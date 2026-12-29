//! Startup Manager: Registry Run/RunOnce (HKCU/HKLM, 32/64-bit), Startup folders and
//! logon/boot scheduled tasks.
//!
//! Disabling uses the same reversible mechanism as Windows Settings / Task Manager: the
//! `Explorer\StartupApproved` state value. The original Run value is never deleted. RunOnce
//! entries (which have no approval state) are moved to the WinCore backup and can be restored.

use crate::error::{AppError, AppResult};
use crate::utils::registry::{Hive, RegKey, RegValue};
use crate::utils::{executable_from_command, time};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use windows::Win32::System::Registry::{KEY_READ, KEY_SET_VALUE, KEY_WOW64_64KEY, REG_BINARY};

const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const RUN_ONCE: &str = r"Software\Microsoft\Windows\CurrentVersion\RunOnce";
const RUN32: &str = r"Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Run";
const RUN_ONCE32: &str = r"Software\WOW6432Node\Microsoft\Windows\CurrentVersion\RunOnce";
const APPROVED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved";

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Location {
    HkcuRun,
    HkcuRunOnce,
    HklmRun,
    HklmRunOnce,
    HklmRun32,
    HklmRunOnce32,
    UserStartupFolder,
    CommonStartupFolder,
    ScheduledTask,
}

impl Location {
    fn registry(self) -> Option<(Hive, &'static str, Option<&'static str>)> {
        // (hive, key path, StartupApproved subkey)
        Some(match self {
            Location::HkcuRun => (Hive::CurrentUser, RUN, Some("Run")),
            Location::HkcuRunOnce => (Hive::CurrentUser, RUN_ONCE, None),
            Location::HklmRun => (Hive::LocalMachine, RUN, Some("Run")),
            Location::HklmRunOnce => (Hive::LocalMachine, RUN_ONCE, None),
            Location::HklmRun32 => (Hive::LocalMachine, RUN32, Some("Run32")),
            Location::HklmRunOnce32 => (Hive::LocalMachine, RUN_ONCE32, None),
            _ => return None,
        })
    }
    pub fn label(self) -> &'static str {
        match self {
            Location::HkcuRun => r"HKCU\...\Run",
            Location::HkcuRunOnce => r"HKCU\...\RunOnce",
            Location::HklmRun => r"HKLM\...\Run",
            Location::HklmRunOnce => r"HKLM\...\RunOnce",
            Location::HklmRun32 => r"HKLM\WOW6432Node\...\Run",
            Location::HklmRunOnce32 => r"HKLM\WOW6432Node\...\RunOnce",
            Location::UserStartupFolder => "Startup folder (current user)",
            Location::CommonStartupFolder => "Startup folder (all users)",
            Location::ScheduledTask => "Task Scheduler",
        }
    }
    pub fn registry_once(self) -> bool {
        matches!(self, Location::HkcuRunOnce | Location::HklmRunOnce | Location::HklmRunOnce32)
    }
    pub fn requires_admin(self) -> bool {
        !matches!(self, Location::HkcuRun | Location::HkcuRunOnce | Location::UserStartupFolder)
    }
    fn all_registry() -> [Location; 6] {
        [Location::HkcuRun, Location::HkcuRunOnce, Location::HklmRun, Location::HklmRunOnce, Location::HklmRun32, Location::HklmRunOnce32]
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StartupEntry {
    /// Stable id: `<location>|<value name or file name or task path>`.
    pub id: String,
    pub name: String,
    pub command: String,
    pub executable: Option<String>,
    pub publisher: Option<String>,
    pub location: Location,
    pub location_label: String,
    pub startup_type: String,
    pub enabled: bool,
    pub requires_admin: bool,
    pub impact: Option<String>,
    pub last_detected: String,
    pub exists: bool,
    pub recommendation: String,
    pub protected: bool,
}

fn approved_enabled(data: &[u8]) -> bool {
    // Byte 0: 0x02 / 0x06 = enabled, 0x03 / 0x07 (odd) = disabled.
    data.first().map(|b| b & 1 == 0).unwrap_or(true)
}

fn approved_value(enabled: bool) -> RegValue {
    let mut data = vec![0u8; 12];
    if enabled {
        data[0] = 0x02;
    } else {
        data[0] = 0x03;
        let ft = time::unix_ms_to_filetime(time::now_ms());
        data[4..12].copy_from_slice(&ft.to_le_bytes());
    }
    RegValue { kind: REG_BINARY.0, data }
}

fn open_approved(hive: Hive, sub: &str, write: bool) -> AppResult<RegKey> {
    let path = format!(r"{APPROVED}\{sub}");
    if write {
        RegKey::create(hive, &path)
    } else {
        RegKey::open_flags(hive, &path, KEY_READ | KEY_WOW64_64KEY)
    }
}

fn approved_state(hive: Hive, sub: &str, name: &str) -> Option<Vec<u8>> {
    open_approved(hive, sub, false).ok()?.get(name).ok().flatten().map(|v| v.data)
}

fn startup_folder(common: bool) -> Option<PathBuf> {
    use windows::Win32::UI::Shell::{FOLDERID_CommonStartup, FOLDERID_Startup, SHGetKnownFolderPath, KNOWN_FOLDER_FLAG};
    unsafe {
        let id = if common { &FOLDERID_CommonStartup } else { &FOLDERID_Startup };
        let p = SHGetKnownFolderPath(id, KNOWN_FOLDER_FLAG(0), None).ok()?;
        let s = p.to_string().ok();
        windows::Win32::System::Com::CoTaskMemFree(Some(p.0 as *const _));
        s.map(PathBuf::from)
    }
}

fn publisher_for(exe: Option<&str>) -> Option<String> {
    exe.filter(|e| std::path::Path::new(e).exists()).and_then(|e| crate::process_manager::win::version_info(e).company)
}

fn recommendation(publisher: Option<&str>, exists: bool, exe: Option<&str>) -> (String, bool) {
    let lower_exe = exe.map(|e| e.to_lowercase()).unwrap_or_default();
    for s in crate::protection::SECURITY_PROCESSES.iter().chain(crate::protection::DRIVER_PROCESSES) {
        if lower_exe.ends_with(s) {
            return ("Keep enabled: security or hardware driver component".into(), true);
        }
    }
    if lower_exe.ends_with("securityhealthsystray.exe") {
        return ("Keep enabled: Windows Security notification icon".into(), true);
    }
    if !exists {
        return ("Target file not found: entry is orphaned and can be disabled".into(), false);
    }
    match publisher {
        Some(p) if p.to_lowercase().starts_with("microsoft") => ("Microsoft component: keep unless you know you don't need it".into(), false),
        Some(_) => ("Optional: disable if you don't need it right after sign-in".into(), false),
        None => ("Unknown publisher: review before keeping it enabled".into(), false),
    }
}

fn entry(id: String, name: String, command: String, location: Location, enabled: bool, startup_type: &str) -> StartupEntry {
    let exe = executable_from_command(&command);
    let exists = exe.as_deref().map(|e| std::path::Path::new(e).exists()).unwrap_or(false);
    let publisher = publisher_for(exe.as_deref());
    let (rec, protected) = recommendation(publisher.as_deref(), exists, exe.as_deref());
    StartupEntry {
        id,
        name,
        command,
        executable: exe,
        publisher,
        location,
        location_label: location.label().into(),
        startup_type: startup_type.into(),
        enabled,
        requires_admin: location.requires_admin(),
        impact: None,
        last_detected: time::now_rfc3339(),
        exists,
        recommendation: rec,
        protected,
    }
}

fn loc_key(l: Location) -> &'static str {
    match l {
        Location::HkcuRun => "hkcu_run",
        Location::HkcuRunOnce => "hkcu_run_once",
        Location::HklmRun => "hklm_run",
        Location::HklmRunOnce => "hklm_run_once",
        Location::HklmRun32 => "hklm_run32",
        Location::HklmRunOnce32 => "hklm_run_once32",
        Location::UserStartupFolder => "user_startup_folder",
        Location::CommonStartupFolder => "common_startup_folder",
        Location::ScheduledTask => "scheduled_task",
    }
}

pub fn parse_id(id: &str) -> AppResult<(Location, String)> {
    let (l, n) = id.split_once('|').ok_or_else(|| AppError::invalid("invalid startup entry id"))?;
    let loc = match l {
        "hkcu_run" => Location::HkcuRun,
        "hkcu_run_once" => Location::HkcuRunOnce,
        "hklm_run" => Location::HklmRun,
        "hklm_run_once" => Location::HklmRunOnce,
        "hklm_run32" => Location::HklmRun32,
        "hklm_run_once32" => Location::HklmRunOnce32,
        "user_startup_folder" => Location::UserStartupFolder,
        "common_startup_folder" => Location::CommonStartupFolder,
        "scheduled_task" => Location::ScheduledTask,
        _ => return Err(AppError::invalid("unknown startup location")),
    };
    if n.is_empty() || n.len() > 1024 || n.contains('\0') {
        return Err(AppError::invalid("invalid startup entry name"));
    }
    if matches!(loc, Location::UserStartupFolder | Location::CommonStartupFolder) && (n.contains('\\') || n.contains('/') || n.contains("..")) {
        return Err(AppError::invalid("startup folder entry must be a plain file name"));
    }
    Ok((loc, n.to_string()))
}

pub fn make_id(l: Location, name: &str) -> String {
    format!("{}|{}", loc_key(l), name)
}

pub fn list(include_tasks: bool) -> AppResult<Vec<StartupEntry>> {
    let mut out = Vec::new();
    for loc in Location::all_registry() {
        let (hive, path, approved) = loc.registry().unwrap();
        let Ok(key) = RegKey::open_flags(hive, path, KEY_READ | KEY_WOW64_64KEY) else { continue };
        for (name, val) in key.values().unwrap_or_default() {
            if name.is_empty() {
                continue;
            }
            let Some(cmd) = val.as_string() else { continue };
            let enabled = approved.and_then(|sub| approved_state(hive, sub, &name)).map(|d| approved_enabled(&d)).unwrap_or(true);
            out.push(entry(make_id(loc, &name), name.clone(), cmd, loc, enabled, if approved.is_some() { "Registry" } else { "Registry (once)" }));
        }
    }
    for (loc, common) in [(Location::UserStartupFolder, false), (Location::CommonStartupFolder, true)] {
        let Some(dir) = startup_folder(common) else { continue };
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        let hive = if common { Hive::LocalMachine } else { Hive::CurrentUser };
        for f in rd.flatten() {
            let fname = f.file_name().to_string_lossy().to_string();
            if fname.eq_ignore_ascii_case("desktop.ini") {
                continue;
            }
            let full = f.path().to_string_lossy().to_string();
            let target = if fname.to_lowercase().ends_with(".lnk") { resolve_shortcut(&full).unwrap_or(full.clone()) } else { full.clone() };
            let enabled = approved_state(hive, "StartupFolder", &fname).map(|d| approved_enabled(&d)).unwrap_or(true);
            let display = fname.trim_end_matches(".lnk").to_string();
            out.push(entry(make_id(loc, &fname), display, format!("\"{target}\""), loc, enabled, "Startup folder"));
        }
    }
    if include_tasks {
        if let Ok(tasks) = crate::scheduled_tasks::list() {
            for t in tasks.into_iter().filter(|t| t.logon_or_boot) {
                let cmd = t.action.clone().unwrap_or_default();
                let mut e = entry(make_id(Location::ScheduledTask, &t.path), t.name.clone(), cmd, Location::ScheduledTask, t.enabled, "Scheduled task");
                e.protected = t.protection.level == crate::protection::ProtectionLevel::Protected;
                if e.protected {
                    e.recommendation = "Protected Windows task".into();
                }
                e.requires_admin = true;
                out.push(e);
            }
        }
    }
    out.sort_by_key(|a| a.name.to_lowercase());
    Ok(out)
}

/// Resolves a .lnk target with IShellLinkW.
fn resolve_shortcut(path: &str) -> Option<String> {
    use windows::core::Interface;
    use windows::Win32::System::Com::{CoCreateInstance, IPersistFile, CLSCTX_INPROC_SERVER, STGM_READ};
    use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
    let _com = crate::utils::win::ComGuard::new().ok()?;
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        let pf: IPersistFile = link.cast().ok()?;
        let w = crate::utils::win::to_wide(path);
        pf.Load(windows::core::PCWSTR(w.as_ptr()), STGM_READ).ok()?;
        let mut buf = vec![0u16; 1024];
        link.GetPath(&mut buf, std::ptr::null_mut(), 0).ok()?;
        let s = crate::utils::win::from_wide(&buf);
        (!s.is_empty()).then_some(s)
    }
}

/// Snapshot of everything needed to restore an entry exactly.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct StartupState {
    pub enabled: bool,
    /// Original registry value (RunOnce entries, which are moved when disabled).
    pub value: Option<RegValue>,
    /// Original StartupApproved bytes, if any.
    pub approved: Option<Vec<u8>>,
}

pub fn current_state(id: &str) -> AppResult<StartupState> {
    let (loc, name) = parse_id(id)?;
    match loc {
        Location::ScheduledTask => {
            let t = crate::scheduled_tasks::get(&name)?;
            Ok(StartupState { enabled: t.enabled, value: None, approved: None })
        }
        Location::UserStartupFolder | Location::CommonStartupFolder => {
            let hive = if loc == Location::CommonStartupFolder { Hive::LocalMachine } else { Hive::CurrentUser };
            let approved = approved_state(hive, "StartupFolder", &name);
            Ok(StartupState { enabled: approved.as_deref().map(approved_enabled).unwrap_or(true), value: None, approved })
        }
        _ => {
            let (hive, path, sub) = loc.registry().unwrap();
            let value = RegKey::open_flags(hive, path, KEY_READ | KEY_WOW64_64KEY).ok().and_then(|k| k.get(&name).ok().flatten());
            let approved = sub.and_then(|s| approved_state(hive, s, &name));
            let enabled = match sub {
                Some(_) => value.is_some() && approved.as_deref().map(approved_enabled).unwrap_or(true),
                None => value.is_some(),
            };
            Ok(StartupState { enabled, value, approved })
        }
    }
}

fn map_access(e: AppError, loc: Location) -> AppError {
    match e {
        AppError::AccessDenied(m) if loc.requires_admin() => AppError::ElevationRequired(m),
        other => other,
    }
}

/// Enables or disables an entry. `backup` is the state captured before the change (needed to
/// re-create RunOnce values when re-enabling).
pub fn set_enabled(id: &str, enabled: bool, backup: Option<&StartupState>) -> AppResult<()> {
    let (loc, name) = parse_id(id)?;
    let r = (|| -> AppResult<()> {
        match loc {
            Location::ScheduledTask => crate::scheduled_tasks::set_enabled(&name, enabled),
            Location::UserStartupFolder | Location::CommonStartupFolder => {
                let hive = if loc == Location::CommonStartupFolder { Hive::LocalMachine } else { Hive::CurrentUser };
                open_approved(hive, "StartupFolder", true)?.set(&name, &approved_value(enabled))
            }
            _ => {
                let (hive, path, sub) = loc.registry().unwrap();
                match sub {
                    Some(sub) => {
                        // The Run value must exist; we only flip the approval state.
                        let k = RegKey::open_flags(hive, path, KEY_READ | KEY_WOW64_64KEY)?;
                        if k.get(&name)?.is_none() {
                            return Err(AppError::NotFound(format!("startup value '{name}' no longer exists")));
                        }
                        open_approved(hive, sub, true)?.set(&name, &approved_value(enabled))
                    }
                    None => {
                        let k = RegKey::open_flags(hive, path, KEY_READ | KEY_SET_VALUE | KEY_WOW64_64KEY)?;
                        if enabled {
                            let v = backup.and_then(|b| b.value.clone()).ok_or_else(|| AppError::NotFound("no backup of the original RunOnce value".into()))?;
                            k.set(&name, &v)
                        } else {
                            k.delete_value(&name)
                        }
                    }
                }
            }
        }
    })();
    r.map_err(|e| map_access(e, loc))
}

/// Restores an entry to a previously captured state.
pub fn restore(id: &str, state: &StartupState) -> AppResult<()> {
    let (loc, name) = parse_id(id)?;
    match loc {
        Location::ScheduledTask => crate::scheduled_tasks::set_enabled(&name, state.enabled),
        Location::UserStartupFolder | Location::CommonStartupFolder => {
            let hive = if loc == Location::CommonStartupFolder { Hive::LocalMachine } else { Hive::CurrentUser };
            let k = open_approved(hive, "StartupFolder", true).map_err(|e| map_access(e, loc))?;
            match &state.approved {
                Some(d) => k.set(&name, &RegValue { kind: REG_BINARY.0, data: d.clone() }),
                None => k.delete_value(&name),
            }
            .map_err(|e| map_access(e, loc))
        }
        _ => {
            let (hive, path, sub) = loc.registry().unwrap();
            if let Some(v) = &state.value {
                let k = RegKey::open_flags(hive, path, KEY_READ | KEY_SET_VALUE | KEY_WOW64_64KEY).map_err(|e| map_access(e, loc))?;
                if k.get(&name)?.as_ref() != Some(v) {
                    k.set(&name, v).map_err(|e| map_access(e, loc))?;
                }
            }
            if let Some(sub) = sub {
                let k = open_approved(hive, sub, true).map_err(|e| map_access(e, loc))?;
                match &state.approved {
                    Some(d) => k.set(&name, &RegValue { kind: REG_BINARY.0, data: d.clone() }),
                    None => k.delete_value(&name),
                }
                .map_err(|e| map_access(e, loc))?;
            }
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Registry::REG_SZ;

    #[test]
    fn approved_bytes() {
        assert!(approved_enabled(&[2, 0, 0, 0]));
        assert!(approved_enabled(&[6, 0, 0, 0]));
        assert!(!approved_enabled(&[3, 0, 0, 0]));
        assert!(!approved_enabled(&approved_value(false).data));
        assert!(approved_enabled(&approved_value(true).data));
    }

    #[test]
    fn id_validation() {
        assert!(parse_id("hkcu_run|App").is_ok());
        assert!(parse_id("user_startup_folder|..\\..\\x.lnk").is_err());
        assert!(parse_id("bogus|x").is_err());
        assert!(parse_id("hkcu_run|").is_err());
    }

    /// Uses a dummy HKCU Run value created by the test, then removes it.
    #[test]
    fn hkcu_run_disable_enable_restore_dummy() {
        let name = format!("WinCoreTest_{}", std::process::id());
        let run = RegKey::open(Hive::CurrentUser, RUN, true).unwrap();
        run.set(&name, &RegValue::string(REG_SZ, r#""C:\Windows\System32\notepad.exe" /wincore-test"#)).unwrap();
        let id = make_id(Location::HkcuRun, &name);

        let before = current_state(&id).unwrap();
        assert!(before.enabled);
        set_enabled(&id, false, Some(&before)).unwrap();
        assert!(!current_state(&id).unwrap().enabled);
        // The original Run value is preserved (non-destructive).
        assert!(run.get(&name).unwrap().is_some());
        assert!(list(false).unwrap().iter().any(|e| e.id == id && !e.enabled));
        restore(&id, &before).unwrap();
        assert_eq!(current_state(&id).unwrap(), before);

        run.delete_value(&name).unwrap();
        let _ = open_approved(Hive::CurrentUser, "Run", true).unwrap().delete_value(&name);
    }

    #[test]
    fn hkcu_runonce_disable_and_restore_dummy() {
        let name = format!("WinCoreTestOnce_{}", std::process::id());
        let k = RegKey::create(Hive::CurrentUser, RUN_ONCE).unwrap();
        let v = RegValue::string(REG_SZ, r"C:\Windows\System32\notepad.exe");
        k.set(&name, &v).unwrap();
        let id = make_id(Location::HkcuRunOnce, &name);
        let before = current_state(&id).unwrap();
        set_enabled(&id, false, Some(&before)).unwrap();
        assert!(k.get(&name).unwrap().is_none());
        set_enabled(&id, true, Some(&before)).unwrap();
        assert_eq!(k.get(&name).unwrap(), Some(v));
        k.delete_value(&name).unwrap();
    }
}
