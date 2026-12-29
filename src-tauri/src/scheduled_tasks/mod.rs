//! Scheduled Tasks via the Task Scheduler 2.0 COM API (ITaskService).

use crate::error::{AppError, AppResult};
use crate::protection::{self, Verdict};
use crate::utils::time::ole_date_to_rfc3339;
use crate::utils::win::ComGuard;
use serde::{Deserialize, Serialize};
use windows::core::{Interface, BSTR};
use windows::Win32::Foundation::{VARIANT_FALSE, VARIANT_TRUE};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
use windows::Win32::System::TaskScheduler::*;
use windows::Win32::System::Variant::VARIANT;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskInfo {
    pub name: String,
    pub path: String,
    pub folder: String,
    pub description: Option<String>,
    pub author: Option<String>,
    pub status: String,
    pub enabled: bool,
    pub triggers: Vec<String>,
    pub logon_or_boot: bool,
    pub next_run: Option<String>,
    pub last_run: Option<String>,
    pub last_result: i32,
    pub last_result_text: String,
    pub action: Option<String>,
    pub publisher: Option<String>,
    pub protection: Verdict,
    pub risk: String,
}

fn service() -> AppResult<ITaskService> {
    unsafe {
        let s: ITaskService = CoCreateInstance(&TaskScheduler, None, CLSCTX_INPROC_SERVER)?;
        let v = VARIANT::default();
        s.Connect(&v, &v, &v, &v)?;
        Ok(s)
    }
}

fn state_str(s: TASK_STATE) -> &'static str {
    match s {
        TASK_STATE_DISABLED => "disabled",
        TASK_STATE_QUEUED => "queued",
        TASK_STATE_READY => "ready",
        TASK_STATE_RUNNING => "running",
        _ => "unknown",
    }
}

fn trigger_str(t: TASK_TRIGGER_TYPE2) -> &'static str {
    match t {
        TASK_TRIGGER_EVENT => "On event",
        TASK_TRIGGER_TIME => "One time",
        TASK_TRIGGER_DAILY => "Daily",
        TASK_TRIGGER_WEEKLY => "Weekly",
        TASK_TRIGGER_MONTHLY => "Monthly",
        TASK_TRIGGER_MONTHLYDOW => "Monthly (day of week)",
        TASK_TRIGGER_IDLE => "On idle",
        TASK_TRIGGER_REGISTRATION => "On registration",
        TASK_TRIGGER_BOOT => "At startup",
        TASK_TRIGGER_LOGON => "At log on",
        TASK_TRIGGER_SESSION_STATE_CHANGE => "On session change",
        TASK_TRIGGER_CUSTOM_TRIGGER_01 => "Custom",
        _ => "Other",
    }
}

pub fn result_text(code: i32) -> String {
    match code as u32 {
        0 => "The operation completed successfully".into(),
        0x0004_1300 => "Task is ready to run".into(),
        0x0004_1301 => "Task is currently running".into(),
        0x0004_1302 => "Task is disabled".into(),
        0x0004_1303 => "Task has not yet run".into(),
        0x0004_1304 => "No more runs scheduled".into(),
        0x0004_1306 => "Task was terminated by the user".into(),
        0x8004_1326 => "Task is disabled".into(),
        0x8007_0005 => "Access denied".into(),
        0x8004_1309 => "A task's trigger is not found".into(),
        0x8004_131F => "An instance of this task is already running".into(),
        0x800710E0 => "The operator or administrator has refused the request".into(),
        c => format!("{c:#010x}"),
    }
}

unsafe fn bstr_out(f: impl FnOnce(*mut BSTR) -> windows::core::Result<()>) -> Option<String> {
    let mut b = BSTR::new();
    f(&mut b).ok()?;
    let s = b.to_string();
    (!s.is_empty()).then_some(s)
}

unsafe fn describe(task: &IRegisteredTask, folder: &str) -> AppResult<TaskInfo> {
    let name = task.Name()?.to_string();
    let path = task.Path()?.to_string();
    let state = task.State().unwrap_or(TASK_STATE_UNKNOWN);
    let enabled = task.Enabled().map(|v| v.as_bool()).unwrap_or(false);
    let next = task.NextRunTime().ok().and_then(ole_date_to_rfc3339);
    let last = task.LastRunTime().ok().and_then(ole_date_to_rfc3339);
    let last_result = task.LastTaskResult().unwrap_or(0);
    let mut description = None;
    let mut author = None;
    let mut triggers = Vec::new();
    let mut logon_or_boot = false;
    let mut action = None;
    if let Ok(def) = task.Definition() {
        if let Ok(ri) = def.RegistrationInfo() {
            description = bstr_out(|p| ri.Description(p)).filter(|d| !d.starts_with('$'));
            author = bstr_out(|p| ri.Author(p)).filter(|a| !a.starts_with('$'));
        }
        if let Ok(tc) = def.Triggers() {
            let mut n = 0;
            let _ = tc.Count(&mut n);
            for i in 1..=n {
                if let Ok(t) = tc.get_Item(i) {
                    let mut ty = TASK_TRIGGER_TYPE2(0);
                    if t.Type(&mut ty).is_ok() {
                        if ty == TASK_TRIGGER_LOGON || ty == TASK_TRIGGER_BOOT {
                            logon_or_boot = true;
                        }
                        triggers.push(trigger_str(ty).to_string());
                    }
                }
            }
        }
        if let Ok(ac) = def.Actions() {
            let mut n = 0;
            let _ = ac.Count(&mut n);
            for i in 1..=n {
                if let Ok(a) = ac.get_Item(i) {
                    let mut ty = TASK_ACTION_TYPE(0);
                    if a.Type(&mut ty).is_ok() && ty == TASK_ACTION_EXEC {
                        if let Ok(ex) = a.cast::<IExecAction>() {
                            let p = bstr_out(|b| ex.Path(b)).unwrap_or_default();
                            let args = bstr_out(|b| ex.Arguments(b)).unwrap_or_default();
                            action = Some(if args.is_empty() { p } else { format!("{p} {args}") });
                            break;
                        }
                    } else if action.is_none() && ty == TASK_ACTION_COM_HANDLER {
                        action = Some("COM handler".into());
                    }
                }
            }
        }
    }
    let protection = protection::check_task(&path);
    let exe = action.as_deref().and_then(crate::utils::executable_from_command);
    let publisher = exe
        .as_deref()
        .filter(|e| std::path::Path::new(e).exists())
        .and_then(|e| crate::process_manager::win::version_info(e).company)
        .or_else(|| author.clone());
    let risk = match protection.level {
        protection::ProtectionLevel::Protected => "critical",
        protection::ProtectionLevel::Essential => "high",
        protection::ProtectionLevel::None => "low",
    }
    .to_string();
    Ok(TaskInfo {
        name,
        path,
        folder: folder.to_string(),
        description,
        author,
        status: state_str(state).into(),
        enabled,
        triggers,
        logon_or_boot,
        next_run: next,
        last_run: last,
        last_result,
        last_result_text: result_text(last_result),
        action,
        publisher,
        protection,
        risk,
    })
}

unsafe fn walk(folder: &ITaskFolder, out: &mut Vec<TaskInfo>, depth: u32) {
    if depth > 16 {
        return;
    }
    let fpath = folder.Path().map(|b| b.to_string()).unwrap_or_default();
    if let Ok(tasks) = folder.GetTasks(TASK_ENUM_HIDDEN.0) {
        let n = tasks.Count().unwrap_or(0);
        for i in 1..=n {
            if let Ok(t) = tasks.get_Item(&VARIANT::from(i)) {
                if let Ok(info) = describe(&t, &fpath) {
                    out.push(info);
                }
            }
        }
    }
    if let Ok(subs) = folder.GetFolders(0) {
        let n = subs.Count().unwrap_or(0);
        for i in 1..=n {
            if let Ok(f) = subs.get_Item(&VARIANT::from(i)) {
                walk(&f, out, depth + 1);
            }
        }
    }
}

pub fn list() -> AppResult<Vec<TaskInfo>> {
    let _com = ComGuard::new()?;
    unsafe {
        let s = service()?;
        let root = s.GetFolder(&BSTR::from("\\"))?;
        let mut out = Vec::new();
        walk(&root, &mut out, 0);
        Ok(out)
    }
}

pub fn validate_path(path: &str) -> AppResult<()> {
    if !path.starts_with('\\') || path.len() > 1024 || path.contains('\0') || path.contains("..") {
        return Err(AppError::invalid("invalid task path"));
    }
    Ok(())
}

unsafe fn open_task(s: &ITaskService, path: &str) -> AppResult<IRegisteredTask> {
    validate_path(path)?;
    let (folder, name) = path.rsplit_once('\\').ok_or_else(|| AppError::invalid("invalid task path"))?;
    let folder = if folder.is_empty() { "\\" } else { folder };
    let f = s.GetFolder(&BSTR::from(folder)).map_err(|_| AppError::NotFound(format!("task folder {folder}")))?;
    f.GetTask(&BSTR::from(name)).map_err(|_| AppError::NotFound(format!("task {path}")))
}

pub fn get(path: &str) -> AppResult<TaskInfo> {
    let _com = ComGuard::new()?;
    unsafe {
        let s = service()?;
        let t = open_task(&s, path)?;
        let folder = path.rsplit_once('\\').map(|(f, _)| f).unwrap_or("\\");
        describe(&t, folder)
    }
}

fn elev(e: windows::core::Error, what: &str) -> AppError {
    if e.code().0 as u32 == 0x8007_0005 {
        AppError::ElevationRequired(format!("{what}: Administrator permission is required"))
    } else {
        e.into()
    }
}

pub fn set_enabled(path: &str, enabled: bool) -> AppResult<()> {
    let _com = ComGuard::new()?;
    unsafe {
        let s = service()?;
        let t = open_task(&s, path)?;
        t.SetEnabled(if enabled { VARIANT_TRUE } else { VARIANT_FALSE }).map_err(|e| elev(e, path))?;
        let now = t.Enabled().map(|v| v.as_bool()).unwrap_or(!enabled);
        if now != enabled {
            return Err(AppError::Other("verification failed: task state did not change".into()));
        }
    }
    Ok(())
}

pub fn run(path: &str) -> AppResult<()> {
    let _com = ComGuard::new()?;
    unsafe {
        let s = service()?;
        let t = open_task(&s, path)?;
        t.Run(&VARIANT::default()).map_err(|e| elev(e, path))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_real_tasks() {
        let l = list().unwrap();
        assert!(!l.is_empty(), "Windows always has scheduled tasks");
        assert!(l.iter().any(|t| t.path.to_lowercase().starts_with(r"\microsoft\windows\")));
        assert!(l.iter().any(|t| t.protection.level == protection::ProtectionLevel::Protected));
    }

    #[test]
    fn path_validation() {
        assert!(validate_path(r"\Folder\Task").is_ok());
        assert!(validate_path("Task").is_err());
        assert!(validate_path(r"\a\..\b").is_err());
    }
}
