//! Windows Services via the Service Control Manager (no shell commands).

use crate::error::{AppError, AppResult};
use crate::protection::{self, ProtectionLevel, Verdict};
use crate::utils::win::{pwstr_to_string, to_wide};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::time::{Duration, Instant};
use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::ERROR_INSUFFICIENT_BUFFER;
use windows::Win32::System::Services::*;

pub struct ScHandle(SC_HANDLE);
impl Drop for ScHandle {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseServiceHandle(self.0);
        }
    }
}

fn map_err(e: windows::core::Error, what: &str) -> AppError {
    let code = e.code().0 as u32;
    match code {
        0x8007_0005 => AppError::ElevationRequired(format!("{what}: Administrator permission is required")),
        0x8007_0424 => AppError::NotFound(format!("{what}: service does not exist")),
        0x8007_041D => AppError::Timeout(format!("{what}: service did not respond in time")),
        0x8007_0420 => AppError::Conflict(format!("{what}: service is already running")),
        0x8007_0426 => AppError::Conflict(format!("{what}: service is not running")),
        0x8007_0422 => AppError::Conflict(format!("{what}: service is disabled")),
        0x8007_041B => AppError::Conflict(format!("{what}: other running services depend on it")),
        0x8007_0425 => AppError::Conflict(format!("{what}: service cannot accept the control now")),
        _ => AppError::Win32 { code, message: format!("{what}: {}", e.message()) },
    }
}

/// Opens the SCM with connect + enumerate rights. Per-service rights are requested when the
/// individual service is opened, so no elevated SCM access is ever requested here.
pub fn open_scm(_write: bool) -> AppResult<ScHandle> {
    let access = SC_MANAGER_CONNECT | SC_MANAGER_ENUMERATE_SERVICE;
    unsafe { OpenSCManagerW(PCWSTR::null(), PCWSTR::null(), access).map(ScHandle).map_err(|e| map_err(e, "OpenSCManager")) }
}

pub fn open_service(scm: &ScHandle, name: &str, access: u32) -> AppResult<ScHandle> {
    validate_name(name)?;
    let w = to_wide(name);
    unsafe { OpenServiceW(scm.0, PCWSTR(w.as_ptr()), access).map(ScHandle).map_err(|e| map_err(e, name)) }
}

pub fn validate_name(name: &str) -> AppResult<()> {
    if name.is_empty() || name.len() > 256 || name.contains(['/', '\\', '\0']) {
        return Err(AppError::invalid("invalid service name"));
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum StartType {
    Boot,
    System,
    Automatic,
    AutomaticDelayed,
    Manual,
    Disabled,
    Unknown,
}

impl StartType {
    fn from_raw(t: SERVICE_START_TYPE, delayed: bool) -> StartType {
        match t {
            SERVICE_BOOT_START => StartType::Boot,
            SERVICE_SYSTEM_START => StartType::System,
            SERVICE_AUTO_START if delayed => StartType::AutomaticDelayed,
            SERVICE_AUTO_START => StartType::Automatic,
            SERVICE_DEMAND_START => StartType::Manual,
            SERVICE_DISABLED => StartType::Disabled,
            _ => StartType::Unknown,
        }
    }
    pub fn raw(self) -> AppResult<(SERVICE_START_TYPE, bool)> {
        Ok(match self {
            StartType::Automatic => (SERVICE_AUTO_START, false),
            StartType::AutomaticDelayed => (SERVICE_AUTO_START, true),
            StartType::Manual => (SERVICE_DEMAND_START, false),
            StartType::Disabled => (SERVICE_DISABLED, false),
            _ => return Err(AppError::invalid("unsupported start type")),
        })
    }
    pub fn as_str(self) -> &'static str {
        match self {
            StartType::Boot => "boot",
            StartType::System => "system",
            StartType::Automatic => "automatic",
            StartType::AutomaticDelayed => "automatic_delayed",
            StartType::Manual => "manual",
            StartType::Disabled => "disabled",
            StartType::Unknown => "unknown",
        }
    }
    pub fn parse(s: &str) -> AppResult<StartType> {
        Ok(match s {
            "automatic" => StartType::Automatic,
            "automatic_delayed" => StartType::AutomaticDelayed,
            "manual" => StartType::Manual,
            "disabled" => StartType::Disabled,
            _ => return Err(AppError::invalid("start type must be automatic, automatic_delayed, manual or disabled")),
        })
    }
}

fn state_str(s: SERVICE_STATUS_CURRENT_STATE) -> &'static str {
    match s {
        SERVICE_STOPPED => "stopped",
        SERVICE_START_PENDING => "start_pending",
        SERVICE_STOP_PENDING => "stop_pending",
        SERVICE_RUNNING => "running",
        SERVICE_CONTINUE_PENDING => "continue_pending",
        SERVICE_PAUSE_PENDING => "pause_pending",
        SERVICE_PAUSED => "paused",
        _ => "unknown",
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServiceInfo {
    pub name: String,
    pub display_name: String,
    pub description: Option<String>,
    pub status: String,
    pub start_type: StartType,
    pub delayed_start: bool,
    pub binary_path: Option<String>,
    pub account: Option<String>,
    pub pid: Option<u32>,
    pub dependencies: Vec<String>,
    pub dependents: Vec<String>,
    pub publisher: Option<String>,
    pub can_stop: bool,
    pub can_pause: bool,
    pub shared_process: bool,
    pub protection: Verdict,
    pub risk: String,
}

struct RawStatus {
    name: String,
    display: String,
    state: SERVICE_STATUS_CURRENT_STATE,
    accepted: u32,
    pid: u32,
    service_type: u32,
}

fn enum_raw(scm: &ScHandle, kind: ENUM_SERVICE_TYPE) -> AppResult<Vec<RawStatus>> {
    let mut out = Vec::new();
    let mut resume = 0u32;
    let mut buf: Vec<u8> = vec![0; 64 * 1024];
    loop {
        let mut needed = 0u32;
        let mut returned = 0u32;
        let r = unsafe {
            EnumServicesStatusExW(
                scm.0,
                SC_ENUM_PROCESS_INFO,
                kind,
                SERVICE_STATE_ALL,
                Some(&mut buf),
                &mut needed,
                &mut returned,
                Some(&mut resume),
                PCWSTR::null(),
            )
        };
        let more = match &r {
            Ok(()) => false,
            Err(e) if e.code() == ERROR_MORE_DATA_HR() => true,
            Err(e) if e.code() == windows::core::HRESULT::from_win32(ERROR_INSUFFICIENT_BUFFER.0) => {
                buf.resize(needed as usize + 1024, 0);
                continue;
            }
            Err(e) => return Err(map_err(e.clone(), "EnumServicesStatusEx")),
        };
        let items = unsafe { std::slice::from_raw_parts(buf.as_ptr() as *const ENUM_SERVICE_STATUS_PROCESSW, returned as usize) };
        for it in items {
            let s = &it.ServiceStatusProcess;
            out.push(RawStatus {
                name: unsafe { pwstr_to_string(it.lpServiceName) },
                display: unsafe { pwstr_to_string(it.lpDisplayName) },
                state: s.dwCurrentState,
                accepted: s.dwControlsAccepted,
                pid: s.dwProcessId,
                service_type: s.dwServiceType.0,
            });
        }
        if !more {
            break;
        }
        if needed as usize > buf.len() {
            buf.resize(needed as usize, 0);
        }
    }
    Ok(out)
}

#[allow(non_snake_case)]
fn ERROR_MORE_DATA_HR() -> windows::core::HRESULT {
    windows::core::HRESULT::from_win32(windows::Win32::Foundation::ERROR_MORE_DATA.0)
}

/// PID -> service names, used to identify service host processes.
pub fn pid_map() -> HashMap<u32, Vec<String>> {
    let mut map: HashMap<u32, Vec<String>> = HashMap::new();
    if let Ok(scm) = open_scm(false) {
        if let Ok(list) = enum_raw(&scm, SERVICE_WIN32) {
            for s in list {
                if s.pid != 0 {
                    map.entry(s.pid).or_default().push(s.name);
                }
            }
        }
    }
    map
}

pub struct Config {
    pub start_type: SERVICE_START_TYPE,
    pub binary_path: Option<String>,
    pub account: Option<String>,
    pub dependencies: Vec<String>,
    pub delayed: bool,
    pub description: Option<String>,
}

fn multi_sz(p: PWSTR) -> Vec<String> {
    let mut out = Vec::new();
    if p.is_null() {
        return out;
    }
    unsafe {
        let mut cur = p.0;
        loop {
            let s = PWSTR(cur).to_string().unwrap_or_default();
            if s.is_empty() {
                break;
            }
            cur = cur.add(s.encode_utf16().count() + 1);
            out.push(s.trim_start_matches('+').to_string());
        }
    }
    out
}

pub fn query_config(h: &ScHandle) -> AppResult<Config> {
    unsafe {
        let mut needed = 0u32;
        let _ = QueryServiceConfigW(h.0, None, 0, &mut needed);
        let mut buf = vec![0u8; needed.max(512) as usize];
        QueryServiceConfigW(h.0, Some(buf.as_mut_ptr() as *mut QUERY_SERVICE_CONFIGW), buf.len() as u32, &mut needed)
            .map_err(|e| map_err(e, "QueryServiceConfig"))?;
        let c = &*(buf.as_ptr() as *const QUERY_SERVICE_CONFIGW);
        let binary = pwstr_to_string(c.lpBinaryPathName);
        let account = pwstr_to_string(c.lpServiceStartName);
        let deps = multi_sz(c.lpDependencies);
        let start = c.dwStartType;

        let mut delayed = false;
        let mut n2 = 0u32;
        let mut b2 = vec![0u8; 64];
        if QueryServiceConfig2W(h.0, SERVICE_CONFIG_DELAYED_AUTO_START_INFO, Some(&mut b2), &mut n2).is_ok() {
            let d = &*(b2.as_ptr() as *const SERVICE_DELAYED_AUTO_START_INFO);
            delayed = d.fDelayedAutostart.as_bool();
        }
        let mut description = None;
        let mut n3 = 0u32;
        let _ = QueryServiceConfig2W(h.0, SERVICE_CONFIG_DESCRIPTION, None, &mut n3);
        if n3 > 0 {
            let mut b3 = vec![0u8; n3 as usize];
            if QueryServiceConfig2W(h.0, SERVICE_CONFIG_DESCRIPTION, Some(&mut b3), &mut n3).is_ok() {
                let d = &*(b3.as_ptr() as *const SERVICE_DESCRIPTIONW);
                let s = pwstr_to_string(d.lpDescription);
                if !s.is_empty() && !s.starts_with('@') {
                    description = Some(s);
                }
            }
        }
        Ok(Config {
            start_type: start,
            binary_path: (!binary.is_empty()).then_some(binary),
            account: (!account.is_empty()).then_some(account),
            dependencies: deps,
            delayed,
            description,
        })
    }
}

pub fn dependents(h: &ScHandle, active_only: bool) -> AppResult<Vec<(String, String)>> {
    let state = if active_only { SERVICE_ACTIVE } else { SERVICE_STATE_ALL };
    unsafe {
        let mut needed = 0u32;
        let mut count = 0u32;
        let r = EnumDependentServicesW(h.0, state, None, 0, &mut needed, &mut count);
        if r.is_ok() || needed == 0 {
            return Ok(Vec::new());
        }
        let mut buf = vec![0u8; needed as usize];
        EnumDependentServicesW(h.0, state, Some(buf.as_mut_ptr() as *mut ENUM_SERVICE_STATUSW), needed, &mut needed, &mut count)
            .map_err(|e| map_err(e, "EnumDependentServices"))?;
        let items = std::slice::from_raw_parts(buf.as_ptr() as *const ENUM_SERVICE_STATUSW, count as usize);
        Ok(items.iter().map(|i| (pwstr_to_string(i.lpServiceName), pwstr_to_string(i.lpDisplayName))).collect())
    }
}

fn status(h: &ScHandle) -> AppResult<SERVICE_STATUS_PROCESS> {
    unsafe {
        let mut buf = vec![0u8; std::mem::size_of::<SERVICE_STATUS_PROCESS>()];
        let mut needed = 0u32;
        QueryServiceStatusEx(h.0, SC_STATUS_PROCESS_INFO, Some(&mut buf), &mut needed).map_err(|e| map_err(e, "QueryServiceStatusEx"))?;
        Ok(*(buf.as_ptr() as *const SERVICE_STATUS_PROCESS))
    }
}

fn publisher_of(binary: Option<&str>, cache: &mut HashMap<String, Option<String>>) -> Option<String> {
    let exe = crate::utils::executable_from_command(binary?)?;
    cache.entry(exe.to_lowercase()).or_insert_with(|| crate::process_manager::win::version_info(&exe).company).clone()
}

fn risk_label(v: &Verdict, dependents: usize) -> String {
    match v.level {
        ProtectionLevel::Protected => "critical",
        ProtectionLevel::Essential => "high",
        ProtectionLevel::None if dependents > 0 => "medium",
        ProtectionLevel::None => "low",
    }
    .into()
}

pub fn list() -> AppResult<Vec<ServiceInfo>> {
    let scm = open_scm(false)?;
    let raw = enum_raw(&scm, SERVICE_WIN32)?;
    let mut pub_cache = HashMap::new();
    let mut out = Vec::with_capacity(raw.len());
    for r in raw {
        let h = open_service(&scm, &r.name, SERVICE_QUERY_CONFIG | SERVICE_ENUMERATE_DEPENDENTS).ok();
        let cfg = h.as_ref().and_then(|h| query_config(h).ok());
        let deps_of_me = h.as_ref().and_then(|h| dependents(h, false).ok()).unwrap_or_default();
        let (start, delayed) = cfg.as_ref().map(|c| (c.start_type, c.delayed)).unwrap_or((SERVICE_START_TYPE(u32::MAX), false));
        let binary = cfg.as_ref().and_then(|c| c.binary_path.clone());
        let verdict = protection::check_service(&r.name, binary.as_deref(), false);
        let risk = risk_label(&verdict, deps_of_me.len());
        out.push(ServiceInfo {
            publisher: publisher_of(binary.as_deref(), &mut pub_cache),
            name: r.name,
            display_name: r.display,
            description: cfg.as_ref().and_then(|c| c.description.clone()),
            status: state_str(r.state).into(),
            start_type: StartType::from_raw(start, delayed),
            delayed_start: delayed,
            binary_path: binary,
            account: cfg.as_ref().and_then(|c| c.account.clone()),
            pid: (r.pid != 0).then_some(r.pid),
            dependencies: cfg.map(|c| c.dependencies).unwrap_or_default(),
            dependents: deps_of_me.into_iter().map(|d| d.0).collect(),
            can_stop: r.accepted & SERVICE_ACCEPT_STOP != 0,
            can_pause: r.accepted & SERVICE_ACCEPT_PAUSE_CONTINUE != 0,
            shared_process: r.service_type & SERVICE_WIN32_SHARE_PROCESS.0 != 0,
            protection: verdict,
            risk,
        });
    }
    out.sort_by_key(|a| a.display_name.to_lowercase());
    Ok(out)
}

pub fn get(name: &str) -> AppResult<ServiceInfo> {
    list()?.into_iter().find(|s| s.name.eq_ignore_ascii_case(name)).ok_or_else(|| AppError::NotFound(name.into()))
}

/// Current configuration snapshot used for backups and conflict detection.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ServiceState {
    pub start_type: StartType,
    pub running: bool,
}

pub fn current_state(name: &str) -> AppResult<ServiceState> {
    let scm = open_scm(false)?;
    let h = open_service(&scm, name, SERVICE_QUERY_CONFIG | SERVICE_QUERY_STATUS)?;
    let c = query_config(&h)?;
    let s = status(&h)?;
    Ok(ServiceState { start_type: StartType::from_raw(c.start_type, c.delayed), running: s.dwCurrentState == SERVICE_RUNNING })
}

fn wait_state(h: &ScHandle, target: SERVICE_STATUS_CURRENT_STATE, timeout: Duration) -> AppResult<()> {
    let start = Instant::now();
    loop {
        let s = status(h)?;
        if s.dwCurrentState == target {
            return Ok(());
        }
        if start.elapsed() > timeout {
            return Err(AppError::Timeout(format!("service did not reach '{}' (now '{}')", state_str(target), state_str(s.dwCurrentState))));
        }
        let hint = (s.dwWaitHint / 10).clamp(100, 1000);
        std::thread::sleep(Duration::from_millis(hint as u64));
    }
}

/// Pre-flight check for a change: protection + dependencies. Returns the active dependents
/// that will also be stopped.
pub fn preflight(name: &str, op: &str, acknowledged: bool) -> AppResult<Vec<String>> {
    validate_name(name)?;
    // Name-based protection is checked before touching the SCM, so protected services are
    // refused even when their configuration cannot be read.
    let by_name = protection::check_service(name, None, false);
    if by_name.level == ProtectionLevel::Protected {
        return Err(AppError::Protected(by_name.reason.unwrap_or_default()));
    }
    let scm = open_scm(false)?;
    let h = open_service(&scm, name, SERVICE_QUERY_CONFIG | SERVICE_ENUMERATE_DEPENDENTS | SERVICE_QUERY_STATUS)?;
    let cfg = query_config(&h)?;
    let v = protection::check_service(name, cfg.binary_path.as_deref(), false);
    protection::authorize(&v, protection::Actor::User, acknowledged, false, false)?;
    let stops = matches!(op, "stop" | "restart" | "disable" | "pause");
    if !stops {
        return Ok(Vec::new());
    }
    let deps = dependents(&h, op != "disable")?;
    for (dn, _) in &deps {
        let dh = open_service(&scm, dn, SERVICE_QUERY_CONFIG).ok();
        let dcfg = dh.as_ref().and_then(|h| query_config(h).ok());
        let dv = protection::check_service(dn, dcfg.and_then(|c| c.binary_path).as_deref(), false);
        if dv.level == ProtectionLevel::Protected {
            return Err(AppError::Protected(format!("protected service '{dn}' depends on '{name}'")));
        }
    }
    let names: Vec<String> = deps.into_iter().map(|d| d.0).collect();
    if !names.is_empty() && !acknowledged {
        return Err(AppError::ConfirmationRequired(format!("dependent services will be affected: {}", names.join(", "))));
    }
    Ok(names)
}

// ---- mutating operations (require admin; called in-process when elevated or by the helper) ----

pub fn start(name: &str) -> AppResult<()> {
    let scm = open_scm(false)?;
    let h = open_service(&scm, name, SERVICE_START | SERVICE_QUERY_STATUS)?;
    unsafe { StartServiceW(h.0, None).map_err(|e| map_err(e, name))? };
    wait_state(&h, SERVICE_RUNNING, Duration::from_secs(30))
}

pub fn stop(name: &str, with_dependents: bool) -> AppResult<()> {
    let scm = open_scm(false)?;
    let h = open_service(&scm, name, SERVICE_STOP | SERVICE_QUERY_STATUS | SERVICE_ENUMERATE_DEPENDENTS)?;
    if status(&h)?.dwCurrentState == SERVICE_STOPPED {
        return Ok(());
    }
    let deps = dependents(&h, true)?;
    if !deps.is_empty() {
        if !with_dependents {
            return Err(AppError::ConfirmationRequired("service has running dependents".into()));
        }
        for (d, _) in deps {
            if protection::check_service(&d, None, false).level == ProtectionLevel::Protected {
                return Err(AppError::Protected(format!("dependent '{d}' is protected")));
            }
            stop(&d, true)?;
        }
    }
    let mut st = SERVICE_STATUS::default();
    unsafe { ControlService(h.0, SERVICE_CONTROL_STOP, &mut st).map_err(|e| map_err(e, name))? };
    wait_state(&h, SERVICE_STOPPED, Duration::from_secs(30))
}

pub fn pause(name: &str) -> AppResult<()> {
    let scm = open_scm(false)?;
    let h = open_service(&scm, name, SERVICE_PAUSE_CONTINUE | SERVICE_QUERY_STATUS)?;
    let mut st = SERVICE_STATUS::default();
    unsafe { ControlService(h.0, SERVICE_CONTROL_PAUSE, &mut st).map_err(|e| map_err(e, name))? };
    wait_state(&h, SERVICE_PAUSED, Duration::from_secs(30))
}

pub fn resume(name: &str) -> AppResult<()> {
    let scm = open_scm(false)?;
    let h = open_service(&scm, name, SERVICE_PAUSE_CONTINUE | SERVICE_QUERY_STATUS)?;
    let mut st = SERVICE_STATUS::default();
    unsafe { ControlService(h.0, SERVICE_CONTROL_CONTINUE, &mut st).map_err(|e| map_err(e, name))? };
    wait_state(&h, SERVICE_RUNNING, Duration::from_secs(30))
}

pub fn set_start_type(name: &str, t: StartType) -> AppResult<()> {
    let (raw, delayed) = t.raw()?;
    let scm = open_scm(false)?;
    let h = open_service(&scm, name, SERVICE_CHANGE_CONFIG | SERVICE_QUERY_CONFIG)?;
    unsafe {
        ChangeServiceConfigW(
            h.0,
            ENUM_SERVICE_TYPE(SERVICE_NO_CHANGE),
            raw,
            SERVICE_ERROR(SERVICE_NO_CHANGE),
            PCWSTR::null(),
            PCWSTR::null(),
            None,
            PCWSTR::null(),
            PCWSTR::null(),
            PCWSTR::null(),
            PCWSTR::null(),
        )
        .map_err(|e| map_err(e, name))?;
        if raw == SERVICE_AUTO_START {
            let info = SERVICE_DELAYED_AUTO_START_INFO { fDelayedAutostart: delayed.into() };
            ChangeServiceConfig2W(h.0, SERVICE_CONFIG_DELAYED_AUTO_START_INFO, Some(&info as *const _ as *const core::ffi::c_void))
                .map_err(|e| map_err(e, name))?;
        }
    }
    // Verify
    let c = query_config(&h)?;
    if StartType::from_raw(c.start_type, c.delayed) != t {
        return Err(AppError::Other(format!("verification failed: start type is {}", StartType::from_raw(c.start_type, c.delayed).as_str())));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_real_services() {
        let l = list().unwrap();
        assert!(l.len() > 50);
        let rpc = l.iter().find(|s| s.name.eq_ignore_ascii_case("RpcSs")).expect("RpcSs exists");
        assert_eq!(rpc.status, "running");
        assert_eq!(rpc.protection.level, ProtectionLevel::Protected);
        assert!(!pid_map().is_empty());
    }

    #[test]
    fn protected_service_preflight_denied() {
        assert!(matches!(preflight("WinDefend", "stop", true), Err(AppError::Protected(_))));
        assert!(matches!(preflight("RpcSs", "disable", true), Err(AppError::Protected(_))));
        assert!(preflight("bad\\name", "stop", true).is_err());
    }

    #[test]
    fn start_type_parsing() {
        assert_eq!(StartType::parse("manual").unwrap(), StartType::Manual);
        assert!(StartType::parse("boot").is_err());
    }
}
