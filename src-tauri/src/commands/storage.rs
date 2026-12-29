//! Storage Optimizer commands. Destructive commands act only on items from a scan this
//! process ran (job id + item ids); the backend re-validates every path before touching it.

use super::{blocking, St};
use crate::error::{AppError, AppResult};
use crate::logging::{self, Activity, Risk};
use crate::storage::{
    self, analyzer::NodeView, automation, cleaner, drives, finders, health, history, optimize, quarantine, safety, JobKind, JobResult, JobStatus, ScanRequest,
};
use serde::Serialize;
use std::sync::atomic::Ordering;
use std::sync::Arc;

// ---------------------------------------------------------------------------------------
// Overview
// ---------------------------------------------------------------------------------------

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LastScans {
    pub analyzer: Option<history::SessionRow>,
    pub cleaner: Option<history::SessionRow>,
    pub duplicates: Option<history::SessionRow>,
    pub large: Option<history::SessionRow>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Overview {
    pub drives: Vec<drives::Drive>,
    pub volume_io: Vec<crate::monitoring::pdh::VolumeIo>,
    pub categories: Option<(history::SessionRow, Vec<history::CategoryStat>)>,
    pub last_scans: LastScans,
    /// Bytes found by the latest Smart Cleaner scan in Safe categories (None = no scan yet).
    pub cleanable_safe: Option<u64>,
    pub cleanable_all: Option<u64>,
    pub cleaner_scanned_at: Option<i64>,
    pub quarantine: quarantine::QSummary,
    pub total_cleaned: i64,
    pub total_reclaimed: Option<i64>,
    pub health: Option<health::HealthReport>,
    pub alerts: Vec<automation::Alert>,
    pub running: Vec<JobStatus>,
    pub recommendations: Vec<Recommendation>,
    pub elevated: bool,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Recommendation {
    pub id: String,
    pub level: String,
    pub title: String,
    pub detail: String,
    /// Tab to open.
    pub tab: String,
}

fn recommendations(drv: &[drives::Drive], settings: &storage::StorageSettings, cleanable: Option<u64>, health: Option<&health::HealthReport>, q: &quarantine::QSummary, cleaner_at: Option<i64>) -> Vec<Recommendation> {
    let mut out = Vec::new();
    for d in drv.iter().filter(|d| d.ready && d.drive_type == "fixed" && d.total > 0) {
        let free_pct = d.free as f64 * 100.0 / d.total as f64;
        if free_pct <= settings.warning_free_pct {
            out.push(Recommendation {
                id: format!("low-space-{}", d.letter),
                level: if free_pct <= settings.critical_free_pct { "critical" } else { "warning" }.into(),
                title: format!("{} has {:.1}% free space", d.letter, free_pct),
                detail: "Analyze the drive to find what uses the space, then review Smart Cleaner and Large Files.".into(),
                tab: "analyzer".into(),
            });
        }
    }
    match cleanable {
        Some(b) if b >= 500 << 20 => out.push(Recommendation {
            id: "cleanable".into(),
            level: "info".into(),
            title: format!("{} can be cleaned safely", storage::fmt_bytes(b)),
            detail: "Found by the last Smart Cleaner scan in Safe categories.".into(),
            tab: "cleaner".into(),
        }),
        None => out.push(Recommendation {
            id: "first-clean-scan".into(),
            level: "info".into(),
            title: "No Smart Cleaner scan yet".into(),
            detail: "Scan to see how much temporary data and cache can be removed. Scanning changes nothing.".into(),
            tab: "cleaner".into(),
        }),
        _ => {}
    }
    if let Some(at) = cleaner_at {
        if crate::utils::time::now_ms() - at > 30 * 86_400_000 {
            out.push(Recommendation { id: "stale-clean-scan".into(), level: "info".into(), title: "Smart Cleaner scan is older than 30 days".into(), detail: "Scan again for current figures.".into(), tab: "cleaner".into() });
        }
    }
    if let Some(h) = health {
        for d in h.disks.iter().filter(|d| d.status == "warning" || d.status == "critical") {
            out.push(Recommendation {
                id: format!("health-{}", d.disk_number),
                level: d.status.clone(),
                title: format!("{}: {}", d.model.clone().unwrap_or_else(|| format!("Disk {}", d.disk_number)), d.status),
                detail: format!("{}. Back up important data.", d.status_reasons.join("; ")),
                tab: "health".into(),
            });
        }
    }
    if q.items > 0 && q.bytes >= 1 << 30 {
        out.push(Recommendation {
            id: "quarantine-size".into(),
            level: "info".into(),
            title: format!("Quarantine holds {}", storage::fmt_bytes(q.bytes)),
            detail: "Files in quarantine still use disk space until they are deleted or expire.".into(),
            tab: "quarantine".into(),
        });
    }
    out
}

#[tauri::command]
pub async fn storage_overview(state: St<'_>) -> AppResult<Overview> {
    blocking(&state, |s| {
        let settings = storage::load_settings(&s.db)?;
        let drv = drives::list();
        let (cleanable_safe, cleanable_all, cleaner_at) = match s.storage.latest(JobKind::Cleaner) {
            Some(j) => match j.result.read().as_ref() {
                Some(JobResult::Cleaner(c)) => (
                    Some(c.categories.iter().filter(|x| x.rule.risk == cleaner::Risk::Safe).map(|x| x.bytes).sum()),
                    Some(c.categories.iter().map(|x| x.bytes).sum()),
                    Some(c.created_at),
                ),
                _ => (None, None, None),
            },
            None => (None, None, None),
        };
        let q = quarantine::summary(&s.db, &settings)?;
        let (total_cleaned, total_reclaimed) = history::totals(&s.db)?;
        let health = s.storage.health.read().clone();
        let alerts = automation::current_alerts(&s, &settings, &drv);
        let recs = recommendations(&drv, &settings, cleanable_safe, health.as_ref(), &q, cleaner_at);
        let running = s.storage.running().iter().map(|j| j.status()).collect();
        let volume_io = s.monitor.lock().volume_io.clone();
        Ok(Overview {
            categories: history::last_categories(&s.db)?,
            last_scans: LastScans {
                analyzer: history::last_session(&s.db, "analyzer")?,
                cleaner: history::last_session(&s.db, "cleaner")?,
                duplicates: history::last_session(&s.db, "duplicates")?,
                large: history::last_session(&s.db, "large")?,
            },
            drives: drv,
            volume_io,
            cleanable_safe,
            cleanable_all,
            cleaner_scanned_at: cleaner_at,
            quarantine: q,
            total_cleaned,
            total_reclaimed,
            health,
            alerts,
            running,
            recommendations: recs,
            elevated: crate::utils::win::is_elevated(),
        })
    })
    .await
}

#[tauri::command]
pub async fn storage_drives(state: St<'_>) -> AppResult<Vec<drives::Drive>> {
    blocking(&state, |_| Ok(drives::list())).await
}

#[tauri::command]
pub async fn storage_drive_history(state: St<'_>, days: u32) -> AppResult<Vec<history::DrivePoint>> {
    blocking(&state, move |s| history::drive_history(&s.db, days.clamp(1, 400))).await
}

// ---------------------------------------------------------------------------------------
// Jobs
// ---------------------------------------------------------------------------------------

#[tauri::command]
pub async fn storage_start_scan(state: St<'_>, request: ScanRequest) -> AppResult<JobStatus> {
    blocking(&state, move |s| storage::start_scan(&s, request, "manual")).await
}

#[tauri::command]
pub async fn storage_jobs(state: St<'_>) -> AppResult<Vec<JobStatus>> {
    blocking(&state, |s| {
        let ids: Vec<String> = s.storage.latest.lock().values().cloned().collect();
        let jobs = s.storage.jobs.lock();
        let mut v: Vec<JobStatus> = jobs.values().filter(|j| !j.is_finished() || ids.contains(&j.id)).map(|j| j.status()).collect();
        v.sort_by_key(|j| std::cmp::Reverse(j.started_at));
        Ok(v)
    })
    .await
}

#[tauri::command]
pub async fn storage_job_status(state: St<'_>, job_id: String) -> AppResult<JobStatus> {
    blocking(&state, move |s| Ok(s.storage.get(&job_id)?.status())).await
}

#[tauri::command]
pub async fn storage_job_control(state: St<'_>, job_id: String, action: String) -> AppResult<JobStatus> {
    blocking(&state, move |s| {
        let j = s.storage.get(&job_id)?;
        if j.is_finished() {
            return Ok(j.status());
        }
        match action.as_str() {
            "pause" => {
                j.pause.store(true, Ordering::Relaxed);
                // Never overwrite a final state set by the worker meanwhile.
                let _ = j.state.compare_exchange(storage::ST_RUNNING, storage::ST_PAUSED, Ordering::Relaxed, Ordering::Relaxed);
            }
            "resume" => {
                j.pause.store(false, Ordering::Relaxed);
                let _ = j.state.compare_exchange(storage::ST_PAUSED, storage::ST_RUNNING, Ordering::Relaxed, Ordering::Relaxed);
            }
            "cancel" => {
                j.cancel.store(true, Ordering::Relaxed);
                j.pause.store(false, Ordering::Relaxed);
            }
            _ => return Err(AppError::invalid("action must be pause, resume or cancel")),
        }
        Ok(j.status())
    })
    .await
}

fn job_result<T>(s: &crate::state::AppState, job_id: &str, kind: &[JobKind], f: impl FnOnce(&JobResult) -> AppResult<T>) -> AppResult<T> {
    let j = s.storage.get(job_id)?;
    if !kind.contains(&j.kind) {
        return Err(AppError::invalid("wrong scan type"));
    }
    let r = j.result.read();
    match r.as_ref() {
        Some(x) => f(x),
        None => Err(AppError::NotFound(if j.is_finished() { "the scan produced no result".into() } else { "the scan is still running".into() })),
    }
}

// ---------------------------------------------------------------------------------------
// Analyzer
// ---------------------------------------------------------------------------------------

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TreeLevel {
    pub node: NodeView,
    pub ancestors: Vec<NodeView>,
    pub children: Vec<NodeView>,
    pub total_children: usize,
    pub categories: Vec<CatOut>,
    pub with_allocated: bool,
    pub total_size: u64,
    pub total_allocated: u64,
    pub finished_at: i64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CatOut {
    pub category: String,
    pub bytes: u64,
    pub files: u64,
}

#[tauri::command]
pub async fn storage_tree(state: St<'_>, job_id: String, node_id: Option<u32>, path: Option<String>, limit: Option<usize>) -> AppResult<TreeLevel> {
    blocking(&state, move |s| {
        job_result(&s, &job_id, &[JobKind::Analyzer], |r| {
            let JobResult::Analyzer(t) = r else { return Err(AppError::invalid("not an analyzer result")) };
            let id = match (&path, node_id) {
                (Some(p), _) if !p.is_empty() => t.find(p).ok_or_else(|| AppError::NotFound(p.clone()))?,
                (_, Some(id)) => id,
                _ => 0,
            };
            let node = t.view(id).ok_or_else(|| AppError::NotFound(format!("node {id}")))?;
            let mut children = t.children(id);
            let total = children.len();
            children.truncate(limit.unwrap_or(2000).clamp(1, 20_000));
            Ok(TreeLevel {
                node,
                ancestors: t.ancestors(id),
                children,
                total_children: total,
                categories: t.categories.iter().map(|(c, b, f)| CatOut { category: c.as_str().into(), bytes: *b, files: *f }).collect(),
                with_allocated: t.with_alloc,
                total_size: t.total_size,
                total_allocated: t.total_alloc,
                finished_at: t.finished_at,
            })
        })
    })
    .await
}

// ---------------------------------------------------------------------------------------
// Finder results
// ---------------------------------------------------------------------------------------

#[tauri::command]
pub async fn storage_files(state: St<'_>, job_id: String) -> AppResult<Vec<finders::FileEntry>> {
    blocking(&state, move |s| {
        job_result(&s, &job_id, &[JobKind::Large, JobKind::Old], |r| match r {
            JobResult::Files(f) => Ok(f.as_ref().clone()),
            _ => Err(AppError::invalid("not a file list")),
        })
    })
    .await
}

#[tauri::command]
pub async fn storage_duplicates(state: St<'_>, job_id: String) -> AppResult<Vec<finders::DupGroup>> {
    blocking(&state, move |s| {
        job_result(&s, &job_id, &[JobKind::Duplicates], |r| match r {
            JobResult::Duplicates(g) => Ok(g.as_ref().clone()),
            _ => Err(AppError::invalid("not a duplicate result")),
        })
    })
    .await
}

#[tauri::command]
pub async fn storage_empty_folders(state: St<'_>, job_id: String) -> AppResult<Vec<finders::EmptyFolder>> {
    blocking(&state, move |s| {
        job_result(&s, &job_id, &[JobKind::Empty], |r| match r {
            JobResult::Empty(e) => Ok(e.as_ref().clone()),
            _ => Err(AppError::invalid("not an empty-folder result")),
        })
    })
    .await
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CleanerView {
    pub job_id: String,
    pub categories: Vec<cleaner::CleanCategory>,
    pub recycle: Vec<cleaner::RecycleInfo>,
    pub created_at: i64,
    pub item_count: usize,
}

#[tauri::command]
pub async fn storage_cleaner_result(state: St<'_>, job_id: String) -> AppResult<CleanerView> {
    blocking(&state, move |s| {
        job_result(&s, &job_id, &[JobKind::Cleaner], |r| match r {
            JobResult::Cleaner(c) => Ok(CleanerView { job_id: job_id.clone(), categories: c.categories.clone(), recycle: c.recycle.clone(), created_at: c.created_at, item_count: c.items.len() }),
            _ => Err(AppError::invalid("not a cleaner result")),
        })
    })
    .await
}

#[tauri::command]
pub async fn storage_cleaner_items(state: St<'_>, job_id: String, rule_id: String) -> AppResult<Vec<cleaner::CleanItem>> {
    blocking(&state, move |s| {
        job_result(&s, &job_id, &[JobKind::Cleaner], |r| match r {
            JobResult::Cleaner(c) => {
                let idx = c.categories.iter().position(|x| x.rule.id == rule_id).ok_or_else(|| AppError::NotFound(rule_id.clone()))?;
                Ok(c.items.iter().filter(|i| i.rule as usize == idx).take(50_000).cloned().collect())
            }
            _ => Err(AppError::invalid("not a cleaner result")),
        })
    })
    .await
}

#[tauri::command]
pub async fn storage_cleaner_rules(state: St<'_>) -> AppResult<Vec<cleaner::Rule>> {
    blocking(&state, |s| Ok(cleaner::rules(&storage::load_settings(&s.db)?))).await
}

// ---------------------------------------------------------------------------------------
// Actions
// ---------------------------------------------------------------------------------------

#[tauri::command]
pub async fn storage_clean(state: St<'_>, request: cleaner::CleanRequest) -> AppResult<cleaner::CleanReport> {
    blocking(&state, move |s| {
        if request.mode == cleaner::ActionMode::Recycle {
            return Err(AppError::invalid("Smart Cleaner removes cache data permanently or to quarantine; the Recycle Bin is not used for caches"));
        }
        cleaner::execute(&s, &request, "manual")
    })
    .await
}

#[tauri::command]
pub async fn storage_file_action(state: St<'_>, request: cleaner::FileActionRequest) -> AppResult<cleaner::CleanReport> {
    blocking(&state, move |s| {
        let rep = cleaner::execute_file_action(&s, &request)?;
        cleaner::prune_results(&s, &request.job_id, &rep);
        Ok(rep)
    })
    .await
}

#[tauri::command]
pub async fn storage_reveal(state: St<'_>, path: String) -> AppResult<()> {
    blocking(&state, move |_| {
        let p = safety::check_syntax(&path)?;
        crate::process_manager::actions::reveal_in_explorer(&p)
    })
    .await
}

// ---------------------------------------------------------------------------------------
// Quarantine
// ---------------------------------------------------------------------------------------

#[tauri::command]
pub async fn storage_quarantine_list(state: St<'_>, query: quarantine::QQuery) -> AppResult<Vec<quarantine::QItem>> {
    blocking(&state, move |s| quarantine::list(&s.db, &query)).await
}

#[tauri::command]
pub async fn storage_quarantine_summary(state: St<'_>) -> AppResult<quarantine::QSummary> {
    blocking(&state, |s| quarantine::summary(&s.db, &storage::load_settings(&s.db)?)).await
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BulkOutcome {
    pub ok: Vec<(i64, String)>,
    pub failed: Vec<(i64, String)>,
}

#[tauri::command]
pub async fn storage_quarantine_restore(state: St<'_>, ids: Vec<i64>, mode: quarantine::RestoreMode, folder: Option<String>) -> AppResult<BulkOutcome> {
    blocking(&state, move |s| {
        if ids.is_empty() || ids.len() > 10_000 {
            return Err(AppError::invalid("select 1–10000 items"));
        }
        let settings = storage::load_settings(&s.db)?;
        let sf = safety::SafetyCtx::load(&s.db, &settings)?;
        let folder = match folder.as_deref() {
            Some(f) => Some(safety::check_syntax(f)?),
            None => None,
        };
        let mut out = BulkOutcome { ok: Vec::new(), failed: Vec::new() };
        for id in ids {
            match quarantine::restore(&s.db, &settings, &sf, id, mode, folder.as_deref()) {
                Ok(p) => out.ok.push((id, p)),
                Err(e) => out.failed.push((id, e.to_string())),
            }
        }
        let r: AppResult<()> = if out.failed.is_empty() { Ok(()) } else { Err(AppError::Other(format!("{} failed", out.failed.len()))) };
        logging::record(
            &s.db,
            Activity { action: "storage_quarantine_restore", target: Some(format!("{} items", out.ok.len() + out.failed.len())), executed_by: "user", module: "storage", new_value: Some(format!("{} restored", out.ok.len())), risk: Some(Risk::Low), ..Default::default() },
            &r,
        );
        Ok(out)
    })
    .await
}

#[tauri::command]
pub async fn storage_quarantine_delete(state: St<'_>, ids: Vec<i64>) -> AppResult<BulkOutcome> {
    blocking(&state, move |s| {
        if ids.is_empty() || ids.len() > 10_000 {
            return Err(AppError::invalid("select 1–10000 items"));
        }
        let settings = storage::load_settings(&s.db)?;
        let mut out = BulkOutcome { ok: Vec::new(), failed: Vec::new() };
        for id in ids {
            match quarantine::delete(&s.db, &settings, id) {
                Ok(b) => out.ok.push((id, b.to_string())),
                Err(e) => out.failed.push((id, e.to_string())),
            }
        }
        let r: AppResult<()> = if out.failed.is_empty() { Ok(()) } else { Err(AppError::Other(format!("{} failed", out.failed.len()))) };
        logging::record(
            &s.db,
            Activity { action: "storage_quarantine_delete", target: Some(format!("{} items", out.ok.len() + out.failed.len())), executed_by: "user", module: "storage", new_value: Some(format!("{} permanently deleted", out.ok.len())), risk: Some(Risk::Medium), ..Default::default() },
            &r,
        );
        Ok(out)
    })
    .await
}

// ---------------------------------------------------------------------------------------
// Exclusions
// ---------------------------------------------------------------------------------------

#[tauri::command]
pub async fn storage_exclusions(state: St<'_>) -> AppResult<Vec<storage::ExclusionRow>> {
    blocking(&state, |s| storage::list_exclusions(&s.db)).await
}

#[tauri::command]
pub async fn storage_add_exclusion(state: St<'_>, kind: String, value: String, note: Option<String>) -> AppResult<storage::ExclusionRow> {
    blocking(&state, move |s| {
        let before = storage::config_snapshot(&s.db)?;
        let r = storage::add_exclusion(&s.db, &kind, &value, note.as_deref());
        logging::record(&s.db, Activity { action: "storage_add_exclusion", target: Some(format!("{kind}: {value}")), executed_by: "user", module: "storage", ..Default::default() }, &r);
        let row = r?;
        backup_change(&s, "Storage exclusion added", &before);
        Ok(row)
    })
    .await
}

#[tauri::command]
pub async fn storage_remove_exclusion(state: St<'_>, id: i64) -> AppResult<()> {
    blocking(&state, move |s| {
        let before = storage::config_snapshot(&s.db)?;
        let r = storage::remove_exclusion(&s.db, id);
        logging::record(&s.db, Activity { action: "storage_remove_exclusion", target: Some(id.to_string()), executed_by: "user", module: "storage", ..Default::default() }, &r);
        r?;
        backup_change(&s, "Storage exclusion removed", &before);
        Ok(())
    })
    .await
}

fn backup_change(s: &crate::state::AppState, label: &str, before: &storage::StorageConfig) {
    if !s.settings.read().backup_before_changes {
        return;
    }
    if let (Ok(prev), Ok(now)) = (serde_json::to_value(before), storage::config_snapshot(&s.db).and_then(|c| Ok(serde_json::to_value(c)?))) {
        if prev != now {
            let _ = crate::backup::record_change(&s.db, label, "update", crate::backup::TargetKind::StorageConfig, "storage_config", &prev, &now);
        }
    }
}

// ---------------------------------------------------------------------------------------
// Health
// ---------------------------------------------------------------------------------------

#[tauri::command]
pub async fn storage_health(state: St<'_>, refresh: bool) -> AppResult<Option<health::HealthReport>> {
    blocking(&state, move |s| {
        if refresh || s.storage.health.read().is_none() {
            let _com = crate::utils::win::ComGuard::new()?;
            let settings = storage::load_settings(&s.db)?;
            let r = health::check(settings.temp_warning_c);
            let _ = health::save(&s.db, &r);
            s.storage.health_checked_at.store(r.checked_at, Ordering::Relaxed);
            *s.storage.health.write() = Some(r);
        }
        Ok(s.storage.health.read().clone())
    })
    .await
}

#[tauri::command]
pub async fn storage_health_history(state: St<'_>, days: u32) -> AppResult<Vec<health::HealthPoint>> {
    blocking(&state, move |s| health::history(&s.db, days.clamp(1, 400))).await
}

// ---------------------------------------------------------------------------------------
// Drive optimizer
// ---------------------------------------------------------------------------------------

#[tauri::command]
pub async fn storage_optimize_overview(state: St<'_>) -> AppResult<optimize::OptOverview> {
    blocking(&state, |s| optimize::overview(&s)).await
}

#[tauri::command]
pub async fn storage_optimize_start(state: St<'_>, drive: String, operation: optimize::OpKind) -> AppResult<optimize::OpStatus> {
    blocking(&state, move |s| optimize::start(Arc::clone(&s), &drive, operation, "manual")).await
}

#[tauri::command]
pub async fn storage_optimize_status(state: St<'_>) -> AppResult<Option<optimize::OpStatus>> {
    blocking(&state, |s| Ok(s.storage.optimize.lock().as_ref().map(|r| r.status()))).await
}

#[tauri::command]
pub async fn storage_optimize_cancel(state: St<'_>) -> AppResult<()> {
    blocking(&state, |s| optimize::cancel(&s)).await
}

#[tauri::command]
pub async fn storage_optimize_history(state: St<'_>) -> AppResult<Vec<optimize::OptRecord>> {
    blocking(&state, |s| optimize::history(&s.db, 200)).await
}

// ---------------------------------------------------------------------------------------
// Schedules
// ---------------------------------------------------------------------------------------

#[tauri::command]
pub async fn storage_schedules(state: St<'_>) -> AppResult<Vec<automation::Schedule>> {
    blocking(&state, |s| automation::list(&s.db)).await
}

#[tauri::command]
pub async fn storage_save_schedule(state: St<'_>, schedule: automation::Schedule) -> AppResult<i64> {
    blocking(&state, move |s| {
        let before = storage::config_snapshot(&s.db)?;
        let r = automation::save(&s.db, &schedule);
        logging::record(
            &s.db,
            Activity { action: "storage_save_schedule", target: Some(schedule.name.clone()), executed_by: "user", module: "storage", new_value: serde_json::to_string(&schedule.config).ok(), ..Default::default() },
            &r,
        );
        let id = r?;
        backup_change(&s, "Storage schedule saved", &before);
        Ok(id)
    })
    .await
}

#[tauri::command]
pub async fn storage_delete_schedule(state: St<'_>, id: i64) -> AppResult<()> {
    blocking(&state, move |s| {
        let before = storage::config_snapshot(&s.db)?;
        let r = automation::delete(&s.db, id);
        logging::record(&s.db, Activity { action: "storage_delete_schedule", target: Some(id.to_string()), executed_by: "user", module: "storage", ..Default::default() }, &r);
        r?;
        backup_change(&s, "Storage schedule deleted", &before);
        Ok(())
    })
    .await
}

#[tauri::command]
pub async fn storage_run_schedule(state: St<'_>, id: i64) -> AppResult<String> {
    blocking(&state, move |s| {
        let sch = automation::list(&s.db)?.into_iter().find(|x| x.id == id).ok_or_else(|| AppError::NotFound(format!("schedule {id}")))?;
        automation::run_schedule(Arc::clone(&s), sch, "run now")
    })
    .await
}

// ---------------------------------------------------------------------------------------
// History
// ---------------------------------------------------------------------------------------

#[tauri::command]
pub async fn storage_history(state: St<'_>, query: history::HistoryQuery) -> AppResult<Vec<history::CleanRecord>> {
    blocking(&state, move |s| history::query(&s.db, &query)).await
}

#[tauri::command]
pub async fn storage_history_items(state: St<'_>, id: i64) -> AppResult<Vec<history::CleanItemRow>> {
    blocking(&state, move |s| history::items(&s.db, id)).await
}

#[tauri::command]
pub async fn storage_history_clear(state: St<'_>, confirm: bool) -> AppResult<usize> {
    blocking(&state, move |s| {
        if !confirm {
            return Err(AppError::ConfirmationRequired("confirm clearing the cleaning history".into()));
        }
        let r = history::clear(&s.db);
        logging::record(&s.db, Activity { action: "storage_history_clear", executed_by: "user", module: "storage", risk: Some(Risk::Low), ..Default::default() }, &r.as_ref().map(|_| ()).map_err(|e| AppError::Other(e.to_string())));
        r
    })
    .await
}

#[tauri::command]
pub async fn storage_history_export(state: St<'_>, path: String, query: history::HistoryQuery) -> AppResult<usize> {
    blocking(&state, move |s| {
        let rows = history::query(&s.db, &history::HistoryQuery { limit: Some(100_000), ..query })?;
        let lower = path.to_lowercase();
        if lower.ends_with(".csv") {
            super::write_user_file(&path, &["csv"], history::to_csv(&rows).as_bytes())?;
        } else {
            super::write_user_file(&path, &["json"], &serde_json::to_vec_pretty(&rows)?)?;
        }
        Ok(rows.len())
    })
    .await
}

// ---------------------------------------------------------------------------------------
// Settings
// ---------------------------------------------------------------------------------------

#[tauri::command]
pub async fn storage_get_settings(state: St<'_>) -> AppResult<storage::StorageSettings> {
    blocking(&state, |s| storage::load_settings(&s.db)).await
}

#[tauri::command]
pub async fn storage_save_settings(state: St<'_>, settings: storage::StorageSettings) -> AppResult<storage::StorageSettings> {
    blocking(&state, move |s| {
        if !settings.quarantine_location.trim().is_empty() {
            safety::check_syntax(settings.quarantine_location.trim())?;
        }
        for p in &settings.protected_directories {
            safety::check_syntax(p)?;
        }
        let before = storage::config_snapshot(&s.db)?;
        let r = storage::save_settings(&s.db, &settings);
        logging::record(&s.db, Activity { action: "storage_save_settings", executed_by: "user", module: "storage", ..Default::default() }, &r);
        r?;
        backup_change(&s, "Storage settings", &before);
        storage::load_settings(&s.db)
    })
    .await
}

#[tauri::command]
pub async fn storage_reset_settings(state: St<'_>) -> AppResult<storage::StorageSettings> {
    blocking(&state, |s| {
        let before = storage::config_snapshot(&s.db)?;
        let d = storage::StorageSettings::default();
        let r = storage::save_settings(&s.db, &d);
        logging::record(&s.db, Activity { action: "storage_reset_settings", executed_by: "user", module: "storage", ..Default::default() }, &r);
        r?;
        backup_change(&s, "Storage settings reset", &before);
        Ok(d)
    })
    .await
}

#[tauri::command]
pub async fn storage_export_config(state: St<'_>, path: String) -> AppResult<()> {
    blocking(&state, move |s| {
        let c = storage::config_snapshot(&s.db)?;
        super::write_user_file(&path, &["json"], &serde_json::to_vec_pretty(&c)?)
    })
    .await
}

#[tauri::command]
pub async fn storage_import_config(state: St<'_>, path: String) -> AppResult<storage::StorageSettings> {
    blocking(&state, move |s| {
        let data = super::read_user_file(&path, &["json"])?;
        let c: storage::StorageConfig = serde_json::from_slice(&data).map_err(|e| AppError::invalid(format!("invalid file: {e}")))?;
        let before = storage::config_snapshot(&s.db)?;
        let r = storage::apply_config(&s.db, &c);
        logging::record(&s.db, Activity { action: "storage_import_config", target: Some(path.clone()), executed_by: "user", module: "storage", ..Default::default() }, &r);
        r?;
        backup_change(&s, "Storage configuration imported", &before);
        storage::load_settings(&s.db)
    })
    .await
}
