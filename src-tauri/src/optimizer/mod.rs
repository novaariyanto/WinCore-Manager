//! Smart Optimizer: rule-based scan of processes, services, startup entries and scheduled
//! tasks, producing a plan of concrete, reversible-where-possible actions with real resource
//! figures. Nothing runs without the user approving the selected items. Results are measured
//! (before/after) and stored; no performance percentage is promised.

pub mod power;
pub mod profiles;

use crate::backup::{self, TargetKind};
use crate::error::{AppError, AppResult};
use crate::ipc::PrivilegedOp;
use crate::logging::{self, Activity, Risk};
use crate::models::{AppCategory, ProcessInfo, ProcessRef, SafetyClass};
use crate::protection::{self, Actor, ProtectionLevel};
use crate::service_manager::{ServiceState, StartType};
use crate::state::{verdict_of, AppState};
use rusqlite::params;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PlanKind {
    CloseApp,
    DisableStartup,
    ServiceManual,
    DisableTask,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanItem {
    pub id: String,
    pub kind: PlanKind,
    pub title: String,
    pub target: String,
    pub reason: String,
    pub impact: String,
    pub risk: Risk,
    pub selected: bool,
    pub requires_admin: bool,
    pub est_ram_bytes: u64,
    pub est_cpu: f32,
    pub processes: Vec<ProcessRef>,
    pub publisher: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Plan {
    pub created_at: i64,
    pub profile: String,
    pub items: Vec<PlanItem>,
    pub skipped_protected: usize,
    pub skipped_whitelisted: usize,
    pub scanned_processes: usize,
    pub scanned_services: usize,
    pub scanned_startup: usize,
    pub scanned_tasks: usize,
    pub cpu_now: f32,
    pub ram_used_now: u64,
    pub ram_total: u64,
    pub notes: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActionResult {
    pub id: String,
    pub kind: PlanKind,
    pub target: String,
    pub result: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunResult {
    pub history_id: i64,
    pub cpu_before: f32,
    pub cpu_after: f32,
    pub ram_before: u64,
    pub ram_after: u64,
    pub processes_closed: usize,
    pub services_changed: usize,
    pub startup_changed: usize,
    pub tasks_changed: usize,
    pub failed: usize,
    pub skipped_protected: usize,
    pub duration_ms: u64,
    pub actions: Vec<ActionResult>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunRequest {
    pub items: Vec<PlanItem>,
    /// Allow forced termination when graceful closure is refused (explicitly confirmed).
    pub allow_force: bool,
    pub profile: Option<String>,
}

struct AppGroup<'a> {
    root: &'a ProcessInfo,
    members: Vec<&'a ProcessInfo>,
}

/// Groups processes by executable path (an application with its child processes).
fn group_apps(procs: &[ProcessInfo]) -> Vec<AppGroup<'_>> {
    let mut by_path: HashMap<String, Vec<&ProcessInfo>> = HashMap::new();
    for p in procs {
        if let Some(path) = &p.exe_path {
            by_path.entry(crate::utils::normalize_path(path)).or_default().push(p);
        }
    }
    by_path
        .into_values()
        .map(|members| {
            let pids: std::collections::HashSet<u32> = members.iter().map(|m| m.pid).collect();
            let root = members.iter().copied().find(|m| m.ppid.map(|pp| !pids.contains(&pp)).unwrap_or(true)).unwrap_or(members[0]);
            AppGroup { root, members }
        })
        .collect()
}

fn mb(b: u64) -> String {
    format!("{:.0} MB", b as f64 / 1_048_576.0)
}

pub fn scan(state: &AppState) -> AppResult<Plan> {
    let settings = state.settings.read().clone();
    let profile_key = state.active_profile_key();
    let profile = profiles::get(&state.db, &profile_key).ok();
    let protect: std::collections::HashSet<String> =
        profile.as_ref().map(|p| p.config.protect_apps.iter().chain(p.config.whitelist.iter()).map(|s| s.to_lowercase()).collect()).unwrap_or_default();
    let cpu_thr = profile.as_ref().and_then(|p| p.config.cpu_threshold_percent).unwrap_or(settings.cpu_threshold_percent) as f32;
    let ram_thr = profile.as_ref().and_then(|p| p.config.ram_threshold_mb).unwrap_or(settings.ram_threshold_mb) << 20;
    let suggest_closing = profile.as_ref().map(|p| p.config.suggest_closing).unwrap_or(true);

    state.tick();
    let procs = state.engine.lock().list.clone();
    let metrics = state.monitor.lock().latest.clone();
    let mut plan = Plan {
        created_at: crate::utils::time::now_ms(),
        profile: profile_key.clone(),
        items: Vec::new(),
        skipped_protected: 0,
        skipped_whitelisted: 0,
        scanned_processes: procs.len(),
        scanned_services: 0,
        scanned_startup: 0,
        scanned_tasks: 0,
        cpu_now: metrics.cpu,
        ram_used_now: metrics.ram_used,
        ram_total: metrics.ram_total,
        notes: Vec::new(),
    };

    // 1. Background applications.
    for g in group_apps(&procs) {
        let root = g.root;
        if g.members.iter().any(|m| m.classification.protected) {
            plan.skipped_protected += 1;
            continue;
        }
        if g.members.iter().any(|m| m.whitelisted) || protect.contains(&root.name.to_lowercase()) {
            plan.skipped_whitelisted += 1;
            continue;
        }
        if g.members.iter().any(|m| m.is_foreground || m.has_window) {
            continue; // in use by the user
        }
        let safety = g.members.iter().map(|m| m.classification.safety).min().unwrap_or(SafetyClass::Unknown);
        if !matches!(safety, SafetyClass::Optional | SafetyClass::ResourceIntensive) {
            continue; // essential and unknown processes are never proposed
        }
        let ram: u64 = g.members.iter().map(|m| m.working_set).sum();
        let cpu: f32 = g.members.iter().map(|m| m.cpu).sum();
        let heavy = ram >= ram_thr || cpu >= cpu_thr;
        if !suggest_closing || (!heavy && ram < 50 << 20) {
            continue;
        }
        let updater = g.members.iter().any(|m| m.classification.category == AppCategory::Updater);
        let name = root.description.clone().filter(|d| !d.is_empty()).unwrap_or_else(|| root.name.clone());
        plan.items.push(PlanItem {
            id: format!("proc:{}:{}", root.pid, root.create_time),
            kind: PlanKind::CloseApp,
            title: format!("Close {name}"),
            target: root.name.clone(),
            reason: format!(
                "{}background app, {} process(es), {} RAM, {:.1}% CPU",
                if updater { "Updater, " } else { "Optional " },
                g.members.len(),
                mb(ram),
                cpu
            ),
            impact: "The app closes gracefully. Its tray icon and background features stop until you open it again; unsaved data in it may be lost.".into(),
            risk: if heavy { Risk::Low } else { Risk::Medium },
            selected: heavy,
            requires_admin: false,
            est_ram_bytes: ram,
            est_cpu: cpu,
            processes: g.members.iter().map(|m| m.to_ref()).collect(),
            publisher: root.publisher.clone(),
        });
    }

    // 2. Startup entries (reversible via StartupApproved).
    if let Ok(entries) = crate::startup_manager::list(false) {
        plan.scanned_startup = entries.len();
        for e in entries.into_iter().filter(|e| e.enabled && !e.protected) {
            let ms = e.publisher.as_deref().map(|p| p.to_lowercase().starts_with("microsoft")).unwrap_or(false);
            if ms {
                continue;
            }
            let lname = e.executable.as_deref().map(crate::utils::file_name_lower).unwrap_or_default();
            if protect.contains(&lname) {
                continue;
            }
            plan.items.push(PlanItem {
                id: format!("startup:{}", e.id),
                kind: PlanKind::DisableStartup,
                title: format!("Disable startup: {}", e.name),
                target: e.id.clone(),
                reason: if e.exists {
                    format!("Starts automatically at sign-in ({})", e.location_label)
                } else {
                    "Target file no longer exists (orphaned entry)".into()
                },
                impact: "The app will no longer start at sign-in. You can still open it manually; re-enable any time (reversible).".into(),
                risk: Risk::Low,
                selected: false,
                requires_admin: e.requires_admin,
                est_ram_bytes: 0,
                est_cpu: 0.0,
                processes: Vec::new(),
                publisher: e.publisher.clone(),
            });
        }
    }

    // 3. Third-party updater services set to Automatic.
    if let Ok(services) = crate::service_manager::list() {
        plan.scanned_services = services.len();
        for s in services {
            if s.protection.level != ProtectionLevel::None || !matches!(s.start_type, StartType::Automatic | StartType::AutomaticDelayed) {
                continue;
            }
            let hay = format!("{} {}", s.name, s.display_name).to_lowercase();
            let is_updater = hay.contains("update") || hay.contains("updater");
            let third_party = !s.publisher.as_deref().map(|p| p.to_lowercase().starts_with("microsoft")).unwrap_or(false);
            if !(is_updater && third_party) || !s.dependents.is_empty() {
                continue;
            }
            plan.items.push(PlanItem {
                id: format!("service:{}", s.name),
                kind: PlanKind::ServiceManual,
                title: format!("Set {} to Manual", s.display_name),
                target: s.name.clone(),
                reason: "Third-party updater service starting automatically with Windows".into(),
                impact: "The service starts only when its application needs it. Updates for that app may be checked less often. Reversible.".into(),
                risk: Risk::Low,
                selected: false,
                requires_admin: true,
                est_ram_bytes: 0,
                est_cpu: 0.0,
                processes: Vec::new(),
                publisher: s.publisher.clone(),
            });
        }
    }

    // 4. Third-party updater scheduled tasks.
    if let Ok(tasks) = crate::scheduled_tasks::list() {
        plan.scanned_tasks = tasks.len();
        for t in tasks {
            if !t.enabled || t.protection.level != ProtectionLevel::None {
                continue;
            }
            let hay = format!("{} {}", t.name, t.action.clone().unwrap_or_default()).to_lowercase();
            if !(hay.contains("update") || hay.contains("updater")) {
                continue;
            }
            plan.items.push(PlanItem {
                id: format!("task:{}", t.path),
                kind: PlanKind::DisableTask,
                title: format!("Disable task: {}", t.name),
                target: t.path.clone(),
                reason: format!("Third-party updater task ({})", t.triggers.join(", ")),
                impact: "The task will no longer run on schedule; the app can still update itself when opened. Reversible.".into(),
                risk: Risk::Low,
                selected: false,
                requires_admin: true,
                est_ram_bytes: 0,
                est_cpu: 0.0,
                processes: Vec::new(),
                publisher: t.publisher.clone(),
            });
        }
    }

    if plan.items.is_empty() {
        plan.notes.push("No optional background load found above the configured thresholds.".into());
    }
    plan.notes.push("Estimated resources are the current usage of the selected apps; actual results are measured after optimization.".into());
    // Storage Optimizer: read-only hints from real drive state and the last cleaner scan
    // (nothing is scanned or cleaned from here).
    if let Ok(ss) = crate::storage::load_settings(&state.db) {
        for d in crate::storage::drives::list().iter().filter(|d| d.ready && d.drive_type == "fixed" && d.total > 0) {
            let pct = d.free as f64 * 100.0 / d.total as f64;
            if pct <= ss.warning_free_pct {
                plan.notes.push(format!("Storage: {} has only {:.1}% free ({}). Open Storage Optimizer to analyze and clean it.", d.letter, pct, crate::storage::fmt_bytes(d.free)));
            }
        }
        if let Some(j) = state.storage.latest(crate::storage::JobKind::Cleaner) {
            if let Some(crate::storage::JobResult::Cleaner(c)) = j.result.read().as_ref() {
                let safe: u64 = c.categories.iter().filter(|x| x.rule.risk == crate::storage::cleaner::Risk::Safe).map(|x| x.bytes).sum();
                if safe >= 500 << 20 {
                    plan.notes.push(format!("Storage: the last Smart Cleaner scan found {} of safe-to-remove temporary data.", crate::storage::fmt_bytes(safe)));
                }
            }
        }
    }
    Ok(plan)
}

/// Average CPU / RAM over a short window, sampled fresh.
fn measure(state: &AppState, secs: u64) -> (f32, u64) {
    let mut cpu = Vec::new();
    let mut ram = Vec::new();
    let end = Instant::now() + Duration::from_secs(secs);
    while Instant::now() < end {
        std::thread::sleep(Duration::from_millis(500));
        let mut eng = state.engine.lock();
        let count = eng.list.len();
        let mut mon = state.monitor.lock();
        mon.sample(eng.system_mut(), count);
        cpu.push(mon.latest.cpu);
        ram.push(mon.latest.ram_used);
    }
    let c = if cpu.is_empty() { 0.0 } else { cpu.iter().sum::<f32>() / cpu.len() as f32 };
    let r = if ram.is_empty() { 0 } else { ram.iter().sum::<u64>() / ram.len() as u64 };
    (c, r)
}

pub fn execute(state: &AppState, req: RunRequest) -> AppResult<RunResult> {
    if req.items.is_empty() {
        return Err(AppError::invalid("no actions selected"));
    }
    if req.items.len() > 500 {
        return Err(AppError::invalid("too many actions"));
    }
    let started = Instant::now();
    let timeout = state.settings.read().graceful_timeout_ms as u32;
    let backup_on = state.settings.read().backup_before_changes;
    let (cpu_before, ram_before) = measure(state, 2);
    let snapshot = if backup_on { Some(backup::create_snapshot(&state.db, "Smart Optimizer", "optimizer")?) } else { None };

    let mut results = Vec::new();
    let (mut closed, mut svc, mut st, mut tk, mut failed, mut skipped) = (0usize, 0usize, 0usize, 0usize, 0usize, 0usize);
    let current: HashMap<(u32, String), ProcessInfo> = state.engine.lock().list.iter().map(|p| ((p.pid, p.create_time.clone()), p.clone())).collect();
    let mut privileged: Vec<(usize, PrivilegedOp, Option<i64>)> = Vec::new();

    for item in &req.items {
        match item.kind {
            PlanKind::CloseApp => {
                let mut ok = 0;
                let mut msgs = Vec::new();
                let mut item_skipped = false;
                for r in &item.processes {
                    // Re-validate against the current snapshot and protection engine.
                    let Some(p) = current.get(&(r.pid, r.create_time.clone())) else {
                        msgs.push(format!("pid {} already exited", r.pid));
                        continue;
                    };
                    let v = verdict_of(p);
                    if let Err(e) = protection::authorize(&v, Actor::Optimizer, false, p.whitelisted, p.classification.safety == SafetyClass::Unknown) {
                        item_skipped = true;
                        msgs.push(e.to_string());
                        continue;
                    }
                    let res = crate::process_manager::actions::request_close(r, timeout).and_then(|c| match c {
                        crate::process_manager::actions::CloseResult::Exited => Ok("closed gracefully".to_string()),
                        _ if req.allow_force => crate::process_manager::actions::terminate(r).map(|_| "terminated after graceful request".into()),
                        crate::process_manager::actions::CloseResult::StillRunning => {
                            Err(AppError::Timeout("did not close (may be waiting for user input)".into()))
                        }
                        _ => Err(AppError::ConfirmationRequired("no graceful shutdown possible; force not allowed".into())),
                    });
                    logging::record(
                        &state.db,
                        Activity {
                            action: "close_app",
                            target: Some(p.name.clone()),
                            target_pid: Some(p.pid),
                            executed_by: "optimizer",
                            module: "optimizer",
                            risk: Some(item.risk),
                            ..Default::default()
                        },
                        &res,
                    );
                    match res {
                        Ok(m) => {
                            ok += 1;
                            msgs.push(m);
                        }
                        Err(AppError::NotFound(_)) | Err(AppError::IdentityMismatch(_)) => msgs.push(format!("pid {} already exited", r.pid)),
                        Err(e) => msgs.push(e.to_string()),
                    }
                }
                let result = if item_skipped && ok == 0 {
                    skipped += 1;
                    "skipped"
                } else if ok > 0 {
                    closed += 1;
                    "success"
                } else {
                    failed += 1;
                    "failed"
                };
                results.push(ActionResult {
                    id: item.id.clone(),
                    kind: item.kind,
                    target: item.target.clone(),
                    result: result.into(),
                    message: msgs.join("; "),
                });
            }
            PlanKind::DisableStartup => {
                let before = crate::startup_manager::current_state(&item.target)?;
                let mut after = before.clone();
                after.enabled = false;
                let bid = match snapshot {
                    Some(s) => Some(backup::add_item(
                        &state.db,
                        s,
                        "disable",
                        TargetKind::Startup,
                        &item.target,
                        &serde_json::to_value(&before)?,
                        Some(&serde_json::to_value(&after)?),
                    )?),
                    None => None,
                };
                privileged.push((results.len(), PrivilegedOp::StartupSetEnabled { id: item.target.clone(), enabled: false, backup: Some(before) }, bid));
                results.push(ActionResult {
                    id: item.id.clone(),
                    kind: item.kind,
                    target: item.target.clone(),
                    result: "pending".into(),
                    message: String::new(),
                });
            }
            PlanKind::ServiceManual => {
                let before = crate::service_manager::current_state(&item.target)?;
                let after = ServiceState { start_type: StartType::Manual, running: before.running };
                let bid = match snapshot {
                    Some(s) => Some(backup::add_item(
                        &state.db,
                        s,
                        "set_start_type",
                        TargetKind::Service,
                        &item.target,
                        &serde_json::to_value(&before)?,
                        Some(&serde_json::to_value(&after)?),
                    )?),
                    None => None,
                };
                privileged.push((results.len(), PrivilegedOp::ServiceSetStartType { name: item.target.clone(), start_type: StartType::Manual }, bid));
                results.push(ActionResult {
                    id: item.id.clone(),
                    kind: item.kind,
                    target: item.target.clone(),
                    result: "pending".into(),
                    message: String::new(),
                });
            }
            PlanKind::DisableTask => {
                let before = crate::scheduled_tasks::get(&item.target)?;
                let bid = match snapshot {
                    Some(s) => Some(backup::add_item(
                        &state.db,
                        s,
                        "disable",
                        TargetKind::Task,
                        &item.target,
                        &serde_json::json!({"enabled": before.enabled}),
                        Some(&serde_json::json!({"enabled": false})),
                    )?),
                    None => None,
                };
                privileged.push((results.len(), PrivilegedOp::TaskSetEnabled { path: item.target.clone(), enabled: false }, bid));
                results.push(ActionResult {
                    id: item.id.clone(),
                    kind: item.kind,
                    target: item.target.clone(),
                    result: "pending".into(),
                    message: String::new(),
                });
            }
        }
    }

    // Run all privileged changes with a single elevation (if needed).
    if !privileged.is_empty() {
        let ops: Vec<PrivilegedOp> = privileged.iter().map(|(_, op, _)| op.clone()).collect();
        match crate::security::run_privileged(ops) {
            Ok(outcomes) => {
                for ((idx, op, bid), o) in privileged.iter().zip(outcomes) {
                    let r = &mut results[*idx];
                    r.result = if o.success {
                        "success".into()
                    } else if o.code.as_deref() == Some("PROTECTED") {
                        "skipped".into()
                    } else {
                        "failed".into()
                    };
                    r.message = o.message.clone();
                    if o.success {
                        match r.kind {
                            PlanKind::DisableStartup => st += 1,
                            PlanKind::ServiceManual => svc += 1,
                            PlanKind::DisableTask => tk += 1,
                            _ => {}
                        }
                    } else {
                        if r.result == "skipped" {
                            skipped += 1;
                        } else {
                            failed += 1;
                        }
                        if let Some(b) = bid {
                            let _ = backup::set_item_status(&state.db, *b, "not_applied", Some(&o.message));
                        }
                    }
                    logging::record_raw(
                        &state.db,
                        Activity {
                            action: "optimizer_change",
                            target: Some(op.target()),
                            executed_by: "optimizer",
                            module: "optimizer",
                            risk: Some(Risk::Low),
                            ..Default::default()
                        },
                        if o.success { "success" } else { "failed" },
                        o.code.clone(),
                        (!o.success).then(|| o.message.clone()),
                    );
                }
            }
            Err(e) => {
                for (idx, _, bid) in &privileged {
                    results[*idx].result = "failed".into();
                    results[*idx].message = e.to_string();
                    failed += 1;
                    if let Some(b) = bid {
                        let _ = backup::set_item_status(&state.db, *b, "not_applied", Some(&e.to_string()));
                    }
                }
            }
        }
    }

    std::thread::sleep(Duration::from_millis(1500));
    state.tick();
    let (cpu_after, ram_after) = measure(state, 2);
    let duration_ms = started.elapsed().as_millis() as u64;
    let history_id = state.db.tx(|tx| {
        tx.execute(
            "INSERT INTO optimization_history(started_at,finished_at,profile_key,cpu_before,cpu_after,ram_before,ram_after,processes_closed,services_changed,startup_changed,tasks_changed,failed_actions,skipped_protected,duration_ms)
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14)",
            params![
                crate::utils::time::now_ms() - duration_ms as i64,
                crate::utils::time::now_ms(),
                req.profile.clone().unwrap_or_else(|| state.active_profile_key()),
                cpu_before,
                cpu_after,
                ram_before as i64,
                ram_after as i64,
                closed as i64,
                svc as i64,
                st as i64,
                tk as i64,
                failed as i64,
                skipped as i64,
                duration_ms as i64
            ],
        )?;
        let hid = tx.last_insert_rowid();
        for r in &results {
            tx.execute(
                "INSERT INTO optimization_actions(history_id,kind,target,result,message) VALUES(?1,?2,?3,?4,?5)",
                params![hid, serde_json::to_value(r.kind)?.as_str().unwrap_or_default(), r.target, r.result, r.message],
            )?;
        }
        Ok(hid)
    })?;
    Ok(RunResult {
        history_id,
        cpu_before,
        cpu_after,
        ram_before,
        ram_after,
        processes_closed: closed,
        services_changed: svc,
        startup_changed: st,
        tasks_changed: tk,
        failed,
        skipped_protected: skipped,
        duration_ms,
        actions: results,
    })
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryRow {
    pub id: i64,
    pub started_at: i64,
    pub profile_key: Option<String>,
    pub cpu_before: Option<f64>,
    pub cpu_after: Option<f64>,
    pub ram_before: Option<i64>,
    pub ram_after: Option<i64>,
    pub processes_closed: i64,
    pub services_changed: i64,
    pub startup_changed: i64,
    pub tasks_changed: i64,
    pub failed_actions: i64,
    pub skipped_protected: i64,
    pub duration_ms: Option<i64>,
}

pub fn history(state: &AppState, limit: u32) -> AppResult<Vec<HistoryRow>> {
    state.db.with(|c| {
        let mut st = c.prepare_cached(
            "SELECT id,started_at,profile_key,cpu_before,cpu_after,ram_before,ram_after,processes_closed,services_changed,startup_changed,tasks_changed,failed_actions,skipped_protected,duration_ms
             FROM optimization_history ORDER BY started_at DESC LIMIT ?1",
        )?;
        let r = st
            .query_map([limit.min(1000)], |r| {
                Ok(HistoryRow {
                    id: r.get(0)?,
                    started_at: r.get(1)?,
                    profile_key: r.get(2)?,
                    cpu_before: r.get(3)?,
                    cpu_after: r.get(4)?,
                    ram_before: r.get(5)?,
                    ram_after: r.get(6)?,
                    processes_closed: r.get(7)?,
                    services_changed: r.get(8)?,
                    startup_changed: r.get(9)?,
                    tasks_changed: r.get(10)?,
                    failed_actions: r.get(11)?,
                    skipped_protected: r.get(12)?,
                    duration_ms: r.get(13)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(r)
    })
}
