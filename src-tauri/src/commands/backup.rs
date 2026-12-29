use super::{blocking, St};
use crate::backup::{self, BackupExport, BackupItem, Snapshot};
use crate::error::AppResult;
use crate::logging::{self, Activity, Risk};
use crate::models::ActionOutcome;

#[tauri::command]
pub async fn list_snapshots(state: St<'_>) -> AppResult<Vec<Snapshot>> {
    blocking(&state, |s| backup::list_snapshots(&s.db)).await
}

#[tauri::command]
pub async fn list_backup_items(state: St<'_>, snapshot_id: i64) -> AppResult<Vec<BackupItem>> {
    blocking(&state, move |s| backup::list_items(&s.db, snapshot_id)).await
}

#[tauri::command]
pub async fn create_snapshot(state: St<'_>, label: String) -> AppResult<(i64, usize)> {
    let label: String = label.chars().take(120).collect();
    blocking(&state, move |s| {
        let r = backup::create_full_snapshot(&s.db, if label.trim().is_empty() { "Manual snapshot" } else { &label });
        logging::record(
            &s.db,
            Activity {
                action: "create_snapshot",
                target: Some(label.clone()),
                executed_by: "user",
                module: "backup",
                new_value: r.as_ref().ok().map(|(_, n)| format!("{n} items")),
                ..Default::default()
            },
            &r,
        );
        r
    })
    .await
}

#[tauri::command]
pub async fn restore_backup_item(state: St<'_>, id: i64, force: bool) -> AppResult<ActionOutcome> {
    blocking(&state, move |s| {
        let r = backup::restore_item(&s.db, id, force);
        logging::record(
            &s.db,
            Activity {
                action: "restore_item",
                target: Some(id.to_string()),
                executed_by: "user",
                module: "backup",
                risk: Some(Risk::Medium),
                ..Default::default()
            },
            &r,
        );
        r
    })
    .await
}

#[tauri::command]
pub async fn restore_snapshot(state: St<'_>, id: i64, force: bool) -> AppResult<Vec<ActionOutcome>> {
    blocking(&state, move |s| {
        let r = backup::restore_snapshot(&s.db, id, force);
        logging::record(
            &s.db,
            Activity {
                action: "restore_snapshot",
                target: Some(id.to_string()),
                executed_by: "user",
                module: "backup",
                risk: Some(Risk::Medium),
                new_value: r
                    .as_ref()
                    .ok()
                    .map(|v| format!("{} ok, {} failed", v.iter().filter(|o| o.success).count(), v.iter().filter(|o| !o.success).count())),
                ..Default::default()
            },
            &r,
        );
        r
    })
    .await
}

#[tauri::command]
pub async fn export_backup(state: St<'_>, id: i64, path: String) -> AppResult<()> {
    blocking(&state, move |s| {
        let ex = backup::export(&s.db, id)?;
        super::write_user_file(&path, &["json"], &serde_json::to_vec_pretty(&ex)?)
    })
    .await
}

#[tauri::command]
pub async fn import_backup(state: St<'_>, path: String) -> AppResult<i64> {
    blocking(&state, move |s| {
        let data = super::read_user_file(&path, &["json"])?;
        let ex: BackupExport = serde_json::from_slice(&data)?;
        let r = backup::import(&s.db, &ex);
        logging::record(
            &s.db,
            Activity { action: "import_backup", target: Some(path.clone()), executed_by: "user", module: "backup", ..Default::default() },
            &r,
        );
        r
    })
    .await
}

#[tauri::command]
pub async fn pending_system_changes(state: St<'_>) -> AppResult<i64> {
    blocking(&state, |s| backup::pending_system_changes(&s.db)).await
}

/// Creates a Windows System Restore point (optional, user-initiated, requires admin; uses the
/// documented SRSetRestorePointW through the System Restore service).
#[tauri::command]
pub async fn create_restore_point(state: St<'_>, description: String) -> AppResult<ActionOutcome> {
    let description: String = description.chars().take(60).collect();
    blocking(&state, move |s| {
        let r = crate::backup::restore_point::create(&description);
        logging::record(
            &s.db,
            Activity { action: "create_restore_point", target: Some(description.clone()), executed_by: "user", module: "backup", ..Default::default() },
            &r,
        );
        r.map(|seq| ActionOutcome::ok("System Restore", format!("restore point created (sequence {seq})")))
    })
    .await
}
