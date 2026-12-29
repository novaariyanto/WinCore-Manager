use super::{blocking, St};
use crate::backup::{self, TargetKind};
use crate::error::{AppError, AppResult};
use crate::ipc::PrivilegedOp;
use crate::logging::{self, Activity, Risk};
use crate::models::ActionOutcome;
use crate::service_manager::{self as sm, ServiceInfo, ServiceState, StartType};
use crate::state::AppState;
use serde::Serialize;

#[tauri::command]
pub async fn list_services(state: St<'_>) -> AppResult<Vec<ServiceInfo>> {
    blocking(&state, |_| sm::list()).await
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ServiceImpact {
    pub service: ServiceInfo,
    pub affected_dependents: Vec<String>,
    pub requires_admin: bool,
    pub risk: String,
    pub impact: String,
    pub allowed: bool,
    pub blocked_reason: Option<String>,
}

/// Step 1-4 of the change workflow: status, dependencies, risk, impact (read-only).
#[tauri::command]
pub async fn preview_service_change(state: St<'_>, name: String, action: String) -> AppResult<ServiceImpact> {
    blocking(&state, move |_| {
        let svc = sm::get(&name)?;
        let (allowed, blocked, deps) = match sm::preflight(&name, &action, true) {
            Ok(d) => (true, None, d),
            Err(e @ AppError::Protected(_)) => (false, Some(e.to_string()), Vec::new()),
            Err(e) => return Err(e),
        };
        let impact = match action.as_str() {
            "stop" => format!(
                "{} will stop{}. Features that rely on it stop working until it is started again.",
                svc.display_name,
                if deps.is_empty() { String::new() } else { format!(" together with {} dependent service(s)", deps.len()) }
            ),
            "restart" => format!("{} will be stopped and started again.", svc.display_name),
            "disable" => format!("{} will not start anymore, not even when an application needs it.", svc.display_name),
            "manual" => format!("{} will only start when an application or Windows requests it.", svc.display_name),
            "automatic" | "automatic_delayed" => format!("{} will start automatically with Windows.", svc.display_name),
            "pause" => format!("{} will pause.", svc.display_name),
            _ => format!("{} will be changed.", svc.display_name),
        };
        Ok(ServiceImpact {
            risk: svc.risk.clone(),
            affected_dependents: deps,
            requires_admin: !crate::utils::win::is_elevated(),
            impact,
            allowed,
            blocked_reason: blocked,
            service: svc,
        })
    })
    .await
}

fn backup_service(s: &AppState, name: &str, op: &str, new: ServiceState) -> AppResult<Option<i64>> {
    if !s.settings.read().backup_before_changes {
        return Ok(None);
    }
    let prev = sm::current_state(name)?;
    Ok(Some(backup::record_change(
        &s.db,
        &format!("Service {name}"),
        op,
        TargetKind::Service,
        name,
        &serde_json::to_value(prev)?,
        &serde_json::to_value(new)?,
    )?))
}

#[allow(clippy::too_many_arguments)]
fn run(
    s: &AppState,
    name: &str,
    action: &str,
    op: PrivilegedOp,
    risk: Risk,
    prev: Option<String>,
    new: Option<String>,
    backup_id: Option<i64>,
) -> AppResult<ActionOutcome> {
    let res = crate::security::run_privileged(vec![op]).and_then(|v| v.into_iter().next().ok_or_else(|| AppError::Other("no result".into())));
    let res = match res {
        Ok(o) if o.success => Ok(o),
        Ok(o) => Err(match o.code.as_deref() {
            Some("PROTECTED") => AppError::Protected(o.message),
            Some("ELEVATION_REQUIRED") => AppError::ElevationRequired(o.message),
            Some("TIMEOUT") => AppError::Timeout(o.message),
            Some("CONFLICT") => AppError::Conflict(o.message),
            _ => AppError::Other(o.message),
        }),
        Err(e) => Err(e),
    };
    if res.is_err() {
        if let Some(b) = backup_id {
            let _ = backup::set_item_status(&s.db, b, "not_applied", res.as_ref().err().map(|e| e.to_string()).as_deref());
        }
    }
    logging::record(
        &s.db,
        Activity {
            action,
            target: Some(name.to_string()),
            executed_by: "user",
            module: "services",
            previous_value: prev,
            new_value: new,
            risk: Some(risk),
            ..Default::default()
        },
        &res,
    );
    res
}

fn risk_for(name: &str) -> Risk {
    match crate::protection::check_service(name, None, false).level {
        crate::protection::ProtectionLevel::Protected => Risk::Critical,
        crate::protection::ProtectionLevel::Essential => Risk::High,
        _ => Risk::Medium,
    }
}

/// Steps 5-9: backup, (confirmation was done by the UI with `acknowledged`), execute, verify, log.
#[tauri::command]
pub async fn service_action(state: St<'_>, name: String, action: String, acknowledged: bool) -> AppResult<ActionOutcome> {
    blocking(&state, move |s| {
        let deps = sm::preflight(&name, &action, acknowledged)?;
        let cur = sm::current_state(&name)?;
        let prev = Some(format!("{} / {}", cur.start_type.as_str(), if cur.running { "running" } else { "stopped" }));
        let risk = risk_for(&name);
        match action.as_str() {
            "start" => run(&s, &name, "service_start", PrivilegedOp::ServiceStart { name: name.clone() }, risk, prev, Some("running".into()), None),
            "stop" => {
                let b = backup_service(&s, &name, "stop", ServiceState { running: false, ..cur })?;
                run(
                    &s,
                    &name,
                    "service_stop",
                    PrivilegedOp::ServiceStop { name: name.clone(), with_dependents: !deps.is_empty() },
                    risk,
                    prev,
                    Some("stopped".into()),
                    b,
                )
            }
            "restart" => {
                let stop = run(
                    &s,
                    &name,
                    "service_stop",
                    PrivilegedOp::ServiceStop { name: name.clone(), with_dependents: !deps.is_empty() },
                    risk,
                    prev.clone(),
                    Some("stopped".into()),
                    None,
                )?;
                let _ = stop;
                let r = run(&s, &name, "service_start", PrivilegedOp::ServiceStart { name: name.clone() }, risk, prev, Some("running".into()), None)?;
                // Dependents that were running are started again.
                for d in deps {
                    let _ = run(&s, &d, "service_start", PrivilegedOp::ServiceStart { name: d.clone() }, risk, None, Some("running".into()), None);
                }
                Ok(r)
            }
            "pause" => run(&s, &name, "service_pause", PrivilegedOp::ServicePause { name: name.clone() }, risk, prev, Some("paused".into()), None),
            "resume" => run(&s, &name, "service_resume", PrivilegedOp::ServiceResume { name: name.clone() }, risk, prev, Some("running".into()), None),
            _ => Err(AppError::invalid("action must be start, stop, restart, pause or resume")),
        }
    })
    .await
}

#[tauri::command]
pub async fn set_service_start_type(state: St<'_>, name: String, start_type: String, acknowledged: bool) -> AppResult<ActionOutcome> {
    blocking(&state, move |s| {
        let t = StartType::parse(&start_type)?;
        let op_name = if t == StartType::Disabled { "disable" } else { "config" };
        sm::preflight(&name, op_name, acknowledged)?;
        let cur = sm::current_state(&name)?;
        if cur.start_type == t {
            return Ok(ActionOutcome::ok(&name, "already set"));
        }
        let b = backup_service(&s, &name, "set_start_type", ServiceState { start_type: t, running: cur.running })?;
        run(
            &s,
            &name,
            "service_set_start_type",
            PrivilegedOp::ServiceSetStartType { name: name.clone(), start_type: t },
            risk_for(&name),
            Some(cur.start_type.as_str().into()),
            Some(t.as_str().into()),
            b,
        )
    })
    .await
}

/// Restores the configuration captured before the most recent WinCore change to this service.
#[tauri::command]
pub async fn restore_service(state: St<'_>, name: String, force: bool) -> AppResult<ActionOutcome> {
    blocking(&state, move |s| {
        sm::validate_name(&name)?;
        let id: Option<i64> = s.db.with(|c| {
            use rusqlite::OptionalExtension;
            Ok(c.query_row(
                "SELECT id FROM backup_items WHERE target_kind='service' AND target_id=?1 AND new_value IS NOT NULL AND restore_status IN ('pending','conflict','failed') ORDER BY id ASC LIMIT 1",
                [&name],
                |r| r.get(0),
            )
            .optional()?)
        })?;
        let id = id.ok_or_else(|| AppError::NotFound(format!("no pending WinCore change recorded for {name}")))?;
        let r = backup::restore_item(&s.db, id, force);
        logging::record(&s.db, Activity { action: "service_restore", target: Some(name.clone()), executed_by: "user", module: "services", risk: Some(Risk::Medium), ..Default::default() }, &r);
        r
    })
    .await
}
