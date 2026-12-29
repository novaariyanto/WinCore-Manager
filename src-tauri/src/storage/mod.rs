//! Storage Optimizer — Analyze. Clean. Optimize. Recover.
//!
//! Every figure shown by the module comes from the machine: volumes and disks from Win32
//! IOCTLs, sizes from real directory enumeration, health from the Windows Storage
//! Management API / NVMe health log, optimization from the Windows Optimize Drives engine.
//! Scans and hashing only run while a job started by the user or an enabled schedule is
//! active; nothing walks the filesystem in the background otherwise.

pub mod analyzer;
pub mod automation;
pub mod cleaner;
pub mod drives;
pub mod finders;
pub mod fsx;
pub mod health;
pub mod history;
pub mod optimize;
pub mod quarantine;
pub mod safety;
pub mod walker;
#[cfg(test)]
mod e2e_tests;

use crate::database::Db;
use crate::error::{AppError, AppResult};
use parking_lot::{Mutex, RwLock};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, AtomicU8, Ordering};
use std::sync::Arc;
use std::time::Instant;

// ---------------------------------------------------------------------------------------
// Settings
// ---------------------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct StorageSettings {
    /// Empty = system drive.
    pub default_scan_location: String,
    /// quick | full
    pub default_scan_type: String,
    /// 0 = automatic (by media type), otherwise 1..=8 worker threads.
    pub scan_concurrency: u8,
    /// low | normal — low uses background I/O priority.
    pub scan_priority: String,
    pub min_large_file_mb: u64,
    pub duplicate_min_size_kb: u64,
    pub duplicate_partial_kb: u64,
    /// Byte-by-byte comparison after SHA-256 match (slower, paranoid).
    pub duplicate_verify_bytes: bool,
    pub default_old_file_days: u32,
    pub protected_directories: Vec<String>,
    /// Empty = `%LOCALAPPDATA%\WinCoreManager\quarantine`.
    pub quarantine_location: String,
    pub quarantine_retention_days: u32,
    pub history_retention_days: u32,
    /// 0 disables periodic health checks.
    pub health_interval_min: u32,
    pub warning_free_pct: f64,
    pub critical_free_pct: f64,
    pub usage_warning_pct: f64,
    pub temp_warning_c: f64,
    pub temp_accumulation_mb: u64,
    /// Allow scheduled scans to run in the background (schedules need this).
    pub background_scanning: bool,
    /// Do not run scheduled/intensive work on battery power.
    pub battery_restriction: bool,
    /// Allow schedules in "Safe Auto Clean" mode to delete Safe categories.
    pub automatic_cleaning: bool,
    pub notifications: bool,
    pub alert_cooldown_min: u32,
}

impl Default for StorageSettings {
    fn default() -> Self {
        StorageSettings {
            default_scan_location: String::new(),
            default_scan_type: "quick".into(),
            scan_concurrency: 0,
            scan_priority: "low".into(),
            min_large_file_mb: 500,
            duplicate_min_size_kb: 1024,
            duplicate_partial_kb: 64,
            duplicate_verify_bytes: false,
            default_old_file_days: 365,
            protected_directories: Vec::new(),
            quarantine_location: String::new(),
            quarantine_retention_days: 30,
            history_retention_days: 180,
            health_interval_min: 60,
            warning_free_pct: 15.0,
            critical_free_pct: 5.0,
            usage_warning_pct: 90.0,
            temp_warning_c: 60.0,
            temp_accumulation_mb: 2048,
            background_scanning: false,
            battery_restriction: true,
            automatic_cleaning: false,
            notifications: true,
            alert_cooldown_min: 360,
        }
    }
}

impl StorageSettings {
    pub fn validate(&self) -> AppResult<()> {
        if !matches!(self.default_scan_type.as_str(), "quick" | "full") {
            return Err(AppError::invalid("default scan type must be quick or full"));
        }
        if self.scan_concurrency > 8 {
            return Err(AppError::invalid("scan concurrency must be 0 (auto) .. 8"));
        }
        if !matches!(self.scan_priority.as_str(), "low" | "normal") {
            return Err(AppError::invalid("scan priority must be low or normal"));
        }
        if !(1..=1_048_576).contains(&self.min_large_file_mb) {
            return Err(AppError::invalid("minimum large file size must be 1 MB .. 1 TB"));
        }
        if !(1..=1_048_576).contains(&self.duplicate_min_size_kb) {
            return Err(AppError::invalid("duplicate minimum size must be 1 KB .. 1 GB"));
        }
        if !(4..=4096).contains(&self.duplicate_partial_kb) {
            return Err(AppError::invalid("partial hash size must be 4 .. 4096 KB"));
        }
        if !(1..=36_500).contains(&self.default_old_file_days) {
            return Err(AppError::invalid("old file age must be 1 .. 36500 days"));
        }
        if !(1..=3650).contains(&self.quarantine_retention_days) || !(1..=3650).contains(&self.history_retention_days) {
            return Err(AppError::invalid("retention must be 1 .. 3650 days"));
        }
        if self.health_interval_min != 0 && !(5..=10_080).contains(&self.health_interval_min) {
            return Err(AppError::invalid("health interval must be 0 (off) or 5 .. 10080 minutes"));
        }
        if !(0.5..=50.0).contains(&self.warning_free_pct) || !(0.1..=50.0).contains(&self.critical_free_pct) || self.critical_free_pct >= self.warning_free_pct {
            return Err(AppError::invalid("free-space thresholds: 0 < critical < warning <= 50%"));
        }
        if !(50.0..=99.9).contains(&self.usage_warning_pct) {
            return Err(AppError::invalid("usage warning must be 50 .. 99.9%"));
        }
        if !(30.0..=100.0).contains(&self.temp_warning_c) {
            return Err(AppError::invalid("temperature warning must be 30 .. 100 °C"));
        }
        if !(10..=1_048_576).contains(&self.temp_accumulation_mb) {
            return Err(AppError::invalid("temporary file alert must be 10 MB .. 1 TB"));
        }
        if !(5..=10_080).contains(&self.alert_cooldown_min) {
            return Err(AppError::invalid("alert cooldown must be 5 .. 10080 minutes"));
        }
        if self.protected_directories.len() > 500 {
            return Err(AppError::invalid("too many protected directories"));
        }
        for p in &self.protected_directories {
            safety::check_syntax(p)?;
        }
        if !self.quarantine_location.is_empty() {
            let p = safety::check_syntax(&self.quarantine_location)?;
            let n = crate::utils::normalize_path(&p);
            if n.starts_with(r"\\") {
                return Err(AppError::invalid("quarantine must be on a local drive"));
            }
            let c = safety::SafetyCtx::new(safety::Exclusions::default(), &[], "");
            if c.classify(&p).level == safety::Level::Protected && !n.starts_with(&crate::utils::normalize_path(&crate::utils::app_data_dir().to_string_lossy())) {
                return Err(AppError::invalid("quarantine cannot be inside a protected system location"));
            }
        }
        Ok(())
    }
}

const SETTINGS_KEY: &str = "storage.settings.v1";

pub fn load_settings(db: &Db) -> AppResult<StorageSettings> {
    Ok(crate::database::settings::get_kv(db, SETTINGS_KEY)?.and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default())
}

pub fn save_settings(db: &Db, s: &StorageSettings) -> AppResult<()> {
    s.validate()?;
    crate::database::settings::set_kv(db, SETTINGS_KEY, &serde_json::to_string(s)?)
}

// ---------------------------------------------------------------------------------------
// Jobs
// ---------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum JobKind {
    Analyzer,
    Large,
    Old,
    Duplicates,
    Empty,
    Cleaner,
}

impl JobKind {
    pub fn as_str(self) -> &'static str {
        match self {
            JobKind::Analyzer => "analyzer",
            JobKind::Large => "large",
            JobKind::Old => "old",
            JobKind::Duplicates => "duplicates",
            JobKind::Empty => "empty",
            JobKind::Cleaner => "cleaner",
        }
    }
}

pub const ST_RUNNING: u8 = 0;
pub const ST_PAUSED: u8 = 1;
pub const ST_COMPLETED: u8 = 2;
pub const ST_CANCELLED: u8 = 3;
pub const ST_FAILED: u8 = 4;

pub enum JobResult {
    Analyzer(Arc<analyzer::Tree>),
    Files(Arc<Vec<finders::FileEntry>>),
    Duplicates(Arc<Vec<finders::DupGroup>>),
    Empty(Arc<Vec<finders::EmptyFolder>>),
    Cleaner(Arc<cleaner::CleanScan>),
}

pub struct Job {
    pub id: String,
    pub kind: JobKind,
    pub scan_type: String,
    pub target: String,
    pub roots: Vec<String>,
    pub source: String,
    pub started_ms: i64,
    started: Instant,
    pub state: AtomicU8,
    pub cancel: AtomicBool,
    pub pause: AtomicBool,
    pub files: AtomicU64,
    pub folders: AtomicU64,
    pub bytes: AtomicU64,
    pub errors: AtomicU64,
    pub skipped: AtomicU64,
    pub phase: Mutex<String>,
    pub phase_done: AtomicU64,
    pub phase_total: AtomicU64,
    /// Bytes expected for a whole-drive scan (used space), 0 if unknown.
    pub estimate_bytes: AtomicU64,
    pub current: Mutex<String>,
    pub error: Mutex<Option<String>>,
    pub warnings: Mutex<Vec<String>>,
    pub finished_ms: AtomicI64,
    pub session_id: AtomicI64,
    pub result: RwLock<Option<JobResult>>,
    /// Paused time is excluded from the ETA.
    paused_ms: AtomicU64,
    pause_started: Mutex<Option<Instant>>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct JobStatus {
    pub id: String,
    pub kind: JobKind,
    pub scan_type: String,
    pub target: String,
    pub roots: Vec<String>,
    pub source: String,
    pub state: String,
    pub files: u64,
    pub folders: u64,
    pub bytes: u64,
    pub errors: u64,
    pub skipped: u64,
    pub phase: String,
    pub phase_done: u64,
    pub phase_total: u64,
    /// Real percentage when the amount of work is known; `None` = indeterminate.
    pub percent: Option<f64>,
    /// True when `percent` is derived from the volume's used space (approximate).
    pub percent_is_estimate: bool,
    pub eta_secs: Option<u64>,
    pub current: String,
    pub started_at: i64,
    pub finished_at: Option<i64>,
    pub elapsed_ms: u64,
    pub error: Option<String>,
    pub warnings: Vec<String>,
    pub session_id: Option<i64>,
}

impl Job {
    pub fn new(kind: JobKind, scan_type: &str, target: &str, roots: Vec<String>, source: &str) -> Arc<Job> {
        Arc::new(Job {
            id: uuid::Uuid::new_v4().simple().to_string(),
            kind,
            scan_type: scan_type.into(),
            target: target.into(),
            roots,
            source: source.into(),
            started_ms: crate::utils::time::now_ms(),
            started: Instant::now(),
            state: AtomicU8::new(ST_RUNNING),
            cancel: AtomicBool::new(false),
            pause: AtomicBool::new(false),
            files: AtomicU64::new(0),
            folders: AtomicU64::new(0),
            bytes: AtomicU64::new(0),
            errors: AtomicU64::new(0),
            skipped: AtomicU64::new(0),
            phase: Mutex::new("enumerating".into()),
            phase_done: AtomicU64::new(0),
            phase_total: AtomicU64::new(0),
            estimate_bytes: AtomicU64::new(0),
            current: Mutex::new(String::new()),
            error: Mutex::new(None),
            warnings: Mutex::new(Vec::new()),
            finished_ms: AtomicI64::new(0),
            session_id: AtomicI64::new(0),
            result: RwLock::new(None),
            paused_ms: AtomicU64::new(0),
            pause_started: Mutex::new(None),
        })
    }

    pub fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }

    pub fn set_phase(&self, phase: &str, total: u64) {
        *self.phase.lock() = phase.into();
        self.phase_total.store(total, Ordering::Relaxed);
        self.phase_done.store(0, Ordering::Relaxed);
    }

    pub fn warn(&self, w: impl Into<String>) {
        let mut ws = self.warnings.lock();
        if ws.len() < 50 {
            ws.push(w.into());
        }
    }

    /// Blocks while paused. Returns false if the job was cancelled.
    pub fn checkpoint(&self) -> bool {
        if self.pause.load(Ordering::Relaxed) {
            {
                let mut ps = self.pause_started.lock();
                if ps.is_none() {
                    *ps = Some(Instant::now());
                }
            }
            self.state.store(ST_PAUSED, Ordering::Relaxed);
            while self.pause.load(Ordering::Relaxed) && !self.cancelled() {
                std::thread::sleep(std::time::Duration::from_millis(150));
            }
            if let Some(t) = self.pause_started.lock().take() {
                self.paused_ms.fetch_add(t.elapsed().as_millis() as u64, Ordering::Relaxed);
            }
            if !self.cancelled() {
                self.state.store(ST_RUNNING, Ordering::Relaxed);
            }
        }
        !self.cancelled()
    }

    pub fn is_finished(&self) -> bool {
        matches!(self.state.load(Ordering::Relaxed), ST_COMPLETED | ST_CANCELLED | ST_FAILED)
    }

    pub fn status(&self) -> JobStatus {
        let state = self.state.load(Ordering::Relaxed);
        let elapsed = self.started.elapsed().as_millis() as u64;
        let paused = self.paused_ms.load(Ordering::Relaxed) + self.pause_started.lock().map(|t| t.elapsed().as_millis() as u64).unwrap_or(0);
        let active = elapsed.saturating_sub(paused).max(1);
        let total = self.phase_total.load(Ordering::Relaxed);
        let done = self.phase_done.load(Ordering::Relaxed);
        let bytes = self.bytes.load(Ordering::Relaxed);
        let est = self.estimate_bytes.load(Ordering::Relaxed);
        let (percent, is_est) = if state == ST_COMPLETED {
            (Some(100.0), false)
        } else if total > 0 {
            (Some((done as f64 * 100.0 / total as f64).min(100.0)), false)
        } else if est > 0 && *self.phase.lock() == "enumerating" {
            (Some((bytes as f64 * 100.0 / est as f64).min(99.0)), true)
        } else {
            (None, false)
        };
        let eta_secs = match (percent, state) {
            (Some(p), ST_RUNNING) if p > 1.0 && p < 100.0 => {
                // Rate of the current phase only; whole-job time would be misleading.
                Some(((active as f64 / p) * (100.0 - p) / 1000.0) as u64)
            }
            _ => None,
        };
        let fin = self.finished_ms.load(Ordering::Relaxed);
        let sid = self.session_id.load(Ordering::Relaxed);
        JobStatus {
            id: self.id.clone(),
            kind: self.kind,
            scan_type: self.scan_type.clone(),
            target: self.target.clone(),
            roots: self.roots.clone(),
            source: self.source.clone(),
            state: match state {
                ST_RUNNING => "running",
                ST_PAUSED => "paused",
                ST_COMPLETED => "completed",
                ST_CANCELLED => "cancelled",
                _ => "failed",
            }
            .into(),
            files: self.files.load(Ordering::Relaxed),
            folders: self.folders.load(Ordering::Relaxed),
            bytes,
            errors: self.errors.load(Ordering::Relaxed),
            skipped: self.skipped.load(Ordering::Relaxed),
            phase: self.phase.lock().clone(),
            phase_done: done,
            phase_total: total,
            percent,
            percent_is_estimate: is_est,
            eta_secs,
            current: self.current.lock().clone(),
            started_at: self.started_ms,
            finished_at: (fin > 0).then_some(fin),
            elapsed_ms: if fin > 0 { (fin - self.started_ms).max(0) as u64 } else { elapsed },
            error: self.error.lock().clone(),
            warnings: self.warnings.lock().clone(),
            session_id: (sid > 0).then_some(sid),
        }
    }
}

/// Runtime state of the module, owned by `AppState`.
#[derive(Default)]
pub struct StorageState {
    pub jobs: Mutex<HashMap<String, Arc<Job>>>,
    pub latest: Mutex<HashMap<JobKind, String>>,
    pub optimize: Mutex<Option<Arc<optimize::OpRun>>>,
    pub health: RwLock<Option<health::HealthReport>>,
    pub health_checked_at: AtomicI64,
    pub last_drive_sample: AtomicI64,
    pub last_alert_check: AtomicI64,
    pub startup_schedules_done: AtomicBool,
    pub last_cleanup_ms: AtomicI64,
    /// Only one cleaning / file action at a time.
    pub action_lock: Mutex<()>,
}

impl StorageState {
    pub fn get(&self, id: &str) -> AppResult<Arc<Job>> {
        self.jobs.lock().get(id).cloned().ok_or_else(|| AppError::NotFound(format!("scan job {id} (it may have expired; run the scan again)")))
    }

    pub fn latest(&self, kind: JobKind) -> Option<Arc<Job>> {
        let id = self.latest.lock().get(&kind).cloned()?;
        self.jobs.lock().get(&id).cloned()
    }

    pub fn running(&self) -> Vec<Arc<Job>> {
        self.jobs.lock().values().filter(|j| !j.is_finished()).cloned().collect()
    }

    /// Registers a job; refuses a second running job of the same kind.
    pub fn register(&self, job: Arc<Job>) -> AppResult<()> {
        let mut jobs = self.jobs.lock();
        if jobs.values().any(|j| j.kind == job.kind && !j.is_finished()) {
            return Err(AppError::Conflict(format!("a {} scan is already running", job.kind.as_str())));
        }
        if jobs.values().filter(|j| !j.is_finished()).count() >= 3 {
            return Err(AppError::Conflict("too many storage scans are running; wait for one to finish".into()));
        }
        // Keep only the latest finished job per kind (memory bound).
        let mut latest = self.latest.lock();
        if let Some(old) = latest.insert(job.kind, job.id.clone()) {
            if jobs.get(&old).map(|j| j.is_finished()).unwrap_or(false) {
                jobs.remove(&old);
            }
        }
        jobs.insert(job.id.clone(), job);
        Ok(())
    }

    pub fn cancel_all(&self) {
        for j in self.jobs.lock().values() {
            j.cancel.store(true, Ordering::Relaxed);
            j.pause.store(false, Ordering::Relaxed);
        }
        if let Some(op) = self.optimize.lock().as_ref() {
            op.cancel.store(true, Ordering::Relaxed);
        }
    }
}

/// Starts `work` on a dedicated low-priority thread, records the session and the activity
/// log, and emits `wincore://storage-job` when the job ends.
pub fn spawn_job<F>(app: Arc<crate::state::AppState>, job: Arc<Job>, work: F) -> AppResult<JobStatus>
where
    F: FnOnce(&Arc<crate::state::AppState>, &Arc<Job>) -> AppResult<JobResult> + Send + 'static,
{
    app.storage.register(Arc::clone(&job))?;
    let sid = history::open_session(&app.db, &job).unwrap_or(0);
    job.session_id.store(sid, Ordering::Relaxed);
    let status = job.status();
    let j = Arc::clone(&job);
    std::thread::Builder::new()
        .name(format!("wincore-storage-{}", job.kind.as_str()))
        .spawn(move || {
            let _com = crate::utils::win::ComGuard::new();
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| work(&app, &j)));
            let r = match r {
                Ok(r) => r,
                Err(_) => Err(AppError::Other("scan worker crashed".into())),
            };
            let final_state = match &r {
                Ok(_) if j.cancelled() => ST_CANCELLED,
                Ok(_) => ST_COMPLETED,
                Err(_) if j.cancelled() => ST_CANCELLED,
                Err(_) => ST_FAILED,
            };
            match r {
                Ok(res) => *j.result.write() = Some(res),
                Err(e) => *j.error.lock() = Some(e.to_string()),
            }
            j.finished_ms.store(crate::utils::time::now_ms(), Ordering::Relaxed);
            j.state.store(final_state, Ordering::Relaxed);
            let st = j.status();
            let _ = history::close_session(&app.db, &j, &st);
            crate::logging::record_raw(
                &app.db,
                crate::logging::Activity {
                    action: "storage_scan",
                    target: Some(format!("{} ({}) {}", j.kind.as_str(), j.scan_type, j.target)),
                    executed_by: if j.source == "manual" { "user" } else { "automation" },
                    module: "storage",
                    new_value: Some(format!("{} files, {} folders, {} bytes, {} errors", st.files, st.folders, st.bytes, st.errors)),
                    ..Default::default()
                },
                match final_state {
                    ST_COMPLETED => "success",
                    ST_CANCELLED => "cancelled",
                    _ => "failed",
                },
                (final_state == ST_FAILED).then(|| "SCAN_FAILED".into()),
                st.error.clone(),
            );
            app.emit("wincore://storage-job", st);
        })
        .map_err(|e| AppError::Other(format!("cannot start scan thread: {e}")))?;
    Ok(status)
}

/// Effective worker count for a set of roots.
pub fn concurrency_for(settings: &StorageSettings, roots: &[String], drives: &[drives::Drive], on_battery: bool) -> usize {
    if settings.scan_concurrency > 0 {
        return settings.scan_concurrency as usize;
    }
    let min = roots.iter().map(|r| drives::kind_for_path(r, drives).default_concurrency()).min().unwrap_or(1);
    if on_battery {
        1
    } else {
        min.max(1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_settings_are_safe_and_valid() {
        let s = StorageSettings::default();
        s.validate().unwrap();
        assert!(!s.automatic_cleaning, "automatic cleaning must be opt-in");
        assert!(!s.background_scanning, "background scanning must be opt-in");
        assert!(s.battery_restriction);
        assert_eq!(s.scan_priority, "low");
    }

    #[test]
    fn invalid_settings_rejected() {
        let s = StorageSettings { critical_free_pct: 20.0, warning_free_pct: 10.0, ..Default::default() };
        assert!(s.validate().is_err());
        let s = StorageSettings { quarantine_location: r"C:\Windows\System32\q".into(), ..Default::default() };
        assert!(s.validate().is_err());
        let s = StorageSettings { protected_directories: vec![r"..\x".into()], ..Default::default() };
        assert!(s.validate().is_err());
    }

    #[test]
    fn settings_roundtrip() {
        let db = Db::open_in_memory().unwrap();
        assert_eq!(load_settings(&db).unwrap(), StorageSettings::default());
        let s = StorageSettings { min_large_file_mb: 2048, ..Default::default() };
        save_settings(&db, &s).unwrap();
        assert_eq!(load_settings(&db).unwrap().min_large_file_mb, 2048);
    }

    #[test]
    fn job_progress_is_never_fake() {
        let j = Job::new(JobKind::Large, "folder", "x", vec![], "manual");
        let st = j.status();
        assert!(st.percent.is_none(), "unknown amount of work must be indeterminate");
        j.estimate_bytes.store(1000, Ordering::Relaxed);
        j.bytes.store(2000, Ordering::Relaxed);
        let st = j.status();
        assert_eq!(st.percent, Some(99.0), "estimate is capped below 100 until really done");
        assert!(st.percent_is_estimate);
        j.set_phase("hashing", 10);
        j.phase_done.store(5, Ordering::Relaxed);
        assert_eq!(j.status().percent, Some(50.0));
        assert!(!j.status().percent_is_estimate);
    }

    #[test]
    fn one_running_job_per_kind() {
        let s = StorageState::default();
        s.register(Job::new(JobKind::Large, "folder", "x", vec![], "manual")).unwrap();
        assert!(s.register(Job::new(JobKind::Large, "folder", "y", vec![], "manual")).is_err());
        s.register(Job::new(JobKind::Old, "folder", "y", vec![], "manual")).unwrap();
    }
}

// ---------------------------------------------------------------------------------------
// Starting scans
// ---------------------------------------------------------------------------------------

/// 1024-based size label (same units as the UI's `formatBytes`).
pub fn fmt_bytes(b: u64) -> String {
    const U: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut v = b as f64;
    let mut i = 0;
    while v >= 1024.0 && i < U.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    if i == 0 {
        format!("{b} B")
    } else {
        format!("{v:.1} {}", U[i])
    }
}

pub fn walk_options(app: &Arc<crate::state::AppState>, settings: &StorageSettings, roots: &[String], drives: &[drives::Drive]) -> walker::WalkOptions {
    let on_battery = app.monitor.lock().latest.battery.ac_online == Some(false);
    walker::WalkOptions {
        threads: concurrency_for(settings, roots, drives, on_battery && settings.battery_restriction),
        low_priority: settings.scan_priority != "normal",
        exclusions: safety::Exclusions::load(&app.db).unwrap_or_default(),
        throttle: walker::Throttle { app: Some(Arc::clone(app)), battery_restricted: settings.battery_restriction },
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanRequest {
    pub kind: JobKind,
    /// Analyzer: quick (user profile) | full (whole drives) | custom (folders).
    #[serde(default)]
    pub scan_type: String,
    #[serde(default)]
    pub roots: Vec<String>,
    /// Drive letters of removable / network / external drives the user explicitly agreed to
    /// scan for this request.
    #[serde(default)]
    pub consent_drives: Vec<String>,
    #[serde(default)]
    pub min_size: Option<u64>,
    #[serde(default)]
    pub older_than_days: Option<u32>,
    #[serde(default)]
    pub time_basis: Option<finders::TimeBasis>,
    #[serde(default)]
    pub with_allocated: bool,
    #[serde(default)]
    pub categories: Vec<String>,
    #[serde(default)]
    pub limit: Option<usize>,
}

/// Validates scan roots: absolute, existing folders, never on a drive that needs consent
/// unless the user gave it.
pub fn validate_roots(roots: &[String], consent: &[String], drives: &[drives::Drive]) -> AppResult<Vec<String>> {
    if roots.is_empty() {
        return Err(AppError::invalid("choose at least one location to scan"));
    }
    if roots.len() > 32 {
        return Err(AppError::invalid("too many locations"));
    }
    let mut out: Vec<String> = Vec::new();
    for r in roots {
        let mut p = r.trim().to_string();
        if p.len() == 2 && p.ends_with(':') {
            p.push('\\');
        }
        let p = if p.len() == 3 && p.ends_with(":\\") { p } else { safety::check_syntax(&p)? };
        if p.starts_with(r"\\") {
            return Err(AppError::Unsupported("network paths are not scanned; map the share to a drive letter and confirm it".into()));
        }
        let attrs = fsx::attributes(&p).ok_or_else(|| AppError::NotFound(p.clone()))?;
        if attrs & fsx::ATTR_DIRECTORY == 0 {
            return Err(AppError::invalid(format!("{p} is not a folder")));
        }
        let letter = p[..2].to_uppercase();
        let d = drives.iter().find(|d| d.letter == letter).ok_or_else(|| AppError::NotFound(format!("drive {letter}")))?;
        if d.requires_consent && !consent.iter().any(|c| c.eq_ignore_ascii_case(&letter)) {
            return Err(AppError::ConfirmationRequired(format!("{letter} is a {:?} drive; confirm that it may be scanned", d.kind)));
        }
        let n = crate::utils::normalize_path(&p);
        // Skip roots nested inside another root (no double counting).
        if out.iter().any(|o| safety::under_or_eq(&n, &crate::utils::normalize_path(o))) {
            continue;
        }
        out.retain(|o| !safety::under_or_eq(&crate::utils::normalize_path(o), &n));
        out.push(p);
    }
    Ok(out)
}

pub fn start_cleaner_scan(app: &Arc<crate::state::AppState>, only: Vec<String>, source: &str) -> AppResult<JobStatus> {
    start_scan(
        app,
        ScanRequest {
            kind: JobKind::Cleaner,
            scan_type: "cleaner".into(),
            roots: Vec::new(),
            consent_drives: Vec::new(),
            min_size: None,
            older_than_days: None,
            time_basis: None,
            with_allocated: false,
            categories: only,
            limit: None,
        },
        source,
    )
}

pub fn start_scan(app: &Arc<crate::state::AppState>, req: ScanRequest, source: &str) -> AppResult<JobStatus> {
    let settings = load_settings(&app.db)?;
    let drives = drives::list();
    let sysdrive = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into()).to_uppercase();
    if req.kind == JobKind::Cleaner {
        let opts = walk_options(app, &settings, &[format!("{sysdrive}\\")], &drives);
        let only = req.categories.clone();
        let job = Job::new(JobKind::Cleaner, "cleaner", "Smart Cleaner", Vec::new(), source);
        return spawn_job(Arc::clone(app), job, move |app, job| {
            let s = cleaner::scan(app, job, &settings, &only, &opts)?;
            job.bytes.store(s.categories.iter().map(|c| c.bytes).sum(), Ordering::Relaxed);
            Ok(JobResult::Cleaner(Arc::new(s)))
        });
    }
    let scan_type = if req.scan_type.is_empty() { "custom".to_string() } else { req.scan_type.clone() };
    let roots_in: Vec<String> = match (req.kind, scan_type.as_str()) {
        (JobKind::Analyzer, "quick") => vec![std::env::var("USERPROFILE").map_err(|_| AppError::NotFound("user profile".into()))?],
        (_, _) if req.roots.is_empty() => vec![format!("{sysdrive}\\")],
        _ => req.roots.clone(),
    };
    let roots = validate_roots(&roots_in, &req.consent_drives, &drives)?;
    let opts = walk_options(app, &settings, &roots, &drives);
    let target = roots.join("; ");
    let job = Job::new(req.kind, &scan_type, &target, roots.clone(), source);
    // A real estimate for progress: used space of whole drives being scanned.
    let est: u64 = roots
        .iter()
        .filter(|r| r.len() == 3)
        .filter_map(|r| drives.iter().find(|d| d.letter.eq_ignore_ascii_case(&r[..2])))
        .map(|d| d.used)
        .sum();
    job.estimate_bytes.store(est, Ordering::Relaxed);
    let safety = safety::SafetyCtx::load(&app.db, &settings)?;
    match req.kind {
        JobKind::Analyzer => {
            let with_alloc = req.with_allocated;
            spawn_job(Arc::clone(app), job, move |app, job| {
                let tree = analyzer::run(job, &job.roots, &opts, with_alloc);
                let sid = job.session_id.load(Ordering::Relaxed);
                if sid > 0 && !job.cancelled() {
                    let _ = history::save_analyzer(&app.db, sid, &tree);
                }
                Ok(JobResult::Analyzer(Arc::new(tree)))
            })
        }
        JobKind::Large | JobKind::Old => {
            let min_size = match req.kind {
                JobKind::Large => req.min_size.unwrap_or(settings.min_large_file_mb << 20).max(1 << 20),
                _ => req.min_size.unwrap_or(0),
            };
            let older = match req.kind {
                JobKind::Old => {
                    let days = req.older_than_days.unwrap_or(settings.default_old_file_days).clamp(1, 36_500);
                    Some((req.time_basis.unwrap_or(finders::TimeBasis::Modified), crate::utils::time::now_ms() - days as i64 * 86_400_000))
                }
                _ => None,
            };
            let limit = req.limit.unwrap_or(10_000).clamp(10, 100_000);
            spawn_job(Arc::clone(app), job, move |_app, job| {
                let f = finders::FileFilter { min_size, older_than: older, limit };
                Ok(JobResult::Files(Arc::new(finders::find_files(job, &job.roots, &opts, &safety, &f))))
            })
        }
        JobKind::Empty => spawn_job(Arc::clone(app), job, move |_app, job| Ok(JobResult::Empty(Arc::new(finders::find_empty(job, &job.roots, &opts, &safety))))),
        JobKind::Duplicates => {
            let o = finders::DupOptions {
                min_size: req.min_size.unwrap_or(settings.duplicate_min_size_kb << 10).max(1),
                partial_bytes: (settings.duplicate_partial_kb << 10).clamp(4096, 16 << 20),
                verify_bytes: settings.duplicate_verify_bytes,
                threads: opts.threads,
            };
            spawn_job(Arc::clone(app), job, move |app, job| {
                let g = finders::find_duplicates(job, &job.roots, &opts, &safety, &o);
                let sid = job.session_id.load(Ordering::Relaxed);
                if sid > 0 && !job.cancelled() {
                    let _ = history::save_duplicates(&app.db, sid, &g);
                }
                Ok(JobResult::Duplicates(Arc::new(g)))
            })
        }
        JobKind::Cleaner => unreachable!(),
    }
}

// ---------------------------------------------------------------------------------------
// Exclusions & configuration snapshot (Restore Settings / import / export)
// ---------------------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ExclusionRow {
    #[serde(default)]
    pub id: i64,
    /// file | folder | drive
    pub kind: String,
    pub value: String,
    #[serde(default)]
    pub note: Option<String>,
    #[serde(default)]
    pub created_at: i64,
}

pub fn list_exclusions(db: &Db) -> AppResult<Vec<ExclusionRow>> {
    db.with(|c| {
        let mut st = c.prepare_cached("SELECT id,kind,value,note,created_at FROM storage_exclusions ORDER BY kind, value")?;
        let r = st
            .query_map([], |r| Ok(ExclusionRow { id: r.get(0)?, kind: r.get(1)?, value: r.get(2)?, note: r.get(3)?, created_at: r.get(4)? }))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(r)
    })
}

fn clean_exclusion(kind: &str, value: &str) -> AppResult<String> {
    match kind {
        "drive" => {
            let v = value.trim().trim_end_matches(['\\', ':']).to_uppercase();
            if v.len() != 1 || !v.chars().all(|c| c.is_ascii_uppercase()) {
                return Err(AppError::invalid("drive must be a letter such as D"));
            }
            Ok(format!("{v}:"))
        }
        "file" | "folder" => {
            let v = value.trim();
            if v.len() == 3 && v.ends_with(":\\") && kind == "folder" {
                return Err(AppError::invalid("exclude a whole drive with the drive option"));
            }
            safety::check_syntax(v)
        }
        _ => Err(AppError::invalid("kind must be file, folder or drive")),
    }
}

pub fn add_exclusion(db: &Db, kind: &str, value: &str, note: Option<&str>) -> AppResult<ExclusionRow> {
    let v = clean_exclusion(kind, value)?;
    let note = note.map(|n| n.chars().take(200).collect::<String>());
    let now = crate::utils::time::now_ms();
    db.with(|c| {
        let count: i64 = c.query_row("SELECT COUNT(*) FROM storage_exclusions", [], |r| r.get(0))?;
        if count >= 5000 {
            return Err(AppError::invalid("too many exclusions"));
        }
        c.execute("INSERT OR IGNORE INTO storage_exclusions(kind,value,note,created_at) VALUES(?1,?2,?3,?4)", rusqlite::params![kind, v, note, now])?;
        let row = c.query_row("SELECT id,kind,value,note,created_at FROM storage_exclusions WHERE kind=?1 AND value=?2", rusqlite::params![kind, v], |r| {
            Ok(ExclusionRow { id: r.get(0)?, kind: r.get(1)?, value: r.get(2)?, note: r.get(3)?, created_at: r.get(4)? })
        })?;
        Ok(row)
    })
}

pub fn remove_exclusion(db: &Db, id: i64) -> AppResult<()> {
    db.with(|c| {
        c.execute("DELETE FROM storage_exclusions WHERE id=?1", [id])?;
        Ok(())
    })
}

pub fn replace_exclusions(db: &Db, rows: &[ExclusionRow]) -> AppResult<()> {
    let cleaned: Vec<(String, String, Option<String>)> = rows.iter().map(|r| clean_exclusion(&r.kind, &r.value).map(|v| (r.kind.clone(), v, r.note.clone()))).collect::<AppResult<_>>()?;
    let now = crate::utils::time::now_ms();
    db.tx(|tx| {
        tx.execute("DELETE FROM storage_exclusions", [])?;
        for (k, v, n) in &cleaned {
            tx.execute("INSERT OR IGNORE INTO storage_exclusions(kind,value,note,created_at) VALUES(?1,?2,?3,?4)", rusqlite::params![k, v, n, now])?;
        }
        Ok(())
    })
}

pub const CONFIG_FORMAT: &str = "wincore-storage-config/1";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StorageConfig {
    pub format: String,
    pub settings: StorageSettings,
    #[serde(default)]
    pub exclusions: Vec<ExclusionRow>,
    #[serde(default)]
    pub schedules: Vec<automation::Schedule>,
}

pub fn config_snapshot(db: &Db) -> AppResult<StorageConfig> {
    let mut schedules = automation::list(db)?;
    for s in &mut schedules {
        s.last_run_at = None;
        s.last_result = None;
        s.next_run_at = None;
        s.running = false;
    }
    let mut exclusions = list_exclusions(db)?;
    for e in &mut exclusions {
        e.id = 0;
        e.created_at = 0;
    }
    Ok(StorageConfig { format: CONFIG_FORMAT.into(), settings: load_settings(db)?, exclusions, schedules })
}

/// Validates everything first, then applies.
pub fn apply_config(db: &Db, c: &StorageConfig) -> AppResult<()> {
    if c.format != CONFIG_FORMAT {
        return Err(AppError::invalid("not a WinCore storage configuration file"));
    }
    c.settings.validate()?;
    for s in &c.schedules {
        s.config.validate()?;
    }
    for e in &c.exclusions {
        clean_exclusion(&e.kind, &e.value)?;
    }
    if c.schedules.len() > 20 {
        return Err(AppError::invalid("too many schedules"));
    }
    save_settings(db, &c.settings)?;
    replace_exclusions(db, &c.exclusions)?;
    automation::replace_all(db, &c.schedules)?;
    Ok(())
}
