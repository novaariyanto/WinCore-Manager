use super::{blocking, St};
use crate::backup::{self, TargetKind};
use crate::error::{AppError, AppResult};
use crate::ipc::PrivilegedOp;
use crate::logging::{self, Activity, Risk};
use crate::models::ActionOutcome;
use crate::startup_manager::{self as sm, StartupEntry};

#[tauri::command]
pub async fn list_startup(state: St<'_>) -> AppResult<Vec<StartupEntry>> {
    blocking(&state, |_| sm::list(true)).await
}

#[tauri::command]
pub async fn set_startup_enabled(state: St<'_>, id: String, enabled: bool) -> AppResult<ActionOutcome> {
    blocking(&state, move |s| {
        let (loc, _) = sm::parse_id(&id)?;
        if loc == sm::Location::ScheduledTask {
            let t = crate::scheduled_tasks::get(&sm::parse_id(&id)?.1)?;
            if t.protection.level == crate::protection::ProtectionLevel::Protected {
                return Err(AppError::Protected("protected Windows task".into()));
            }
        }
        let before = sm::current_state(&id)?;
        if before.enabled == enabled {
            return Ok(ActionOutcome::ok(&id, "already in that state"));
        }
        let mut after = before.clone();
        after.enabled = enabled;
        if !enabled {
            after.value = if loc.registry_once() { None } else { before.value.clone() };
        }
        let bid = if s.settings.read().backup_before_changes {
            Some(backup::record_change(
                &s.db,
                "Startup entry",
                if enabled { "enable" } else { "disable" },
                TargetKind::Startup,
                &id,
                &serde_json::to_value(&before)?,
                &serde_json::to_value(&after)?,
            )?)
        } else {
            None
        };
        // Re-enabling a RunOnce entry needs the original value from the backup.
        let backup_state = if enabled && before.value.is_none() {
            let prevs: Vec<String> = s.db.with(|c| {
                let mut st =
                    c.prepare_cached("SELECT previous_value FROM backup_items WHERE target_kind='startup' AND target_id=?1 ORDER BY id DESC LIMIT 50")?;
                let r = st.query_map([&id], |r| r.get::<_, String>(0))?.collect::<Result<Vec<_>, _>>()?;
                Ok(r)
            })?;
            prevs.iter().filter_map(|v| serde_json::from_str::<sm::StartupState>(v).ok()).find(|st| st.value.is_some())
        } else {
            Some(before.clone())
        };
        let res = if loc.requires_admin() {
            crate::security::run_privileged(vec![PrivilegedOp::StartupSetEnabled { id: id.clone(), enabled, backup: backup_state }])
                .and_then(|v| v.into_iter().next().ok_or_else(|| AppError::Other("no result".into())))
                .and_then(|o| if o.success { Ok(o) } else { Err(AppError::Other(o.message)) })
        } else {
            sm::set_enabled(&id, enabled, backup_state.as_ref()).map(|_| ActionOutcome::ok(&id, if enabled { "enabled" } else { "disabled" }))
        };
        if res.is_err() {
            if let Some(b) = bid {
                let _ = backup::set_item_status(&s.db, b, "not_applied", None);
            }
        }
        logging::record(
            &s.db,
            Activity {
                action: if enabled { "startup_enable" } else { "startup_disable" },
                target: Some(id.clone()),
                executed_by: "user",
                module: "startup",
                previous_value: Some(before.enabled.to_string()),
                new_value: Some(enabled.to_string()),
                risk: Some(Risk::Low),
                ..Default::default()
            },
            &res,
        );
        res
    })
    .await
}

#[tauri::command]
pub async fn restore_startup(state: St<'_>, id: String, force: bool) -> AppResult<ActionOutcome> {
    blocking(&state, move |s| {
        sm::parse_id(&id)?;
        let item: Option<i64> = s.db.with(|c| {
            use rusqlite::OptionalExtension;
            Ok(c.query_row(
                "SELECT id FROM backup_items WHERE target_kind='startup' AND target_id=?1 AND new_value IS NOT NULL AND restore_status IN ('pending','conflict','failed') ORDER BY id ASC LIMIT 1",
                [&id],
                |r| r.get(0),
            )
            .optional()?)
        })?;
        let item = item.ok_or_else(|| AppError::NotFound("no pending WinCore change recorded for this entry".into()))?;
        let r = backup::restore_item(&s.db, item, force);
        logging::record(&s.db, Activity { action: "startup_restore", target: Some(id.clone()), executed_by: "user", module: "startup", risk: Some(Risk::Low), ..Default::default() }, &r);
        r
    })
    .await
}

#[tauri::command]
pub async fn export_startup_csv(state: St<'_>, path: String) -> AppResult<usize> {
    blocking(&state, move |_| {
        let list = sm::list(true)?;
        use super::csv_escape as e;
        let mut out = String::from("Name,Publisher,Executable,Command,Location,Type,Enabled,File exists,Recommendation\r\n");
        for x in &list {
            out.push_str(&format!(
                "{},{},{},{},{},{},{},{},{}\r\n",
                e(&x.name),
                e(x.publisher.as_deref().unwrap_or("")),
                e(x.executable.as_deref().unwrap_or("")),
                e(&x.command),
                e(&x.location_label),
                e(&x.startup_type),
                x.enabled,
                x.exists,
                e(&x.recommendation)
            ));
        }
        super::write_user_file(&path, &["csv"], out.as_bytes())?;
        Ok(list.len())
    })
    .await
}
