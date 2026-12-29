use super::{blocking, St};
use crate::backup::{self, TargetKind};
use crate::error::{AppError, AppResult};
use crate::ipc::PrivilegedOp;
use crate::logging::{self, Activity, Risk};
use crate::models::ActionOutcome;
use crate::protection::{self, Actor};
use crate::scheduled_tasks::{self as st, TaskInfo};

#[tauri::command]
pub async fn list_tasks(state: St<'_>) -> AppResult<Vec<TaskInfo>> {
    blocking(&state, |_| st::list()).await
}

#[tauri::command]
pub async fn get_task(state: St<'_>, path: String) -> AppResult<TaskInfo> {
    blocking(&state, move |_| st::get(&path)).await
}

fn exec(op: PrivilegedOp) -> AppResult<ActionOutcome> {
    // Tasks owned by the current user can be changed without elevation; others need the helper.
    let direct = match &op {
        PrivilegedOp::TaskSetEnabled { path, enabled } => {
            st::set_enabled(path, *enabled).map(|_| ActionOutcome::ok(path, if *enabled { "enabled" } else { "disabled" }))
        }
        PrivilegedOp::TaskRun { path } => st::run(path).map(|_| ActionOutcome::ok(path, "started")),
        _ => return Err(AppError::invalid("unexpected op")),
    };
    match direct {
        Err(AppError::ElevationRequired(_)) | Err(AppError::AccessDenied(_)) if !crate::utils::win::is_elevated() => {
            let o = crate::security::run_privileged(vec![op])?.into_iter().next().ok_or_else(|| AppError::Other("no result".into()))?;
            if o.success {
                Ok(o)
            } else {
                Err(AppError::Other(o.message))
            }
        }
        other => other,
    }
}

#[tauri::command]
pub async fn set_task_enabled(state: St<'_>, path: String, enabled: bool, acknowledged: bool) -> AppResult<ActionOutcome> {
    blocking(&state, move |s| {
        st::validate_path(&path)?;
        let v = protection::check_task(&path);
        protection::authorize(&v, Actor::User, acknowledged, false, false)?;
        let before = st::get(&path)?;
        if before.enabled == enabled {
            return Ok(ActionOutcome::ok(&path, "already in that state"));
        }
        let bid = if s.settings.read().backup_before_changes {
            Some(backup::record_change(
                &s.db,
                "Scheduled task",
                if enabled { "enable" } else { "disable" },
                TargetKind::Task,
                &path,
                &serde_json::json!({"enabled": before.enabled}),
                &serde_json::json!({"enabled": enabled}),
            )?)
        } else {
            None
        };
        let res = exec(PrivilegedOp::TaskSetEnabled { path: path.clone(), enabled });
        if res.is_err() {
            if let Some(b) = bid {
                let _ = backup::set_item_status(&s.db, b, "not_applied", None);
            }
        }
        logging::record(
            &s.db,
            Activity {
                action: if enabled { "task_enable" } else { "task_disable" },
                target: Some(path.clone()),
                executed_by: "user",
                module: "tasks",
                previous_value: Some(before.enabled.to_string()),
                new_value: Some(enabled.to_string()),
                risk: Some(if v.level == protection::ProtectionLevel::Essential { Risk::High } else { Risk::Low }),
                ..Default::default()
            },
            &res,
        );
        res
    })
    .await
}

#[tauri::command]
pub async fn run_task(state: St<'_>, path: String) -> AppResult<ActionOutcome> {
    blocking(&state, move |s| {
        st::validate_path(&path)?;
        let res = exec(PrivilegedOp::TaskRun { path: path.clone() });
        logging::record(
            &s.db,
            Activity { action: "task_run", target: Some(path.clone()), executed_by: "user", module: "tasks", risk: Some(Risk::Low), ..Default::default() },
            &res,
        );
        res
    })
    .await
}

#[tauri::command]
pub async fn restore_task(state: St<'_>, path: String, force: bool) -> AppResult<ActionOutcome> {
    blocking(&state, move |s| {
        st::validate_path(&path)?;
        let item: Option<i64> = s.db.with(|c| {
            use rusqlite::OptionalExtension;
            Ok(c.query_row(
                "SELECT id FROM backup_items WHERE target_kind='task' AND target_id=?1 AND new_value IS NOT NULL AND restore_status IN ('pending','conflict','failed') ORDER BY id ASC LIMIT 1",
                [&path],
                |r| r.get(0),
            )
            .optional()?)
        })?;
        let item = item.ok_or_else(|| AppError::NotFound("no pending WinCore change recorded for this task".into()))?;
        let r = backup::restore_item(&s.db, item, force);
        logging::record(&s.db, Activity { action: "task_restore", target: Some(path.clone()), executed_by: "user", module: "tasks", risk: Some(Risk::Low), ..Default::default() }, &r);
        r
    })
    .await
}
