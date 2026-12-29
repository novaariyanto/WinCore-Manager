use super::{blocking, St};
use crate::error::{AppError, AppResult};
use crate::ipc::PrivilegedOp;
use crate::logging::{self, Activity, Risk};
use crate::models::{AppCategory, Classification, ProcessInfo, ProcessRef, SafetyClass, SignatureInfo};
use crate::process_manager::actions::{self, CloseResult};
use crate::protection::{self, Actor, ProtectionLevel};
use crate::state::{verdict_of, AppState};
use serde::Serialize;
use std::collections::HashMap;

fn find(s: &AppState, r: &ProcessRef) -> AppResult<ProcessInfo> {
    let get = |s: &AppState| s.engine.lock().list.iter().find(|p| p.pid == r.pid && p.create_time == r.create_time).cloned();
    if let Some(p) = get(s) {
        return Ok(p);
    }
    s.tick();
    get(s).ok_or_else(|| AppError::NotFound(format!("process {} is no longer running", r.pid)))
}

/// Protection gate for interactive actions.
fn authorize(s: &AppState, r: &ProcessRef, acknowledged: bool) -> AppResult<ProcessInfo> {
    let p = find(s, r)?;
    let v = verdict_of(&p);
    protection::authorize(&v, Actor::User, acknowledged, p.whitelisted, false)?;
    if p.classification.safety == SafetyClass::Essential && !acknowledged {
        return Err(AppError::ConfirmationRequired(format!("{} is an essential process", p.name)));
    }
    Ok(p)
}

fn risk_of(c: &Classification) -> Risk {
    match c.safety {
        SafetyClass::Protected => Risk::Critical,
        SafetyClass::Essential => Risk::High,
        SafetyClass::Unknown => Risk::Medium,
        _ => Risk::Low,
    }
}

fn log(s: &AppState, action: &str, p: &ProcessInfo, prev: Option<String>, new: Option<String>, res: &AppResult<impl Sized>) {
    logging::record(
        &s.db,
        Activity {
            action,
            target: Some(p.exe_path.clone().unwrap_or_else(|| p.name.clone())),
            target_pid: Some(p.pid),
            executed_by: "user",
            module: "process",
            previous_value: prev,
            new_value: new,
            risk: Some(risk_of(&p.classification)),
        },
        res,
    );
}

#[tauri::command]
pub async fn get_processes(state: St<'_>) -> AppResult<Vec<ProcessInfo>> {
    Ok(state.engine.lock().list.clone())
}

#[tauri::command]
pub async fn refresh_processes(state: St<'_>) -> AppResult<Vec<ProcessInfo>> {
    blocking(&state, |s| {
        s.tick();
        Ok(s.engine.lock().list.clone())
    })
    .await
}

#[tauri::command]
pub async fn get_process_icon(state: St<'_>, path: String) -> AppResult<Option<String>> {
    if path.len() > 1024 || !path.to_lowercase().ends_with(".exe") {
        return Ok(None);
    }
    blocking(&state, move |_| Ok(crate::process_manager::icons::icon_data_url(&path))).await
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProcessDetails {
    pub info: ProcessInfo,
    pub command_line: Vec<String>,
    pub version: crate::process_manager::win::VersionInfo,
    pub signature: SignatureInfo,
    pub affinity: Option<u64>,
    pub system_affinity: Option<u64>,
    pub parent_name: Option<String>,
    pub children: Vec<(u32, String)>,
    pub protection: protection::Verdict,
    pub observed_secs: u64,
}

#[tauri::command]
pub async fn get_process_details(state: St<'_>, process: ProcessRef) -> AppResult<ProcessDetails> {
    blocking(&state, move |s| {
        let info = find(&s, &process)?;
        let sig = info.exe_path.as_deref().map(crate::process_manager::signature::verify).unwrap_or_else(SignatureInfo::unchecked);
        let version = info.exe_path.as_deref().map(crate::process_manager::win::version_info).unwrap_or_default();
        let (aff, sys_aff) = actions::get_affinity(&process).map(|(a, b)| (Some(a), Some(b))).unwrap_or((None, None));
        let (cmd, parent, children, observed) = {
            let eng = s.engine.lock();
            let parent = info.ppid.and_then(|pp| eng.find(pp)).map(|p| p.name.clone());
            let children = eng.list.iter().filter(|c| c.ppid == Some(info.pid)).map(|c| (c.pid, c.name.clone())).collect();
            (eng.command_line(info.pid), parent, children, eng.observed_secs(info.pid))
        };
        let protection = verdict_of(&info);
        Ok(ProcessDetails {
            info,
            command_line: cmd,
            version,
            signature: sig,
            affinity: aff,
            system_affinity: sys_aff,
            parent_name: parent,
            children,
            protection,
            observed_secs: observed,
        })
    })
    .await
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EndResult {
    /// closed | terminated | needs_force | needs_elevation
    pub result: String,
    pub message: String,
}

fn end_one(s: &AppState, r: &ProcessRef, force: bool, acknowledged: bool) -> AppResult<EndResult> {
    let p = authorize(s, r, acknowledged)?;
    let timeout = s.settings.read().graceful_timeout_ms as u32;
    let graceful = actions::request_close(r, timeout);
    let res: AppResult<EndResult> = match graceful {
        Ok(CloseResult::Exited) => Ok(EndResult { result: "closed".into(), message: format!("{} closed gracefully", p.name) }),
        Ok(other) if !force => Ok(EndResult {
            result: "needs_force".into(),
            message: match other {
                CloseResult::StillRunning => format!("{} did not close (it may be asking to save work). Force termination?", p.name),
                _ => format!("{} has no window to close gracefully. Force termination?", p.name),
            },
        }),
        Ok(_) | Err(AppError::AccessDenied(_)) if force => match actions::terminate(r) {
            Ok(_) => Ok(EndResult { result: "terminated".into(), message: format!("{} terminated", p.name) }),
            Err(AppError::AccessDenied(m)) if !crate::utils::win::is_elevated() => Ok(EndResult { result: "needs_elevation".into(), message: m }),
            Err(e) => Err(e),
        },
        Err(AppError::AccessDenied(m)) if !crate::utils::win::is_elevated() => Ok(EndResult { result: "needs_elevation".into(), message: m }),
        Err(e) => Err(e),
        Ok(_) => unreachable!(),
    };
    log(s, if force { "terminate_process" } else { "end_process" }, &p, None, res.as_ref().ok().map(|r| r.result.clone()), &res);
    res
}

#[tauri::command]
pub async fn end_process(state: St<'_>, process: ProcessRef, force: bool, acknowledged: bool) -> AppResult<EndResult> {
    blocking(&state, move |s| end_one(&s, &process, force, acknowledged)).await
}

#[tauri::command]
pub async fn end_process_elevated(state: St<'_>, process: ProcessRef, acknowledged: bool) -> AppResult<EndResult> {
    blocking(&state, move |s| {
        let p = authorize(&s, &process, acknowledged)?;
        let out = crate::security::run_privileged(vec![PrivilegedOp::ProcessTerminate { process: process.clone(), acknowledged }])?;
        let o = out.into_iter().next().ok_or_else(|| AppError::Other("no result".into()))?;
        let res = if o.success { Ok(EndResult { result: "terminated".into(), message: o.message }) } else { Err(AppError::Other(o.message)) };
        log(&s, "terminate_process_elevated", &p, None, None, &res);
        res
    })
    .await
}

#[tauri::command]
pub async fn end_process_tree(state: St<'_>, process: ProcessRef, force: bool, acknowledged: bool) -> AppResult<Vec<crate::models::ActionOutcome>> {
    blocking(&state, move |s| {
        let root = authorize(&s, &process, acknowledged)?;
        let list = s.engine.lock().list.clone();
        // Descendants; a child must have started after its parent (guards against PID reuse).
        let mut order = Vec::new();
        let mut stack = vec![root.clone()];
        while let Some(cur) = stack.pop() {
            for c in list.iter().filter(|c| c.ppid == Some(cur.pid) && c.pid != cur.pid) {
                let newer = match (c.start_time, cur.start_time) {
                    (Some(a), Some(b)) => a >= b,
                    _ => true,
                };
                if newer && !order.iter().any(|o: &ProcessInfo| o.pid == c.pid) {
                    stack.push(c.clone());
                    order.push(c.clone());
                }
            }
        }
        let mut out = Vec::new();
        // Children first (deepest last discovered first), then the root.
        for c in order.iter().rev() {
            let r = c.to_ref();
            let res = end_one(&s, &r, true, acknowledged);
            out.push(match res {
                Ok(e) => crate::models::ActionOutcome {
                    target: format!("{} ({})", c.name, c.pid),
                    success: e.result == "closed" || e.result == "terminated",
                    code: None,
                    message: e.message,
                },
                Err(e) => crate::models::ActionOutcome::err(format!("{} ({})", c.name, c.pid), &e),
            });
        }
        let res = end_one(&s, &process, force, acknowledged);
        out.push(match res {
            Ok(e) => crate::models::ActionOutcome {
                target: format!("{} ({})", root.name, root.pid),
                success: e.result == "closed" || e.result == "terminated",
                code: (e.result == "needs_force").then(|| "NEEDS_FORCE".into()),
                message: e.message,
            },
            Err(e) => crate::models::ActionOutcome::err(format!("{} ({})", root.name, root.pid), &e),
        });
        Ok(out)
    })
    .await
}

#[tauri::command]
pub async fn restart_process(state: St<'_>, process: ProcessRef, force: bool, acknowledged: bool) -> AppResult<u32> {
    blocking(&state, move |s| {
        let p = authorize(&s, &process, acknowledged)?;
        let args = s.engine.lock().command_line(process.pid);
        let timeout = s.settings.read().graceful_timeout_ms as u32;
        let res = actions::restart(&process, &args, force, timeout);
        log(&s, "restart_process", &p, None, res.as_ref().ok().map(|pid| format!("new pid {pid}")), &res);
        res
    })
    .await
}

#[tauri::command]
pub async fn suspend_process(state: St<'_>, process: ProcessRef, acknowledged: bool) -> AppResult<u32> {
    blocking(&state, move |s| {
        let p = authorize(&s, &process, acknowledged)?;
        // Suspending a process that owns a visible window freezes it; only suspend when the user
        // acknowledged that, and never essential system/session components.
        if p.classification.safety == SafetyClass::Essential {
            return Err(AppError::Protected("essential processes cannot be suspended".into()));
        }
        let res = actions::suspend(&process);
        if res.is_ok() {
            let ct: u64 = process.create_time.parse().unwrap_or(0);
            s.engine.lock().suspended.insert((process.pid, ct));
        }
        log(&s, "suspend_process", &p, None, None, &res);
        res
    })
    .await
}

#[tauri::command]
pub async fn resume_process(state: St<'_>, process: ProcessRef) -> AppResult<u32> {
    blocking(&state, move |s| {
        let p = find(&s, &process)?;
        let res = actions::resume(&process);
        if res.is_ok() {
            let ct: u64 = process.create_time.parse().unwrap_or(0);
            s.engine.lock().suspended.remove(&(process.pid, ct));
        }
        log(&s, "resume_process", &p, None, None, &res);
        res
    })
    .await
}

#[tauri::command]
pub async fn set_process_priority(state: St<'_>, process: ProcessRef, priority: String, acknowledged: bool) -> AppResult<String> {
    blocking(&state, move |s| {
        let p = authorize(&s, &process, acknowledged)?;
        if priority == "high" && !acknowledged {
            return Err(AppError::ConfirmationRequired("High priority can make other applications less responsive".into()));
        }
        let res = actions::set_priority(&process, &priority);
        let res = match res {
            Err(AppError::AccessDenied(_)) if !crate::utils::win::is_elevated() => {
                let out = crate::security::run_privileged(vec![PrivilegedOp::ProcessSetPriority {
                    process: process.clone(),
                    priority: priority.clone(),
                    acknowledged,
                }])?;
                match out.into_iter().next() {
                    Some(o) if o.success => Ok(o.message),
                    Some(o) => Err(AppError::Other(o.message)),
                    None => Err(AppError::Other("no result".into())),
                }
            }
            other => other,
        };
        log(&s, "set_priority", &p, res.as_ref().ok().cloned(), Some(priority.clone()), &res);
        res
    })
    .await
}

#[tauri::command]
pub async fn set_process_affinity(state: St<'_>, process: ProcessRef, mask: String, acknowledged: bool) -> AppResult<String> {
    let mask: u64 = mask.parse().map_err(|_| AppError::invalid("mask must be a decimal number"))?;
    blocking(&state, move |s| {
        let p = authorize(&s, &process, acknowledged)?;
        let res = actions::set_affinity(&process, mask).map(|prev| prev.to_string());
        log(&s, "set_affinity", &p, res.as_ref().ok().cloned(), Some(mask.to_string()), &res);
        res
    })
    .await
}

#[tauri::command]
pub async fn open_file_location(state: St<'_>, path: String) -> AppResult<()> {
    if path.len() > 2048 {
        return Err(AppError::invalid("path"));
    }
    blocking(&state, move |_| actions::reveal_in_explorer(&path)).await
}

#[tauri::command]
pub async fn verify_signature(state: St<'_>, path: String) -> AppResult<SignatureInfo> {
    if path.len() > 2048 {
        return Err(AppError::invalid("path"));
    }
    blocking(&state, move |_| Ok(crate::process_manager::signature::verify(&path))).await
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct BackgroundApp {
    pub key: String,
    pub name: String,
    pub exe_path: Option<String>,
    pub publisher: Option<String>,
    pub process_count: usize,
    pub child_count: usize,
    pub cpu: f32,
    pub working_set: u64,
    pub background_secs: u64,
    pub category: AppCategory,
    pub safety: SafetyClass,
    pub protected: bool,
    pub whitelisted: bool,
    pub recommendation: String,
    pub reasons: Vec<String>,
    pub risk: Risk,
    pub processes: Vec<ProcessRef>,
    pub has_window: bool,
}

#[tauri::command]
pub async fn get_background_apps(state: St<'_>) -> AppResult<Vec<BackgroundApp>> {
    blocking(&state, |s| {
        let list = s.engine.lock().list.clone();
        let eng = s.engine.lock();
        let mut groups: HashMap<String, Vec<&ProcessInfo>> = HashMap::new();
        for p in &list {
            let key = p.exe_path.as_deref().map(crate::utils::normalize_path).unwrap_or_else(|| format!("name:{}", p.name.to_lowercase()));
            groups.entry(key).or_default().push(p);
        }
        let mut out = Vec::new();
        for (key, members) in groups {
            if members.iter().any(|m| m.is_foreground) {
                continue;
            }
            let pids: std::collections::HashSet<u32> = members.iter().map(|m| m.pid).collect();
            let root = members.iter().copied().find(|m| m.ppid.map(|pp| !pids.contains(&pp)).unwrap_or(true)).unwrap_or(members[0]);
            let worst = members.iter().map(|m| m.classification.safety).min().unwrap_or(SafetyClass::Unknown);
            let protected = members.iter().any(|m| m.classification.protected);
            let mut reasons: Vec<String> = root.classification.reasons.clone();
            reasons.dedup();
            let has_window = members.iter().any(|m| m.has_window);
            out.push(BackgroundApp {
                key,
                name: root.description.clone().filter(|d| !d.is_empty()).unwrap_or_else(|| root.name.clone()),
                exe_path: root.exe_path.clone(),
                publisher: root.publisher.clone(),
                process_count: members.len(),
                child_count: members.len().saturating_sub(1),
                cpu: members.iter().map(|m| m.cpu).sum(),
                working_set: members.iter().map(|m| m.working_set).sum(),
                background_secs: eng.observed_secs(root.pid),
                category: if has_window { AppCategory::User } else { root.classification.category },
                safety: worst,
                protected,
                whitelisted: members.iter().any(|m| m.whitelisted),
                recommendation: root.classification.recommendation.clone().unwrap_or_default(),
                reasons,
                risk: risk_of(&Classification { safety: worst, ..root.classification.clone() }),
                processes: members.iter().map(|m| m.to_ref()).collect(),
                has_window,
            });
        }
        out.sort_by_key(|p| std::cmp::Reverse(p.working_set));
        Ok(out)
    })
    .await
}

/// Batch close for background apps that pass the safety policy (manual, user-confirmed).
#[tauri::command]
pub async fn close_background_apps(state: St<'_>, processes: Vec<ProcessRef>, force: bool) -> AppResult<Vec<crate::models::ActionOutcome>> {
    if processes.len() > 500 {
        return Err(AppError::invalid("too many processes"));
    }
    blocking(&state, move |s| {
        Ok(processes
            .iter()
            .map(|r| {
                // Batch operations never include essential components (no blanket acknowledgment).
                match end_one(&s, r, force, false) {
                    Ok(e) => crate::models::ActionOutcome {
                        target: format!("pid {}", r.pid),
                        success: e.result == "closed" || e.result == "terminated",
                        code: (e.result != "closed" && e.result != "terminated").then(|| e.result.to_uppercase()),
                        message: e.message,
                    },
                    Err(e) => crate::models::ActionOutcome::err(format!("pid {}", r.pid), &e),
                }
            })
            .collect())
    })
    .await
}

#[tauri::command]
pub async fn export_processes_csv(state: St<'_>, path: String) -> AppResult<usize> {
    blocking(&state, move |s| {
        let list = s.engine.lock().list.clone();
        let mut out = String::from("Name,PID,Parent PID,Publisher,User,Session,CPU %,Working Set (bytes),Private (bytes),Disk Read B/s,Disk Write B/s,Threads,Handles,Start Time,Priority,Architecture,Path,Signature,Signer,Category,Safety,Status\r\n");
        use super::csv_escape as e;
        for p in &list {
            out.push_str(&format!(
                "{},{},{},{},{},{},{:.2},{},{},{},{},{},{},{},{},{},{},{:?},{},{:?},{:?},{}\r\n",
                e(&p.name),
                p.pid,
                p.ppid.map(|x| x.to_string()).unwrap_or_default(),
                e(p.publisher.as_deref().unwrap_or("")),
                e(p.user.as_deref().unwrap_or("")),
                p.session_id.map(|x| x.to_string()).unwrap_or_default(),
                p.cpu,
                p.working_set,
                p.private_bytes.map(|x| x.to_string()).unwrap_or_default(),
                p.disk_read_bps,
                p.disk_write_bps,
                p.threads,
                p.handles.map(|x| x.to_string()).unwrap_or_default(),
                p.start_time.map(crate::utils::time::unix_ms_to_rfc3339).unwrap_or_default(),
                p.priority.as_deref().unwrap_or(""),
                p.architecture.as_deref().unwrap_or(""),
                e(p.exe_path.as_deref().unwrap_or("")),
                p.signature.state,
                e(p.signature.signer.as_deref().unwrap_or("")),
                p.classification.category,
                p.classification.safety,
                p.status
            ));
        }
        super::write_user_file(&path, &["csv"], out.as_bytes())?;
        Ok(list.len())
    })
    .await
}

#[tauri::command]
pub async fn get_protection_info() -> AppResult<serde_json::Value> {
    Ok(serde_json::json!({
        "criticalProcesses": protection::CRITICAL_PROCESSES,
        "securityProcesses": protection::SECURITY_PROCESSES,
        "driverProcesses": protection::DRIVER_PROCESSES,
        "antiCheatProcesses": protection::ANTI_CHEAT_PROCESSES,
        "protectedServices": protection::PROTECTED_SERVICES,
        "protectedTaskFolders": protection::PROTECTED_TASK_PREFIXES,
        "canBeDisabled": false,
        "levels": [ProtectionLevel::Protected, ProtectionLevel::Essential, ProtectionLevel::None],
    }))
}
