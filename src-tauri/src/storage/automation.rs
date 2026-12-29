//! Scheduled storage maintenance, alerts and periodic sampling.
//!
//! There is no separate scheduler: `tick` is called by the existing sampler thread
//! (`AppState::start_worker`) and only checks timestamps; any real work (a scan, a health
//! check) is started on its own low-priority thread. Defaults are conservative: schedules are
//! created disabled, the default mode is *scan only*, and *safe auto clean* additionally
//! requires the global "automatic cleaning" setting and only touches Safe categories that need
//! no administrator rights and whose applications are not running.

use super::cleaner::{self, ActionMode, CleanRequest, Method, Risk};
use super::{history, quarantine, JobKind, JobResult, StorageSettings};
use crate::database::Db;
use crate::error::{AppError, AppResult};
use crate::state::AppState;
use chrono::{Datelike, Local, NaiveTime, TimeZone};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::sync::atomic::Ordering;
use std::sync::{Arc, OnceLock};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct ScheduleConfig {
    /// daily | weekly | monthly | idle | startup | low_space
    pub trigger: String,
    /// "HH:MM" local time (daily / weekly / monthly).
    pub time: String,
    /// 0 = Monday … 6 = Sunday (weekly).
    pub weekday: u8,
    /// 1–28 (monthly).
    pub day_of_month: u8,
    pub idle_minutes: u32,
    /// Free-space percentage below which a low_space schedule fires.
    pub threshold_pct: f64,
    /// Drive for low_space (None = any fixed drive).
    pub drive: Option<String>,
    /// scan_only | safe_auto | manual_review
    pub mode: String,
    /// Cleaner rule ids. Empty = all Safe rules.
    pub categories: Vec<String>,
    pub skip_on_battery: bool,
    pub cooldown_min: u32,
    pub max_duration_min: u32,
}

impl Default for ScheduleConfig {
    fn default() -> Self {
        ScheduleConfig {
            trigger: "weekly".into(),
            time: "12:00".into(),
            weekday: 6,
            day_of_month: 1,
            idle_minutes: 15,
            threshold_pct: 10.0,
            drive: None,
            mode: "scan_only".into(),
            categories: Vec::new(),
            skip_on_battery: true,
            cooldown_min: 720,
            max_duration_min: 30,
        }
    }
}

impl ScheduleConfig {
    pub fn validate(&self) -> AppResult<()> {
        if !["daily", "weekly", "monthly", "idle", "startup", "low_space"].contains(&self.trigger.as_str()) {
            return Err(AppError::invalid("unknown trigger"));
        }
        if !["scan_only", "safe_auto", "manual_review"].contains(&self.mode.as_str()) {
            return Err(AppError::invalid("unknown mode"));
        }
        if NaiveTime::parse_from_str(&self.time, "%H:%M").is_err() {
            return Err(AppError::invalid("time must be HH:MM"));
        }
        if self.weekday > 6 || !(1..=28).contains(&self.day_of_month) {
            return Err(AppError::invalid("invalid day"));
        }
        if !(1..=1440).contains(&self.idle_minutes) || !(1.0..=90.0).contains(&self.threshold_pct) {
            return Err(AppError::invalid("invalid idle minutes or threshold"));
        }
        if !(5..=10_080).contains(&self.cooldown_min) || !(1..=240).contains(&self.max_duration_min) {
            return Err(AppError::invalid("invalid cooldown or maximum duration"));
        }
        if let Some(d) = &self.drive {
            let b = d.as_bytes();
            if b.len() != 2 || !b[0].is_ascii_alphabetic() || b[1] != b':' {
                return Err(AppError::invalid("drive must be a letter such as C:"));
            }
        }
        if self.categories.len() > 100 || self.categories.iter().any(|c| c.len() > 64 || !c.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '_')) {
            return Err(AppError::invalid("invalid category list"));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Schedule {
    #[serde(default)]
    pub id: i64,
    pub name: String,
    pub enabled: bool,
    pub config: ScheduleConfig,
    #[serde(default)]
    pub last_run_at: Option<i64>,
    #[serde(default)]
    pub last_result: Option<String>,
    #[serde(default)]
    pub next_run_at: Option<i64>,
    #[serde(default)]
    pub running: bool,
}

fn running_set() -> &'static Mutex<HashSet<i64>> {
    static S: OnceLock<Mutex<HashSet<i64>>> = OnceLock::new();
    S.get_or_init(|| Mutex::new(HashSet::new()))
}

pub fn list(db: &Db) -> AppResult<Vec<Schedule>> {
    let running = running_set().lock().clone();
    db.with(|c| {
        let mut st = c.prepare_cached("SELECT id,name,enabled,config,last_run_at,last_result FROM storage_schedules ORDER BY id")?;
        let rows = st
            .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(2)? != 0, r.get::<_, String>(3)?, r.get::<_, Option<i64>>(4)?, r.get::<_, Option<String>>(5)?)))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows
            .into_iter()
            .map(|(id, name, enabled, cfg, last, res)| {
                let config: ScheduleConfig = serde_json::from_str(&cfg).unwrap_or_default();
                let next = if enabled { next_occurrence(&config, crate::utils::time::now_ms()) } else { None };
                Schedule { id, name, enabled, config, last_run_at: last, last_result: res, next_run_at: next, running: running.contains(&id) }
            })
            .collect())
    })
}

pub fn save(db: &Db, s: &Schedule) -> AppResult<i64> {
    s.config.validate()?;
    let name = s.name.trim();
    if name.is_empty() || name.chars().count() > 80 {
        return Err(AppError::invalid("name must be 1–80 characters"));
    }
    let cfg = serde_json::to_string(&s.config)?;
    let now = crate::utils::time::now_ms();
    db.with(|c| {
        if s.id > 0 {
            let n = c.execute("UPDATE storage_schedules SET name=?1, enabled=?2, config=?3, updated_at=?4 WHERE id=?5", rusqlite::params![name, s.enabled as i64, cfg, now, s.id])?;
            if n == 0 {
                return Err(AppError::NotFound(format!("schedule {}", s.id)));
            }
            Ok(s.id)
        } else {
            let count: i64 = c.query_row("SELECT COUNT(*) FROM storage_schedules", [], |r| r.get(0))?;
            if count >= 20 {
                return Err(AppError::invalid("at most 20 storage schedules"));
            }
            c.execute(
                "INSERT INTO storage_schedules(name,enabled,config,created_at,updated_at) VALUES(?1,?2,?3,?4,?4)",
                rusqlite::params![name, s.enabled as i64, cfg, now],
            )?;
            Ok(c.last_insert_rowid())
        }
    })
}

pub fn delete(db: &Db, id: i64) -> AppResult<()> {
    db.with(|c| {
        c.execute("DELETE FROM storage_schedules WHERE id=?1", [id])?;
        Ok(())
    })
}

pub fn replace_all(db: &Db, items: &[Schedule]) -> AppResult<()> {
    for s in items {
        s.config.validate()?;
    }
    db.with(|c| {
        c.execute("DELETE FROM storage_schedules", [])?;
        Ok(())
    })?;
    for s in items {
        let mut s = s.clone();
        s.id = 0;
        save(db, &s)?;
    }
    Ok(())
}

fn set_result(db: &Db, id: i64, result: &str, ran: bool) {
    let now = crate::utils::time::now_ms();
    let _ = db.with(|c| {
        if ran {
            c.execute("UPDATE storage_schedules SET last_run_at=?1, last_result=?2 WHERE id=?3", rusqlite::params![now, result, id])?;
        } else {
            c.execute("UPDATE storage_schedules SET last_result=?1 WHERE id=?2", rusqlite::params![result, id])?;
        }
        Ok(())
    });
}

// ---------------------------------------------------------------------------------------
// Timing
// ---------------------------------------------------------------------------------------

/// Most recent calendar occurrence at or before `now_ms` (local time).
pub fn last_occurrence(cfg: &ScheduleConfig, now_ms: i64) -> Option<i64> {
    let t = NaiveTime::parse_from_str(&cfg.time, "%H:%M").ok()?;
    let now = Local.timestamp_millis_opt(now_ms).single()?;
    for back in 0..62 {
        let day = now.date_naive() - chrono::Duration::days(back);
        let ok = match cfg.trigger.as_str() {
            "daily" => true,
            "weekly" => day.weekday().num_days_from_monday() as u8 == cfg.weekday,
            "monthly" => day.day() as u8 == cfg.day_of_month,
            _ => return None,
        };
        if !ok {
            continue;
        }
        let at = Local.from_local_datetime(&day.and_time(t)).earliest()?;
        if at.timestamp_millis() <= now_ms {
            return Some(at.timestamp_millis());
        }
    }
    None
}

pub fn next_occurrence(cfg: &ScheduleConfig, now_ms: i64) -> Option<i64> {
    let t = NaiveTime::parse_from_str(&cfg.time, "%H:%M").ok()?;
    let now = Local.timestamp_millis_opt(now_ms).single()?;
    for fwd in 0..62 {
        let day = now.date_naive() + chrono::Duration::days(fwd);
        let ok = match cfg.trigger.as_str() {
            "daily" => true,
            "weekly" => day.weekday().num_days_from_monday() as u8 == cfg.weekday,
            "monthly" => day.day() as u8 == cfg.day_of_month,
            _ => return None,
        };
        if !ok {
            continue;
        }
        let at = Local.from_local_datetime(&day.and_time(t)).earliest()?;
        if at.timestamp_millis() > now_ms {
            return Some(at.timestamp_millis());
        }
    }
    None
}

/// Seconds since the last keyboard / mouse input.
pub fn idle_seconds() -> u64 {
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
    let mut li = LASTINPUTINFO { cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
    unsafe {
        if !GetLastInputInfo(&mut li).as_bool() {
            return 0;
        }
        let now = windows::Win32::System::SystemInformation::GetTickCount();
        (now.wrapping_sub(li.dwTime) / 1000) as u64
    }
}

/// Why a schedule is due now, or None.
fn due(app: &AppState, s: &Schedule, drives: &[super::drives::Drive], now: i64) -> Option<&'static str> {
    let last = s.last_run_at.unwrap_or(0);
    let cooldown = s.config.cooldown_min as i64 * 60_000;
    match s.config.trigger.as_str() {
        "daily" | "weekly" | "monthly" => {
            let occ = last_occurrence(&s.config, now)?;
            // Catch up a missed run (computer off / app closed) for up to 12 hours.
            (last < occ && now - occ < 12 * 3_600_000).then_some("schedule")
        }
        "startup" => {
            let uptime = app.started_at.elapsed().as_secs();
            (!app.storage.startup_schedules_done.load(Ordering::Relaxed) && uptime >= 300 && now - last > cooldown).then_some("startup")
        }
        "idle" => (idle_seconds() >= s.config.idle_minutes as u64 * 60 && now - last > cooldown.max(3_600_000)).then_some("idle"),
        "low_space" => {
            let hit = drives.iter().filter(|d| d.ready && d.drive_type == "fixed" && d.total > 0).any(|d| {
                s.config.drive.as_deref().map(|x| x.eq_ignore_ascii_case(&d.letter)).unwrap_or(true) && (d.free as f64 * 100.0 / d.total as f64) < s.config.threshold_pct
            });
            (hit && now - last > cooldown).then_some("low free space")
        }
        _ => None,
    }
}

// ---------------------------------------------------------------------------------------
// Tick (called from the sampler thread)
// ---------------------------------------------------------------------------------------

fn every(slot: &std::sync::atomic::AtomicI64, now: i64, period_ms: i64) -> bool {
    let last = slot.load(Ordering::Relaxed);
    if now - last >= period_ms {
        slot.store(now, Ordering::Relaxed);
        true
    } else {
        false
    }
}

pub fn tick(app: &Arc<AppState>) {
    let now = crate::utils::time::now_ms();
    let st = &app.storage;
    // Everything here is cheap and time-gated; the first check waits ~1 min after start.
    if st.last_alert_check.load(Ordering::Relaxed) == 0 {
        st.last_alert_check.store(now, Ordering::Relaxed);
        st.last_drive_sample.store(now - 29 * 60_000, Ordering::Relaxed);
        st.last_cleanup_ms.store(now - 6 * 3_600_000 + 10 * 60_000, Ordering::Relaxed);
        return;
    }
    let settings = match super::load_settings(&app.db) {
        Ok(s) => s,
        Err(_) => return,
    };
    let sample = every(&st.last_drive_sample, now, 30 * 60_000);
    let alerts = every(&st.last_alert_check, now, 60_000);
    if !(sample || alerts) {
        return;
    }
    let drives = super::drives::list();
    if sample {
        let _ = history::sample_drives(&app.db, &drives);
    }
    if every(&st.last_cleanup_ms, now, 6 * 3_600_000) {
        let a = Arc::clone(app);
        let s2 = settings.clone();
        let _ = std::thread::Builder::new().name("wincore-storage-retention".into()).spawn(move || {
            let (n, bytes) = quarantine::apply_retention(&a.db, &s2).unwrap_or((0, 0));
            let _ = history::apply_retention(&a.db, s2.history_retention_days);
            if n > 0 {
                crate::logging::record_raw(
                    &a.db,
                    crate::logging::Activity {
                        action: "storage_quarantine_retention",
                        target: Some(format!("{n} items")),
                        executed_by: "automation",
                        module: "storage",
                        new_value: Some(format!("{bytes} bytes deleted after the retention period")),
                        ..Default::default()
                    },
                    "success",
                    None,
                    None,
                );
            }
        });
    }
    if settings.health_interval_min > 0 {
        let last = st.health_checked_at.load(Ordering::Relaxed);
        if now - last >= settings.health_interval_min as i64 * 60_000 {
            st.health_checked_at.store(now, Ordering::Relaxed);
            spawn_health_check(Arc::clone(app), settings.temp_warning_c);
        }
    }
    if alerts {
        check_alerts(app, &settings, &drives, now);
        run_schedules(app, &settings, &drives, now);
    }
}

pub fn spawn_health_check(app: Arc<AppState>, temp_warning_c: f64) {
    let _ = std::thread::Builder::new().name("wincore-storage-health".into()).spawn(move || {
        let _com = crate::utils::win::ComGuard::new();
        let r = super::health::check(temp_warning_c);
        let _ = super::health::save(&app.db, &r);
        app.storage.health_checked_at.store(r.checked_at, Ordering::Relaxed);
        *app.storage.health.write() = Some(r);
        app.emit("wincore://storage-health", serde_json::json!({}));
    });
}

// ---------------------------------------------------------------------------------------
// Alerts
// ---------------------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Alert {
    pub key: String,
    pub level: String,
    pub title: String,
    pub body: String,
}

/// Current alert conditions (no side effects).
pub fn current_alerts(app: &AppState, settings: &StorageSettings, drives: &[super::drives::Drive]) -> Vec<Alert> {
    let mut out = Vec::new();
    for d in drives.iter().filter(|d| d.ready && d.drive_type == "fixed" && d.total > 0) {
        let free_pct = d.free as f64 * 100.0 / d.total as f64;
        let free = super::fmt_bytes(d.free);
        if free_pct <= settings.critical_free_pct {
            out.push(Alert { key: format!("space:{}", d.letter), level: "critical".into(), title: format!("Drive {} is almost full", d.letter), body: format!("Only {free} ({free_pct:.1}%) free.") });
        } else if free_pct <= settings.warning_free_pct || d.usage_pct >= settings.usage_warning_pct {
            out.push(Alert { key: format!("space:{}", d.letter), level: "warning".into(), title: format!("Drive {} is running low on space", d.letter), body: format!("{free} ({free_pct:.1}%) free.") });
        }
    }
    if let Some(h) = app.storage.health.read().as_ref() {
        for disk in &h.disks {
            let name = disk.model.clone().unwrap_or_else(|| format!("Disk {}", disk.disk_number));
            if disk.status == "critical" || disk.status == "warning" {
                out.push(Alert {
                    key: format!("health:disk{}", disk.disk_number),
                    level: disk.status.clone(),
                    title: format!("{name}: health {}", disk.status),
                    body: disk.status_reasons.join("; "),
                });
            }
        }
    }
    if let Some(job) = app.storage.latest(JobKind::Cleaner) {
        if let Some(JobResult::Cleaner(scan)) = job.result.read().as_ref() {
            let temp: u64 = scan.categories.iter().filter(|c| c.rule.id == "user_temp" || c.rule.id == "windows_temp").map(|c| c.bytes).sum();
            if temp >= settings.temp_accumulation_mb << 20 {
                out.push(Alert {
                    key: "temp-accumulation".into(),
                    level: "info".into(),
                    title: "Temporary files have accumulated".into(),
                    body: format!("The last Smart Cleaner scan found {} of temporary files.", super::fmt_bytes(temp)),
                });
            }
        }
    }
    out
}

fn check_alerts(app: &Arc<AppState>, settings: &StorageSettings, drives: &[super::drives::Drive], now: i64) {
    let alerts = current_alerts(app, settings, drives);
    let keys: HashSet<String> = alerts.iter().map(|a| a.key.clone()).collect();
    // Conditions that cleared are forgotten so they alert again when they return.
    let _ = app.db.with(|c| {
        let mut st = c.prepare("SELECT key FROM storage_alert_state")?;
        let stored: Vec<String> = st.query_map([], |r| r.get(0))?.collect::<Result<Vec<_>, _>>()?;
        for k in stored.into_iter().filter(|k| !keys.contains(k)) {
            c.execute("DELETE FROM storage_alert_state WHERE key=?1", [k])?;
        }
        Ok(())
    });
    if !settings.notifications {
        return;
    }
    let cooldown = settings.alert_cooldown_min as i64 * 60_000;
    for a in alerts {
        let prev: Option<(i64, String)> = app
            .db
            .with(|c| Ok(c.query_row("SELECT last_sent_at, level FROM storage_alert_state WHERE key=?1", [&a.key], |r| Ok((r.get(0)?, r.get(1)?))).ok()))
            .unwrap_or(None);
        let escalated = prev.as_ref().map(|(_, l)| l != &a.level && a.level == "critical").unwrap_or(false);
        let send = match &prev {
            None => true,
            Some((t, _)) => escalated || now - t >= cooldown,
        };
        if !send {
            continue;
        }
        let _ = app.db.with(|c| {
            c.execute(
                "INSERT INTO storage_alert_state(key,last_sent_at,level) VALUES(?1,?2,?3) ON CONFLICT(key) DO UPDATE SET last_sent_at=excluded.last_sent_at, level=excluded.level",
                rusqlite::params![a.key, now, a.level],
            )?;
            Ok(())
        });
        app.notify(&a.title, &a.body, if a.level == "critical" { "error" } else if a.level == "warning" { "warning" } else { "info" });
    }
}

// ---------------------------------------------------------------------------------------
// Schedules
// ---------------------------------------------------------------------------------------

fn run_schedules(app: &Arc<AppState>, settings: &StorageSettings, drives: &[super::drives::Drive], now: i64) {
    let Ok(list) = list(&app.db) else { return };
    if !settings.background_scanning {
        // Schedules only run when the user allowed background scanning in Storage settings.
        return;
    }
    let mut any_startup = false;
    for s in list.into_iter().filter(|s| s.enabled && !s.running) {
        let Some(reason) = due(app, &s, drives, now) else { continue };
        if s.config.trigger == "startup" {
            any_startup = true;
        }
        let on_battery = app.monitor.lock().latest.battery.ac_online == Some(false);
        if on_battery && (s.config.skip_on_battery || settings.battery_restriction) {
            set_result(&app.db, s.id, "skipped: running on battery", false);
            continue;
        }
        if !app.storage.running().is_empty() {
            set_result(&app.db, s.id, "postponed: another storage scan is running", false);
            continue;
        }
        let _ = run_schedule(Arc::clone(app), s, reason);
    }
    if any_startup {
        app.storage.startup_schedules_done.store(true, Ordering::Relaxed);
    }
}

/// Runs a schedule now (also used by "Run now"). Returns the scan job id.
pub fn run_schedule(app: Arc<AppState>, s: Schedule, reason: &str) -> AppResult<String> {
    if !running_set().lock().insert(s.id) {
        return Err(AppError::Conflict("this schedule is already running".into()));
    }
    let only = s.config.categories.clone();
    let status = match super::start_cleaner_scan(&app, only, "schedule") {
        Ok(st) => st,
        Err(e) => {
            running_set().lock().remove(&s.id);
            set_result(&app.db, s.id, &format!("failed to start: {e}"), true);
            return Err(e);
        }
    };
    let job_id = status.id.clone();
    set_result(&app.db, s.id, &format!("running ({reason})"), true);
    let reason = reason.to_string();
    std::thread::Builder::new()
        .name("wincore-storage-schedule".into())
        .spawn(move || {
            let started = std::time::Instant::now();
            let max = std::time::Duration::from_secs(s.config.max_duration_min as u64 * 60);
            let job = app.storage.get(&job_id).ok();
            let mut timed_out = false;
            if let Some(job) = &job {
                while !job.is_finished() {
                    if started.elapsed() > max && !timed_out {
                        job.cancel.store(true, Ordering::Relaxed);
                        timed_out = true;
                    }
                    if app.shutdown.load(Ordering::Relaxed) {
                        job.cancel.store(true, Ordering::Relaxed);
                    }
                    std::thread::sleep(std::time::Duration::from_millis(1000));
                }
            }
            let result = finish_schedule(&app, &s, job.as_deref(), timed_out, &reason);
            set_result(&app.db, s.id, &result, true);
            running_set().lock().remove(&s.id);
            app.emit("wincore://storage-schedule", serde_json::json!({ "id": s.id, "result": result }));
        })
        .map_err(|e| AppError::Other(e.to_string()))?;
    Ok(status.id)
}

fn finish_schedule(app: &Arc<AppState>, s: &Schedule, job: Option<&super::Job>, timed_out: bool, reason: &str) -> String {
    let Some(job) = job else { return "failed: scan job lost".into() };
    if timed_out {
        return format!("stopped after the maximum duration of {} min", s.config.max_duration_min);
    }
    if job.state.load(Ordering::Relaxed) != super::ST_COMPLETED {
        return job.error.lock().clone().map(|e| format!("scan failed: {e}")).unwrap_or_else(|| "scan cancelled".into());
    }
    let scan = match job.result.read().as_ref() {
        Some(JobResult::Cleaner(x)) => Arc::clone(x),
        _ => return "no result".into(),
    };
    let settings = super::load_settings(&app.db).unwrap_or_default();
    let total: u64 = scan.categories.iter().filter(|c| c.rule.risk == Risk::Safe).map(|c| c.bytes).sum();
    let found = format!("{} in Safe categories", super::fmt_bytes(total));
    match s.config.mode.as_str() {
        "safe_auto" if settings.automatic_cleaning => {
            let ids: Vec<String> = scan
                .categories
                .iter()
                .filter(|c| c.rule.risk == Risk::Safe && c.rule.method == Method::Files && !c.rule.requires_admin && c.running.is_empty() && c.files > 0)
                .filter(|c| s.config.categories.is_empty() || s.config.categories.contains(&c.rule.id))
                .map(|c| c.rule.id.clone())
                .collect();
            if ids.is_empty() {
                return format!("scanned ({reason}): nothing safe to clean automatically");
            }
            let req = CleanRequest { job_id: job.id.clone(), rule_ids: ids, excluded_items: Vec::new(), mode: ActionMode::Delete };
            match cleaner::execute(app, &req, "schedule") {
                Ok(rep) => {
                    let msg = format!(
                        "cleaned {} files, {} ({} skipped, {} failed)",
                        rep.record.files_cleaned,
                        super::fmt_bytes(rep.record.bytes_cleaned),
                        rep.record.files_skipped,
                        rep.record.files_failed
                    );
                    if settings.notifications {
                        app.notify(&format!("Scheduled cleaning: {}", s.name), &msg, "info");
                    }
                    msg
                }
                Err(e) => format!("cleaning failed: {e}"),
            }
        }
        "safe_auto" => {
            if settings.notifications {
                app.notify(&format!("Scheduled scan: {}", s.name), &format!("Found {found}. Automatic cleaning is turned off in Storage settings."), "info");
            }
            format!("scanned ({reason}): {found}; automatic cleaning is disabled in settings")
        }
        "manual_review" => {
            if settings.notifications {
                app.notify(&format!("Ready for review: {}", s.name), &format!("Found {found}. Open Storage Optimizer › Smart Cleaner to review."), "info");
            }
            format!("scanned ({reason}): {found}; waiting for review")
        }
        _ => {
            if settings.notifications && total > 0 {
                app.notify(&format!("Scheduled scan: {}", s.name), &format!("Found {found}."), "info");
            }
            format!("scanned ({reason}): {found}")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Timelike;

    #[test]
    fn schedule_validation_and_timing() {
        let mut c = ScheduleConfig::default();
        assert!(c.validate().is_ok());
        assert_eq!(c.mode, "scan_only", "default mode is scan only");
        c.time = "25:00".into();
        assert!(c.validate().is_err());
        c.time = "03:30".into();
        c.trigger = "daily".into();
        let now = Local::now().timestamp_millis();
        let last = last_occurrence(&c, now).unwrap();
        let next = next_occurrence(&c, now).unwrap();
        assert!(last <= now && next > now);
        assert!((next - last) <= 25 * 3_600_000 && (next - last) >= 23 * 3_600_000);
        let lt = Local.timestamp_millis_opt(last).unwrap();
        assert_eq!((lt.hour(), lt.minute()), (3, 30));
        c.trigger = "weekly".into();
        c.weekday = 2;
        let n = Local.timestamp_millis_opt(next_occurrence(&c, now).unwrap()).unwrap();
        assert_eq!(n.weekday().num_days_from_monday(), 2);
        c.categories = vec!["../x".into()];
        assert!(c.validate().is_err());
    }

    #[test]
    fn schedules_crud() {
        let db = Db::open_in_memory().unwrap();
        let s = Schedule { id: 0, name: "Weekly temp".into(), enabled: false, config: ScheduleConfig::default(), last_run_at: None, last_result: None, next_run_at: None, running: false };
        let id = save(&db, &s).unwrap();
        let l = list(&db).unwrap();
        assert_eq!(l.len(), 1);
        assert!(!l[0].enabled, "schedules are stored as given; UI creates them disabled");
        assert!(l[0].next_run_at.is_none());
        let mut s2 = l[0].clone();
        s2.enabled = true;
        save(&db, &s2).unwrap();
        assert!(list(&db).unwrap()[0].next_run_at.is_some());
        delete(&db, id).unwrap();
        assert!(list(&db).unwrap().is_empty());
    }
}
