//! Configuration backup & restore with conflict detection.
//!
//! Every change WinCore makes to a service, startup entry, scheduled task, power scheme or its
//! own configuration is preceded by a backup item holding the previous value and the value
//! WinCore is about to set. Restoring compares the *current* value with what WinCore set: if
//! someone else changed it since, the restore reports a conflict instead of overwriting.

pub mod restore_point;

use crate::database::Db;
use crate::error::{AppError, AppResult};
use crate::ipc::PrivilegedOp;
use crate::models::ActionOutcome;
use crate::service_manager::{ServiceState, StartType};
use crate::startup_manager::StartupState;
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TargetKind {
    Service,
    Startup,
    Task,
    Power,
    Settings,
    AutomationRules,
    Profiles,
    /// Storage Optimizer settings, exclusions and schedules.
    StorageConfig,
}

impl TargetKind {
    pub fn as_str(self) -> &'static str {
        match self {
            TargetKind::Service => "service",
            TargetKind::Startup => "startup",
            TargetKind::Task => "task",
            TargetKind::Power => "power",
            TargetKind::Settings => "settings",
            TargetKind::AutomationRules => "automation_rules",
            TargetKind::Profiles => "profiles",
            TargetKind::StorageConfig => "storage_config",
        }
    }
    pub fn parse(s: &str) -> AppResult<Self> {
        Ok(match s {
            "service" => TargetKind::Service,
            "startup" => TargetKind::Startup,
            "task" => TargetKind::Task,
            "power" => TargetKind::Power,
            "settings" => TargetKind::Settings,
            "automation_rules" => TargetKind::AutomationRules,
            "profiles" => TargetKind::Profiles,
            "storage_config" => TargetKind::StorageConfig,
            _ => return Err(AppError::invalid("unknown backup target kind")),
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub id: i64,
    pub uuid: String,
    pub created_at: i64,
    pub label: String,
    pub kind: String,
    pub item_count: i64,
    pub pending: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupItem {
    pub id: i64,
    pub snapshot_id: i64,
    pub created_at: i64,
    pub operation: String,
    pub target_kind: String,
    pub target_id: String,
    pub previous_value: Value,
    pub new_value: Option<Value>,
    pub restore_status: String,
    pub restored_at: Option<i64>,
    pub message: Option<String>,
}

pub fn create_snapshot(db: &Db, label: &str, kind: &str) -> AppResult<i64> {
    db.with(|c| {
        c.execute(
            "INSERT INTO backup_snapshots(uuid,created_at,label,kind,item_count) VALUES(?1,?2,?3,?4,0)",
            params![uuid::Uuid::new_v4().to_string(), crate::utils::time::now_ms(), label, kind],
        )?;
        Ok(c.last_insert_rowid())
    })
}

pub fn add_item(db: &Db, snapshot_id: i64, operation: &str, kind: TargetKind, target_id: &str, previous: &Value, new: Option<&Value>) -> AppResult<i64> {
    db.tx(|tx| {
        let now = crate::utils::time::now_ms();
        tx.execute(
            "INSERT INTO backup_items(snapshot_id,created_at,operation,target_kind,target_id,previous_value,new_value,restore_status)
             VALUES(?1,?2,?3,?4,?5,?6,?7,'pending')",
            params![snapshot_id, now, operation, kind.as_str(), target_id, previous.to_string(), new.map(|v| v.to_string())],
        )?;
        let item_id = tx.last_insert_rowid();
        tx.execute("UPDATE backup_snapshots SET item_count=item_count+1 WHERE id=?1", [snapshot_id])?;
        // Typed per-domain snapshot tables.
        match kind {
            TargetKind::Service => {
                if let Ok(s) = serde_json::from_value::<ServiceState>(previous.clone()) {
                    let (raw, delayed) = s.start_type.raw().map(|(r, d)| (r.0 as i64, d)).unwrap_or((-1, false));
                    tx.execute(
                        "INSERT INTO service_snapshots(backup_item_id,service_name,start_type,delayed_auto,was_running,created_at) VALUES(?1,?2,?3,?4,?5,?6)",
                        params![item_id, target_id, raw, delayed, s.running, now],
                    )?;
                }
            }
            TargetKind::Startup => {
                if let Ok(s) = serde_json::from_value::<StartupState>(previous.clone()) {
                    let (loc, name) = crate::startup_manager::parse_id(target_id).unwrap_or((crate::startup_manager::Location::HkcuRun, target_id.into()));
                    tx.execute(
                        "INSERT INTO startup_snapshots(backup_item_id,entry_id,location,value_name,reg_type,reg_data,approved_data,created_at) VALUES(?1,?2,?3,?4,?5,?6,?7,?8)",
                        params![item_id, target_id, loc.label(), name, s.value.as_ref().map(|v| v.kind), s.value.as_ref().map(|v| v.data.clone()), s.approved, now],
                    )?;
                }
            }
            TargetKind::Task => {
                let enabled = previous.get("enabled").and_then(|v| v.as_bool()).unwrap_or(false);
                tx.execute(
                    "INSERT INTO scheduled_task_snapshots(backup_item_id,task_path,enabled,created_at) VALUES(?1,?2,?3,?4)",
                    params![item_id, target_id, enabled, now],
                )?;
            }
            _ => {}
        }
        Ok(item_id)
    })
}

/// Convenience: one snapshot for a single change.
pub fn record_change(db: &Db, label: &str, op: &str, kind: TargetKind, target: &str, previous: &Value, new: &Value) -> AppResult<i64> {
    let s = create_snapshot(db, label, "change")?;
    add_item(db, s, op, kind, target, previous, Some(new))
}

pub fn set_item_status(db: &Db, id: i64, status: &str, message: Option<&str>) -> AppResult<()> {
    db.with(|c| {
        c.execute(
            "UPDATE backup_items SET restore_status=?2, restored_at=?3, message=?4 WHERE id=?1",
            params![id, status, crate::utils::time::now_ms(), message],
        )?;
        Ok(())
    })
}

pub fn list_snapshots(db: &Db) -> AppResult<Vec<Snapshot>> {
    db.with(|c| {
        let mut st = c.prepare_cached(
            "SELECT s.id,s.uuid,s.created_at,s.label,s.kind,s.item_count,
                    (SELECT count(*) FROM backup_items i WHERE i.snapshot_id=s.id AND i.restore_status IN ('pending','conflict','failed'))
             FROM backup_snapshots s ORDER BY s.created_at DESC LIMIT 1000",
        )?;
        let r = st
            .query_map([], |r| {
                Ok(Snapshot {
                    id: r.get(0)?,
                    uuid: r.get(1)?,
                    created_at: r.get(2)?,
                    label: r.get(3)?,
                    kind: r.get(4)?,
                    item_count: r.get(5)?,
                    pending: r.get(6)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(r)
    })
}

fn row_to_item(r: &rusqlite::Row<'_>) -> rusqlite::Result<BackupItem> {
    let prev: String = r.get(5)?;
    let new: Option<String> = r.get(6)?;
    Ok(BackupItem {
        id: r.get(0)?,
        snapshot_id: r.get(1)?,
        created_at: r.get(2)?,
        operation: r.get(3)?,
        target_kind: r.get(4)?,
        target_id: r.get(7)?,
        previous_value: serde_json::from_str(&prev).unwrap_or(Value::Null),
        new_value: new.and_then(|n| serde_json::from_str(&n).ok()),
        restore_status: r.get(8)?,
        restored_at: r.get(9)?,
        message: r.get(10)?,
    })
}

const ITEM_COLS: &str = "id,snapshot_id,created_at,operation,target_kind,previous_value,new_value,target_id,restore_status,restored_at,message";

pub fn list_items(db: &Db, snapshot_id: i64) -> AppResult<Vec<BackupItem>> {
    db.with(|c| {
        let mut st = c.prepare_cached(&format!("SELECT {ITEM_COLS} FROM backup_items WHERE snapshot_id=?1 ORDER BY id"))?;
        let r = st.query_map([snapshot_id], row_to_item)?.collect::<Result<Vec<_>, _>>()?;
        Ok(r)
    })
}

pub fn get_item(db: &Db, id: i64) -> AppResult<BackupItem> {
    db.with(|c| {
        c.query_row(&format!("SELECT {ITEM_COLS} FROM backup_items WHERE id=?1"), [id], row_to_item)
            .optional()?
            .ok_or_else(|| AppError::NotFound(format!("backup item {id}")))
    })
}

/// Items that WinCore changed and that are not restored yet (for the uninstaller notice).
pub fn pending_system_changes(db: &Db) -> AppResult<i64> {
    db.with(|c| {
        Ok(c.query_row(
            "SELECT count(*) FROM backup_items WHERE new_value IS NOT NULL AND restore_status='pending' AND target_kind IN ('service','startup','task','power')",
            [],
            |r| r.get(0),
        )?)
    })
}

/// Reads the current value of a target, in the same JSON shape as stored backups.
pub fn current_value(kind: TargetKind, target: &str, db: &Db) -> AppResult<Value> {
    Ok(match kind {
        TargetKind::Service => serde_json::to_value(crate::service_manager::current_state(target)?)?,
        TargetKind::Startup => serde_json::to_value(crate::startup_manager::current_state(target)?)?,
        TargetKind::Task => serde_json::json!({ "enabled": crate::scheduled_tasks::get(target)?.enabled }),
        TargetKind::Power => serde_json::json!({ "scheme": crate::optimizer::power::active_scheme()? }),
        TargetKind::Settings => serde_json::to_value(crate::database::settings::load(db)?)?,
        TargetKind::AutomationRules => serde_json::to_value(crate::automation::list_rules(db)?)?,
        TargetKind::Profiles => serde_json::to_value(crate::optimizer::profiles::list(db)?)?,
        TargetKind::StorageConfig => serde_json::to_value(crate::storage::config_snapshot(db)?)?,
    })
}

/// Comparison that ignores volatile fields (e.g. the timestamp in StartupApproved bytes).
fn same(kind: TargetKind, a: &Value, b: &Value) -> bool {
    match kind {
        TargetKind::Startup => {
            let pa: Option<StartupState> = serde_json::from_value(a.clone()).ok();
            let pb: Option<StartupState> = serde_json::from_value(b.clone()).ok();
            match (pa, pb) {
                (Some(x), Some(y)) => x.enabled == y.enabled && (x.value.is_none() || y.value.is_none() || x.value == y.value),
                _ => a == b,
            }
        }
        TargetKind::Service => {
            let pa: Option<ServiceState> = serde_json::from_value(a.clone()).ok();
            let pb: Option<ServiceState> = serde_json::from_value(b.clone()).ok();
            match (pa, pb) {
                // Running state changes on its own; configuration is what we compare.
                (Some(x), Some(y)) => x.start_type == y.start_type,
                _ => a == b,
            }
        }
        _ => a == b,
    }
}

/// Operations needed to put a target back to `previous`.
fn restore_ops(kind: TargetKind, target: &str, previous: &Value) -> AppResult<Vec<PrivilegedOp>> {
    Ok(match kind {
        TargetKind::Service => {
            let s: ServiceState = serde_json::from_value(previous.clone())?;
            let mut ops = Vec::new();
            if matches!(s.start_type, StartType::Automatic | StartType::AutomaticDelayed | StartType::Manual | StartType::Disabled) {
                ops.push(PrivilegedOp::ServiceSetStartType { name: target.into(), start_type: s.start_type });
            }
            if s.running {
                ops.push(PrivilegedOp::ServiceStart { name: target.into() });
            }
            ops
        }
        TargetKind::Startup => vec![PrivilegedOp::StartupRestore { id: target.into(), state: serde_json::from_value(previous.clone())? }],
        TargetKind::Task => vec![PrivilegedOp::TaskSetEnabled {
            path: target.into(),
            enabled: previous.get("enabled").and_then(|v| v.as_bool()).ok_or_else(|| AppError::invalid("bad task backup"))?,
        }],
        _ => Vec::new(),
    })
}

enum Check {
    /// Nothing to do (already at the backed-up value).
    Done(ActionOutcome),
    Ready(BackupItem, TargetKind),
}

/// Conflict detection shared by single and batched restores.
fn check_item(db: &Db, id: i64, force: bool) -> AppResult<Check> {
    let item = get_item(db, id)?;
    let kind = TargetKind::parse(&item.target_kind)?;
    let current = match current_value(kind, &item.target_id, db) {
        Ok(v) => v,
        Err(AppError::NotFound(m)) => {
            set_item_status(db, id, "failed", Some("target no longer exists"))?;
            return Err(AppError::NotFound(m));
        }
        Err(e) => return Err(e),
    };
    if same(kind, &current, &item.previous_value) {
        set_item_status(db, id, "restored", Some("already at the backed-up value"))?;
        return Ok(Check::Done(ActionOutcome::ok(&item.target_id, "already at the backed-up value")));
    }
    let changed_by_others = match &item.new_value {
        Some(nv) => !same(kind, &current, nv),
        // Reference snapshot: any difference is a change made after the snapshot.
        None => true,
    };
    if changed_by_others && !force {
        set_item_status(db, id, "conflict", Some("value changed after the backup; review before restoring"))?;
        return Err(AppError::Conflict(format!(
            "{} '{}' was changed after this backup (current: {}). Confirm to overwrite.",
            kind.as_str(),
            item.target_id,
            current
        )));
    }
    Ok(Check::Ready(item, kind))
}

fn is_system_kind(kind: TargetKind) -> bool {
    matches!(kind, TargetKind::Service | TargetKind::Startup | TargetKind::Task)
}

fn apply_local(db: &Db, item: &BackupItem, kind: TargetKind) -> AppResult<String> {
    match kind {
        TargetKind::Service | TargetKind::Startup | TargetKind::Task => {
            let ops = restore_ops(kind, &item.target_id, &item.previous_value)?;
            let outcomes = crate::security::run_privileged(ops)?;
            match outcomes.iter().find(|o| !o.success) {
                Some(f) => Err(AppError::Other(f.message.clone())),
                None => Ok("restored".into()),
            }
        }
        TargetKind::Power => {
            let g = item.previous_value.get("scheme").and_then(|v| v.as_str()).ok_or_else(|| AppError::invalid("bad power backup"))?;
            crate::optimizer::power::set_scheme(g).map(|_| "restored".into())
        }
        TargetKind::Settings => {
            let s: crate::database::settings::AppSettings = serde_json::from_value(item.previous_value.clone())?;
            crate::database::settings::save(db, &s).map(|_| "restored".into())
        }
        TargetKind::AutomationRules => {
            let rules: Vec<crate::automation::Rule> = serde_json::from_value(item.previous_value.clone())?;
            crate::automation::replace_rules(db, &rules).map(|_| "restored".into())
        }
        TargetKind::Profiles => {
            let p: Vec<crate::optimizer::profiles::Profile> = serde_json::from_value(item.previous_value.clone())?;
            crate::optimizer::profiles::replace_custom(db, &p).map(|_| "restored".into())
        }
        TargetKind::StorageConfig => {
            let c: crate::storage::StorageConfig = serde_json::from_value(item.previous_value.clone())?;
            crate::storage::apply_config(db, &c).map(|_| "restored".into())
        }
    }
}

fn finish(db: &Db, item: &BackupItem, r: AppResult<String>) -> AppResult<ActionOutcome> {
    match r {
        Ok(m) => {
            set_item_status(db, item.id, "restored", None)?;
            Ok(ActionOutcome::ok(&item.target_id, m))
        }
        Err(e) => {
            set_item_status(db, item.id, "failed", Some(&e.to_string()))?;
            Err(e)
        }
    }
}

/// Restores one item. `force` overrides a detected conflict after the user reviewed it.
pub fn restore_item(db: &Db, id: i64, force: bool) -> AppResult<ActionOutcome> {
    match check_item(db, id, force)? {
        Check::Done(o) => Ok(o),
        Check::Ready(item, kind) => {
            let r = apply_local(db, &item, kind);
            finish(db, &item, r)
        }
    }
}

/// Restores several items (newest first). All operations that need administrator rights are
/// sent to the elevated helper in one batch, so the user sees at most one UAC prompt.
pub fn restore_many(db: &Db, ids: &[i64], force: bool) -> AppResult<Vec<ActionOutcome>> {
    let mut out = Vec::new();
    let mut batch: Vec<(BackupItem, std::ops::Range<usize>)> = Vec::new();
    let mut ops: Vec<PrivilegedOp> = Vec::new();
    for &id in ids {
        match check_item(db, id, force) {
            Ok(Check::Done(o)) => out.push(o),
            Ok(Check::Ready(item, kind)) if is_system_kind(kind) => match restore_ops(kind, &item.target_id, &item.previous_value) {
                Ok(o) => {
                    let start = ops.len();
                    ops.extend(o);
                    batch.push((item, start..ops.len()));
                }
                Err(e) => out.push(ActionOutcome::err(&item.target_id, &e)),
            },
            Ok(Check::Ready(item, kind)) => {
                let r = apply_local(db, &item, kind);
                out.push(finish(db, &item, r).unwrap_or_else(|e| ActionOutcome::err(&item.target_id, &e)));
            }
            Err(e) => {
                let target = get_item(db, id).map(|i| i.target_id).unwrap_or_else(|_| id.to_string());
                out.push(ActionOutcome::err(target, &e));
            }
        }
    }
    if !ops.is_empty() {
        match crate::security::run_privileged(ops) {
            Ok(results) => {
                for (item, range) in batch {
                    let failed = results.get(range).unwrap_or(&[]).iter().find(|o| !o.success).map(|o| o.message.clone());
                    let r = match failed {
                        Some(m) => Err(AppError::Other(m)),
                        None => Ok("restored".to_string()),
                    };
                    out.push(finish(db, &item, r).unwrap_or_else(|e| ActionOutcome::err(&item.target_id, &e)));
                }
            }
            Err(e) => {
                for (item, _) in batch {
                    let _ = set_item_status(db, item.id, "failed", Some(&e.to_string()));
                    out.push(ActionOutcome::err(&item.target_id, &e));
                }
            }
        }
    }
    Ok(out)
}

pub fn restore_snapshot(db: &Db, snapshot_id: i64, force: bool) -> AppResult<Vec<ActionOutcome>> {
    let items = list_items(db, snapshot_id)?;
    // Restore in reverse order of application.
    let ids: Vec<i64> = items.iter().rev().filter(|i| i.restore_status != "restored").map(|i| i.id).collect();
    restore_many(db, &ids, force)
}

/// Every change WinCore made to Windows that has not been restored yet, newest first.
pub fn pending_system_item_ids(db: &Db) -> AppResult<Vec<i64>> {
    db.with(|c| {
        let mut st = c.prepare(
            "SELECT id FROM backup_items WHERE new_value IS NOT NULL AND restore_status='pending' AND target_kind IN ('service','startup','task','power') ORDER BY id DESC",
        )?;
        let ids = st.query_map([], |r| r.get::<_, i64>(0))?.collect::<Result<Vec<_>, _>>()?;
        Ok(ids)
    })
}

/// Full reference snapshot of all supported settings (read-only operation).
pub fn create_full_snapshot(db: &Db, label: &str) -> AppResult<(i64, usize)> {
    let sid = create_snapshot(db, label, "full")?;
    let mut n = 0;
    if let Ok(services) = crate::service_manager::list() {
        for s in services.into_iter().filter(|s| s.protection.level != crate::protection::ProtectionLevel::Protected) {
            let v = serde_json::to_value(ServiceState { start_type: s.start_type, running: s.status == "running" })?;
            add_item(db, sid, "snapshot", TargetKind::Service, &s.name, &v, None)?;
            n += 1;
        }
    }
    if let Ok(entries) = crate::startup_manager::list(false) {
        for e in entries {
            if let Ok(st) = crate::startup_manager::current_state(&e.id) {
                add_item(db, sid, "snapshot", TargetKind::Startup, &e.id, &serde_json::to_value(st)?, None)?;
                n += 1;
            }
        }
    }
    if let Ok(tasks) = crate::scheduled_tasks::list() {
        for t in tasks.into_iter().filter(|t| t.protection.level == crate::protection::ProtectionLevel::None) {
            add_item(db, sid, "snapshot", TargetKind::Task, &t.path, &serde_json::json!({ "enabled": t.enabled }), None)?;
            n += 1;
        }
    }
    if let Ok(g) = crate::optimizer::power::active_scheme() {
        add_item(db, sid, "snapshot", TargetKind::Power, "active_scheme", &serde_json::json!({ "scheme": g }), None)?;
        n += 1;
    }
    for kind in [TargetKind::Settings, TargetKind::AutomationRules, TargetKind::Profiles, TargetKind::StorageConfig] {
        let v = current_value(kind, kind.as_str(), db)?;
        add_item(db, sid, "snapshot", kind, kind.as_str(), &v, None)?;
        n += 1;
    }
    Ok((sid, n))
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupExport {
    pub format: String,
    pub exported_at: String,
    pub snapshot: Snapshot,
    pub items: Vec<BackupItem>,
}

pub fn export(db: &Db, snapshot_id: i64) -> AppResult<BackupExport> {
    let snap = list_snapshots(db)?.into_iter().find(|s| s.id == snapshot_id).ok_or_else(|| AppError::NotFound("snapshot".into()))?;
    Ok(BackupExport { format: "wincore-backup/1".into(), exported_at: crate::utils::time::now_rfc3339(), snapshot: snap, items: list_items(db, snapshot_id)? })
}

pub fn import(db: &Db, data: &BackupExport) -> AppResult<i64> {
    if data.format != "wincore-backup/1" {
        return Err(AppError::invalid("unsupported backup format"));
    }
    if data.items.len() > 100_000 {
        return Err(AppError::invalid("backup too large"));
    }
    for i in &data.items {
        TargetKind::parse(&i.target_kind)?;
        if i.target_id.len() > 2048 {
            return Err(AppError::invalid("invalid target id"));
        }
        if i.target_kind == "startup" {
            crate::startup_manager::parse_id(&i.target_id)?;
        }
        if i.target_kind == "service" {
            crate::service_manager::validate_name(&i.target_id)?;
        }
        if i.target_kind == "task" {
            crate::scheduled_tasks::validate_path(&i.target_id)?;
        }
    }
    let sid = create_snapshot(db, &format!("Imported: {}", data.snapshot.label), "imported")?;
    for i in &data.items {
        add_item(db, sid, &i.operation, TargetKind::parse(&i.target_kind)?, &i.target_id, &i.previous_value, i.new_value.as_ref())?;
    }
    Ok(sid)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_backup_and_conflict_detection() {
        let db = Db::open_in_memory().unwrap();
        let before = crate::database::settings::load(&db).unwrap();
        let mut after = before.clone();
        after.language = "id".into();
        let item = record_change(
            &db,
            "lang",
            "update",
            TargetKind::Settings,
            "settings",
            &serde_json::to_value(&before).unwrap(),
            &serde_json::to_value(&after).unwrap(),
        )
        .unwrap();
        crate::database::settings::save(&db, &after).unwrap();
        // Someone else changes it again -> conflict
        let mut other = after.clone();
        other.theme = "dark".into();
        crate::database::settings::save(&db, &other).unwrap();
        assert!(matches!(restore_item(&db, item, false), Err(AppError::Conflict(_))));
        assert_eq!(get_item(&db, item).unwrap().restore_status, "conflict");
        // Forced restore after review
        restore_item(&db, item, true).unwrap();
        assert_eq!(crate::database::settings::load(&db).unwrap(), before);
        assert_eq!(get_item(&db, item).unwrap().restore_status, "restored");
    }

    #[test]
    fn clean_restore_without_conflict() {
        let db = Db::open_in_memory().unwrap();
        let before = crate::database::settings::load(&db).unwrap();
        let after = crate::database::settings::AppSettings { compact_mode: true, ..before.clone() };
        let item = record_change(
            &db,
            "c",
            "update",
            TargetKind::Settings,
            "settings",
            &serde_json::to_value(&before).unwrap(),
            &serde_json::to_value(&after).unwrap(),
        )
        .unwrap();
        crate::database::settings::save(&db, &after).unwrap();
        restore_item(&db, item, false).unwrap();
        assert!(!crate::database::settings::load(&db).unwrap().compact_mode);
    }

    #[test]
    fn export_import_roundtrip() {
        let db = Db::open_in_memory().unwrap();
        let sid = create_snapshot(&db, "t", "change").unwrap();
        add_item(&db, sid, "update", TargetKind::Task, r"\Vendor\Task", &serde_json::json!({"enabled": true}), Some(&serde_json::json!({"enabled": false})))
            .unwrap();
        let ex = export(&db, sid).unwrap();
        let json = serde_json::to_string(&ex).unwrap();
        let back: BackupExport = serde_json::from_str(&json).unwrap();
        let sid2 = import(&db, &back).unwrap();
        assert_eq!(list_items(&db, sid2).unwrap().len(), 1);
        let mut bad = back;
        bad.items[0].target_id = "no-leading-backslash".into();
        assert!(import(&db, &bad).is_err());
    }

    /// Startup backup -> change -> restore using a dummy HKCU Run value.
    #[test]
    fn startup_backup_restore_dummy() {
        use crate::utils::registry::{Hive, RegKey, RegValue};
        let db = Db::open_in_memory().unwrap();
        let name = format!("WinCoreBackupTest_{}", std::process::id());
        let run = RegKey::open(Hive::CurrentUser, r"Software\Microsoft\Windows\CurrentVersion\Run", true).unwrap();
        run.set(&name, &RegValue::string(windows::Win32::System::Registry::REG_SZ, r"C:\Windows\System32\notepad.exe")).unwrap();
        let id = crate::startup_manager::make_id(crate::startup_manager::Location::HkcuRun, &name);
        let before = crate::startup_manager::current_state(&id).unwrap();
        crate::startup_manager::set_enabled(&id, false, Some(&before)).unwrap();
        let after = crate::startup_manager::current_state(&id).unwrap();
        let item =
            record_change(&db, "s", "disable", TargetKind::Startup, &id, &serde_json::to_value(&before).unwrap(), &serde_json::to_value(&after).unwrap())
                .unwrap();
        restore_item(&db, item, false).unwrap();
        assert!(crate::startup_manager::current_state(&id).unwrap().enabled);
        run.delete_value(&name).unwrap();
        let _ = RegKey::create(Hive::CurrentUser, r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run").unwrap().delete_value(&name);
    }

    /// Batch restore (used by Backup & Restore and the uninstaller) with two dummy HKCU entries.
    #[test]
    fn restore_many_dummy_startup_entries() {
        use crate::utils::registry::{Hive, RegKey, RegValue};
        let db = Db::open_in_memory().unwrap();
        let run = RegKey::open(Hive::CurrentUser, r"Software\Microsoft\Windows\CurrentVersion\Run", true).unwrap();
        let mut ids = Vec::new();
        let mut names = Vec::new();
        for i in 0..2 {
            let name = format!("WinCoreBatchTest_{}_{}", std::process::id(), i);
            run.set(&name, &RegValue::string(windows::Win32::System::Registry::REG_SZ, r"C:\Windows\System32\notepad.exe")).unwrap();
            let id = crate::startup_manager::make_id(crate::startup_manager::Location::HkcuRun, &name);
            let before = crate::startup_manager::current_state(&id).unwrap();
            crate::startup_manager::set_enabled(&id, false, Some(&before)).unwrap();
            let after = crate::startup_manager::current_state(&id).unwrap();
            ids.push(
                record_change(
                    &db,
                    "batch",
                    "disable",
                    TargetKind::Startup,
                    &id,
                    &serde_json::to_value(&before).unwrap(),
                    &serde_json::to_value(&after).unwrap(),
                )
                .unwrap(),
            );
            names.push((id, name));
        }
        assert_eq!(pending_system_changes(&db).unwrap(), 2);
        let pending = pending_system_item_ids(&db).unwrap();
        let out = restore_many(&db, &pending, false).unwrap();
        assert_eq!(out.len(), 2);
        assert!(out.iter().all(|o| o.success), "{out:?}");
        assert_eq!(pending_system_changes(&db).unwrap(), 0);
        for (id, name) in &names {
            assert!(crate::startup_manager::current_state(id).unwrap().enabled);
            run.delete_value(name).unwrap();
            let _ = RegKey::create(Hive::CurrentUser, r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run").unwrap().delete_value(name);
        }
        let _ = ids;
    }
}
