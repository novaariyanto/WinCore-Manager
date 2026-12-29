//! Process enumeration and enrichment.
//!
//! Uses sysinfo for fast incremental CPU / memory / disk sampling and Win32 (Toolhelp,
//! OpenProcess, token, version resources, Authenticode) for metadata. Expensive metadata is
//! cached per process identity (PID + creation time), so a refresh only re-queries counters.

pub mod actions;
pub mod icons;
pub mod signature;
pub mod win;

use crate::models::{ProcessInfo, SignatureInfo};
use crate::process_classifier::{classify, ClassifyInput, KnowledgeBase};
use crate::protection::{self, ProcessFacts};
use crate::utils::normalize_path;
use std::collections::{HashMap, HashSet};
use std::time::Instant;
use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};

#[derive(Clone)]
struct Meta {
    create_time: u64,
    exe_path: Option<String>,
    user: Option<String>,
    architecture: Option<String>,
    session_id: Option<u32>,
    publisher: Option<String>,
    description: Option<String>,
    accessible: bool,
    first_seen: Instant,
}

/// Whitelist entry as used by the matcher (path / publisher / name).
#[derive(Debug, Clone, Default)]
pub struct WhitelistMatcher {
    pub paths: HashSet<String>,
    pub names: HashSet<String>,
    pub publishers: Vec<String>,
}

impl WhitelistMatcher {
    pub fn matches(&self, name: &str, path: Option<&str>, publisher: Option<&str>, signer: Option<&str>) -> bool {
        if let Some(p) = path {
            if self.paths.contains(&normalize_path(p)) {
                return true;
            }
        }
        if self.names.contains(&name.to_lowercase()) {
            return true;
        }
        let cand: Vec<String> = [publisher, signer].into_iter().flatten().map(|s| s.to_lowercase()).collect();
        self.publishers.iter().any(|wp| cand.iter().any(|c| c == wp))
    }
}

pub struct ProcessEngine {
    sys: System,
    meta: HashMap<u32, Meta>,
    cpu_ema: HashMap<(u32, u64), f32>,
    last_refresh: Option<Instant>,
    pub suspended: HashSet<(u32, u64)>,
    logical_cpus: f32,
    own_pid: u32,
    pub list: Vec<ProcessInfo>,
}

pub struct RefreshContext<'a> {
    pub kb: &'a KnowledgeBase,
    pub whitelist: &'a WhitelistMatcher,
    pub service_pids: &'a HashMap<u32, Vec<String>>,
    /// Query per-process counters that need OpenProcess (priority, handles, private bytes).
    pub detailed: bool,
    pub cpu_threshold: f32,
    pub ram_threshold: u64,
}

impl ProcessEngine {
    pub fn new() -> crate::error::AppResult<Self> {
        let logical = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1) as f32;
        Ok(ProcessEngine {
            sys: System::new().map_err(|e| crate::error::AppError::Unsupported(format!("sysinfo: {e:?}")))?,
            meta: HashMap::new(),
            cpu_ema: HashMap::new(),
            last_refresh: None,
            suspended: HashSet::new(),
            logical_cpus: logical,
            own_pid: std::process::id(),
            list: Vec::new(),
        })
    }

    pub fn system(&self) -> &System {
        &self.sys
    }

    pub fn system_mut(&mut self) -> &mut System {
        &mut self.sys
    }

    fn meta_for(&mut self, pid: u32, name: &str, exe_hint: Option<String>) -> Meta {
        // Reuse cached metadata only if the creation time still matches (PID reuse guard).
        if let Some(m) = self.meta.get(&pid) {
            if m.accessible {
                if let Ok(h) = win::open_process(pid, windows::Win32::System::Threading::PROCESS_QUERY_LIMITED_INFORMATION) {
                    if win::creation_time(h.raw()).ok() == Some(m.create_time) {
                        return m.clone();
                    }
                }
            } else if m.exe_path == exe_hint {
                return m.clone();
            }
        }
        let mut m = Meta {
            create_time: 0,
            exe_path: exe_hint,
            user: None,
            architecture: None,
            session_id: win::session_id(pid),
            publisher: None,
            description: None,
            accessible: false,
            first_seen: Instant::now(),
        };
        if let Ok(h) = win::open_process(pid, windows::Win32::System::Threading::PROCESS_QUERY_LIMITED_INFORMATION) {
            m.accessible = true;
            m.create_time = win::creation_time(h.raw()).unwrap_or(0);
            if let Some(p) = win::image_path(h.raw()) {
                m.exe_path = Some(p);
            }
            m.user = win::token_user(h.raw());
            m.architecture = win::architecture(h.raw());
        }
        if let Some(p) = &m.exe_path {
            let vi = win::version_info(p);
            m.publisher = vi.company;
            m.description = vi.description;
        }
        let _ = name;
        self.meta.insert(pid, m.clone());
        m
    }

    /// Refreshes counters and rebuilds the process list.
    pub fn refresh(&mut self, ctx: &RefreshContext<'_>) {
        let now = Instant::now();
        let elapsed = self.last_refresh.map(|t| now.duration_since(t).as_secs_f64()).unwrap_or(1.0).max(0.05);
        self.last_refresh = Some(now);
        self.sys.refresh_processes_specifics(
            ProcessesToUpdate::All,
            true,
            ProcessRefreshKind::nothing().with_cpu().with_memory().with_disk_usage().with_exe(UpdateKind::OnlyIfNotSet),
        );
        let toolhelp: HashMap<u32, win::ToolhelpEntry> = win::toolhelp_processes().unwrap_or_default().into_iter().map(|e| (e.pid, e)).collect();
        let windows = win::top_level_windows();
        let fg = win::foreground_pid();

        let alive: HashSet<u32> = toolhelp.keys().copied().collect();
        self.meta.retain(|pid, _| alive.contains(pid));

        let mut list = Vec::with_capacity(toolhelp.len());
        let mut seen_ids = HashSet::new();
        let pids: Vec<u32> = toolhelp.keys().copied().collect();
        for pid in pids {
            let th = &toolhelp[&pid];
            let exe_hint =
                self.sys.process(sysinfo::Pid::from_u32(pid)).and_then(|p| p.exe()).map(|p| p.to_string_lossy().to_string()).filter(|s| !s.is_empty());
            let name = th.name.clone();
            let meta = self.meta_for(pid, &name, exe_hint);
            let sp = self.sys.process(sysinfo::Pid::from_u32(pid));
            let id = (pid, meta.create_time);
            seen_ids.insert(id);

            let raw_cpu = sp.map(|p| p.cpu_usage()).unwrap_or(0.0);
            let cpu = (raw_cpu / self.logical_cpus).clamp(0.0, 100.0);
            let ema = self.cpu_ema.entry(id).or_insert(cpu);
            *ema = *ema * 0.9 + cpu * 0.1;
            let avg_cpu = *ema;
            let (dr, dw) = sp
                .map(|p| {
                    let d = p.disk_usage();
                    ((d.read_bytes as f64 / elapsed) as u64, (d.written_bytes as f64 / elapsed) as u64)
                })
                .unwrap_or((0, 0));
            let mut working_set = sp.map(|p| p.memory()).unwrap_or(0);
            let start_time = sp.map(|p| p.start_time() as i64 * 1000).filter(|t| *t > 0);

            let (mut priority, mut handles, mut private_bytes) = (None, None, None);
            if ctx.detailed && meta.accessible {
                let ex = win::query_extra(pid, false);
                priority = ex.priority;
                handles = ex.handles;
                private_bytes = ex.private_bytes;
                if let Some(ws) = ex.working_set {
                    working_set = ws;
                }
            }

            let signature = meta.exe_path.as_deref().and_then(signature::cached).unwrap_or_else(SignatureInfo::unchecked);
            let services = ctx.service_pids.get(&pid).cloned().unwrap_or_default();
            let has_window = windows.contains_key(&pid);
            let is_foreground = fg == Some(pid);
            let whitelisted = ctx.whitelist.matches(&name, meta.exe_path.as_deref(), meta.publisher.as_deref(), signature.signer.as_deref());

            let facts = ProcessFacts {
                pid,
                name: &name,
                exe_path: meta.exe_path.as_deref(),
                user: meta.user.as_deref(),
                session_id: meta.session_id,
                signature: &signature,
                hosts_services: !services.is_empty(),
                own_pid: self.own_pid,
            };
            let verdict = protection::check_process(&facts);
            let classification = classify(
                ctx.kb,
                &ClassifyInput {
                    name: &name,
                    exe_path: meta.exe_path.as_deref(),
                    publisher: meta.publisher.as_deref(),
                    session_id: meta.session_id,
                    signature: &signature,
                    verdict: &verdict,
                    has_window,
                    is_foreground,
                    hosts_services: !services.is_empty(),
                    whitelisted,
                    cpu,
                    avg_cpu,
                    working_set,
                    cpu_threshold: ctx.cpu_threshold,
                    ram_threshold: ctx.ram_threshold,
                },
            );
            let status = if self.suspended.contains(&id) { "suspended" } else { "running" };
            list.push(ProcessInfo {
                pid,
                ppid: (th.ppid != 0 || pid == 4).then_some(th.ppid),
                name,
                exe_path: meta.exe_path.clone(),
                publisher: meta.publisher.clone().or_else(|| signature.signer.clone()),
                description: meta.description.clone(),
                user: meta.user.clone(),
                session_id: meta.session_id,
                cpu,
                working_set,
                private_bytes,
                disk_read_bps: dr,
                disk_write_bps: dw,
                threads: th.threads,
                handles,
                start_time,
                create_time: meta.create_time.to_string(),
                priority,
                architecture: meta.architecture.clone(),
                signature,
                classification,
                status: status.into(),
                has_window,
                is_foreground,
                services,
                whitelisted,
                accessible: meta.accessible,
            });
        }
        self.cpu_ema.retain(|k, _| seen_ids.contains(k));
        self.suspended.retain(|k| seen_ids.contains(k));
        self.list = list;
    }

    /// Seconds a process has been running without a visible window (approximation of
    /// "background duration": time since WinCore first observed it).
    pub fn observed_secs(&self, pid: u32) -> u64 {
        self.meta.get(&pid).map(|m| m.first_seen.elapsed().as_secs()).unwrap_or(0)
    }

    pub fn command_line(&self, pid: u32) -> Vec<String> {
        self.sys.process(sysinfo::Pid::from_u32(pid)).map(|p| p.cmd().iter().map(|s| s.to_string_lossy().to_string()).collect()).unwrap_or_default()
    }

    pub fn find(&self, pid: u32) -> Option<&ProcessInfo> {
        self.list.iter().find(|p| p.pid == pid)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enumerates_real_processes_including_self() {
        let kb = KnowledgeBase::default();
        let wl = WhitelistMatcher::default();
        let sp = HashMap::new();
        let mut e = ProcessEngine::new().unwrap();
        let ctx = RefreshContext { kb: &kb, whitelist: &wl, service_pids: &sp, detailed: true, cpu_threshold: 25.0, ram_threshold: 300 << 20 };
        e.refresh(&ctx);
        std::thread::sleep(std::time::Duration::from_millis(300));
        e.refresh(&ctx);
        assert!(e.list.len() > 10, "expected many processes, got {}", e.list.len());
        let me = e.find(std::process::id()).expect("own process listed");
        assert!(me.classification.protected, "own process must be protected");
        assert!(me.working_set > 0, "memory must be reported");
        assert!(me.threads >= 1);
        assert_ne!(me.create_time, "0");
        let sys = e.find(4).expect("System process listed");
        assert!(sys.classification.protected);
        for p in &e.list {
            assert!(p.cpu >= 0.0 && p.cpu <= 100.0, "cpu out of range for {}", p.name);
        }
    }

    #[test]
    fn whitelist_matcher() {
        let mut wl = WhitelistMatcher::default();
        wl.paths.insert(normalize_path(r"C:\Apps\Tool.exe"));
        wl.publishers.push("contoso ltd".into());
        assert!(wl.matches("tool.exe", Some(r"c:\apps\tool.EXE"), None, None));
        assert!(wl.matches("x.exe", None, Some("Contoso Ltd"), None));
        assert!(!wl.matches("x.exe", Some(r"C:\Other\x.exe"), Some("Other"), None));
    }
}
