//! Privilege management: elevation status, the UAC-elevated one-shot helper, and the single
//! executor for privileged operations (used in-process when already elevated, or inside the
//! helper). Every operation re-runs protection checks here, independent of the UI.

use crate::error::{AppError, AppResult};
use crate::ipc::{HelperRequest, HelperResult, PrivilegedOp, PROTOCOL};
use crate::models::ActionOutcome;
use crate::protection::{self, ProcessFacts, ProtectionLevel};
use crate::utils::win::{is_elevated, to_wide, OwnedHandle};
use base64::Engine;
use std::path::{Path, PathBuf};
use windows::core::PCWSTR;
use windows::Win32::System::Threading::{GetExitCodeProcess, WaitForSingleObject, PROCESS_QUERY_LIMITED_INFORMATION};
use windows::Win32::UI::Shell::{ShellExecuteExW, SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW};
use windows::Win32::UI::WindowsAndMessaging::SW_HIDE;

pub const HELPER_FLAG: &str = "--wincore-helper";
const MAX_OPS: usize = 256;

fn helper_dir() -> PathBuf {
    crate::utils::app_data_dir().join("helper")
}

/// Facts for a process, gathered fresh (not from the UI snapshot).
fn fresh_verdict(r: &crate::models::ProcessRef) -> AppResult<protection::Verdict> {
    use crate::process_manager::win;
    let h = win::open_verified(r, PROCESS_QUERY_LIMITED_INFORMATION)?;
    let path = win::image_path(h.raw());
    let name = path.as_deref().map(crate::utils::file_name_lower).unwrap_or_default();
    let user = win::token_user(h.raw());
    let session = win::session_id(r.pid);
    let services = crate::service_manager::pid_map();
    let sig = path.as_deref().map(crate::process_manager::signature::verify).unwrap_or_else(crate::models::SignatureInfo::unchecked);
    Ok(protection::check_process(&ProcessFacts {
        pid: r.pid,
        name: &name,
        exe_path: path.as_deref(),
        user: user.as_deref(),
        session_id: session,
        signature: &sig,
        hosts_services: services.contains_key(&r.pid),
        own_pid: std::process::id(),
    }))
}

fn validate_op(op: &PrivilegedOp) -> AppResult<()> {
    use crate::service_manager::validate_name;
    match op {
        PrivilegedOp::ServiceStart { name } | PrivilegedOp::ServiceResume { name } => validate_name(name),
        PrivilegedOp::ServiceStop { name, .. } | PrivilegedOp::ServicePause { name } => {
            validate_name(name)?;
            let v = protection::check_service(name, None, false);
            if v.level == ProtectionLevel::Protected {
                return Err(AppError::Protected(v.reason.unwrap_or_default()));
            }
            Ok(())
        }
        PrivilegedOp::ServiceSetStartType { name, start_type } => {
            validate_name(name)?;
            start_type.raw()?;
            let v = protection::check_service(name, None, false);
            if v.level == ProtectionLevel::Protected {
                return Err(AppError::Protected(v.reason.unwrap_or_default()));
            }
            Ok(())
        }
        PrivilegedOp::StartupSetEnabled { id, .. } | PrivilegedOp::StartupRestore { id, .. } => crate::startup_manager::parse_id(id).map(|_| ()),
        PrivilegedOp::TaskSetEnabled { path, .. } | PrivilegedOp::TaskRun { path } => {
            crate::scheduled_tasks::validate_path(path)?;
            if protection::check_task(path).level == ProtectionLevel::Protected {
                return Err(AppError::Protected("protected Windows task".into()));
            }
            Ok(())
        }
        PrivilegedOp::ProcessTerminate { .. } => Ok(()),
        PrivilegedOp::ProcessSetPriority { priority, .. } => crate::process_manager::win::priority_from_name(priority).map(|_| ()),
        PrivilegedOp::CreateRestorePoint { description } => {
            if description.chars().count() > 255 {
                return Err(AppError::invalid("description too long"));
            }
            Ok(())
        }
        PrivilegedOp::StorageDeleteFiles { files, roots } => {
            if files.len() > 200_000 || roots.is_empty() {
                return Err(AppError::invalid("invalid storage delete request"));
            }
            let allowed: Vec<String> = crate::storage::cleaner::admin_clean_roots().iter().map(|r| crate::utils::normalize_path(r)).collect();
            if let Some(r) = roots.iter().find(|r| !allowed.contains(&crate::utils::normalize_path(r))) {
                return Err(AppError::Protected(format!("{r} is not an allowed administrator cleanup location")));
            }
            Ok(())
        }
        PrivilegedOp::StorageOfficialCleanup { .. } => Ok(()),
        PrivilegedOp::StorageDriveOp { drive, operation } => crate::storage::optimize::validate_drive(drive, *operation).map(|_| ()),
    }
}

/// Executes one privileged operation with full validation.
pub fn execute(op: &PrivilegedOp) -> AppResult<String> {
    validate_op(op)?;
    match op {
        PrivilegedOp::ServiceStart { name } => crate::service_manager::start(name).map(|_| "started".into()),
        PrivilegedOp::ServiceStop { name, with_dependents } => crate::service_manager::stop(name, *with_dependents).map(|_| "stopped".into()),
        PrivilegedOp::ServicePause { name } => crate::service_manager::pause(name).map(|_| "paused".into()),
        PrivilegedOp::ServiceResume { name } => crate::service_manager::resume(name).map(|_| "resumed".into()),
        PrivilegedOp::ServiceSetStartType { name, start_type } => {
            crate::service_manager::set_start_type(name, *start_type).map(|_| format!("start type set to {}", start_type.as_str()))
        }
        PrivilegedOp::StartupSetEnabled { id, enabled, backup } => {
            crate::startup_manager::set_enabled(id, *enabled, backup.as_ref()).map(|_| if *enabled { "enabled".into() } else { "disabled".into() })
        }
        PrivilegedOp::StartupRestore { id, state } => crate::startup_manager::restore(id, state).map(|_| "restored".into()),
        PrivilegedOp::TaskSetEnabled { path, enabled } => {
            crate::scheduled_tasks::set_enabled(path, *enabled).map(|_| if *enabled { "enabled".into() } else { "disabled".into() })
        }
        PrivilegedOp::TaskRun { path } => crate::scheduled_tasks::run(path).map(|_| "started".into()),
        PrivilegedOp::ProcessTerminate { process, acknowledged } => {
            let v = fresh_verdict(process)?;
            protection::authorize(&v, protection::Actor::User, *acknowledged, false, false)?;
            crate::process_manager::actions::terminate(process).map(|_| "terminated".into())
        }
        PrivilegedOp::ProcessSetPriority { process, priority, acknowledged } => {
            let v = fresh_verdict(process)?;
            protection::authorize(&v, protection::Actor::User, *acknowledged, false, false)?;
            crate::process_manager::actions::set_priority(process, priority).map(|prev| format!("priority changed from {prev}"))
        }
        PrivilegedOp::CreateRestorePoint { description } => {
            crate::backup::restore_point::create_local(description).map(|seq| format!("restore point created (sequence {seq})"))
        }
        PrivilegedOp::StorageDeleteFiles { files, roots } => crate::storage::cleaner::elevated_delete(files, roots),
        PrivilegedOp::StorageOfficialCleanup { kind } => crate::storage::cleaner::official_cleanup(*kind),
        PrivilegedOp::StorageDriveOp { drive, operation } => {
            if !is_elevated() {
                return Err(AppError::ElevationRequired("Optimize Drives and chkdsk require administrator rights".into()));
            }
            crate::storage::optimize::run_tool(drive, *operation, None).map(|(code, out)| format!("{code}\n{out}"))
        }
    }
}

/// Runs operations that always need administrator rights: in-process when already elevated,
/// otherwise in one UAC-elevated helper invocation (no unelevated attempt first).
pub fn run_elevated(ops: Vec<PrivilegedOp>) -> AppResult<Vec<ActionOutcome>> {
    if ops.is_empty() {
        return Ok(Vec::new());
    }
    if ops.len() > MAX_OPS {
        return Err(AppError::invalid("too many operations in one request"));
    }
    for op in &ops {
        validate_op(op)?;
    }
    if is_elevated() {
        return Ok(ops
            .iter()
            .map(|op| match execute(op) {
                Ok(m) => ActionOutcome::ok(op.target(), m),
                Err(e) => ActionOutcome::err(op.target(), &e),
            })
            .collect());
    }
    launch_helper(ops)
}

/// Runs operations: in-process if already elevated, otherwise through one UAC-elevated helper
/// invocation for the whole batch.
pub fn run_privileged(ops: Vec<PrivilegedOp>) -> AppResult<Vec<ActionOutcome>> {
    if ops.is_empty() {
        return Ok(Vec::new());
    }
    if ops.len() > MAX_OPS {
        return Err(AppError::invalid("too many operations in one request"));
    }
    for op in &ops {
        validate_op(op)?;
    }
    let elevated = is_elevated();
    // Least privilege: every operation is first attempted in-process with the user's own
    // token (e.g. HKCU startup items need no elevation). Only operations Windows refuses
    // with "access denied" are batched into one UAC-elevated helper invocation.
    let mut results: Vec<Option<ActionOutcome>> = Vec::with_capacity(ops.len());
    let mut pending: Vec<(usize, PrivilegedOp)> = Vec::new();
    for (i, op) in ops.into_iter().enumerate() {
        match execute(&op) {
            Ok(m) => results.push(Some(ActionOutcome::ok(op.target(), m))),
            Err(AppError::AccessDenied(_) | AppError::ElevationRequired(_)) if !elevated => {
                results.push(None);
                pending.push((i, op));
            }
            Err(e) => results.push(Some(ActionOutcome::err(op.target(), &e))),
        }
    }
    if !pending.is_empty() {
        let idx: Vec<usize> = pending.iter().map(|(i, _)| *i).collect();
        let outcomes = launch_helper(pending.into_iter().map(|(_, op)| op).collect())?;
        for (i, o) in idx.into_iter().zip(outcomes) {
            results[i] = Some(o);
        }
    }
    Ok(results.into_iter().map(|o| o.unwrap_or_else(|| ActionOutcome::err("", &AppError::Other("elevated helper returned no outcome".into())))).collect())
}

fn launch_helper(ops: Vec<PrivilegedOp>) -> AppResult<Vec<ActionOutcome>> {
    let dir = helper_dir();
    std::fs::create_dir_all(&dir)?;
    let nonce = uuid::Uuid::new_v4().simple().to_string();
    let result_path = dir.join(format!("res-{nonce}.json"));
    let long_running = ops.iter().any(|o| o.is_long_running());
    let req = HelperRequest { protocol: PROTOCOL.into(), nonce: nonce.clone(), parent_pid: std::process::id(), ops };
    let json = serde_json::to_vec(&req)?;
    let mut payload = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(&json);
    let mut req_file: Option<PathBuf> = None;
    if payload.len() > 28_000 {
        // Large requests (many files) go through a request file next to the result file;
        // the helper validates its name and deletes it after reading.
        let p = dir.join(format!("req-{nonce}.json"));
        crate::utils::atomic_write(&p, &json)?;
        payload = format!("@{}", p.display());
        req_file = Some(p);
    }
    struct Cleanup(Option<PathBuf>);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            if let Some(p) = &self.0 {
                let _ = std::fs::remove_file(p);
            }
        }
    }
    let _cleanup = Cleanup(req_file);
    let exe = std::env::current_exe()?;
    let params = if payload.starts_with('@') {
        format!("{HELPER_FLAG} \"{payload}\" \"{}\"", result_path.display())
    } else {
        format!("{HELPER_FLAG} {payload} \"{}\"", result_path.display())
    };
    if params.len() > 30_000 {
        return Err(AppError::invalid("request too large for one elevation; split it"));
    }
    let wexe = to_wide(&exe.to_string_lossy());
    let wparams = to_wide(&params);
    let wverb = to_wide("runas");
    let mut info = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC,
        lpVerb: PCWSTR(wverb.as_ptr()),
        lpFile: PCWSTR(wexe.as_ptr()),
        lpParameters: PCWSTR(wparams.as_ptr()),
        nShow: SW_HIDE.0,
        ..Default::default()
    };
    unsafe {
        if let Err(e) = ShellExecuteExW(&mut info) {
            if e.code().0 as u32 == 0x8007_04C7 {
                return Err(AppError::AccessDenied("the Windows UAC prompt was cancelled".into()));
            }
            return Err(e.into());
        }
    }
    let proc = OwnedHandle(info.hProcess);
    unsafe {
        // DISM component cleanup, defragmentation of a large HDD or chkdsk can take hours.
        WaitForSingleObject(proc.raw(), if long_running { 6 * 3600 * 1000 } else { 5 * 60 * 1000 });
        let mut code = 0u32;
        let _ = GetExitCodeProcess(proc.raw(), &mut code);
        if code == 259 {
            return Err(AppError::Timeout("elevated helper did not finish".into()));
        }
    }
    let data = std::fs::read(&result_path).map_err(|e| AppError::Other(format!("helper produced no result: {e}")))?;
    let _ = std::fs::remove_file(&result_path);
    let res: HelperResult = serde_json::from_slice(&data)?;
    if res.protocol != PROTOCOL || res.nonce != nonce {
        return Err(AppError::Other("helper result failed validation".into()));
    }
    Ok(res.outcomes)
}

fn valid_result_path(p: &Path) -> bool {
    let Some(name) = p.file_name().and_then(|n| n.to_str()) else { return false };
    let Some(parent) = p.parent() else { return false };
    let parent_ok = parent.file_name().map(|n| n == "helper").unwrap_or(false)
        && parent.parent().and_then(|g| g.file_name()).map(|n| n == "WinCoreManager").unwrap_or(false);
    name.starts_with("res-") && name.ends_with(".json") && name.len() == 4 + 32 + 5 && parent_ok && !p.exists()
}

/// A request file must sit next to the result file and carry the same nonce.
fn valid_request_path(p: &Path, result: &Path) -> bool {
    let (Some(name), Some(rname)) = (p.file_name().and_then(|n| n.to_str()), result.file_name().and_then(|n| n.to_str())) else { return false };
    let nonce = &rname[4..rname.len() - 5];
    p.parent() == result.parent() && name == format!("req-{nonce}.json") && p.is_file()
}

/// Entry point when started as `WinCoreManager.exe --wincore-helper <payload> <result>`.
/// Returns the process exit code.
pub fn helper_main(args: &[String]) -> i32 {
    let (Some(payload), Some(result)) = (args.get(2), args.get(3)) else { return 2 };
    let result_path = PathBuf::from(result);
    if !valid_result_path(&result_path) {
        return 3;
    }
    let bytes = if let Some(file) = payload.strip_prefix('@') {
        let p = PathBuf::from(file);
        if !valid_request_path(&p, &result_path) {
            return 3;
        }
        let Ok(b) = std::fs::read(&p) else { return 4 };
        let _ = std::fs::remove_file(&p);
        b
    } else {
        let Ok(b) = base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(payload) else { return 4 };
        b
    };
    let Ok(req) = serde_json::from_slice::<HelperRequest>(&bytes) else { return 5 };
    if req.protocol != PROTOCOL || req.ops.len() > MAX_OPS || !result_path.to_string_lossy().contains(&req.nonce) {
        return 6;
    }
    // The requesting UI process must still exist (best-effort caller check).
    if crate::process_manager::win::open_process(req.parent_pid, PROCESS_QUERY_LIMITED_INFORMATION).is_err() {
        return 7;
    }
    if !is_elevated() {
        return 8;
    }
    let outcomes = req
        .ops
        .iter()
        .map(|op| match execute(op) {
            Ok(m) => ActionOutcome::ok(op.target(), m),
            Err(e) => ActionOutcome::err(op.target(), &e),
        })
        .collect();
    let res = HelperResult { protocol: PROTOCOL.into(), nonce: req.nonce, outcomes };
    match serde_json::to_vec(&res) {
        Ok(d) if crate::utils::atomic_write(&result_path, &d).is_ok() => 0,
        _ => 9,
    }
}

/// Waits (max 15 s) for the process given by `--wait-pid <pid>` to exit.
pub fn wait_for_parent_exit(args: &[String]) {
    let Some(pid) = args.iter().position(|a| a == "--wait-pid").and_then(|i| args.get(i + 1)).and_then(|p| p.parse::<u32>().ok()) else { return };
    unsafe {
        if let Ok(h) = windows::Win32::System::Threading::OpenProcess(windows::Win32::System::Threading::PROCESS_SYNCHRONIZE, false, pid) {
            let h = OwnedHandle(h);
            WaitForSingleObject(h.raw(), 15_000);
        }
    }
}

/// Starts this executable elevated with `params` and waits for it. Returns its exit code, or
/// None if elevation was declined or failed.
pub fn run_self_elevated_wait(params: &str) -> Option<i32> {
    let exe = std::env::current_exe().ok()?;
    let wexe = to_wide(&exe.to_string_lossy());
    let wparams = to_wide(params);
    let wverb = to_wide("runas");
    let mut info = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC,
        lpVerb: PCWSTR(wverb.as_ptr()),
        lpFile: PCWSTR(wexe.as_ptr()),
        lpParameters: PCWSTR(wparams.as_ptr()),
        nShow: SW_HIDE.0,
        ..Default::default()
    };
    unsafe {
        ShellExecuteExW(&mut info).ok()?;
        let proc = OwnedHandle(info.hProcess);
        WaitForSingleObject(proc.raw(), 10 * 60 * 1000);
        let mut code = 0u32;
        GetExitCodeProcess(proc.raw(), &mut code).ok()?;
        (code != 259).then_some(code as i32)
    }
}

/// Relaunches the whole UI elevated (optional, user-initiated).
pub fn relaunch_as_admin() -> AppResult<()> {
    let exe = std::env::current_exe()?;
    let wexe = to_wide(&exe.to_string_lossy());
    let wverb = to_wide("runas");
    // The new instance waits for this one to exit so the single-instance guard lets it start.
    let wparams = to_wide(&format!("--wait-pid {}", std::process::id()));
    let mut info = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOASYNC,
        lpVerb: PCWSTR(wverb.as_ptr()),
        lpFile: PCWSTR(wexe.as_ptr()),
        lpParameters: PCWSTR(wparams.as_ptr()),
        nShow: 1,
        ..Default::default()
    };
    unsafe {
        ShellExecuteExW(&mut info).map_err(|e| if e.code().0 as u32 == 0x8007_04C7 { AppError::AccessDenied("UAC prompt cancelled".into()) } else { e.into() })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn helper_rejects_bad_paths() {
        assert!(!valid_result_path(Path::new(r"C:\Windows\System32\evil.json")));
        assert!(!valid_result_path(Path::new(r"C:\x\WinCoreManager\helper\res-short.json")));
        let ok = format!(r"C:\x\WinCoreManager\helper\res-{}.json", uuid::Uuid::new_v4().simple());
        assert!(valid_result_path(Path::new(&ok)));
    }

    #[test]
    fn helper_rejects_garbage() {
        let args = vec!["x".into(), HELPER_FLAG.into(), "!!!".into(), format!(r"C:\x\WinCoreManager\helper\res-{}.json", uuid::Uuid::new_v4().simple())];
        assert_ne!(helper_main(&args), 0);
    }

    #[test]
    fn protected_ops_are_refused_before_elevation() {
        assert!(matches!(run_privileged(vec![PrivilegedOp::ServiceStop { name: "WinDefend".into(), with_dependents: true }]), Err(AppError::Protected(_))));
        assert!(matches!(
            run_privileged(vec![PrivilegedOp::ServiceSetStartType { name: "mpssvc".into(), start_type: crate::service_manager::StartType::Disabled }]),
            Err(AppError::Protected(_))
        ));
        assert!(matches!(
            run_privileged(vec![PrivilegedOp::TaskSetEnabled {
                path: r"\Microsoft\Windows\Windows Defender\Windows Defender Scheduled Scan".into(),
                enabled: false
            }]),
            Err(AppError::Protected(_))
        ));
        assert!(run_privileged(vec![PrivilegedOp::ServiceStart { name: "a\\b".into() }]).is_err());
    }

    #[test]
    fn ops_json_is_an_allowlist() {
        // Unknown op kinds must not deserialize.
        let bad = r#"{"op":"run_command","cmd":"calc.exe"}"#;
        assert!(serde_json::from_str::<PrivilegedOp>(bad).is_err());
    }
}
