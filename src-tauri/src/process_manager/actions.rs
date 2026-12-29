//! Process actions. Callers must authorize through the protection engine first
//! (`commands::process` does this); every action re-verifies process identity on open.

use super::win;
use crate::error::{AppError, AppResult};
use crate::models::ProcessRef;
use crate::utils::win::OwnedHandle;
use serde::Serialize;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::Threading::*;
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_CLOSE};

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CloseResult {
    /// Process exited after WM_CLOSE.
    Exited,
    /// WM_CLOSE sent but process still running after the timeout (may be showing a save dialog).
    StillRunning,
    /// Process has no window to close gracefully; force termination needed.
    NoWindow,
    /// Process was terminated.
    Terminated,
}

/// Requests graceful closure: WM_CLOSE to visible top-level windows; for window-less (tray /
/// background) apps, the Windows Restart Manager shutdown protocol (WM_QUERYENDSESSION /
/// console control events) without forcing. Restart Manager identifies the process by PID +
/// creation time, so it is also PID-reuse safe.
pub fn request_close(r: &ProcessRef, timeout_ms: u32) -> AppResult<CloseResult> {
    let h = win::open_verified(r, PROCESS_SYNCHRONIZE)?;
    let windows = win::top_level_windows();
    match windows.get(&r.pid) {
        Some(hwnds) => {
            for &hwnd in hwnds {
                unsafe {
                    let _ = PostMessageW(Some(HWND(hwnd as *mut _)), WM_CLOSE, WPARAM(0), LPARAM(0));
                }
            }
        }
        None => {
            if restart_manager_shutdown(r).is_err() {
                return Ok(CloseResult::NoWindow);
            }
        }
    }
    if win::wait_for_exit(h.raw(), timeout_ms) {
        Ok(CloseResult::Exited)
    } else if windows.contains_key(&r.pid) {
        Ok(CloseResult::StillRunning)
    } else {
        Ok(CloseResult::NoWindow)
    }
}

fn restart_manager_shutdown(r: &ProcessRef) -> AppResult<()> {
    use windows::core::PWSTR;
    use windows::Win32::Foundation::FILETIME;
    use windows::Win32::System::RestartManager::*;
    let ct: u64 = r.create_time.parse().map_err(|_| AppError::invalid("createTime"))?;
    let app = RM_UNIQUE_PROCESS { dwProcessId: r.pid, ProcessStartTime: FILETIME { dwLowDateTime: ct as u32, dwHighDateTime: (ct >> 32) as u32 } };
    unsafe {
        let mut session = 0u32;
        let mut key = [0u16; 64];
        let e = RmStartSession(&mut session, None, PWSTR(key.as_mut_ptr()));
        if e.0 != 0 {
            return Err(AppError::Win32 { code: e.0, message: "RmStartSession".into() });
        }
        let res = (|| {
            let e = RmRegisterResources(session, None, Some(&[app]), None);
            if e.0 != 0 {
                return Err(AppError::Win32 { code: e.0, message: "RmRegisterResources".into() });
            }
            // lActionFlags = 0: ask politely, never force.
            let e = RmShutdown(session, 0, None);
            if e.0 != 0 {
                return Err(AppError::Win32 { code: e.0, message: "RmShutdown (application refused to close)".into() });
            }
            Ok(())
        })();
        let _ = RmEndSession(session);
        res
    }
}

/// Forcefully terminates a verified process.
pub fn terminate(r: &ProcessRef) -> AppResult<CloseResult> {
    let h = win::open_verified(r, PROCESS_TERMINATE | PROCESS_SYNCHRONIZE)?;
    unsafe { TerminateProcess(h.raw(), 1)? };
    win::wait_for_exit(h.raw(), 3000);
    Ok(CloseResult::Terminated)
}

pub fn suspend(r: &ProcessRef) -> AppResult<u32> {
    let _h = win::open_verified(r, PROCESS_SUSPEND_RESUME)?;
    for_each_thread(r.pid, |t| unsafe { SuspendThread(t) != u32::MAX })
}

pub fn resume(r: &ProcessRef) -> AppResult<u32> {
    let _h = win::open_verified(r, PROCESS_SUSPEND_RESUME)?;
    for_each_thread(r.pid, |t| unsafe { ResumeThread(t) != u32::MAX })
}

fn for_each_thread(pid: u32, f: impl Fn(windows::Win32::Foundation::HANDLE) -> bool) -> AppResult<u32> {
    let mut n = 0;
    for tid in win::thread_ids_of(pid)? {
        if let Ok(t) = unsafe { OpenThread(THREAD_SUSPEND_RESUME, false, tid) } {
            let t = OwnedHandle(t);
            if f(t.raw()) {
                n += 1;
            }
        }
    }
    if n == 0 {
        return Err(AppError::AccessDenied("no threads could be accessed".into()));
    }
    Ok(n)
}

pub fn get_priority(r: &ProcessRef) -> AppResult<String> {
    let h = win::open_verified(r, PROCESS_QUERY_LIMITED_INFORMATION)?;
    let c = unsafe { GetPriorityClass(h.raw()) };
    if c == 0 {
        return Err(crate::utils::win::last_error().into());
    }
    Ok(win::priority_name(c).to_string())
}

pub fn set_priority(r: &ProcessRef, priority: &str) -> AppResult<String> {
    let class = win::priority_from_name(priority)?;
    let h = win::open_verified(r, PROCESS_SET_INFORMATION | PROCESS_QUERY_LIMITED_INFORMATION)?;
    let prev = unsafe { GetPriorityClass(h.raw()) };
    unsafe { SetPriorityClass(h.raw(), class)? };
    Ok(win::priority_name(prev).to_string())
}

pub fn get_affinity(r: &ProcessRef) -> AppResult<(u64, u64)> {
    let h = win::open_verified(r, PROCESS_QUERY_LIMITED_INFORMATION)?;
    let (mut proc_mask, mut sys_mask) = (0usize, 0usize);
    unsafe { GetProcessAffinityMask(h.raw(), &mut proc_mask, &mut sys_mask)? };
    Ok((proc_mask as u64, sys_mask as u64))
}

pub fn set_affinity(r: &ProcessRef, mask: u64) -> AppResult<u64> {
    let h = win::open_verified(r, PROCESS_SET_INFORMATION | PROCESS_QUERY_LIMITED_INFORMATION)?;
    let (mut proc_mask, mut sys_mask) = (0usize, 0usize);
    unsafe { GetProcessAffinityMask(h.raw(), &mut proc_mask, &mut sys_mask)? };
    let mask = mask as usize;
    if mask == 0 || mask & !sys_mask != 0 {
        return Err(AppError::invalid("affinity mask must be a non-empty subset of the system's processors"));
    }
    unsafe { SetProcessAffinityMask(h.raw(), mask)? };
    Ok(proc_mask as u64)
}

/// Restarts an application: graceful close (or forced, if allowed by the caller), then starts
/// the same verified executable with the arguments it was started with.
pub fn restart(r: &ProcessRef, args: &[String], force: bool, timeout_ms: u32) -> AppResult<u32> {
    let exe = r.exe_path.clone().ok_or_else(|| AppError::invalid("executable path unknown"))?;
    match request_close(r, timeout_ms)? {
        CloseResult::Exited | CloseResult::Terminated => {}
        CloseResult::StillRunning | CloseResult::NoWindow if force => {
            terminate(r)?;
        }
        CloseResult::StillRunning => return Err(AppError::Timeout("application did not close; save your work and retry".into())),
        CloseResult::NoWindow => return Err(AppError::ConfirmationRequired("application has no window; forced restart requires confirmation".into())),
    }
    let child = std::process::Command::new(&exe)
        .args(args.iter().skip(1))
        .current_dir(std::path::Path::new(&exe).parent().unwrap_or(std::path::Path::new(".")))
        .spawn()?;
    Ok(child.id())
}

/// Opens Explorer with the file selected (SHOpenFolderAndSelectItems).
pub fn reveal_in_explorer(path: &str) -> AppResult<()> {
    use crate::utils::win::to_wide;
    use windows::core::PCWSTR;
    use windows::Win32::UI::Shell::{ILCreateFromPathW, ILFree, SHOpenFolderAndSelectItems};
    if !std::path::Path::new(path).exists() {
        return Err(AppError::NotFound(path.to_string()));
    }
    let _com = crate::utils::win::ComGuard::new()?;
    let w = to_wide(path);
    unsafe {
        let pidl = ILCreateFromPathW(PCWSTR(w.as_ptr()));
        if pidl.is_null() {
            return Err(AppError::NotFound(path.to_string()));
        }
        let r = SHOpenFolderAndSelectItems(pidl, None, 0);
        ILFree(Some(pidl));
        r?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    fn spawn_dummy() -> std::process::Child {
        // A harmless dummy process created by the test itself.
        Command::new("cmd.exe").args(["/C", "ping -n 30 127.0.0.1 >NUL"]).spawn().unwrap()
    }

    fn ref_for(pid: u32) -> ProcessRef {
        let h = win::open_process(pid, PROCESS_QUERY_LIMITED_INFORMATION).unwrap();
        ProcessRef { pid, create_time: win::creation_time(h.raw()).unwrap().to_string(), exe_path: win::image_path(h.raw()) }
    }

    #[test]
    fn pid_reuse_is_detected() {
        let mut child = spawn_dummy();
        let mut r = ref_for(child.id());
        r.create_time = "12345".into();
        assert!(matches!(terminate(&r), Err(AppError::IdentityMismatch(_))));
        let _ = child.kill();
        let _ = child.wait();
    }

    #[test]
    fn wrong_path_is_detected() {
        let mut child = spawn_dummy();
        let mut r = ref_for(child.id());
        r.exe_path = Some(r"C:\Windows\System32\notepad.exe".into());
        assert!(matches!(terminate(&r), Err(AppError::IdentityMismatch(_))));
        let _ = child.kill();
        let _ = child.wait();
    }

    #[test]
    fn priority_suspend_resume_terminate_dummy() {
        let mut child = spawn_dummy();
        let r = ref_for(child.id());
        let prev = set_priority(&r, "below_normal").unwrap();
        assert_eq!(prev, "normal");
        assert_eq!(get_priority(&r).unwrap(), "below_normal");
        assert!(set_priority(&r, "realtime").is_err(), "realtime must be refused");
        assert!(suspend(&r).unwrap() >= 1);
        assert!(resume(&r).unwrap() >= 1);
        let (_, sys) = get_affinity(&r).unwrap();
        assert!(set_affinity(&r, 0).is_err());
        assert!(set_affinity(&r, sys).is_ok());
        // A windowless console child either has nothing to close (NoWindow) or may be shut down
        // through the Restart Manager (Exited). Both are valid graceful outcomes.
        match request_close(&r, 500).unwrap() {
            CloseResult::Exited => {}
            other => {
                assert!(matches!(other, CloseResult::NoWindow | CloseResult::StillRunning), "unexpected {other:?}");
                assert_eq!(terminate(&r).unwrap(), CloseResult::Terminated);
                let st = child.wait().unwrap();
                assert!(!st.success());
            }
        }
        let _ = child.wait();
        assert!(matches!(terminate(&r), Err(AppError::NotFound(_)) | Err(AppError::IdentityMismatch(_)) | Err(AppError::AccessDenied(_))));
    }
}
