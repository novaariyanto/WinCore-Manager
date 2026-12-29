//! Rule-based automation engine. Disabled by default (global switch in Settings, plus a
//! per-rule switch). Evaluated on the background monitoring tick; uses cooldowns and retry
//! limits so an action never loops, and every closing action goes through the protection
//! engine with `Actor::Automation` (essential, protected, unknown and whitelisted processes
//! are refused).

use crate::database::Db;
use crate::error::{AppError, AppResult};
use crate::logging::Risk;
use crate::models::{ProcessInfo, SafetyClass};
use rusqlite::params;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::time::Instant;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Condition {
    /// Target process CPU above `threshold` % for `min_duration_secs`.
    CpuAbove,
    /// Target process RAM above `threshold` MB while in the background for `min_duration_secs`.
    RamAboveIdle,
    /// Target process started.
    ProcessStarted,
    /// Target process exited (all instances).
    ProcessExited,
    /// Device switched to battery power.
    OnBattery,
    /// Device switched to AC power.
    OnAc,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    Notify,
    SetPriority,
    RequestClose,
    ApplyProfile,
    RestoreProfile,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Rule {
    #[serde(default)]
    pub id: i64,
    pub name: String,
    pub enabled: bool,
    pub target_exe: Option<String>,
    pub target_path: Option<String>,
    pub condition: Condition,
    pub threshold: Option<f64>,
    pub min_duration_secs: u64,
    pub action: Action,
    pub action_param: Option<String>,
    pub cooldown_secs: u64,
    pub max_retries: u32,
    #[serde(default)]
    pub last_executed_at: Option<i64>,
    #[serde(default)]
    pub execution_count: i64,
    #[serde(default)]
    pub risk_level: String,
}

impl Rule {
    pub fn compute_risk(&self) -> Risk {
        match self.action {
            Action::Notify => Risk::Low,
            Action::ApplyProfile | Action::RestoreProfile => Risk::Low,
            Action::SetPriority => Risk::Medium,
            Action::RequestClose => Risk::High,
        }
    }

    pub fn validate(&self) -> AppResult<()> {
        if self.name.trim().is_empty() || self.name.len() > 120 {
            return Err(AppError::invalid("rule name must be 1..120 characters"));
        }
        let needs_target = !matches!(self.condition, Condition::OnBattery | Condition::OnAc);
        if needs_target && self.target_exe.as_deref().unwrap_or("").trim().is_empty() && self.target_path.as_deref().unwrap_or("").trim().is_empty() {
            return Err(AppError::invalid("this condition needs a target executable or path"));
        }
        if let Some(e) = &self.target_exe {
            if e.contains(['\\', '/', ':']) || e.len() > 260 {
                return Err(AppError::invalid("target executable must be a file name such as app.exe"));
            }
        }
        if let Some(p) = &self.target_path {
            if p.len() > 1024 {
                return Err(AppError::invalid("target path too long"));
            }
        }
        match self.condition {
            Condition::CpuAbove => {
                let t = self.threshold.ok_or_else(|| AppError::invalid("CPU threshold required"))?;
                if !(1.0..=100.0).contains(&t) {
                    return Err(AppError::invalid("CPU threshold must be 1..100 %"));
                }
            }
            Condition::RamAboveIdle => {
                let t = self.threshold.ok_or_else(|| AppError::invalid("RAM threshold required"))?;
                if !(10.0..=262_144.0).contains(&t) {
                    return Err(AppError::invalid("RAM threshold must be 10..262144 MB"));
                }
            }
            _ => {}
        }
        if self.min_duration_secs > 86_400 {
            return Err(AppError::invalid("minimum duration must be <= 86400 s"));
        }
        if !(10..=604_800).contains(&self.cooldown_secs) {
            return Err(AppError::invalid("cooldown must be 10..604800 s"));
        }
        if self.max_retries == 0 || self.max_retries > 20 {
            return Err(AppError::invalid("retry limit must be 1..20"));
        }
        match self.action {
            Action::SetPriority => {
                let p = self.action_param.as_deref().unwrap_or("");
                if !matches!(p, "idle" | "below_normal" | "normal" | "above_normal") {
                    return Err(AppError::invalid("automation priority must be idle, below_normal, normal or above_normal"));
                }
            }
            Action::ApplyProfile => {
                if self.action_param.as_deref().unwrap_or("").is_empty() {
                    return Err(AppError::invalid("profile key required"));
                }
            }
            Action::RequestClose => {
                // Auto-closing requires an explicit, user-chosen target.
                if self.target_exe.is_none() && self.target_path.is_none() {
                    return Err(AppError::invalid("closing requires an explicit target application"));
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn matches(&self, p: &ProcessInfo) -> bool {
        if let Some(path) = self.target_path.as_deref().filter(|s| !s.is_empty()) {
            if let Some(pp) = &p.exe_path {
                return crate::utils::normalize_path(pp) == crate::utils::normalize_path(path);
            }
            return false;
        }
        match self.target_exe.as_deref().filter(|s| !s.is_empty()) {
            Some(e) => p.name.eq_ignore_ascii_case(e),
            None => false,
        }
    }
}

pub fn list_rules(db: &Db) -> AppResult<Vec<Rule>> {
    db.with(|c| {
        let mut st = c.prepare_cached(
            "SELECT id,name,enabled,target_exe,target_path,condition,threshold,min_duration_secs,action,action_param,cooldown_secs,max_retries,last_executed_at,execution_count,risk_level
             FROM automation_rules ORDER BY id",
        )?;
        let rows = st
            .query_map([], |r| {
                let cond: String = r.get(5)?;
                let act: String = r.get(8)?;
                Ok(Rule {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    enabled: r.get::<_, i64>(2)? != 0,
                    target_exe: r.get(3)?,
                    target_path: r.get(4)?,
                    condition: serde_json::from_value(serde_json::Value::String(cond)).unwrap_or(Condition::ProcessStarted),
                    threshold: r.get(6)?,
                    min_duration_secs: r.get::<_, i64>(7)? as u64,
                    action: serde_json::from_value(serde_json::Value::String(act)).unwrap_or(Action::Notify),
                    action_param: r.get(9)?,
                    cooldown_secs: r.get::<_, i64>(10)? as u64,
                    max_retries: r.get::<_, i64>(11)? as u32,
                    last_executed_at: r.get(12)?,
                    execution_count: r.get(13)?,
                    risk_level: r.get(14)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    })
}

fn enum_str<T: Serialize>(v: &T) -> String {
    serde_json::to_value(v).ok().and_then(|v| v.as_str().map(String::from)).unwrap_or_default()
}

pub fn save_rule(db: &Db, rule: &Rule) -> AppResult<Rule> {
    rule.validate()?;
    let now = crate::utils::time::now_ms();
    let risk = rule.compute_risk().as_str();
    let id = db.with(|c| {
        if rule.id > 0 {
            let n = c.execute(
                "UPDATE automation_rules SET name=?2,enabled=?3,target_exe=?4,target_path=?5,condition=?6,threshold=?7,min_duration_secs=?8,action=?9,action_param=?10,cooldown_secs=?11,max_retries=?12,risk_level=?13,updated_at=?14 WHERE id=?1",
                params![rule.id, rule.name, rule.enabled, rule.target_exe, rule.target_path, enum_str(&rule.condition), rule.threshold, rule.min_duration_secs as i64, enum_str(&rule.action), rule.action_param, rule.cooldown_secs as i64, rule.max_retries, risk, now],
            )?;
            if n == 0 {
                return Err(AppError::NotFound(format!("rule {}", rule.id)));
            }
            Ok(rule.id)
        } else {
            c.execute(
                "INSERT INTO automation_rules(name,enabled,target_exe,target_path,condition,threshold,min_duration_secs,action,action_param,cooldown_secs,max_retries,risk_level,created_at,updated_at)
                 VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?13)",
                params![rule.name, rule.enabled, rule.target_exe, rule.target_path, enum_str(&rule.condition), rule.threshold, rule.min_duration_secs as i64, enum_str(&rule.action), rule.action_param, rule.cooldown_secs as i64, rule.max_retries, risk, now],
            )?;
            Ok(c.last_insert_rowid())
        }
    })?;
    list_rules(db)?.into_iter().find(|r| r.id == id).ok_or_else(|| AppError::NotFound("rule".into()))
}

pub fn delete_rule(db: &Db, id: i64) -> AppResult<()> {
    db.with(|c| {
        c.execute("DELETE FROM automation_rules WHERE id=?1", [id])?;
        Ok(())
    })
}

pub fn replace_rules(db: &Db, rules: &[Rule]) -> AppResult<()> {
    for r in rules {
        r.validate()?;
    }
    db.tx(|tx| {
        tx.execute("DELETE FROM automation_rules", [])?;
        let now = crate::utils::time::now_ms();
        for r in rules {
            tx.execute(
                "INSERT INTO automation_rules(name,enabled,target_exe,target_path,condition,threshold,min_duration_secs,action,action_param,cooldown_secs,max_retries,risk_level,created_at,updated_at,execution_count)
                 VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?13,?14)",
                params![r.name, r.enabled, r.target_exe, r.target_path, enum_str(&r.condition), r.threshold, r.min_duration_secs as i64, enum_str(&r.action), r.action_param, r.cooldown_secs as i64, r.max_retries, r.compute_risk().as_str(), now, r.execution_count],
            )?;
        }
        Ok(())
    })
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryEntry {
    pub id: i64,
    pub rule_id: i64,
    pub executed_at: i64,
    pub target: Option<String>,
    pub action: String,
    pub result: String,
    pub message: Option<String>,
}

pub fn history(db: &Db, limit: u32) -> AppResult<Vec<HistoryEntry>> {
    db.with(|c| {
        let mut st =
            c.prepare_cached("SELECT id,rule_id,executed_at,target,action,result,message FROM automation_history ORDER BY executed_at DESC LIMIT ?1")?;
        let r = st
            .query_map([limit.min(5000)], |r| {
                Ok(HistoryEntry {
                    id: r.get(0)?,
                    rule_id: r.get(1)?,
                    executed_at: r.get(2)?,
                    target: r.get(3)?,
                    action: r.get(4)?,
                    result: r.get(5)?,
                    message: r.get(6)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(r)
    })
}

/// What the engine decided to do; executed by the caller (which owns the app state).
#[derive(Debug, Clone)]
pub struct Firing {
    pub rule: Rule,
    pub target: Option<ProcessInfo>,
}

/// In-memory evaluation state.
#[derive(Default)]
pub struct Runtime {
    since: HashMap<(i64, u32, String), Instant>,
    last_fired: HashMap<i64, Instant>,
    retries: HashMap<(i64, u32, String), u32>,
    running_before: HashMap<i64, bool>,
    on_battery_before: Option<bool>,
}

impl Runtime {
    /// Evaluates all enabled rules against the current snapshot. Pure with respect to the
    /// system: returns firings, never acts.
    pub fn evaluate(&mut self, rules: &[Rule], procs: &[ProcessInfo], on_battery: Option<bool>) -> Vec<Firing> {
        let now = Instant::now();
        let mut out = Vec::new();
        let battery_changed = match (self.on_battery_before, on_battery) {
            (Some(a), Some(b)) => a != b,
            _ => false,
        };
        for rule in rules.iter().filter(|r| r.enabled) {
            if let Some(t) = self.last_fired.get(&rule.id) {
                if t.elapsed().as_secs() < rule.cooldown_secs {
                    continue;
                }
            }
            let matching: Vec<&ProcessInfo> = procs.iter().filter(|p| rule.matches(p)).collect();
            let mut fire_target: Option<Option<ProcessInfo>> = None;
            match rule.condition {
                Condition::OnBattery => {
                    if battery_changed && on_battery == Some(true) {
                        fire_target = Some(None);
                    }
                }
                Condition::OnAc => {
                    if battery_changed && on_battery == Some(false) {
                        fire_target = Some(None);
                    }
                }
                Condition::ProcessStarted | Condition::ProcessExited => {
                    let running = !matching.is_empty();
                    let before = self.running_before.insert(rule.id, running);
                    if let Some(before) = before {
                        if rule.condition == Condition::ProcessStarted && running && !before {
                            fire_target = Some(matching.first().map(|p| (*p).clone()));
                        }
                        if rule.condition == Condition::ProcessExited && !running && before {
                            fire_target = Some(None);
                        }
                    }
                }
                Condition::CpuAbove | Condition::RamAboveIdle => {
                    let thr = rule.threshold.unwrap_or(f64::MAX);
                    let mut live = HashSet::new();
                    for p in &matching {
                        let key = (rule.id, p.pid, p.create_time.clone());
                        let over = match rule.condition {
                            Condition::CpuAbove => p.cpu as f64 >= thr,
                            _ => (p.working_set as f64 / 1_048_576.0) >= thr && !p.is_foreground && !p.has_window,
                        };
                        if over {
                            live.insert(key.clone());
                            let since = *self.since.entry(key.clone()).or_insert(now);
                            if now.duration_since(since).as_secs() >= rule.min_duration_secs && fire_target.is_none() {
                                let tries = self.retries.entry(key.clone()).or_insert(0);
                                if *tries < rule.max_retries {
                                    *tries += 1;
                                    fire_target = Some(Some((*p).clone()));
                                }
                            }
                        }
                    }
                    self.since.retain(|k, _| k.0 != rule.id || live.contains(k));
                }
            }
            if let Some(target) = fire_target {
                self.last_fired.insert(rule.id, now);
                out.push(Firing { rule: rule.clone(), target });
            }
        }
        self.on_battery_before = on_battery.or(self.on_battery_before);
        // Forget retries of processes that are gone.
        let alive: HashSet<(u32, String)> = procs.iter().map(|p| (p.pid, p.create_time.clone())).collect();
        self.retries.retain(|k, _| alive.contains(&(k.1, k.2.clone())));
        out
    }
}

pub fn record_execution(db: &Db, rule_id: i64, target: Option<&str>, action: Action, result: &str, message: Option<&str>) {
    let now = crate::utils::time::now_ms();
    let _ = db.with(|c| {
        c.execute(
            "INSERT INTO automation_history(rule_id,executed_at,target,action,result,message) VALUES(?1,?2,?3,?4,?5,?6)",
            params![rule_id, now, target, enum_str(&action), result, message],
        )?;
        c.execute("UPDATE automation_rules SET last_executed_at=?2, execution_count=execution_count+1 WHERE id=?1", params![rule_id, now])?;
        // History retention: keep the most recent 5000 entries.
        c.execute("DELETE FROM automation_history WHERE id NOT IN (SELECT id FROM automation_history ORDER BY id DESC LIMIT 5000)", [])?;
        Ok(())
    });
}

/// Extra safety gate for closing actions fired by automation.
pub fn may_auto_close(p: &ProcessInfo) -> AppResult<()> {
    if p.classification.protected {
        return Err(AppError::Protected("protected process".into()));
    }
    if p.whitelisted {
        return Err(AppError::Protected("whitelisted application".into()));
    }
    match p.classification.safety {
        SafetyClass::Optional | SafetyClass::ResourceIntensive => Ok(()),
        SafetyClass::Unknown => Err(AppError::Protected("unknown processes are never closed automatically".into())),
        _ => Err(AppError::Protected("only optional applications can be closed automatically".into())),
    }
}

pub fn examples() -> Vec<Rule> {
    let base = |name: &str, cond, action| Rule {
        id: 0,
        name: name.into(),
        enabled: false,
        target_exe: None,
        target_path: None,
        condition: cond,
        threshold: None,
        min_duration_secs: 0,
        action,
        action_param: None,
        cooldown_secs: 300,
        max_retries: 3,
        last_executed_at: None,
        execution_count: 0,
        risk_level: String::new(),
    };
    vec![
        Rule {
            target_exe: Some("app.exe".into()),
            threshold: Some(50.0),
            min_duration_secs: 120,
            ..base("Notify when app.exe uses >50% CPU for 2 minutes", Condition::CpuAbove, Action::Notify)
        },
        Rule {
            target_exe: Some("app.exe".into()),
            threshold: Some(500.0),
            min_duration_secs: 600,
            ..base("Recommend when app.exe uses >500 MB while idle 10 min", Condition::RamAboveIdle, Action::Notify)
        },
        Rule {
            target_exe: Some("game.exe".into()),
            action_param: Some("gaming".into()),
            cooldown_secs: 30,
            ..base("Gaming Mode when game.exe starts", Condition::ProcessStarted, Action::ApplyProfile)
        },
        Rule {
            target_exe: Some("game.exe".into()),
            cooldown_secs: 30,
            ..base("Restore profile when game.exe closes", Condition::ProcessExited, Action::RestoreProfile)
        },
        Rule {
            target_exe: Some("code.exe".into()),
            action_param: Some("developer".into()),
            cooldown_secs: 60,
            ..base("Developer Mode when VS Code opens", Condition::ProcessStarted, Action::ApplyProfile)
        },
        Rule {
            action_param: Some("battery_saver".into()),
            cooldown_secs: 60,
            ..base("Battery Saver on battery power", Condition::OnBattery, Action::ApplyProfile)
        },
        Rule { cooldown_secs: 60, ..base("Restore profile on AC power", Condition::OnAc, Action::RestoreProfile) },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::*;

    fn proc(name: &str, pid: u32, cpu: f32, ws_mb: u64) -> ProcessInfo {
        ProcessInfo {
            pid,
            ppid: None,
            name: name.into(),
            exe_path: Some(format!(r"C:\Apps\{name}")),
            publisher: Some("Vendor".into()),
            description: None,
            user: None,
            session_id: Some(1),
            cpu,
            working_set: ws_mb << 20,
            private_bytes: None,
            disk_read_bps: 0,
            disk_write_bps: 0,
            threads: 1,
            handles: None,
            start_time: None,
            create_time: "1".into(),
            priority: None,
            architecture: None,
            signature: SignatureInfo::unchecked(),
            classification: Classification {
                category: AppCategory::Background,
                safety: SafetyClass::Optional,
                protected: false,
                reasons: vec![],
                recommendation: None,
                description: None,
            },
            status: "running".into(),
            has_window: false,
            is_foreground: false,
            services: vec![],
            whitelisted: false,
            accessible: true,
        }
    }

    fn rule(cond: Condition) -> Rule {
        let mut r = examples()[0].clone();
        r.id = 1;
        r.enabled = true;
        r.condition = cond;
        r.min_duration_secs = 0;
        r.cooldown_secs = 10;
        r
    }

    #[test]
    fn defaults_are_disabled_and_valid() {
        for r in examples() {
            assert!(!r.enabled);
            r.validate().unwrap();
        }
    }

    #[test]
    fn cpu_rule_fires_once_then_cooldown() {
        let mut rt = Runtime::default();
        let r = rule(Condition::CpuAbove);
        let ps = vec![proc("app.exe", 10, 80.0, 50)];
        assert_eq!(rt.evaluate(std::slice::from_ref(&r), &ps, None).len(), 1);
        assert_eq!(rt.evaluate(std::slice::from_ref(&r), &ps, None).len(), 0, "cooldown prevents repeat");
        let low = vec![proc("app.exe", 10, 1.0, 50)];
        rt.last_fired.clear();
        assert_eq!(rt.evaluate(&[r], &low, None).len(), 0);
    }

    #[test]
    fn retry_limit_stops_repeated_kills() {
        let mut rt = Runtime::default();
        let mut r = rule(Condition::CpuAbove);
        r.max_retries = 2;
        let ps = vec![proc("app.exe", 10, 80.0, 50)];
        let mut fired = 0;
        for _ in 0..5 {
            rt.last_fired.clear();
            fired += rt.evaluate(std::slice::from_ref(&r), &ps, None).len();
        }
        assert_eq!(fired, 2);
    }

    #[test]
    fn start_and_exit_transitions() {
        let mut rt = Runtime::default();
        let mut start = rule(Condition::ProcessStarted);
        start.id = 2;
        start.target_exe = Some("game.exe".into());
        let mut exit = start.clone();
        exit.id = 3;
        exit.condition = Condition::ProcessExited;
        let rules = vec![start, exit];
        assert!(rt.evaluate(&rules, &[], None).is_empty(), "first tick only records state");
        let f = rt.evaluate(&rules, &[proc("game.exe", 5, 1.0, 10)], None);
        assert_eq!(f.len(), 1);
        assert_eq!(f[0].rule.id, 2);
        let f = rt.evaluate(&rules, &[], None);
        assert_eq!(f.len(), 1);
        assert_eq!(f[0].rule.id, 3);
    }

    #[test]
    fn battery_transitions() {
        let mut rt = Runtime::default();
        let mut r = rule(Condition::OnBattery);
        r.target_exe = None;
        assert!(rt.evaluate(std::slice::from_ref(&r), &[], Some(false)).is_empty());
        assert_eq!(rt.evaluate(&[r], &[], Some(true)).len(), 1);
    }

    #[test]
    fn auto_close_gate() {
        let mut p = proc("app.exe", 1, 0.0, 10);
        assert!(may_auto_close(&p).is_ok());
        p.whitelisted = true;
        assert!(may_auto_close(&p).is_err());
        p.whitelisted = false;
        p.classification.safety = SafetyClass::Unknown;
        assert!(may_auto_close(&p).is_err());
        p.classification.safety = SafetyClass::Essential;
        assert!(may_auto_close(&p).is_err());
    }

    #[test]
    fn rules_persist() {
        let db = Db::open_in_memory().unwrap();
        let r = save_rule(&db, &examples()[2]).unwrap();
        assert!(r.id > 0);
        assert_eq!(list_rules(&db).unwrap().len(), 1);
        record_execution(&db, r.id, Some("game.exe"), Action::ApplyProfile, "success", None);
        assert_eq!(list_rules(&db).unwrap()[0].execution_count, 1);
        assert_eq!(history(&db, 10).unwrap().len(), 1);
        let mut bad = r.clone();
        bad.max_retries = 0;
        assert!(save_rule(&db, &bad).is_err());
    }
}
