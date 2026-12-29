//! Application state and the background sampler thread.
//!
//! One worker thread owns all periodic work (process refresh, metrics, service map refresh,
//! signature verification queue, history flush, retention, automation). Its interval adapts:
//! the dashboard refresh interval while the window is visible, the (longer) background
//! interval while hidden or minimized to tray.

use crate::automation::{self, Action, Runtime};
use crate::database::{settings, Db};
use crate::error::{AppError, AppResult};
use crate::logging::{self, Activity, Risk};
use crate::models::{AppCategory, ProcessInfo, ProcessRef, SafetyClass};
use crate::monitoring::Monitor;
use crate::optimizer::profiles::{self, Profile};
use crate::process_classifier::KnowledgeBase;
use crate::process_manager::{actions, signature, ProcessEngine, RefreshContext, WhitelistMatcher};
use crate::protection::{self, Actor};
use parking_lot::{Mutex, RwLock};
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProfileSession {
    pub key: String,
    pub name: String,
    pub previous_key: Option<String>,
    pub previous_power: Option<String>,
    pub applied_power: Option<String>,
    pub applied_at: i64,
    #[serde(skip)]
    pub priority_changes: Vec<(ProcessRef, String, String)>,
    #[serde(skip)]
    pub touched: HashSet<(u32, String)>,
    pub adjusted_count: usize,
    /// Gaming-style profiles: a configured game executable has been seen running in this session.
    pub game_seen: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Notice {
    pub title: String,
    pub body: String,
    pub level: String,
}

pub struct AppState {
    pub db: Db,
    pub settings: RwLock<settings::AppSettings>,
    pub kb: RwLock<KnowledgeBase>,
    pub whitelist: RwLock<WhitelistMatcher>,
    pub engine: Mutex<ProcessEngine>,
    pub monitor: Mutex<Monitor>,
    pub service_pids: RwLock<HashMap<u32, Vec<String>>>,
    pub ui_visible: AtomicBool,
    pub ui_page: RwLock<String>,
    pub automation_paused: AtomicBool,
    pub automation_rt: Mutex<Runtime>,
    pub session: Mutex<Option<ProfileSession>>,
    pub app: OnceLock<AppHandle>,
    pub shutdown: AtomicBool,
    pub ticks: AtomicU64,
    worker: Mutex<Option<std::thread::Thread>>,
    pub started_at: Instant,
    pub storage: crate::storage::StorageState,
}

impl AppState {
    pub fn new(db: Db) -> AppResult<Arc<AppState>> {
        let s = settings::load(&db)?;
        profiles::ensure_builtins(&db)?;
        crate::process_classifier::knowledge::ensure_builtin(&db, include_bytes!("../resources/knowledge_base.json"))?;
        let kb = KnowledgeBase::load(&db)?;
        let wl = crate::whitelist::matcher(&db, None, &[])?;
        let monitor = build_monitor_off_main_thread(s.enable_gpu_monitoring, s.enable_network_monitoring)?;
        Ok(Arc::new(AppState {
            db,
            settings: RwLock::new(s),
            kb: RwLock::new(kb),
            whitelist: RwLock::new(wl),
            engine: Mutex::new(ProcessEngine::new()?),
            monitor: Mutex::new(monitor),
            service_pids: RwLock::new(HashMap::new()),
            ui_visible: AtomicBool::new(true),
            ui_page: RwLock::new("dashboard".into()),
            automation_paused: AtomicBool::new(false),
            automation_rt: Mutex::new(Runtime::default()),
            session: Mutex::new(None),
            app: OnceLock::new(),
            shutdown: AtomicBool::new(false),
            ticks: AtomicU64::new(0),
            worker: Mutex::new(None),
            started_at: Instant::now(),
            storage: crate::storage::StorageState::default(),
        }))
    }

    pub fn wake(&self) {
        if let Some(t) = self.worker.lock().as_ref() {
            t.unpark();
        }
    }

    pub fn emit<S: Serialize + Clone>(&self, event: &str, payload: S) {
        if let Some(app) = self.app.get() {
            let _ = app.emit(event, payload);
        }
    }

    pub fn notify(&self, title: &str, body: &str, level: &str) {
        self.emit("wincore://notice", Notice { title: title.into(), body: body.into(), level: level.into() });
        if !self.ui_visible.load(Ordering::Relaxed) {
            if let Some(app) = self.app.get() {
                use tauri_plugin_notification::NotificationExt;
                let _ = app.notification().builder().title(title).body(body).show();
            }
        }
    }

    pub fn active_profile_key(&self) -> String {
        self.session.lock().as_ref().map(|s| s.key.clone()).unwrap_or_else(|| self.settings.read().default_profile.clone())
    }

    pub fn rebuild_whitelist(&self) -> AppResult<()> {
        let key = self.active_profile_key();
        let p = profiles::get(&self.db, &key).ok();
        let mut names: Vec<String> = Vec::new();
        if let Some(p) = &p {
            names.extend(p.config.whitelist.iter().cloned());
        }
        *self.whitelist.write() = crate::whitelist::matcher(&self.db, p.as_ref().map(|p| p.id), &names)?;
        Ok(())
    }

    fn interval(&self) -> Duration {
        let s = self.settings.read();
        let visible = self.ui_visible.load(Ordering::Relaxed);
        let bg = self
            .session
            .lock()
            .as_ref()
            .and_then(|sess| profiles::get(&self.db, &sess.key).ok())
            .and_then(|p| p.config.polling_interval_ms)
            .unwrap_or(s.background_interval_ms);
        Duration::from_millis(if visible { s.refresh_interval_ms } else { bg.max(s.background_interval_ms) })
    }

    /// One sampler tick.
    pub fn tick(&self) {
        let n = self.ticks.fetch_add(1, Ordering::Relaxed);
        if n % 10 == 0 {
            *self.service_pids.write() = crate::service_manager::pid_map();
        }
        let (cpu_thr, ram_thr) = {
            let s = self.settings.read();
            (s.cpu_threshold_percent as f32, s.ram_threshold_mb << 20)
        };
        let page = self.ui_page.read().clone();
        let visible = self.ui_visible.load(Ordering::Relaxed);
        let detailed = visible && matches!(page.as_str(), "processes" | "background");
        let procs: Vec<ProcessInfo> = {
            let kb = self.kb.read();
            let wl = self.whitelist.read();
            let sp = self.service_pids.read();
            let mut eng = self.engine.lock();
            eng.refresh(&RefreshContext { kb: &kb, whitelist: &wl, service_pids: &sp, detailed, cpu_threshold: cpu_thr, ram_threshold: ram_thr });
            let count = eng.list.len();
            // Monitor shares the sysinfo System owned by the engine.
            let mut mon = self.monitor.lock();
            // Per-volume I/O counters only while the Storage Optimizer page is on screen.
            mon.volume_io_wanted = visible && page == "storage";
            mon.sample(eng.system_mut(), count);
            if let Err(e) = mon.flush_minute(&self.db, false) {
                tracing::warn!("history flush failed: {e}");
            }
            eng.list.clone()
        };

        // Background signature verification: bounded work per tick, never the whole list.
        let budget = if visible { 6 } else { 2 };
        let mut seen = HashSet::new();
        let mut done = 0;
        for p in &procs {
            if done >= budget {
                break;
            }
            if let Some(path) = &p.exe_path {
                if seen.insert(path.clone()) && signature::cached(path).is_none() {
                    signature::verify(path);
                    done += 1;
                }
            }
        }

        if n % 3600 == 30 {
            let s = self.settings.read().clone();
            let _ = crate::monitoring::apply_retention(&self.db, s.history_retention_hours);
            let _ = logging::apply_retention(&self.db, s.log_retention_days);
        }

        self.maintain_session(&procs);
        self.run_automation(&procs);
    }

    fn run_automation(&self, procs: &[ProcessInfo]) {
        if !self.settings.read().automation_enabled || self.automation_paused.load(Ordering::Relaxed) {
            return;
        }
        let rules = match automation::list_rules(&self.db) {
            Ok(r) => r,
            Err(_) => return,
        };
        if rules.iter().all(|r| !r.enabled) {
            return;
        }
        let on_battery = self.monitor.lock().latest.battery.ac_online.map(|ac| !ac);
        let firings = self.automation_rt.lock().evaluate(&rules, procs, on_battery);
        for f in firings {
            let target_name = f.target.as_ref().map(|p| p.name.clone()).or_else(|| f.rule.target_exe.clone());
            let res: AppResult<String> = match f.rule.action {
                Action::Notify => {
                    let body = match &f.target {
                        Some(p) => format!("{} — CPU {:.1}%, RAM {} MB", p.name, p.cpu, p.working_set >> 20),
                        None => f.rule.name.clone(),
                    };
                    self.notify(&f.rule.name, &body, "info");
                    Ok("notified".into())
                }
                Action::SetPriority => match &f.target {
                    Some(p) => {
                        let v = verdict_of(p);
                        protection::authorize(&v, Actor::Automation, false, p.whitelisted, p.classification.safety == SafetyClass::Unknown)
                            .and_then(|_| actions::set_priority(&p.to_ref(), f.rule.action_param.as_deref().unwrap_or("below_normal")))
                            .map(|prev| format!("priority changed from {prev}"))
                    }
                    None => Err(AppError::NotFound("target not running".into())),
                },
                Action::RequestClose => match &f.target {
                    Some(p) => {
                        let v = verdict_of(p);
                        let timeout = self.settings.read().graceful_timeout_ms as u32;
                        automation::may_auto_close(p)
                            .and_then(|_| protection::authorize(&v, Actor::Automation, false, p.whitelisted, false))
                            .and_then(|_| actions::request_close(&p.to_ref(), timeout))
                            .map(|r| format!("{r:?}"))
                    }
                    None => Err(AppError::NotFound("target not running".into())),
                },
                Action::ApplyProfile => self
                    .apply_profile(f.rule.action_param.as_deref().unwrap_or("balanced"), Actor::Automation)
                    .map(|s| format!("{} applied ({} adjustments)", s.name, s.adjusted_count)),
                Action::RestoreProfile => self.restore_profile(Actor::Automation).map(|_| "restored".into()),
            };
            let (result, msg) = match &res {
                Ok(m) => ("success", Some(m.clone())),
                Err(AppError::Protected(m)) => ("blocked", Some(m.clone())),
                Err(e) => ("failed", Some(e.to_string())),
            };
            automation::record_execution(&self.db, f.rule.id, target_name.as_deref(), f.rule.action, result, msg.as_deref());
            logging::record(
                &self.db,
                Activity {
                    action: "automation_rule",
                    target: Some(format!("{} → {}", f.rule.name, target_name.clone().unwrap_or_default())),
                    target_pid: f.target.as_ref().map(|p| p.pid),
                    executed_by: "automation",
                    module: "automation",
                    new_value: msg.clone(),
                    risk: Some(f.rule.compute_risk()),
                    ..Default::default()
                },
                &res,
            );
            self.emit("wincore://automation", serde_json::json!({ "ruleId": f.rule.id, "result": result, "message": msg }));
        }
    }

    /// Applies profile priority adjustments to processes started after the profile was applied.
    fn maintain_session(&self, procs: &[ProcessInfo]) {
        let key = match self.session.lock().as_ref() {
            Some(s) => s.key.clone(),
            None => return,
        };
        let Ok(profile) = profiles::get(&self.db, &key) else { return };
        let revert = {
            let mut guard = self.session.lock();
            let Some(sess) = guard.as_mut() else { return };
            adjust_priorities(&profile, procs, sess);
            game_session_should_revert(&profile.config.game_executables, procs.iter().map(|p| p.name.as_str()), &mut sess.game_seen)
        };
        if revert {
            match self.restore_profile(Actor::Automation) {
                Ok(()) => self.notify(&profile.name, "Game closed - previous profile restored", "info"),
                Err(e) => tracing::warn!("auto-revert of {} failed: {e}", profile.key),
            }
        }
    }

    pub fn apply_profile(&self, key: &str, actor: Actor) -> AppResult<ProfileSession> {
        let profile = profiles::get(&self.db, key)?;
        // Undo the previous temporary profile first so changes never stack.
        let previous_key = {
            let prev = self.session.lock().as_ref().map(|s| s.key.clone());
            if prev.as_deref() == Some(key) {
                return Ok(self.session.lock().clone().unwrap());
            }
            if prev.is_some() {
                self.undo_session()?;
            }
            prev.or_else(|| Some(self.settings.read().default_profile.clone()))
        };
        let previous_power = crate::optimizer::power::active_scheme().ok();
        let mut applied_power = None;
        if let Some(ps) = &profile.config.power_scheme {
            if let Some(target) = crate::optimizer::power::alias(ps) {
                if previous_power.as_deref() != Some(target) {
                    let backup_new = serde_json::json!({ "scheme": target });
                    let backup_prev = serde_json::json!({ "scheme": previous_power.clone().unwrap_or_default() });
                    if self.settings.read().backup_before_changes {
                        let _ = crate::backup::record_change(
                            &self.db,
                            &format!("Profile {}", profile.name),
                            "set_power_scheme",
                            crate::backup::TargetKind::Power,
                            "active_scheme",
                            &backup_prev,
                            &backup_new,
                        );
                    }
                    let r = crate::optimizer::power::set_scheme(target);
                    logging::record(
                        &self.db,
                        Activity {
                            action: "set_power_scheme",
                            target: Some(crate::optimizer::power::scheme_name(target).into()),
                            executed_by: actor.label(),
                            module: "profiles",
                            previous_value: previous_power.clone(),
                            new_value: Some(target.into()),
                            risk: Some(Risk::Low),
                            ..Default::default()
                        },
                        &r,
                    );
                    if r.is_ok() {
                        applied_power = Some(target.to_string());
                    }
                }
            }
        }
        let mut sess = ProfileSession {
            key: profile.key.clone(),
            name: profile.name.clone(),
            previous_key,
            previous_power,
            applied_power,
            applied_at: crate::utils::time::now_ms(),
            priority_changes: Vec::new(),
            touched: HashSet::new(),
            adjusted_count: 0,
            game_seen: false,
        };
        let procs = self.engine.lock().list.clone();
        adjust_priorities(&profile, &procs, &mut sess);
        let _ = settings::set_kv(&self.db, "profile.active", &profile.key);
        logging::record_raw(
            &self.db,
            Activity {
                action: "apply_profile",
                target: Some(profile.name.clone()),
                executed_by: actor.label(),
                module: "profiles",
                new_value: Some(format!("{} priority adjustments", sess.adjusted_count)),
                risk: Some(Risk::Low),
                ..Default::default()
            },
            "success",
            None,
            None,
        );
        *self.session.lock() = Some(sess.clone());
        let _ = self.rebuild_whitelist();
        self.emit("wincore://profile", serde_json::json!({ "active": profile.key }));
        self.wake();
        Ok(sess)
    }

    /// Reverts all temporary changes of the active session (priorities, power plan).
    fn undo_session(&self) -> AppResult<Option<ProfileSession>> {
        let Some(sess) = self.session.lock().take() else { return Ok(None) };
        for (r, original, applied) in &sess.priority_changes {
            // Only revert if the priority is still what we set (otherwise the user or the app
            // changed it since, and we leave it alone).
            if actions::get_priority(r).ok().as_deref() == Some(applied.as_str()) {
                let _ = actions::set_priority(r, original);
            }
        }
        if let (Some(prev), Some(applied)) = (&sess.previous_power, &sess.applied_power) {
            if crate::optimizer::power::active_scheme().ok().as_deref() == Some(applied.as_str()) {
                let _ = crate::optimizer::power::set_scheme(prev);
            }
        }
        Ok(Some(sess))
    }

    pub fn restore_profile(&self, actor: Actor) -> AppResult<()> {
        let sess = self.undo_session()?;
        let _ = settings::set_kv(&self.db, "profile.active", "");
        if let Some(s) = &sess {
            logging::record_raw(
                &self.db,
                Activity {
                    action: "restore_profile",
                    target: Some(s.name.clone()),
                    executed_by: actor.label(),
                    module: "profiles",
                    previous_value: Some(s.key.clone()),
                    new_value: s.previous_key.clone(),
                    risk: Some(Risk::Low),
                    ..Default::default()
                },
                "success",
                None,
                None,
            );
            // Return to the profile that was active before, if it was itself a temporary one.
            if let Some(prev) = &s.previous_key {
                if prev != &self.settings.read().default_profile && prev != &s.key {
                    let _ = self.apply_profile(prev, actor);
                }
            }
        }
        let _ = self.rebuild_whitelist();
        self.emit("wincore://profile", serde_json::json!({ "active": self.active_profile_key() }));
        Ok(())
    }

    pub fn start_worker(self: &Arc<Self>) {
        let me = Arc::clone(self);
        let handle = std::thread::Builder::new()
            .name("wincore-sampler".into())
            .spawn(move || {
                while !me.shutdown.load(Ordering::Relaxed) {
                    let started = Instant::now();
                    me.tick();
                    crate::storage::automation::tick(&me);
                    let interval = me.interval();
                    let spent = started.elapsed();
                    std::thread::park_timeout(interval.saturating_sub(spent).max(Duration::from_millis(100)));
                }
                let _ = me.monitor.lock().flush_minute(&me.db, true);
            })
            .expect("spawn sampler");
        *self.worker.lock() = Some(handle.thread().clone());
    }

    pub fn stop(&self) {
        self.shutdown.store(true, Ordering::Relaxed);
        self.storage.cancel_all();
        self.wake();
        let _ = self.undo_session();
    }
}

pub fn verdict_of(p: &ProcessInfo) -> protection::Verdict {
    let sig = p.signature.clone();
    protection::check_process(&protection::ProcessFacts {
        pid: p.pid,
        name: &p.name,
        exe_path: p.exe_path.as_deref(),
        user: p.user.as_deref(),
        session_id: p.session_id,
        signature: &sig,
        hosts_services: !p.services.is_empty(),
        own_pid: std::process::id(),
    })
}

fn adjust_priorities(profile: &Profile, procs: &[ProcessInfo], sess: &mut ProfileSession) {
    let cfg = &profile.config;
    let protect: HashSet<String> = cfg.protect_apps.iter().chain(cfg.whitelist.iter()).map(|s| s.to_lowercase()).collect();
    let boost: HashSet<String> = cfg.boost_apps.iter().chain(cfg.game_executables.iter()).map(|s| s.to_lowercase()).collect();
    for p in procs {
        let id = (p.pid, p.create_time.clone());
        if sess.touched.contains(&id) || p.classification.protected {
            continue;
        }
        let lname = p.name.to_lowercase();
        let target = if boost.contains(&lname) {
            Some("above_normal")
        } else if cfg.lower_background_priority
            && !protect.contains(&lname)
            && !p.whitelisted
            && !p.is_foreground
            && !p.has_window
            && matches!(p.classification.safety, SafetyClass::Optional | SafetyClass::ResourceIntensive)
            && matches!(p.classification.category, AppCategory::Background | AppCategory::Updater)
        {
            Some("below_normal")
        } else {
            None
        };
        let Some(target) = target else { continue };
        sess.touched.insert(id);
        let v = verdict_of(p);
        if protection::authorize(&v, Actor::Optimizer, false, p.whitelisted && target == "below_normal", false).is_err() {
            continue;
        }
        let r = p.to_ref();
        match actions::get_priority(&r) {
            Ok(cur) if cur == "normal" && actions::set_priority(&r, target).is_ok() => {
                sess.priority_changes.push((r, cur, target.to_string()));
                sess.adjusted_count += 1;
            }
            _ => {}
        }
    }
}

/// Gaming mode: once a configured game was seen running and every configured game has exited,
/// the profile session should revert to the previous profile.
pub fn game_session_should_revert<'a>(games: &[String], running: impl Iterator<Item = &'a str>, game_seen: &mut bool) -> bool {
    if games.is_empty() {
        return false;
    }
    let games: HashSet<String> = games.iter().map(|g| g.to_lowercase()).collect();
    let mut running = running;
    let game_running = running.any(|n| games.contains(&n.to_lowercase()));
    if game_running {
        *game_seen = true;
    }
    *game_seen && !game_running
}

/// sysinfo's temperature sensors use WMI, which initializes COM as multithreaded (MTA) on the calling
/// thread. The UI thread must stay single-threaded (OLE drag-and-drop in the WebView window), so the
/// monitor is created on a dedicated thread that keeps the process MTA alive for the app's lifetime.
fn build_monitor_off_main_thread(gpu: bool, net: bool) -> AppResult<Monitor> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .name("wincore-com-mta".into())
        .spawn(move || {
            let _com = crate::utils::win::ComGuard::new();
            let _ = tx.send(Monitor::new(gpu, net));
            loop {
                std::thread::park();
            }
        })
        .map_err(|e| crate::error::AppError::Other(format!("cannot start monitor thread: {e}")))?;
    rx.recv().map_err(|e| crate::error::AppError::Other(format!("monitor thread failed: {e}")))
}

#[cfg(test)]
mod game_tests {
    use super::game_session_should_revert;

    #[test]
    fn reverts_only_after_game_was_seen_and_exited() {
        let games = vec!["Game.exe".to_string()];
        let mut seen = false;
        assert!(!game_session_should_revert(&games, ["explorer.exe"].into_iter(), &mut seen), "game not started yet");
        assert!(!game_session_should_revert(&games, ["explorer.exe", "game.exe"].into_iter(), &mut seen), "game running");
        assert!(seen);
        assert!(game_session_should_revert(&games, ["explorer.exe"].into_iter(), &mut seen), "game exited");
        let mut seen2 = false;
        assert!(!game_session_should_revert(&[], ["x.exe"].into_iter(), &mut seen2), "no games configured");
    }
}

