//! Windows Core Protection engine.
//!
//! Every backend command that modifies a process, service or scheduled task calls into this
//! module before acting. There is deliberately **no** API, setting or flag to bypass it: the
//! frontend hiding a button is cosmetic, this is the enforcement point.
//!
//! Principle: matching a critical *name* is enough to protect (fail-safe), but matching a name
//! is never enough to consider something *safe* to stop. A process called `lsass.exe` outside
//! System32 is not trusted as the real LSASS, but it is also not auto-terminated: it is surfaced
//! to the user as suspicious.

use crate::models::SignatureInfo;
use crate::utils::{file_name_lower, normalize_path, system_root};
use serde::{Deserialize, Serialize};

/// Core Windows processes. Protected when they run from the Windows directory (or have no
/// accessible image, as kernel-backed processes do).
pub const CRITICAL_PROCESSES: &[&str] = &[
    "system",
    "registry",
    "secure system",
    "memory compression",
    "idle",
    "system idle process",
    "smss.exe",
    "csrss.exe",
    "wininit.exe",
    "winlogon.exe",
    "services.exe",
    "lsass.exe",
    "lsaiso.exe",
    "svchost.exe",
    "dwm.exe",
    "fontdrvhost.exe",
    "logonui.exe",
    "userinit.exe",
    "sihost.exe",
    "ctfmon.exe",
    "taskhostw.exe",
    "runtimebroker.exe",
    "audiodg.exe",
    "spoolsv.exe",
    "wudfhost.exe",
    "conhost.exe",
    "dllhost.exe",
    "wmiprvse.exe",
    "searchindexer.exe",
    "trustedinstaller.exe",
    "tiworker.exe",
    "msmpeng.exe",
    "nissrv.exe",
    "mpdefendercoreservice.exe",
    "securityhealthservice.exe",
    "securityhealthsystray.exe",
    "smartscreen.exe",
    "sgrmbroker.exe",
    "lsm.exe",
    "consent.exe",
    "credentialuibroker.exe",
    "werfault.exe",
    "vmmem",
    "vmmemwsl",
    "vmcompute.exe",
];

/// Essential Windows shell/session processes: manual action is possible with an explicit
/// high-risk acknowledgment, automation never touches them.
pub const ESSENTIAL_PROCESSES: &[&str] = &[
    "explorer.exe",
    "startmenuexperiencehost.exe",
    "searchhost.exe",
    "searchapp.exe",
    "shellexperiencehost.exe",
    "textinputhost.exe",
    "applicationframehost.exe",
    "systemsettings.exe",
    "lockapp.exe",
    "wlanext.exe",
    "dashost.exe",
    "taskmgr.exe",
];

/// Security products (Microsoft and well-known third-party AV / EDR / firewall). Protected by
/// name regardless of location: over-protecting a security product is the safe failure mode.
pub const SECURITY_PROCESSES: &[&str] = &[
    "msmpeng.exe",
    "nissrv.exe",
    "msseces.exe",
    "mssense.exe",
    "sensecncproxy.exe",
    "senseir.exe",
    "securityhealthservice.exe",
    "smartscreen.exe",
    // Kaspersky
    "avp.exe",
    "avpui.exe",
    "klnagent.exe",
    // ESET
    "ekrn.exe",
    "egui.exe",
    // Bitdefender
    "bdagent.exe",
    "vsserv.exe",
    "bdservicehost.exe",
    "bdredline.exe",
    // Avast / AVG
    "avastsvc.exe",
    "avastui.exe",
    "avgsvc.exe",
    "avgui.exe",
    "afwserv.exe",
    // Norton / Symantec
    "nortonsecurity.exe",
    "ns.exe",
    "ccsvchst.exe",
    "sepmasterservice.exe",
    "smc.exe",
    // McAfee / Trellix
    "mcshield.exe",
    "mfemms.exe",
    "mfevtps.exe",
    "masvc.exe",
    "mcapexe.exe",
    // Trend Micro
    "pccntmon.exe",
    "ntrtscan.exe",
    "tmlisten.exe",
    "coreserviceshell.exe",
    // Sophos
    "sophoshealth.exe",
    "savservice.exe",
    "sophosfs.exe",
    // CrowdStrike / SentinelOne / Cylance / Carbon Black
    "csfalconservice.exe",
    "csfalconcontainer.exe",
    "sentinelagent.exe",
    "sentinelservicehost.exe",
    "cylancesvc.exe",
    "cb.exe",
    "repmgr.exe",
    // Malwarebytes
    "mbamservice.exe",
    "mbamtray.exe",
    // F-Secure / WithSecure
    "fshoster32.exe",
    "fsorsp64.exe",
    // Comodo
    "cmdagent.exe",
    "cis.exe",
    // Firewalls / VPN security agents
    "zlclient.exe",
    "vsmon.exe",
];

/// GPU / audio / input driver companion processes and anti-cheat services.
pub const DRIVER_PROCESSES: &[&str] = &[
    "nvdisplay.container.exe",
    "nvcontainer.exe",
    "nvidia web helper.exe",
    "nvsphelper64.exe",
    "atiesrxx.exe",
    "atieclxx.exe",
    "amdrsserv.exe",
    "amdow.exe",
    "radeonsoftware.exe",
    "igfxem.exe",
    "igfxhk.exe",
    "igfxtray.exe",
    "igfxcuiservice.exe",
    "intelcphdcpsvc.exe",
    "intelcpheciservice.exe",
    "rtkauduservice64.exe",
    "rtkaudioservice.exe",
    "ravbg64.exe",
    "nahimicsvc64.exe",
    "synaptics.exe",
    "syntpenh.exe",
    "etdctrl.exe",
    "tabtip.exe",
    "wudfhost.exe",
];

pub const ANTI_CHEAT_PROCESSES: &[&str] = &[
    "easyanticheat.exe",
    "easyanticheat_eos.exe",
    "beservice.exe",
    "beservice_x64.exe",
    "vgc.exe",
    "vgtray.exe",
    "faceitservice.exe",
    "faceit.exe",
    "gameguard.exe",
    "xigncode.exe",
    "ricochet.exe",
];

/// Service names that may never be stopped, paused or reconfigured from WinCore.
pub const PROTECTED_SERVICES: &[&str] = &[
    "rpcss",
    "rpceptmapper",
    "dcomlaunch",
    "lsm",
    "samss",
    "eventlog",
    "plugplay",
    "power",
    "profsvc",
    "schedule",
    "sens",
    "winmgmt",
    "windefend",
    "wdnissvc",
    "wdboot",
    "wdfilter",
    "sense",
    "mdcoresvc",
    "securityhealthservice",
    "wscsvc",
    "mpssvc",
    "bfe",
    "cryptsvc",
    "dhcp",
    "dnscache",
    "nsi",
    "nlasvc",
    "netprofm",
    "gpsvc",
    "usermanager",
    "coremessagingregistrar",
    "brokerinfrastructure",
    "systemeventsbroker",
    "timebrokersvc",
    "staterepository",
    "wuauserv",
    "usosvc",
    "waasmedicsvc",
    "bits",
    "trustedinstaller",
    "keyiso",
    "vaultsvc",
    "netlogon",
    "sgrmbroker",
    "appidsvc",
    "appinfo",
    "lanmanworkstation",
    "winhttpautoproxysvc",
    "wcmsvc",
    "eaphost",
    "deviceinstall",
    "dsmsvc",
    "msiserver",
    "audiosrv",
    "audioendpointbuilder",
    "w32time",
    "seclogon",
    "idsvc",
    "ngcsvc",
    "ngcctnrsvc",
    "wbiosrvc",
    "tokenbroker",
    "tbs",
    "efs",
    "ikeext",
    "policyagent",
    "mpsdrv",
    "camsvc",
    "lsa",
    "smsrouter",
    "devicesflow",
    "cdpsvc",
    "dispbrokerdesktopsvc",
    "fontcache",
    "themes",
    "shellhwdetection",
    "wlansvc",
    "wpnservice",
    "storsvc",
    "vds",
    "vss",
    "sppsvc",
    "clipsvc",
    "licensemanager",
    "wdiservicehost",
    "wdisystemhost",
];

/// Scheduled task path prefixes (lowercase) that are protected.
pub const PROTECTED_TASK_PREFIXES: &[&str] = &[
    r"\microsoft\windows\windows defender\",
    r"\microsoft\windows\windowsupdate\",
    r"\microsoft\windows\updateorchestrator\",
    r"\microsoft\windows\waasmedic\",
    r"\microsoft\windows\tpm\",
    r"\microsoft\windows\bitlocker\",
    r"\microsoft\windows\maintenance\",
    r"\microsoft\windows\registry\",
    r"\microsoft\windows\systemrestore\",
    r"\microsoft\windows\time synchronization\",
    r"\microsoft\windows\certificateservicesclient\",
    r"\microsoft\windows\exploitguard\",
    r"\microsoft\windows\appid\",
    r"\microsoft\windows\chkdsk\",
    r"\microsoft\windows\servicing\",
    r"\microsoft\windows\plug and play\",
    r"\microsoft\windows\installservice\",
    r"\microsoft\windows\defrag\",
    r"\microsoft\windows\securityhealth\",
    r"\microsoft\windows\wininet\",
    r"\microsoft\windows\setup\",
    r"\microsoft\windows\recovery\",
    r"\microsoft\windows\bootevent\",
];

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum ProtectionLevel {
    /// No special protection.
    None,
    /// Manual action requires explicit high-risk acknowledgment; never automated.
    Essential,
    /// No modification allowed at all.
    Protected,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Verdict {
    pub level: ProtectionLevel,
    pub reason: Option<String>,
    /// Process carries a critical name but runs outside the Windows directory.
    pub suspicious: bool,
}

impl Verdict {
    fn none() -> Self {
        Verdict { level: ProtectionLevel::None, reason: None, suspicious: false }
    }
    fn protected(reason: impl Into<String>) -> Self {
        Verdict { level: ProtectionLevel::Protected, reason: Some(reason.into()), suspicious: false }
    }
    fn essential(reason: impl Into<String>) -> Self {
        Verdict { level: ProtectionLevel::Essential, reason: Some(reason.into()), suspicious: false }
    }
}

/// Facts about a process collected from Windows. Kept independent of Win32 types so the
/// policy is unit-testable.
#[derive(Debug, Clone)]
pub struct ProcessFacts<'a> {
    pub pid: u32,
    pub name: &'a str,
    pub exe_path: Option<&'a str>,
    pub user: Option<&'a str>,
    pub session_id: Option<u32>,
    pub signature: &'a SignatureInfo,
    pub hosts_services: bool,
    pub own_pid: u32,
}

fn in_windows_dir(path: &str) -> bool {
    let p = normalize_path(path);
    let root = system_root();
    p.starts_with(&format!("{root}\\"))
}

fn is_system_account(user: Option<&str>) -> bool {
    match user {
        Some(u) => {
            let u = u.to_lowercase();
            u.ends_with("\\system")
                || u.ends_with("\\local service")
                || u.ends_with("\\network service")
                || u == "system"
                || u.starts_with("nt authority\\")
                || u.starts_with("font driver host\\")
                || u.starts_with("window manager\\")
        }
        None => false,
    }
}

pub fn check_process(f: &ProcessFacts<'_>) -> Verdict {
    let name = f.name.to_lowercase();
    if f.pid == 0 || f.pid == 4 {
        return Verdict::protected("Windows kernel process");
    }
    if f.pid == f.own_pid {
        return Verdict::protected("WinCore Manager itself");
    }
    if SECURITY_PROCESSES.contains(&name.as_str()) {
        return Verdict::protected("Security software (antivirus / firewall / EDR)");
    }
    if ANTI_CHEAT_PROCESSES.contains(&name.as_str()) {
        return Verdict::protected("Anti-cheat component");
    }
    if f.hosts_services {
        return Verdict::protected("Hosts Windows services: manage them from Windows Services (Service Control Manager)");
    }
    let path_in_windows = f.exe_path.map(in_windows_dir);
    if CRITICAL_PROCESSES.contains(&name.as_str()) {
        match path_in_windows {
            // Kernel-backed or protected processes often have no accessible image path.
            None => return Verdict::protected("Critical Windows process"),
            Some(true) => return Verdict::protected("Critical Windows process"),
            Some(false) => {
                return Verdict {
                    level: ProtectionLevel::Essential,
                    reason: Some(format!("Uses the name of a critical Windows process ({}) but runs outside the Windows directory; review carefully", f.name)),
                    suspicious: true,
                }
            }
        }
    }
    if DRIVER_PROCESSES.contains(&name.as_str()) {
        return Verdict::protected("Hardware driver companion process");
    }
    // Any system-account process living in the Windows directory is part of Windows.
    if path_in_windows == Some(true) && (is_system_account(f.user) || f.session_id == Some(0)) {
        return Verdict::protected("Windows system component running in the system context");
    }
    // Inaccessible session-0 processes: we cannot verify them, so we do not touch them.
    if f.exe_path.is_none() && (f.session_id == Some(0) || is_system_account(f.user)) {
        return Verdict::protected("System-context process whose image cannot be inspected");
    }
    if ESSENTIAL_PROCESSES.contains(&name.as_str()) && path_in_windows == Some(true) {
        return Verdict::essential("Windows shell / session component");
    }
    if path_in_windows == Some(true) && f.signature.is_microsoft() {
        return Verdict::essential("Microsoft-signed Windows component");
    }
    if is_system_account(f.user) {
        return Verdict::essential("Runs as a system account");
    }
    Verdict::none()
}

pub fn check_service(name: &str, image_path: Option<&str>, is_kernel_driver: bool) -> Verdict {
    let n = name.to_lowercase();
    if is_kernel_driver {
        return Verdict::protected("Kernel / file system driver");
    }
    if PROTECTED_SERVICES.contains(&n.as_str()) {
        return Verdict::protected("Critical Windows or security service");
    }
    // Per-user service instances (e.g. CDPUserSvc_1a2b3) inherit protection of their template.
    if let Some((base, suffix)) = n.rsplit_once('_') {
        if suffix.chars().all(|c| c.is_ascii_hexdigit()) && PROTECTED_SERVICES.contains(&base) {
            return Verdict::protected("Critical per-user Windows service");
        }
    }
    let lower_img = image_path.map(|p| p.to_lowercase()).unwrap_or_default();
    for sec in SECURITY_PROCESSES {
        if lower_img.contains(sec) {
            return Verdict::protected("Security software service");
        }
    }
    for ac in ANTI_CHEAT_PROCESSES {
        if lower_img.contains(ac) {
            return Verdict::protected("Anti-cheat service");
        }
    }
    for d in DRIVER_PROCESSES {
        if lower_img.contains(d) {
            return Verdict::essential("Hardware driver companion service");
        }
    }
    if let Some(p) = image_path {
        let exe = crate::utils::executable_from_command(p).unwrap_or_default();
        if !exe.is_empty() && in_windows_dir(&exe) {
            return Verdict::essential("Windows built-in service");
        }
        if file_name_lower(&exe) == "svchost.exe" {
            return Verdict::essential("Windows built-in service (svchost)");
        }
    }
    Verdict::none()
}

pub fn check_task(path: &str) -> Verdict {
    let p = path.to_lowercase();
    if PROTECTED_TASK_PREFIXES.iter().any(|pre| p.starts_with(pre)) {
        return Verdict::protected("Windows security / maintenance / update task");
    }
    if p.starts_with(r"\microsoft\") {
        return Verdict::essential("Microsoft scheduled task");
    }
    Verdict::none()
}

/// Who is asking for an operation.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Actor {
    /// Interactive request from the user, after a confirmation dialog.
    User,
    /// Smart Optimizer executing a plan the user approved.
    Optimizer,
    /// Automation rule firing without user interaction.
    Automation,
}

impl Actor {
    pub fn label(self) -> &'static str {
        match self {
            Actor::User => "user",
            Actor::Optimizer => "optimizer",
            Actor::Automation => "automation",
        }
    }
}

/// Final authorization gate. `acknowledged_risk` is only honoured for interactive user actions.
pub fn authorize(verdict: &Verdict, actor: Actor, acknowledged_risk: bool, whitelisted: bool, unknown: bool) -> crate::error::AppResult<()> {
    use crate::error::AppError;
    match verdict.level {
        ProtectionLevel::Protected => return Err(AppError::Protected(verdict.reason.clone().unwrap_or_else(|| "protected".into()))),
        ProtectionLevel::Essential => {
            if actor != Actor::User {
                return Err(AppError::Protected(format!(
                    "{} (automatic actions are not allowed on essential components)",
                    verdict.reason.clone().unwrap_or_default()
                )));
            }
            if !acknowledged_risk {
                return Err(AppError::ConfirmationRequired(verdict.reason.clone().unwrap_or_else(|| "essential component".into())));
            }
        }
        ProtectionLevel::None => {}
    }
    if actor != Actor::User && whitelisted {
        return Err(AppError::Protected("Application is on the user whitelist".into()));
    }
    if actor == Actor::Automation && unknown {
        return Err(AppError::Protected("Unknown processes are never stopped automatically".into()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{SignatureInfo, SignatureState};

    fn sig() -> SignatureInfo {
        SignatureInfo::unchecked()
    }
    fn ms_sig() -> SignatureInfo {
        SignatureInfo { state: SignatureState::Signed, signer: Some("Microsoft Windows".into()), catalog_signed: true, detail: None }
    }
    fn facts<'a>(pid: u32, name: &'a str, path: Option<&'a str>, s: &'a SignatureInfo) -> ProcessFacts<'a> {
        ProcessFacts { pid, name, exe_path: path, user: Some("PC\\user"), session_id: Some(1), signature: s, hosts_services: false, own_pid: 99999 }
    }

    #[test]
    fn kernel_and_self_are_protected() {
        let s = sig();
        assert_eq!(check_process(&facts(4, "System", None, &s)).level, ProtectionLevel::Protected);
        assert_eq!(check_process(&facts(0, "Idle", None, &s)).level, ProtectionLevel::Protected);
        assert_eq!(check_process(&facts(99999, "WinCoreManager.exe", Some(r"C:\x\WinCoreManager.exe"), &s)).level, ProtectionLevel::Protected);
    }

    #[test]
    fn critical_names_in_system32_are_protected() {
        let s = sig();
        for n in ["lsass.exe", "csrss.exe", "winlogon.exe", "services.exe", "dwm.exe", "smss.exe", "wininit.exe", "svchost.exe"] {
            let p = format!(r"C:\Windows\System32\{n}");
            std::env::set_var("SystemRoot", r"C:\Windows");
            assert_eq!(check_process(&facts(500, n, Some(&p), &s)).level, ProtectionLevel::Protected, "{n}");
        }
    }

    #[test]
    fn impostor_name_is_not_trusted_but_flagged() {
        std::env::set_var("SystemRoot", r"C:\Windows");
        let s = sig();
        let v = check_process(&facts(600, "lsass.exe", Some(r"C:\Users\x\AppData\Local\Temp\lsass.exe"), &s));
        assert!(v.suspicious);
        assert_eq!(v.level, ProtectionLevel::Essential);
        assert!(authorize(&v, Actor::Automation, false, false, false).is_err());
        assert!(authorize(&v, Actor::User, false, false, false).is_err());
        assert!(authorize(&v, Actor::User, true, false, false).is_ok());
    }

    #[test]
    fn security_products_always_protected() {
        let s = sig();
        let v = check_process(&facts(700, "MsMpEng.exe", Some(r"C:\ProgramData\Microsoft\Windows Defender\Platform\MsMpEng.exe"), &s));
        assert_eq!(v.level, ProtectionLevel::Protected);
        let v = check_process(&facts(701, "avp.exe", Some(r"D:\Kaspersky\avp.exe"), &s));
        assert_eq!(v.level, ProtectionLevel::Protected);
        assert!(authorize(&v, Actor::User, true, false, false).is_err(), "no override exists");
    }

    #[test]
    fn service_hosts_are_protected() {
        let s = sig();
        let mut f = facts(800, "someservice.exe", Some(r"C:\Program Files\Vendor\svc.exe"), &s);
        f.hosts_services = true;
        assert_eq!(check_process(&f).level, ProtectionLevel::Protected);
    }

    #[test]
    fn user_apps_are_not_protected() {
        let s = sig();
        let v = check_process(&facts(900, "Spotify.exe", Some(r"C:\Users\u\AppData\Roaming\Spotify\Spotify.exe"), &s));
        assert_eq!(v.level, ProtectionLevel::None);
        assert!(authorize(&v, Actor::Optimizer, false, false, false).is_ok());
        assert!(authorize(&v, Actor::Optimizer, false, true, false).is_err(), "whitelist blocks automatic action");
        assert!(authorize(&v, Actor::Automation, false, false, true).is_err(), "unknown never auto-stopped");
    }

    #[test]
    fn ms_signed_windows_component_is_essential() {
        std::env::set_var("SystemRoot", r"C:\Windows");
        let s = ms_sig();
        let v = check_process(&facts(1000, "notepad.exe", Some(r"C:\Windows\System32\notepad.exe"), &s));
        assert_eq!(v.level, ProtectionLevel::Essential);
    }

    #[test]
    fn services_policy() {
        std::env::set_var("SystemRoot", r"C:\Windows");
        assert_eq!(check_service("WinDefend", None, false).level, ProtectionLevel::Protected);
        assert_eq!(check_service("mpssvc", None, false).level, ProtectionLevel::Protected);
        assert_eq!(check_service("wuauserv", None, false).level, ProtectionLevel::Protected);
        assert_eq!(check_service("TokenBroker_1a2b3c", None, false).level, ProtectionLevel::Protected);
        assert_eq!(check_service("anydriver", None, true).level, ProtectionLevel::Protected);
        assert_eq!(check_service("Spooler", Some(r"C:\Windows\System32\spoolsv.exe"), false).level, ProtectionLevel::Essential);
        assert_eq!(check_service("gupdate", Some(r#""C:\Program Files (x86)\Google\Update\GoogleUpdate.exe" /svc"#), false).level, ProtectionLevel::None);
    }

    #[test]
    fn tasks_policy() {
        assert_eq!(check_task(r"\Microsoft\Windows\Windows Defender\Windows Defender Scheduled Scan").level, ProtectionLevel::Protected);
        assert_eq!(check_task(r"\Microsoft\Windows\UpdateOrchestrator\Schedule Scan").level, ProtectionLevel::Protected);
        assert_eq!(check_task(r"\Microsoft\Office\OfficeTelemetryAgentLogOn").level, ProtectionLevel::Essential);
        assert_eq!(check_task(r"\GoogleUpdateTaskMachineUA").level, ProtectionLevel::None);
    }
}
