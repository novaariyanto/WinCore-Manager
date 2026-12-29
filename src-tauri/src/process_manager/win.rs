//! Low-level Win32 process queries. All handles are wrapped in `OwnedHandle` (RAII).

use crate::error::{AppError, AppResult};
use crate::models::ProcessRef;
use crate::utils::normalize_path;
use crate::utils::win::{from_wide, to_wide, OwnedHandle};
use std::collections::HashMap;
use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::{FILETIME, HANDLE, HWND, LPARAM, WAIT_OBJECT_0};
use windows::Win32::Security::{GetTokenInformation, LookupAccountSidW, TokenUser, SID_NAME_USE, TOKEN_QUERY, TOKEN_USER};
use windows::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, Thread32First, Thread32Next, PROCESSENTRY32W, TH32CS_SNAPPROCESS, TH32CS_SNAPTHREAD,
    THREADENTRY32,
};
use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX};
use windows::Win32::System::RemoteDesktop::ProcessIdToSessionId;
use windows::Win32::System::SystemInformation::{IMAGE_FILE_MACHINE, IMAGE_FILE_MACHINE_UNKNOWN};
use windows::Win32::System::Threading::*;
use windows::Win32::UI::WindowsAndMessaging::{EnumWindows, GetForegroundWindow, GetWindow, GetWindowThreadProcessId, IsWindowVisible, GW_OWNER};

pub struct ToolhelpEntry {
    pub pid: u32,
    pub ppid: u32,
    pub threads: u32,
    pub name: String,
}

pub fn toolhelp_processes() -> AppResult<Vec<ToolhelpEntry>> {
    unsafe {
        let snap = OwnedHandle(CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0)?);
        let mut e = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut out = Vec::with_capacity(400);
        if Process32FirstW(snap.raw(), &mut e).is_ok() {
            loop {
                out.push(ToolhelpEntry { pid: e.th32ProcessID, ppid: e.th32ParentProcessID, threads: e.cntThreads, name: from_wide(&e.szExeFile) });
                if Process32NextW(snap.raw(), &mut e).is_err() {
                    break;
                }
            }
        }
        Ok(out)
    }
}

pub fn thread_ids_of(pid: u32) -> AppResult<Vec<u32>> {
    unsafe {
        let snap = OwnedHandle(CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0)?);
        let mut e = THREADENTRY32 { dwSize: std::mem::size_of::<THREADENTRY32>() as u32, ..Default::default() };
        let mut out = Vec::new();
        if Thread32First(snap.raw(), &mut e).is_ok() {
            loop {
                if e.th32OwnerProcessID == pid {
                    out.push(e.th32ThreadID);
                }
                if Thread32Next(snap.raw(), &mut e).is_err() {
                    break;
                }
            }
        }
        Ok(out)
    }
}

pub fn open_process(pid: u32, access: PROCESS_ACCESS_RIGHTS) -> AppResult<OwnedHandle> {
    unsafe {
        match OpenProcess(access, false, pid) {
            Ok(h) => Ok(OwnedHandle(h)),
            Err(e) => {
                let code = e.code().0 as u32;
                if code == 0x8007_0005 {
                    Err(AppError::AccessDenied(format!("cannot open process {pid} (protected process or insufficient rights)")))
                } else if code == 0x8007_0057 {
                    Err(AppError::NotFound(format!("process {pid} has exited")))
                } else {
                    Err(e.into())
                }
            }
        }
    }
}

fn ft_u64(ft: FILETIME) -> u64 {
    ((ft.dwHighDateTime as u64) << 32) | ft.dwLowDateTime as u64
}

pub fn creation_time(h: HANDLE) -> AppResult<u64> {
    let (mut c, mut e, mut k, mut u) = (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
    unsafe { GetProcessTimes(h, &mut c, &mut e, &mut k, &mut u)? };
    Ok(ft_u64(c))
}

pub fn image_path(h: HANDLE) -> Option<String> {
    let mut buf = vec![0u16; 32768];
    let mut len = buf.len() as u32;
    unsafe {
        QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len).ok()?;
    }
    Some(String::from_utf16_lossy(&buf[..len as usize]))
}

/// Opens a process and verifies that it is still the same process the UI saw (PID + creation
/// time + image path). This prevents acting on an unrelated process after PID reuse. The
/// returned handle is used for the action itself, so there is no race after verification.
pub fn open_verified(r: &ProcessRef, access: PROCESS_ACCESS_RIGHTS) -> AppResult<OwnedHandle> {
    let expected_ct: u64 = r.create_time.parse().map_err(|_| AppError::invalid("createTime must be a decimal FILETIME"))?;
    let h = open_process(r.pid, access | PROCESS_QUERY_LIMITED_INFORMATION)?;
    let ct = creation_time(h.raw())?;
    if ct != expected_ct {
        return Err(AppError::IdentityMismatch(format!("PID {} now belongs to a different process", r.pid)));
    }
    if let Some(expected) = &r.exe_path {
        if let Some(actual) = image_path(h.raw()) {
            if normalize_path(&actual) != normalize_path(expected) {
                return Err(AppError::IdentityMismatch(format!("PID {} image path changed", r.pid)));
            }
        }
    }
    // Exited but handle still valid?
    let mut code = 0u32;
    unsafe {
        if GetExitCodeProcess(h.raw(), &mut code).is_ok() && code != 259 {
            return Err(AppError::NotFound(format!("process {} has already exited", r.pid)));
        }
    }
    Ok(h)
}

pub fn session_id(pid: u32) -> Option<u32> {
    let mut s = 0u32;
    unsafe { ProcessIdToSessionId(pid, &mut s).ok().map(|_| s) }
}

pub fn priority_name(class: u32) -> &'static str {
    match PROCESS_CREATION_FLAGS(class) {
        IDLE_PRIORITY_CLASS => "idle",
        BELOW_NORMAL_PRIORITY_CLASS => "below_normal",
        NORMAL_PRIORITY_CLASS => "normal",
        ABOVE_NORMAL_PRIORITY_CLASS => "above_normal",
        HIGH_PRIORITY_CLASS => "high",
        REALTIME_PRIORITY_CLASS => "realtime",
        _ => "unknown",
    }
}

pub fn priority_from_name(name: &str) -> AppResult<PROCESS_CREATION_FLAGS> {
    Ok(match name {
        "idle" => IDLE_PRIORITY_CLASS,
        "below_normal" => BELOW_NORMAL_PRIORITY_CLASS,
        "normal" => NORMAL_PRIORITY_CLASS,
        "above_normal" => ABOVE_NORMAL_PRIORITY_CLASS,
        "high" => HIGH_PRIORITY_CLASS,
        // Realtime can starve the OS (input, disk, audio). Not offered.
        "realtime" => return Err(AppError::Protected("Realtime priority is not allowed (can freeze Windows)".into())),
        _ => return Err(AppError::invalid("unknown priority")),
    })
}

pub struct Extra {
    pub user: Option<String>,
    pub priority: Option<String>,
    pub architecture: Option<String>,
    pub private_bytes: Option<u64>,
    pub handles: Option<u32>,
    pub working_set: Option<u64>,
}

pub fn architecture(h: HANDLE) -> Option<String> {
    let mut process = IMAGE_FILE_MACHINE_UNKNOWN;
    let mut native = IMAGE_FILE_MACHINE_UNKNOWN;
    unsafe { IsWow64Process2(h, &mut process, Some(&mut native)).ok()? };
    let m: IMAGE_FILE_MACHINE = if process == IMAGE_FILE_MACHINE_UNKNOWN { native } else { process };
    Some(
        match m.0 {
            0x8664 => "x64",
            0x014c => "x86",
            0xAA64 => "ARM64",
            0x01c4 => "ARM",
            _ => "unknown",
        }
        .to_string(),
    )
}

pub fn token_user(h: HANDLE) -> Option<String> {
    unsafe {
        let mut token = HANDLE::default();
        OpenProcessToken(h, TOKEN_QUERY, &mut token).ok()?;
        let token = OwnedHandle(token);
        let mut len = 0u32;
        let _ = GetTokenInformation(token.raw(), TokenUser, None, 0, &mut len);
        if len == 0 {
            return None;
        }
        let mut buf = vec![0u8; len as usize];
        GetTokenInformation(token.raw(), TokenUser, Some(buf.as_mut_ptr() as *mut _), len, &mut len).ok()?;
        let tu = &*(buf.as_ptr() as *const TOKEN_USER);
        let mut name = vec![0u16; 256];
        let mut name_len = name.len() as u32;
        let mut dom = vec![0u16; 256];
        let mut dom_len = dom.len() as u32;
        let mut use_ = SID_NAME_USE::default();
        LookupAccountSidW(PCWSTR::null(), tu.User.Sid, Some(PWSTR(name.as_mut_ptr())), &mut name_len, Some(PWSTR(dom.as_mut_ptr())), &mut dom_len, &mut use_)
            .ok()?;
        let n = from_wide(&name);
        let d = from_wide(&dom);
        Some(if d.is_empty() { n } else { format!("{d}\\{n}") })
    }
}

/// Cheap-ish per-refresh extras (one OpenProcess per process).
pub fn query_extra(pid: u32, want_user: bool) -> Extra {
    let mut ex = Extra { user: None, priority: None, architecture: None, private_bytes: None, handles: None, working_set: None };
    let Ok(h) = open_process(pid, PROCESS_QUERY_LIMITED_INFORMATION) else { return ex };
    unsafe {
        let pc = GetPriorityClass(h.raw());
        if pc != 0 {
            ex.priority = Some(priority_name(pc).to_string());
        }
        let mut hc = 0u32;
        if GetProcessHandleCount(h.raw(), &mut hc).is_ok() {
            ex.handles = Some(hc);
        }
        let mut pmc = PROCESS_MEMORY_COUNTERS_EX { cb: std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32, ..Default::default() };
        if GetProcessMemoryInfo(h.raw(), &mut pmc as *mut _ as *mut PROCESS_MEMORY_COUNTERS, pmc.cb).is_ok() {
            ex.private_bytes = Some(pmc.PrivateUsage as u64);
            ex.working_set = Some(pmc.WorkingSetSize as u64);
        }
    }
    if want_user {
        ex.user = token_user(h.raw());
        ex.architecture = architecture(h.raw());
    }
    ex
}

pub fn wait_for_exit(h: HANDLE, timeout_ms: u32) -> bool {
    unsafe { WaitForSingleObject(h, timeout_ms) == WAIT_OBJECT_0 }
}

/// Map PID -> visible top-level windows (unowned). Used for foreground/background detection
/// and graceful WM_CLOSE.
pub fn top_level_windows() -> HashMap<u32, Vec<isize>> {
    unsafe extern "system" fn cb(hwnd: HWND, lparam: LPARAM) -> windows::core::BOOL {
        let map = &mut *(lparam.0 as *mut HashMap<u32, Vec<isize>>);
        if IsWindowVisible(hwnd).as_bool() && GetWindow(hwnd, GW_OWNER).map(|o| o.0.is_null()).unwrap_or(true) {
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            map.entry(pid).or_default().push(hwnd.0 as isize);
        }
        true.into()
    }
    let mut map: HashMap<u32, Vec<isize>> = HashMap::new();
    unsafe {
        let _ = EnumWindows(Some(cb), LPARAM(&mut map as *mut _ as isize));
    }
    map
}

pub fn foreground_pid() -> Option<u32> {
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.0.is_null() {
            return None;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        (pid != 0).then_some(pid)
    }
}

#[derive(Debug, Clone, Default, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VersionInfo {
    pub company: Option<String>,
    pub description: Option<String>,
    pub product: Option<String>,
    pub version: Option<String>,
}

/// Reads CompanyName / FileDescription from the PE version resource.
pub fn version_info(path: &str) -> VersionInfo {
    let wpath = to_wide(path);
    let mut out = VersionInfo::default();
    unsafe {
        let size = GetFileVersionInfoSizeW(PCWSTR(wpath.as_ptr()), None);
        if size == 0 {
            return out;
        }
        let mut data = vec![0u8; size as usize];
        if GetFileVersionInfoW(PCWSTR(wpath.as_ptr()), None, size, data.as_mut_ptr() as *mut _).is_err() {
            return out;
        }
        // Translation table -> language/codepage
        let mut ptr: *mut core::ffi::c_void = std::ptr::null_mut();
        let mut len = 0u32;
        let tr = to_wide(r"\VarFileInfo\Translation");
        let mut langs: Vec<(u16, u16)> = Vec::new();
        if VerQueryValueW(data.as_ptr() as *const _, PCWSTR(tr.as_ptr()), &mut ptr, &mut len).as_bool() && len >= 4 {
            let n = (len / 4) as usize;
            let s = std::slice::from_raw_parts(ptr as *const u16, n * 2);
            for i in 0..n {
                langs.push((s[i * 2], s[i * 2 + 1]));
            }
        }
        langs.extend([(0x0409, 0x04B0), (0x0409, 0x04E4), (0x0000, 0x04B0)]);
        let get = |key: &str| -> Option<String> {
            for (l, c) in &langs {
                let q = to_wide(&format!("\\StringFileInfo\\{l:04x}{c:04x}\\{key}"));
                let mut p: *mut core::ffi::c_void = std::ptr::null_mut();
                let mut n = 0u32;
                if VerQueryValueW(data.as_ptr() as *const _, PCWSTR(q.as_ptr()), &mut p, &mut n).as_bool() && n > 0 {
                    let s = std::slice::from_raw_parts(p as *const u16, n as usize);
                    let v = from_wide(s).trim().to_string();
                    if !v.is_empty() {
                        return Some(v);
                    }
                }
            }
            None
        };
        out.company = get("CompanyName");
        out.description = get("FileDescription");
        out.product = get("ProductName");
        out.version = get("FileVersion");
    }
    out
}
