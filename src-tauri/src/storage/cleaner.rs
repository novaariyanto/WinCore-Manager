//! Smart Cleaner and the shared file-action engine (recycle / quarantine / delete) used by
//! the Large, Old, Duplicate and Empty Folder finders.
//!
//! Security properties:
//! * The UI never sends paths to delete. It sends a scan job id and item ids; the backend
//!   acts only on items its own scan found, inside the scanned roots.
//! * Every item is re-validated by `safety::SafetyCtx` immediately before the action and the
//!   action is performed on the validated handle.
//! * Directories are never deleted recursively; only empty folders are removed.
//! * Windows-managed areas (component store, Delivery Optimization, Recycle Bin) are cleaned
//!   only through the official Windows mechanisms.

use super::fsx::{self, Access};
use super::safety::{Expect, Level, SafetyCtx};
use super::walker::{self, Visitor};
use super::{history, quarantine, Job, JobKind, JobResult, StorageSettings};
use crate::error::{AppError, AppResult};
use crate::logging::{self, Activity, Risk as LogRisk};
use crate::state::AppState;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap};
use std::sync::atomic::Ordering;
use std::sync::Arc;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Risk {
    Safe,
    Review,
    High,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Method {
    Files,
    RecycleBin,
    /// Windows component / Delivery Optimization cleanup through the Windows tools.
    Official,
    /// A package manager's own cache command, with file deletion as fallback.
    Tool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Rule {
    pub id: String,
    pub group: String,
    pub name: String,
    pub description: String,
    pub risk: Risk,
    pub method: Method,
    pub roots: Vec<String>,
    /// Lower-case file name patterns (`*` wildcard); empty = all files.
    pub patterns: Vec<String>,
    pub recursive: bool,
    pub min_age_hours: u64,
    pub default_selected: bool,
    pub requires_admin: bool,
    pub can_quarantine: bool,
    pub warning: Option<String>,
    /// Executable names whose running instance locks these files.
    pub processes: Vec<String>,
    #[serde(skip)]
    pub tool: Option<(Vec<&'static str>, Vec<&'static str>)>,
}

fn env(v: &str) -> Option<String> {
    std::env::var(v).ok().filter(|s| !s.is_empty()).map(|s| s.trim_end_matches('\\').to_string())
}

fn exists_dir(p: &str) -> bool {
    fsx::attributes(p).map(|a| a & fsx::ATTR_DIRECTORY != 0).unwrap_or(false)
}

fn files_rule(id: &str, group: &str, name: &str, desc: &str, risk: Risk, roots: Vec<String>) -> Rule {
    Rule {
        id: id.into(),
        group: group.into(),
        name: name.into(),
        description: desc.into(),
        risk,
        method: Method::Files,
        roots,
        patterns: Vec::new(),
        recursive: true,
        min_age_hours: 0,
        default_selected: risk == Risk::Safe,
        requires_admin: false,
        can_quarantine: true,
        warning: None,
        processes: Vec::new(),
        tool: None,
    }
}

const CHROMIUM_CACHE_DIRS: &[&str] = &[r"Cache\Cache_Data", "Code Cache", "GPUCache", "DawnCache", "DawnWebGPUCache", "DawnGraphiteCache"];
const CHROMIUM_ROOT_CACHES: &[&str] = &["ShaderCache", "GrShaderCache", "GraphiteDawnCache"];
const ELECTRON_CACHE_DIRS: &[&str] = &["Cache", "Code Cache", "GPUCache", "DawnCache", "DawnWebGPUCache"];

fn chromium_roots(user_data: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut profiles = Vec::new();
    let _ = fsx::list_dir(user_data, |e| {
        if e.is_dir() && !e.is_reparse() && (e.name == "Default" || e.name.starts_with("Profile ") || e.name == "Guest Profile") {
            profiles.push(fsx::join(user_data, &e.name));
        }
    });
    for p in profiles {
        for c in CHROMIUM_CACHE_DIRS {
            let d = fsx::join(&p, c);
            if exists_dir(&d) {
                out.push(d);
            }
        }
    }
    for c in CHROMIUM_ROOT_CACHES {
        let d = fsx::join(user_data, c);
        if exists_dir(&d) {
            out.push(d);
        }
    }
    out
}

/// All cleaning rules applicable to this machine (detected = at least one root exists).
pub fn rules(settings: &StorageSettings) -> Vec<Rule> {
    let local = env("LOCALAPPDATA").unwrap_or_default();
    let roaming = env("APPDATA").unwrap_or_default();
    let sysroot = env("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
    let pdata = env("ProgramData").unwrap_or_else(|| r"C:\ProgramData".into());
    let profile = env("USERPROFILE").unwrap_or_default();
    let sysdrive = env("SystemDrive").unwrap_or_else(|| "C:".into());
    let mut v = Vec::new();

    // --- Windows temporary files
    let mut temps: Vec<String> = ["TEMP", "TMP"].iter().filter_map(|x| env(x)).collect();
    temps.sort();
    temps.dedup();
    let mut r = files_rule("user_temp", "windows_temp", "User temporary files", "Files in your %TEMP% folder older than 24 hours.", Risk::Safe, temps);
    r.min_age_hours = 24;
    v.push(r);
    let mut r = files_rule("windows_temp", "windows_temp", "Windows temporary files", "Files in %SystemRoot%\\Temp older than 24 hours.", Risk::Safe, vec![format!(r"{sysroot}\Temp")]);
    r.min_age_hours = 24;
    r.requires_admin = true;
    v.push(r);
    let mut r = files_rule(
        "installer_leftovers",
        "windows_temp",
        "Driver installer leftovers",
        "Extracted driver installation packages (C:\\NVIDIA\\DisplayDriver, C:\\AMD) that installers leave behind.",
        Risk::Review,
        vec![format!(r"{sysdrive}\NVIDIA\DisplayDriver"), format!(r"{sysdrive}\AMD")],
    );
    r.min_age_hours = 24 * 7;
    v.push(r);

    // --- Windows system cache
    let mut r = files_rule(
        "thumbnail_cache",
        "system_cache",
        "Thumbnail cache",
        "Explorer thumbnail databases; Windows rebuilds them on demand.",
        Risk::Safe,
        vec![format!(r"{local}\Microsoft\Windows\Explorer")],
    );
    r.patterns = vec!["thumbcache_*.db".into()];
    r.recursive = false;
    r.processes = vec!["explorer.exe".into()];
    r.warning = Some("Files in use by Explorer are skipped.".into());
    v.push(r);
    let mut r = files_rule(
        "error_reports",
        "system_cache",
        "Windows error reports",
        "Queued and archived Windows Error Reporting files.",
        Risk::Safe,
        vec![
            format!(r"{local}\Microsoft\Windows\WER\ReportArchive"),
            format!(r"{local}\Microsoft\Windows\WER\ReportQueue"),
            format!(r"{pdata}\Microsoft\Windows\WER\ReportArchive"),
            format!(r"{pdata}\Microsoft\Windows\WER\ReportQueue"),
        ],
    );
    r.requires_admin = true;
    v.push(r);
    let mut r = files_rule(
        "crash_dumps",
        "system_cache",
        "Old crash dumps",
        "Application crash dumps and Windows minidumps older than 7 days. Developers / support may need them to diagnose crashes.",
        Risk::Review,
        vec![format!(r"{local}\CrashDumps"), format!(r"{sysroot}\Minidump")],
    );
    r.min_age_hours = 24 * 7;
    r.requires_admin = true;
    r.default_selected = false;
    v.push(r);
    v.push(Rule {
        id: "delivery_optimization".into(),
        group: "system_cache".into(),
        name: "Delivery Optimization cache".into(),
        description: "Windows Update peer-to-peer cache, cleared with Delete-DeliveryOptimizationCache (official).".into(),
        risk: Risk::Safe,
        method: Method::Official,
        roots: vec![format!(r"{sysroot}\ServiceProfiles\NetworkService\AppData\Local\Microsoft\Windows\DeliveryOptimization\Cache")],
        patterns: Vec::new(),
        recursive: true,
        min_age_hours: 0,
        default_selected: false,
        requires_admin: true,
        can_quarantine: false,
        warning: Some("Requires administrator. Cannot be quarantined or restored.".into()),
        processes: Vec::new(),
        tool: None,
    });
    v.push(Rule {
        id: "windows_update_cleanup".into(),
        group: "system_cache".into(),
        name: "Windows Update cleanup".into(),
        description: "Superseded component versions removed by DISM /StartComponentCleanup (official). Windows decides what is removable; the size is measured afterwards.".into(),
        risk: Risk::Review,
        method: Method::Official,
        roots: Vec::new(),
        patterns: Vec::new(),
        recursive: false,
        min_age_hours: 0,
        default_selected: false,
        requires_admin: true,
        can_quarantine: false,
        warning: Some("Requires administrator, can take a long time, and removes the ability to uninstall superseded updates. Cannot be restored.".into()),
        processes: Vec::new(),
        tool: None,
    });

    // --- Browsers (cache only: never cookies, passwords, history, sessions, bookmarks, autofill)
    let chromium: [(&str, &str, String, &str); 7] = [
        ("browser_chrome", "Google Chrome", format!(r"{local}\Google\Chrome\User Data"), "chrome.exe"),
        ("browser_edge", "Microsoft Edge", format!(r"{local}\Microsoft\Edge\User Data"), "msedge.exe"),
        ("browser_brave", "Brave", format!(r"{local}\BraveSoftware\Brave-Browser\User Data"), "brave.exe"),
        ("browser_vivaldi", "Vivaldi", format!(r"{local}\Vivaldi\User Data"), "vivaldi.exe"),
        ("browser_chromium", "Chromium", format!(r"{local}\Chromium\User Data"), "chrome.exe"),
        ("browser_opera", "Opera", format!(r"{local}\Opera Software\Opera Stable"), "opera.exe"),
        ("browser_opera_gx", "Opera GX", format!(r"{local}\Opera Software\Opera GX Stable"), "opera.exe"),
    ];
    for (id, name, ud, proc_) in chromium {
        let roots = if id.starts_with("browser_opera") {
            ["Cache", r"Cache\Cache_Data", "Code Cache", "GPUCache"].iter().map(|c| fsx::join(&ud, c)).filter(|d| exists_dir(d)).collect()
        } else {
            chromium_roots(&ud)
        };
        if roots.is_empty() {
            continue;
        }
        let mut r = files_rule(id, "browser", &format!("{name} cache"), "Browser cache only. Cookies, passwords, sessions, history, bookmarks and autofill are not touched.", Risk::Safe, roots);
        r.processes = vec![proc_.into()];
        v.push(r);
    }
    let ff = format!(r"{local}\Mozilla\Firefox\Profiles");
    let mut ff_roots = Vec::new();
    let _ = fsx::list_dir(&ff, |e| {
        if e.is_dir() && !e.is_reparse() {
            for c in ["cache2", "startupCache", "thumbnails"] {
                let d = fsx::join(&fsx::join(&ff, &e.name), c);
                if exists_dir(&d) {
                    ff_roots.push(d);
                }
            }
        }
    });
    if !ff_roots.is_empty() {
        let mut r = files_rule("browser_firefox", "browser", "Mozilla Firefox cache", "Browser cache only (cache2, startupCache, thumbnails). Profile data is not touched.", Risk::Safe, ff_roots);
        r.processes = vec!["firefox.exe".into()];
        v.push(r);
    }

    // --- Application caches (validated locations only)
    let electron = |dir: &str| -> Vec<String> { ELECTRON_CACHE_DIRS.iter().map(|c| fsx::join(dir, c)).filter(|d| exists_dir(d)).collect() };
    let apps: Vec<(&str, &str, Vec<String>, Vec<&str>, Risk)> = vec![
        ("app_teams", "Microsoft Teams (classic) cache", electron(&format!(r"{roaming}\Microsoft\Teams")), vec!["teams.exe"], Risk::Safe),
        ("app_discord", "Discord cache", electron(&format!(r"{roaming}\discord")), vec!["discord.exe"], Risk::Safe),
        ("app_slack", "Slack cache", electron(&format!(r"{roaming}\Slack")), vec!["slack.exe"], Risk::Safe),
        (
            "app_vscode",
            "Visual Studio Code cache",
            {
                let mut v = electron(&format!(r"{roaming}\Code"));
                for c in ["CachedData", "CachedExtensionVSIXs"] {
                    let d = format!(r"{roaming}\Code\{c}");
                    if exists_dir(&d) {
                        v.push(d);
                    }
                }
                v
            },
            vec!["code.exe"],
            Risk::Safe,
        ),
        ("app_spotify", "Spotify streaming cache", vec![format!(r"{local}\Spotify\Data")].into_iter().filter(|d| exists_dir(d)).collect(), vec!["spotify.exe"], Risk::Safe),
        (
            "app_adobe",
            "Adobe media cache",
            vec![format!(r"{roaming}\Adobe\Common\Media Cache Files"), format!(r"{roaming}\Adobe\Common\Media Cache")].into_iter().filter(|d| exists_dir(d)).collect(),
            vec!["premiere pro.exe", "afterfx.exe", "adobe media encoder.exe"],
            Risk::Review,
        ),
    ];
    for (id, name, roots, procs, risk) in apps {
        if roots.is_empty() {
            continue;
        }
        let mut r = files_rule(id, "applications", name, "Cache folders of a recognized application. Databases and settings are not touched.", risk, roots);
        r.processes = procs.into_iter().map(String::from).collect();
        v.push(r);
    }

    // --- Recycle Bin (never pre-selected)
    v.push(Rule {
        id: "recycle_bin".into(),
        group: "recycle_bin".into(),
        name: "Recycle Bin".into(),
        description: "Emptied through the Windows Shell. Deleted items cannot be recovered afterwards.".into(),
        risk: Risk::Review,
        method: Method::RecycleBin,
        roots: Vec::new(),
        patterns: Vec::new(),
        recursive: false,
        min_age_hours: 0,
        default_selected: false,
        requires_admin: false,
        can_quarantine: false,
        warning: Some("Emptying the Recycle Bin deletes its items permanently.".into()),
        processes: Vec::new(),
        tool: None,
    });

    // --- Old logs
    let log_days = settings.default_old_file_days.clamp(7, 90) as u64;
    let mut r = files_rule(
        "old_logs",
        "logs",
        "Old log files",
        "Log files in known log folders older than the retention period. Active (recent or locked) logs are skipped.",
        Risk::Review,
        vec![format!(r"{sysroot}\Logs\CBS"), format!(r"{roaming}\Code\logs"), format!(r"{local}\Microsoft\Windows\WebCache\logs")],
    );
    r.patterns = vec!["*.log".into(), "*.log.*".into(), "*.etl".into(), "*.old".into(), "cbspersist_*.cab".into(), "cbspersist_*.log".into()];
    r.min_age_hours = log_days * 24;
    r.requires_admin = true;
    r.default_selected = false;
    v.push(r);

    // --- Development caches (opt-in)
    let dev: Vec<(&str, &str, String, Vec<&'static str>, Vec<&'static str>)> = vec![
        ("dev_npm", "npm cache", format!(r"{local}\npm-cache"), vec!["npm.cmd"], vec!["cache", "clean", "--force"]),
        ("dev_yarn", "Yarn cache", format!(r"{local}\Yarn\Cache"), vec!["yarn.cmd"], vec!["cache", "clean"]),
        ("dev_pip", "pip cache", format!(r"{local}\pip\cache"), vec!["pip.exe", "pip3.exe"], vec!["cache", "purge"]),
        ("dev_composer", "Composer cache", format!(r"{local}\Composer"), vec!["composer.bat"], vec!["clear-cache"]),
        ("dev_nuget", "NuGet HTTP cache", format!(r"{local}\NuGet\v3-cache"), vec!["dotnet.exe"], vec!["nuget", "locals", "http-cache", "--clear"]),
        ("dev_cargo", "Cargo registry download cache", format!(r"{profile}\.cargo\registry\cache"), vec![], vec![]),
    ];
    for (id, name, root, exes, args) in dev {
        if !exists_dir(&root) {
            continue;
        }
        let mut r = files_rule(id, "development", name, "Package download cache. Source code, node_modules, vendor and project files are never touched.", Risk::Review, vec![root]);
        r.default_selected = false;
        r.warning = Some("Removed packages are downloaded again the next time a project needs them.".into());
        if id == "dev_cargo" {
            r.patterns = vec!["*.crate".into()];
        } else {
            r.method = Method::Tool;
            r.can_quarantine = false;
            r.tool = Some((exes, args));
        }
        v.push(r);
    }
    v
}

fn matches_pattern(name: &str, pat: &str) -> bool {
    // Minimal glob: '*' matches any run of characters.
    let parts: Vec<&str> = pat.split('*').collect();
    if parts.len() == 1 {
        return name == pat;
    }
    let mut pos = 0usize;
    for (i, part) in parts.iter().enumerate() {
        if part.is_empty() {
            continue;
        }
        if i == 0 {
            if !name.starts_with(part) {
                return false;
            }
            pos = part.len();
        } else if i == parts.len() - 1 {
            return name.len() >= pos + part.len() && name[pos..].ends_with(part);
        } else {
            match name[pos..].find(part) {
                Some(j) => pos += j + part.len(),
                None => return false,
            }
        }
    }
    true
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CleanItem {
    pub id: u32,
    pub rule: u16,
    pub path: String,
    pub size: u64,
    pub modified: i64,
    pub created: i64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecycleInfo {
    pub drive: String,
    pub items: i64,
    pub bytes: i64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CleanCategory {
    pub rule: Rule,
    pub files: u64,
    pub bytes: u64,
    /// False when Windows decides the amount (official tools) or access was denied.
    pub size_known: bool,
    pub denied: u64,
    pub note: Option<String>,
    pub running: Vec<String>,
    pub tool_available: Option<bool>,
}

pub struct CleanScan {
    pub categories: Vec<CleanCategory>,
    pub items: Vec<CleanItem>,
    pub recycle: Vec<RecycleInfo>,
    pub created_at: i64,
}

struct RuleVisitor<'a> {
    rule: &'a Rule,
    idx: u16,
    cutoff: i64,
    ex: &'a super::safety::Exclusions,
    items: parking_lot::Mutex<Vec<CleanItem>>,
    denied: std::sync::atomic::AtomicU64,
}

impl Visitor for RuleVisitor<'_> {
    type Ctx = ();
    fn visit(&self, job: &Job, path: &str, _: &(), entries: Vec<fsx::DirEntry>) -> Vec<(String, ())> {
        let mut out = Vec::new();
        let mut found = Vec::new();
        for e in &entries {
            if e.is_dir() {
                if self.rule.recursive {
                    if let Some(p) = walker::descend(job, self.ex, path, e) {
                        out.push((p, ()));
                    }
                }
                continue;
            }
            job.files.fetch_add(1, Ordering::Relaxed);
            if e.is_reparse() || e.is_cloud() || e.attrs & fsx::ATTR_SYSTEM != 0 {
                continue;
            }
            if self.cutoff > 0 && e.modified > self.cutoff {
                continue;
            }
            if !self.rule.patterns.is_empty() {
                let lname = e.name.to_lowercase();
                if !self.rule.patterns.iter().any(|p| matches_pattern(&lname, p)) {
                    continue;
                }
            }
            job.bytes.fetch_add(e.size, Ordering::Relaxed);
            found.push(CleanItem { id: 0, rule: self.idx, path: fsx::join(path, &e.name), size: e.size, modified: e.modified, created: e.created });
        }
        if !found.is_empty() {
            self.items.lock().extend(found);
        }
        out
    }
    fn failed(&self, _: &str, _: &(), denied: bool) {
        if denied {
            self.denied.fetch_add(1, Ordering::Relaxed);
        }
    }
}

pub fn find_on_path(names: &[&str]) -> Option<std::path::PathBuf> {
    let path = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path) {
        for n in names {
            let p = dir.join(n);
            if p.is_file() {
                return Some(p);
            }
        }
    }
    None
}

pub fn recycle_bins(drives: &[super::drives::Drive]) -> Vec<RecycleInfo> {
    use windows::Win32::UI::Shell::{SHQueryRecycleBinW, SHQUERYRBINFO};
    let mut out = Vec::new();
    for d in drives.iter().filter(|d| d.ready && d.drive_type == "fixed") {
        let w = crate::utils::win::to_wide(&d.root);
        let mut info = SHQUERYRBINFO { cbSize: std::mem::size_of::<SHQUERYRBINFO>() as u32, ..Default::default() };
        if unsafe { SHQueryRecycleBinW(windows::core::PCWSTR(w.as_ptr()), &mut info) }.is_ok() {
            out.push(RecycleInfo { drive: d.letter.clone(), items: info.i64NumItems, bytes: info.i64Size });
        }
    }
    out
}

/// Scans the selected rules (all detected rules when `only` is empty).
pub fn scan(app: &Arc<AppState>, job: &Job, settings: &StorageSettings, only: &[String], opts: &walker::WalkOptions) -> AppResult<CleanScan> {
    let all = rules(settings);
    let running: Vec<String> = app.engine.lock().list.iter().map(|p| p.name.to_lowercase()).collect();
    let drives = super::drives::list();
    let mut cats = Vec::new();
    let mut items: Vec<CleanItem> = Vec::new();
    let now = crate::utils::time::now_ms();
    let mut recycle = Vec::new();
    let selected: Vec<&Rule> = all.iter().filter(|r| only.is_empty() || only.contains(&r.id)).collect();
    job.set_phase("scanning_categories", selected.len() as u64);
    for (i, rule) in selected.into_iter().enumerate() {
        if !job.checkpoint() {
            break;
        }
        *job.current.lock() = rule.name.clone();
        let run: Vec<String> = rule.processes.iter().filter(|p| running.contains(p)).cloned().collect();
        let mut cat = CleanCategory { rule: rule.clone(), files: 0, bytes: 0, size_known: true, denied: 0, note: None, running: run, tool_available: None };
        match rule.method {
            Method::Files | Method::Tool => {
                let roots: Vec<String> = rule.roots.iter().filter(|r| exists_dir(r)).cloned().collect();
                let cutoff = if rule.min_age_hours > 0 { now - rule.min_age_hours as i64 * 3_600_000 } else { 0 };
                let v = RuleVisitor { rule, idx: i as u16, cutoff, ex: &opts.exclusions, items: parking_lot::Mutex::new(Vec::new()), denied: Default::default() };
                walker::walk(job, roots.into_iter().map(|r| (r, ())).collect(), opts, &v);
                let mut found = v.items.into_inner();
                cat.files = found.len() as u64;
                cat.bytes = found.iter().map(|x| x.size).sum();
                cat.denied = v.denied.load(Ordering::Relaxed);
                if cat.denied > 0 {
                    cat.size_known = false;
                    cat.note = Some(if crate::utils::win::is_elevated() {
                        "Some folders could not be read.".into()
                    } else {
                        "Some folders require administrator rights to read; restart WinCore Manager as administrator to include them.".into()
                    });
                }
                if rule.method == Method::Tool {
                    cat.tool_available = Some(rule.tool.as_ref().map(|(n, _)| find_on_path(n).is_some()).unwrap_or(false));
                }
                for it in found.iter_mut() {
                    it.rule = cats.len() as u16;
                }
                items.extend(found);
            }
            Method::RecycleBin => {
                recycle = recycle_bins(&drives);
                cat.files = recycle.iter().map(|r| r.items.max(0) as u64).sum();
                cat.bytes = recycle.iter().map(|r| r.bytes.max(0) as u64).sum();
            }
            Method::Official => {
                cat.size_known = false;
                if rule.id == "delivery_optimization" {
                    let mut total = 0u64;
                    let mut ok = false;
                    for r in &rule.roots {
                        let j = Job::new(JobKind::Cleaner, "measure", r, vec![], "manual");
                        let v = RuleVisitor { rule, idx: 0, cutoff: 0, ex: &opts.exclusions, items: parking_lot::Mutex::new(Vec::new()), denied: Default::default() };
                        if exists_dir(r) {
                            walker::walk(&j, vec![(r.clone(), ())], opts, &v);
                            ok = v.denied.load(Ordering::Relaxed) == 0;
                            total += v.items.into_inner().iter().map(|x| x.size).sum::<u64>();
                        }
                    }
                    if ok {
                        cat.bytes = total;
                        cat.size_known = true;
                    } else {
                        cat.note = Some("Size cannot be read without administrator rights; the freed space is measured after cleaning.".into());
                    }
                } else {
                    cat.note = Some("Windows determines what can be removed; the freed space is measured after cleaning.".into());
                }
            }
        }
        cats.push(cat);
        job.phase_done.fetch_add(1, Ordering::Relaxed);
    }
    for (i, it) in items.iter_mut().enumerate() {
        it.id = i as u32;
    }
    Ok(CleanScan { categories: cats, items, recycle, created_at: now })
}

// ---------------------------------------------------------------------------------------
// Execution
// ---------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ActionMode {
    Delete,
    Recycle,
    Quarantine,
}

impl ActionMode {
    fn as_str(self) -> &'static str {
        match self {
            ActionMode::Delete => "delete",
            ActionMode::Recycle => "recycle",
            ActionMode::Quarantine => "quarantine",
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CleanRequest {
    pub job_id: String,
    pub rule_ids: Vec<String>,
    #[serde(default)]
    pub excluded_items: Vec<u32>,
    pub mode: ActionMode,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CleanReport {
    pub record: history::CleanRecord,
    pub items: Vec<history::CleanItemRow>,
    pub notes: Vec<String>,
    pub elevation_used: bool,
}

#[derive(Default)]
struct Tally {
    rec: history::CleanRecord,
    rows: Vec<history::CleanItemRow>,
    notes: Vec<String>,
    elevated: bool,
}

impl Tally {
    /// One row standing for `files` files cleaned by a Windows / tool mechanism.
    fn add_summary(&mut self, label: &str, files: u64, bytes: u64, cat: &str, action: &str, r: &AppResult<()>) {
        self.rec.files_selected += files.max(1);
        let (result, msg) = match r {
            Ok(()) => {
                self.rec.files_cleaned += files;
                self.rec.files_deleted += files;
                self.rec.bytes_cleaned += bytes;
                ("cleaned", None)
            }
            Err(e) => {
                self.rec.files_failed += files.max(1);
                ("failed", Some(e.to_string()))
            }
        };
        self.rows.push(history::CleanItemRow { path: label.into(), size: bytes, category: cat.into(), action: action.into(), result: result.into(), message: msg });
    }

    fn add(&mut self, path: &str, size: u64, cat: &str, action: &str, r: &AppResult<()>) {
        let (result, msg) = match r {
            Ok(()) => {
                self.rec.files_cleaned += 1;
                self.rec.bytes_cleaned += size;
                match action {
                    "delete" => self.rec.files_deleted += 1,
                    "recycle" => self.rec.files_recycled += 1,
                    "quarantine" => self.rec.files_quarantined += 1,
                    _ => {}
                }
                ("cleaned", None)
            }
            Err(AppError::NotFound(_)) => {
                self.rec.files_skipped += 1;
                ("skipped", Some("already removed".to_string()))
            }
            Err(e @ (AppError::Conflict(_) | AppError::Protected(_) | AppError::ConfirmationRequired(_))) => {
                self.rec.files_skipped += 1;
                ("skipped", Some(e.to_string()))
            }
            Err(e) => {
                self.rec.files_failed += 1;
                ("failed", Some(e.to_string()))
            }
        };
        if self.rows.len() < 20_000 {
            self.rows.push(history::CleanItemRow { path: path.into(), size, category: cat.into(), action: action.into(), result: result.into(), message: msg });
        }
    }
}

/// Recycle via the Windows Shell. Refused on drives without a Recycle Bin (removable /
/// network), where the shell would delete permanently. If a file is too large for the Recycle
/// Bin, Windows itself asks the user before deleting it permanently.
pub fn recycle_path(path: &str) -> AppResult<()> {
    use windows::Win32::UI::Shell::{SHFileOperationW, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_NO_CONNECTED_ELEMENTS, FOF_SILENT, FOF_WANTNUKEWARNING, FO_DELETE, SHFILEOPSTRUCTW};
    if path.len() >= 260 {
        return Err(AppError::Unsupported("path too long for the Recycle Bin; use quarantine instead".into()));
    }
    let root = format!("{}\\", &path[..2]);
    let wr = crate::utils::win::to_wide(&root);
    let dt = unsafe { windows::Win32::Storage::FileSystem::GetDriveTypeW(windows::core::PCWSTR(wr.as_ptr())) };
    if dt != 3 {
        return Err(AppError::Unsupported("this drive has no Recycle Bin; use quarantine or permanent delete".into()));
    }
    let mut w: Vec<u16> = path.encode_utf16().collect();
    w.push(0);
    w.push(0);
    let mut op = SHFILEOPSTRUCTW {
        wFunc: FO_DELETE,
        pFrom: windows::core::PCWSTR(w.as_ptr()),
        fFlags: (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_SILENT | FOF_NOERRORUI | FOF_WANTNUKEWARNING | FOF_NO_CONNECTED_ELEMENTS).0 as u16,
        ..Default::default()
    };
    let r = unsafe { SHFileOperationW(&mut op) };
    if r != 0 || op.fAnyOperationsAborted.as_bool() {
        return Err(AppError::Other(format!("Recycle Bin operation failed (code {r:#x})")));
    }
    if fsx::attributes(path).is_some() {
        return Err(AppError::Other("file is still present after the Recycle Bin operation".into()));
    }
    Ok(())
}

fn act(settings: &StorageSettings, safety: &SafetyCtx, db: &crate::database::Db, path: &str, expect: &Expect, scope: &[String], high_risk_ok: bool, mode: ActionMode, cat: &str) -> AppResult<()> {
    match mode {
        ActionMode::Delete => {
            let f = safety.validate_file(path, expect, scope, high_risk_ok, Access::Delete)?;
            f.delete()
        }
        ActionMode::Quarantine => {
            let f = safety.validate_file(path, expect, scope, high_risk_ok, Access::ReadDelete)?;
            quarantine::quarantine_file(db, settings, f, &fsx::display_path(path), cat).map(|_| ())
        }
        ActionMode::Recycle => {
            let f = safety.validate_file(path, expect, scope, high_risk_ok, Access::Query)?;
            drop(f);
            recycle_path(path)
        }
    }
}

fn measure_free(paths: &BTreeSet<String>) -> HashMap<String, u64> {
    paths.iter().filter_map(|d| fsx::free_space(&format!("{d}\\")).map(|f| (d.clone(), f))).collect()
}

fn reclaimed(before: &HashMap<String, u64>, after: &HashMap<String, u64>) -> Option<i64> {
    if before.is_empty() {
        return None;
    }
    Some(before.iter().map(|(d, b)| after.get(d).map(|a| *a as i64 - *b as i64).unwrap_or(0)).sum())
}

fn drive_of(p: &str) -> Option<String> {
    let b = p.as_bytes();
    (b.len() >= 2 && b[1] == b':').then(|| p[..2].to_uppercase())
}

/// Removes folders emptied by the cleaning (deepest first), strictly inside `roots`.
fn prune_empty_dirs(safety: &SafetyCtx, dirs: BTreeSet<String>, roots: &[String]) {
    let mut v: Vec<String> = dirs.into_iter().collect();
    v.sort_by_key(|d| std::cmp::Reverse(d.matches('\\').count()));
    for d in v {
        let mut cur = d;
        loop {
            let n = crate::utils::normalize_path(&cur);
            let strictly_inside = roots.iter().any(|r| {
                let rn = crate::utils::normalize_path(r);
                let rn = rn.trim_end_matches('\\');
                n.len() > rn.len() && n.starts_with(rn) && n.as_bytes()[rn.len()] == b'\\'
            });
            if !strictly_inside {
                break;
            }
            let ok = safety.validate_dir(&cur, roots).and_then(|p| fsx::remove_empty_dir(&p)).is_ok();
            if !ok {
                break;
            }
            match cur.rsplit_once('\\') {
                Some((p, _)) => cur = p.to_string(),
                None => break,
            }
        }
    }
}

fn run_tool(exe: &std::path::Path, args: &[&str]) -> AppResult<String> {
    use std::os::windows::process::CommandExt;
    let out = std::process::Command::new(exe)
        .args(args)
        .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|e| AppError::Other(format!("cannot run {}: {e}", exe.display())))?;
    let text = String::from_utf8_lossy(&out.stdout).to_string() + &String::from_utf8_lossy(&out.stderr);
    if out.status.success() {
        Ok(text.trim().chars().take(500).collect())
    } else {
        Err(AppError::Other(format!("{} exited with {}: {}", exe.display(), out.status, text.trim().chars().take(300).collect::<String>())))
    }
}

fn measure_dir(root: &str, ex: &super::safety::Exclusions) -> u64 {
    let rule = files_rule("m", "m", "m", "", Risk::Safe, vec![]);
    let j = Job::new(JobKind::Cleaner, "measure", root, vec![], "manual");
    let v = RuleVisitor { rule: &rule, idx: 0, cutoff: 0, ex, items: parking_lot::Mutex::new(Vec::new()), denied: Default::default() };
    let opts = walker::WalkOptions { threads: 1, low_priority: true, exclusions: ex.clone(), throttle: walker::Throttle::none() };
    walker::walk(&j, vec![(root.to_string(), ())], &opts, &v);
    v.items.into_inner().iter().map(|i| i.size).sum()
}

/// Executes a Smart Cleaner request against a finished cleaner scan.
pub fn execute(app: &Arc<AppState>, req: &CleanRequest, source: &str) -> AppResult<CleanReport> {
    let _guard = app.storage.action_lock.try_lock().ok_or_else(|| AppError::Conflict("another cleaning action is running".into()))?;
    let job = app.storage.get(&req.job_id)?;
    if job.kind != JobKind::Cleaner || job.state.load(Ordering::Relaxed) != super::ST_COMPLETED {
        return Err(AppError::invalid("the cleaner scan has not completed"));
    }
    let scan = match job.result.read().as_ref() {
        Some(JobResult::Cleaner(s)) => Arc::clone(s),
        _ => return Err(AppError::invalid("no cleaner scan result")),
    };
    if crate::utils::time::now_ms() - scan.created_at > 2 * 3_600_000 {
        return Err(AppError::Conflict("scan results are older than 2 hours; scan again before cleaning".into()));
    }
    let settings = super::load_settings(&app.db)?;
    let safety = SafetyCtx::load(&app.db, &settings)?;
    let started = std::time::Instant::now();
    let mut t = Tally::default();
    t.rec.started_at = crate::utils::time::now_ms();
    t.rec.scan_type = "cleaner".into();
    t.rec.source = source.into();
    t.rec.files_scanned = job.files.load(Ordering::Relaxed);
    let excluded: std::collections::HashSet<u32> = req.excluded_items.iter().copied().collect();
    let selected: Vec<(usize, &CleanCategory)> = scan.categories.iter().enumerate().filter(|(_, c)| req.rule_ids.contains(&c.rule.id)).collect();
    if selected.is_empty() {
        return Err(AppError::invalid("no category selected"));
    }
    t.rec.categories = selected.iter().map(|(_, c)| c.rule.id.clone()).collect::<Vec<_>>().join(",");
    let mut drives_touched: BTreeSet<String> = BTreeSet::new();
    for (_, c) in &selected {
        for r in &c.rule.roots {
            if let Some(d) = drive_of(r) {
                drives_touched.insert(d);
            }
        }
        if c.rule.method == Method::RecycleBin {
            for rb in &scan.recycle {
                drives_touched.insert(rb.drive.clone());
            }
        }
        if c.rule.method == Method::Official {
            drives_touched.insert(std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into()).to_uppercase());
        }
    }
    let free_before = measure_free(&drives_touched);
    let elevated = crate::utils::win::is_elevated();
    let mut denied: Vec<crate::ipc::StorageFile> = Vec::new();
    let mut denied_roots: BTreeSet<String> = BTreeSet::new();

    for (ci, c) in &selected {
        let rule = &c.rule;
        let mode = if req.mode == ActionMode::Quarantine && !rule.can_quarantine { ActionMode::Delete } else { req.mode };
        if req.mode == ActionMode::Quarantine && !rule.can_quarantine {
            t.notes.push(format!("{}: cannot be quarantined; cleaned with the official / permanent method.", rule.name));
        }
        match rule.method {
            Method::Files | Method::Tool => {
                let tool = if rule.method == Method::Tool { rule.tool.as_ref().and_then(|(n, a)| find_on_path(n).map(|p| (p, a.clone()))) } else { None };
                if let Some((exe, args)) = tool {
                    let before: u64 = rule.roots.iter().map(|r| measure_dir(r, &safety.exclusions)).sum();
                    let r = run_tool(&exe, &args);
                    let after: u64 = rule.roots.iter().map(|r| measure_dir(r, &safety.exclusions)).sum();
                    let label = format!("{} {}", exe.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default(), args.join(" "));
                    match &r {
                        Ok(_) => t.notes.push(format!("{}: ran the official command `{label}`", rule.name)),
                        Err(e) => t.notes.push(format!("{}: `{label}` failed: {e}", rule.name)),
                    }
                    t.rec.bytes_selected += c.bytes;
                    t.add_summary(&format!("{} ({label})", rule.roots.join("; ")), c.files, before.saturating_sub(after), &rule.id, "official", &r.map(|_| ()));
                    continue;
                }
                let mut parents = BTreeSet::new();
                for it in scan.items.iter().filter(|i| i.rule as usize == *ci && !excluded.contains(&i.id)) {
                    if job.cancelled() {
                        break;
                    }
                    t.rec.files_selected += 1;
                    t.rec.bytes_selected += it.size;
                    let e = Expect { size: Some(it.size), modified: Some(it.modified), created: Some(it.created) };
                    let r = act(&settings, &safety, &app.db, &it.path, &e, &rule.roots, true, mode, &rule.id);
                    if matches!(r, Err(AppError::AccessDenied(_))) && rule.requires_admin && !elevated && mode == ActionMode::Delete {
                        denied.push(crate::ipc::StorageFile { path: it.path.clone(), size: it.size, modified: it.modified, created: it.created });
                        for root in &rule.roots {
                            denied_roots.insert(root.clone());
                        }
                        continue;
                    }
                    if r.is_ok() {
                        if let Some((p, _)) = it.path.rsplit_once('\\') {
                            parents.insert(p.to_string());
                        }
                    }
                    t.add(&it.path, it.size, &rule.id, mode.as_str(), &r);
                }
                if mode == ActionMode::Delete {
                    prune_empty_dirs(&safety, parents, &rule.roots);
                }
            }
            Method::RecycleBin => {
                use windows::Win32::UI::Shell::{SHEmptyRecycleBinW, SHERB_NOCONFIRMATION, SHERB_NOPROGRESSUI, SHERB_NOSOUND};
                for rb in &scan.recycle {
                    if rb.items <= 0 {
                        continue;
                    }
                    t.rec.bytes_selected += rb.bytes.max(0) as u64;
                    let w = crate::utils::win::to_wide(&format!("{}\\", rb.drive));
                    let r: AppResult<()> = unsafe { SHEmptyRecycleBinW(None, windows::core::PCWSTR(w.as_ptr()), SHERB_NOCONFIRMATION | SHERB_NOPROGRESSUI | SHERB_NOSOUND) }.map_err(|e| e.into());
                    t.add_summary(&format!("{} Recycle Bin ({} items)", rb.drive, rb.items), rb.items as u64, rb.bytes.max(0) as u64, &rule.id, "delete", &r);
                }
            }
            Method::Official => {
                let kind = match rule.id.as_str() {
                    "delivery_optimization" => crate::ipc::OfficialCleanup::DeliveryOptimization,
                    _ => crate::ipc::OfficialCleanup::ComponentStore,
                };
                let r = crate::security::run_elevated(vec![crate::ipc::PrivilegedOp::StorageOfficialCleanup { kind }]);
                t.elevated |= !elevated;
                let r = match r {
                    Ok(o) => match o.into_iter().next() {
                        Some(o) if o.success => {
                            t.notes.push(format!("{}: {}", rule.name, o.message));
                            Ok(())
                        }
                        Some(o) => Err(AppError::Other(o.message)),
                        None => Err(AppError::Other("no result".into())),
                    },
                    Err(e) => Err(e),
                };
                t.add_summary(&rule.name, 0, 0, &rule.id, "official", &r);
            }
        }
    }

    // Files Windows refused with the user's token: one UAC prompt for all of them, then the
    // elevated helper re-validates each file with the same safety rules.
    if !denied.is_empty() {
        let n = denied.len();
        let bytes: u64 = denied.iter().map(|d| d.size).sum();
        let roots: Vec<String> = denied_roots.into_iter().collect();
        t.elevated = true;
        t.rec.files_selected += n as u64;
        t.rec.bytes_selected += bytes;
        let files = denied.clone();
        match crate::security::run_elevated(vec![crate::ipc::PrivilegedOp::StorageDeleteFiles { files, roots }]) {
            Ok(o) => {
                let msg = o.first().map(|x| x.message.clone()).unwrap_or_default();
                let res = parse_elevated_summary(&msg);
                t.rec.files_cleaned += res.0;
                t.rec.files_deleted += res.0;
                t.rec.bytes_cleaned += res.1;
                t.rec.files_skipped += res.2;
                t.rec.files_failed += (n as u64).saturating_sub(res.0 + res.2);
                t.notes.push(format!("Administrator cleanup: {msg}"));
            }
            Err(e) => {
                t.rec.files_skipped += n as u64;
                t.notes.push(format!("{n} files need administrator rights and were skipped: {e}"));
            }
        }
    }

    let free_after = measure_free(&drives_touched);
    t.rec.reclaimed = reclaimed(&free_before, &free_after);
    finish(app, t, started, "storage_clean", &job.target)
}

/// Summary format produced by `elevated_delete`: "deleted=N bytes=B skipped=S".
fn parse_elevated_summary(msg: &str) -> (u64, u64, u64) {
    let get = |k: &str| msg.split_whitespace().find_map(|p| p.strip_prefix(k).and_then(|v| v.parse::<u64>().ok())).unwrap_or(0);
    (get("deleted="), get("bytes="), get("skipped="))
}

fn finish(app: &Arc<AppState>, mut t: Tally, started: std::time::Instant, action: &str, target: &str) -> AppResult<CleanReport> {
    t.rec.finished_at = crate::utils::time::now_ms();
    t.rec.duration_ms = started.elapsed().as_millis() as u64;
    t.rec.target = target.into();
    t.rec.status = if t.rec.files_selected == 0 {
        "skipped"
    } else if t.rec.files_failed == 0 && t.rec.files_skipped == 0 {
        "success"
    } else if t.rec.files_cleaned > 0 {
        "partial"
    } else {
        "failed"
    }
    .into();
    if t.rec.files_quarantined > 0 || t.rec.files_recycled > 0 {
        t.notes.push("Files moved to the Recycle Bin or to a quarantine on the same drive still occupy space until they are deleted from there.".into());
    }
    t.rec.details = Some(serde_json::json!({ "notes": t.notes }));
    let id = history::record_cleaning(&app.db, &t.rec, &t.rows)?;
    t.rec.id = id;
    let ok: AppResult<()> = if t.rec.status == "failed" { Err(AppError::Other(format!("{} failed", t.rec.files_failed))) } else { Ok(()) };
    logging::record(
        &app.db,
        Activity {
            action,
            target: Some(format!("{} [{}]", t.rec.categories, t.rec.target)),
            executed_by: if t.rec.source == "manual" { "user" } else { "automation" },
            module: "storage",
            new_value: Some(format!(
                "{} cleaned ({} deleted, {} recycled, {} quarantined), {} skipped, {} failed, {} bytes, reclaimed {}",
                t.rec.files_cleaned,
                t.rec.files_deleted,
                t.rec.files_recycled,
                t.rec.files_quarantined,
                t.rec.files_skipped,
                t.rec.files_failed,
                t.rec.bytes_cleaned,
                t.rec.reclaimed.map(|r| r.to_string()).unwrap_or_else(|| "n/a".into())
            )),
            risk: Some(LogRisk::Medium),
            ..Default::default()
        },
        &ok,
    );
    let items = t.rows.into_iter().filter(|r| r.result != "cleaned").take(2000).collect();
    app.emit("wincore://storage-cleaned", serde_json::json!({ "historyId": id }));
    Ok(CleanReport { record: t.rec, items, notes: t.notes, elevation_used: t.elevated })
}

/// Official Windows cleanup mechanisms (administrator). Fixed commands only.
/// * Delivery Optimization: `Delete-DeliveryOptimizationCache -Force` (DeliveryOptimization
///   PowerShell module shipped with Windows).
/// * Component store: `DISM /Online /Cleanup-Image /StartComponentCleanup` (without
///   `/ResetBase`, so installed updates can still be uninstalled).
pub fn official_cleanup(kind: crate::ipc::OfficialCleanup) -> AppResult<String> {
    use std::os::windows::process::CommandExt;
    if !crate::utils::win::is_elevated() {
        return Err(AppError::ElevationRequired("this Windows cleanup requires administrator rights".into()));
    }
    let sysroot = env("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
    let (exe, args): (String, Vec<&str>) = match kind {
        crate::ipc::OfficialCleanup::DeliveryOptimization => (
            format!(r"{sysroot}\System32\WindowsPowerShell\v1.0\powershell.exe"),
            vec!["-NoProfile", "-NonInteractive", "-Command", "Delete-DeliveryOptimizationCache -Force"],
        ),
        crate::ipc::OfficialCleanup::ComponentStore => (format!(r"{sysroot}\System32\Dism.exe"), vec!["/Online", "/Cleanup-Image", "/StartComponentCleanup", "/NoRestart"]),
    };
    let out = std::process::Command::new(&exe)
        .args(&args)
        .creation_flags(0x0800_0000 | 0x0000_4000)
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|e| AppError::Other(format!("cannot run {exe}: {e}")))?;
    let text = super::optimize::decode_oem(&out.stdout) + &super::optimize::decode_oem(&out.stderr);
    let tail: String = text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.contains('%')).collect::<Vec<_>>().join(" ").chars().rev().take(400).collect::<Vec<_>>().into_iter().rev().collect();
    if out.status.success() {
        Ok(if tail.is_empty() { "completed".into() } else { tail })
    } else {
        Err(AppError::Other(format!("exit code {}: {tail}", out.status.code().unwrap_or(-1))))
    }
}

/// Allow-listed roots the elevated helper may delete inside (Windows-owned temporary /
/// diagnostic data only).
pub fn admin_clean_roots() -> Vec<String> {
    let sysroot = env("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
    let pdata = env("ProgramData").unwrap_or_else(|| r"C:\ProgramData".into());
    let local = env("LOCALAPPDATA").unwrap_or_default();
    vec![
        format!(r"{sysroot}\Temp"),
        format!(r"{sysroot}\Minidump"),
        format!(r"{sysroot}\Logs\CBS"),
        format!(r"{pdata}\Microsoft\Windows\WER\ReportArchive"),
        format!(r"{pdata}\Microsoft\Windows\WER\ReportQueue"),
        format!(r"{local}\Microsoft\Windows\WER\ReportArchive"),
        format!(r"{local}\Microsoft\Windows\WER\ReportQueue"),
        format!(r"{local}\CrashDumps"),
    ]
}

/// Runs inside the elevated helper (or in-process when elevated): deletes files that the
/// user's token could not, after full re-validation.
pub fn elevated_delete(files: &[crate::ipc::StorageFile], roots: &[String]) -> AppResult<String> {
    let allowed: Vec<String> = admin_clean_roots().iter().map(|r| crate::utils::normalize_path(r)).collect();
    for r in roots {
        if !allowed.contains(&crate::utils::normalize_path(r)) {
            return Err(AppError::Protected(format!("{r} is not an allowed administrator cleanup location")));
        }
    }
    let db_path = crate::utils::app_data_dir().join("wincore.db");
    let (ex, extra, q) = match crate::database::Db::open(&db_path) {
        Ok(db) => {
            let s = super::load_settings(&db).unwrap_or_default();
            (super::safety::Exclusions::load(&db).unwrap_or_default(), s.protected_directories.clone(), quarantine::quarantine_root(&s))
        }
        Err(_) => (Default::default(), Vec::new(), String::new()),
    };
    let safety = SafetyCtx::new(ex, &extra, &q);
    let (mut deleted, mut bytes, mut skipped) = (0u64, 0u64, 0u64);
    for f in files.iter().take(200_000) {
        let e = Expect { size: Some(f.size), modified: Some(f.modified), created: Some(f.created) };
        match safety.validate_file(&f.path, &e, roots, true, Access::Delete).and_then(|h| h.delete()) {
            Ok(()) => {
                deleted += 1;
                bytes += f.size;
            }
            Err(_) => skipped += 1,
        }
    }
    Ok(format!("deleted={deleted} bytes={bytes} skipped={skipped}"))
}

// ---------------------------------------------------------------------------------------
// File actions for the finders
// ---------------------------------------------------------------------------------------

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileActionRequest {
    pub job_id: String,
    pub item_ids: Vec<u32>,
    pub action: ActionMode,
    #[serde(default)]
    pub ack_high_risk: bool,
    #[serde(default)]
    pub confirm_permanent: bool,
}

pub fn execute_file_action(app: &Arc<AppState>, req: &FileActionRequest) -> AppResult<CleanReport> {
    if req.item_ids.is_empty() {
        return Err(AppError::invalid("nothing selected"));
    }
    if req.action == ActionMode::Delete && !req.confirm_permanent {
        return Err(AppError::ConfirmationRequired("permanent deletion requires an additional confirmation".into()));
    }
    let _guard = app.storage.action_lock.try_lock().ok_or_else(|| AppError::Conflict("another file action is running".into()))?;
    let job = app.storage.get(&req.job_id)?;
    if job.state.load(Ordering::Relaxed) != super::ST_COMPLETED {
        return Err(AppError::invalid("the scan has not completed"));
    }
    let settings = super::load_settings(&app.db)?;
    let safety = SafetyCtx::load(&app.db, &settings)?;
    let started = std::time::Instant::now();
    let mut t = Tally::default();
    t.rec.started_at = crate::utils::time::now_ms();
    t.rec.scan_type = job.kind.as_str().into();
    t.rec.categories = job.kind.as_str().into();
    t.rec.source = "manual".into();
    t.rec.files_scanned = job.files.load(Ordering::Relaxed);
    let wanted: std::collections::HashSet<u32> = req.item_ids.iter().copied().collect();
    let scope = job.roots.clone();
    let mut drives: BTreeSet<String> = BTreeSet::new();
    let result = job.result.read();
    let cat = job.kind.as_str();
    match result.as_ref() {
        Some(JobResult::Files(files)) => {
            for f in files.iter().filter(|f| wanted.contains(&f.id)) {
                drives.extend(drive_of(&f.path));
            }
            let before = measure_free(&drives);
            for f in files.iter().filter(|f| wanted.contains(&f.id)) {
                t.rec.files_selected += 1;
                t.rec.bytes_selected += f.size;
                let r = if f.protection == Level::Protected {
                    Err(AppError::Protected(f.protection_reason.clone().unwrap_or_default()))
                } else if f.protection == Level::HighRisk && !req.ack_high_risk {
                    Err(AppError::ConfirmationRequired("high-risk file: acknowledgement required".into()))
                } else {
                    let e = Expect { size: Some(f.size), modified: Some(f.modified), created: Some(f.created) };
                    act(&settings, &safety, &app.db, &f.path, &e, &scope, req.ack_high_risk, req.action, cat)
                };
                t.add(&f.path, f.size, cat, req.action.as_str(), &r);
            }
            t.rec.reclaimed = reclaimed(&before, &measure_free(&drives));
        }
        Some(JobResult::Duplicates(groups)) => {
            for g in groups.iter() {
                for f in g.files.iter().filter(|f| wanted.contains(&f.id)) {
                    drives.extend(drive_of(&f.path));
                }
            }
            let before = measure_free(&drives);
            for g in groups.iter() {
                let sel: Vec<&super::finders::DupFile> = g.files.iter().filter(|f| wanted.contains(&f.id)).collect();
                if sel.is_empty() {
                    continue;
                }
                // At least one valid copy must remain in every group.
                let keepers: Vec<&super::finders::DupFile> = g.files.iter().filter(|f| !wanted.contains(&f.id)).collect();
                // A keeper only counts if it is still a regular file of the same size AND its
                // content still hashes to the group's SHA-256 (timestamps alone can be equal
                // after a same-second rewrite).
                let no_cancel = || false;
                let keeper_ok = keepers.iter().any(|k| {
                    let same_identity = fsx::open(&k.path, Access::Query, false)
                        .and_then(|h| h.id())
                        .map(|id| id.size == g.size && id.attrs & fsx::ATTR_REPARSE == 0)
                        .unwrap_or(false);
                    same_identity && super::finders::full_hash(&k.path, &no_cancel, &|_| {}).as_deref() == Some(g.sha256.as_str())
                });
                if !keeper_ok {
                    for f in sel {
                        t.rec.files_selected += 1;
                        t.rec.bytes_selected += g.size;
                        t.add(&f.path, g.size, cat, req.action.as_str(), &Err(AppError::Protected("no other valid copy of this file would remain; skipped".into())));
                    }
                    continue;
                }
                for f in sel {
                    t.rec.files_selected += 1;
                    t.rec.bytes_selected += g.size;
                    let r = if f.protection == Level::Protected {
                        Err(AppError::Protected(f.protection_reason.clone().unwrap_or_default()))
                    } else if f.protection == Level::HighRisk && !req.ack_high_risk {
                        Err(AppError::ConfirmationRequired("high-risk file: acknowledgement required".into()))
                    } else {
                        // Content may have changed since the scan: re-hash before acting.
                        let e = Expect { size: Some(g.size), modified: Some(f.modified), created: Some(f.created) };
                        let cancel = || false;
                        match super::finders::full_hash(&f.path, &cancel, &|_| {}) {
                            Some(h) if h == g.sha256 => act(&settings, &safety, &app.db, &f.path, &e, &scope, req.ack_high_risk, req.action, cat),
                            Some(_) => Err(AppError::Conflict("content changed since the scan (hash differs)".into())),
                            None => Err(AppError::NotFound(f.path.clone())),
                        }
                    };
                    t.add(&f.path, g.size, cat, req.action.as_str(), &r);
                }
            }
            t.rec.reclaimed = reclaimed(&before, &measure_free(&drives));
        }
        Some(JobResult::Empty(folders)) => {
            for e in folders.iter().filter(|f| wanted.contains(&f.id)) {
                t.rec.files_selected += 1;
                let r = if e.protection == Level::Protected {
                    Err(AppError::Protected(e.protection_reason.clone().unwrap_or_default()))
                } else if e.protection == Level::HighRisk && !req.ack_high_risk {
                    Err(AppError::ConfirmationRequired("high-risk folder: acknowledgement required".into()))
                } else {
                    let mut r = Ok(());
                    for n in e.nested.iter().chain(std::iter::once(&e.path)) {
                        r = safety.validate_dir(n, &scope).and_then(|p| fsx::remove_empty_dir(&p));
                        if r.is_err() {
                            break;
                        }
                    }
                    r
                };
                t.add(&e.path, 0, cat, "remove_folder", &r);
            }
        }
        _ => return Err(AppError::invalid("this scan has no actionable results")),
    }
    drop(result);
    finish(app, t, started, "storage_file_action", &job.target)
}

/// Removes items acted on from the cached results so tables refresh without a rescan.
pub fn prune_results(app: &Arc<AppState>, job_id: &str, report: &CleanReport) {
    let Ok(job) = app.storage.get(job_id) else { return };
    let failed: std::collections::HashSet<&str> = report.items.iter().map(|i| i.path.as_str()).collect();
    let mut w = job.result.write();
    let gone = |p: &str| fsx::attributes(p).is_none() && !failed.contains(p);
    match w.as_mut() {
        Some(JobResult::Files(f)) => {
            let v: Vec<_> = f.iter().filter(|x| !gone(&x.path)).cloned().collect();
            *f = Arc::new(v);
        }
        Some(JobResult::Duplicates(g)) => {
            let v: Vec<_> = g
                .iter()
                .map(|grp| {
                    let mut grp = grp.clone();
                    grp.files.retain(|f| !gone(&f.path));
                    grp.reclaimable = grp.size * grp.files.len().saturating_sub(1) as u64;
                    grp
                })
                .filter(|g| g.files.len() > 1)
                .collect();
            *g = Arc::new(v);
        }
        Some(JobResult::Empty(e)) => {
            let v: Vec<_> = e.iter().filter(|x| !gone(&x.path)).cloned().collect();
            *e = Arc::new(v);
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glob_matching() {
        assert!(matches_pattern("thumbcache_1024.db", "thumbcache_*.db"));
        assert!(!matches_pattern("iconcache_16.db", "thumbcache_*.db"));
        assert!(matches_pattern("cbs.log", "*.log"));
        assert!(matches_pattern("x.log.1", "*.log.*"));
        assert!(!matches_pattern("x.txt", "*.log"));
        assert!(matches_pattern("cbspersist_2024.cab", "cbspersist_*.cab"));
    }

    #[test]
    fn rule_catalog_is_safe_by_default() {
        let rs = rules(&StorageSettings::default());
        let rb = rs.iter().find(|r| r.id == "recycle_bin").unwrap();
        assert!(!rb.default_selected, "Recycle Bin is never pre-selected");
        for r in &rs {
            if r.risk != Risk::Safe {
                assert!(!r.default_selected, "{} is not Safe and must not be pre-selected", r.id);
            }
            for root in &r.roots {
                let n = crate::utils::normalize_path(root);
                assert!(!n.contains(r"\system32") && !n.contains(r"\winsxs") && !n.ends_with(r"\windows"), "{} targets a protected location", r.id);
                assert!(!n.contains("node_modules") && !n.contains(r"\vendor"), "{} targets project dependencies", r.id);
            }
            if r.group == "browser" {
                for root in &r.roots {
                    let n = root.to_lowercase();
                    for bad in ["cookies", "login data", "history", "bookmarks", "web data", "sessions"] {
                        assert!(!n.contains(bad), "{} would touch {bad}", r.id);
                    }
                }
            }
        }
        assert!(rs.iter().any(|r| r.id == "user_temp"));
    }

    #[test]
    fn elevated_delete_refuses_non_allowlisted_roots() {
        let r = elevated_delete(&[], &[r"C:\Users\x\Documents".into()]);
        assert!(matches!(r, Err(AppError::Protected(_))));
        assert_eq!(parse_elevated_summary("deleted=3 bytes=100 skipped=1"), (3, 100, 1));
    }
}
