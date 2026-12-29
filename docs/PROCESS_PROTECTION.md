# Process protection (Core Protection)

Core Protection is implemented in `src-tauri/src/protection/mod.rs` and is evaluated by **every** backend
command that changes a process, service or task — and again inside the elevated helper.

## Levels

| Level | Meaning | Allowed actions |
| --- | --- | --- |
| **Protected** | Windows kernel/session/security components, security software, drivers, anti-cheat, critical services | None. Requests return `PROTECTED` and are logged as *blocked*. |
| **Essential** | Important for the Windows shell / user session (`explorer.exe`, Start menu, search, shell experience host, text input, Task Manager, …) | Only by the user, only after the explicit "I understand the risk" confirmation. Never by optimizer or automation. |
| **None** | Everything else | Normal flow (graceful close first, force only with consent). |

Classification shown in the UI (`Protected`, `Essential`, `Optional`, `Resource intensive`, `Unknown`) is
derived from protection level + knowledge base + signature + observed behaviour.

## Protected processes (by name, path-checked)

The authoritative lists are the constants in `protection/mod.rs`:

* `CRITICAL_PROCESSES` (45): System, Registry, Secure System, Memory Compression, smss, csrss, wininit,
  winlogon, services, lsass, lsaiso, svchost, dwm, fontdrvhost, logonui, userinit, sihost, ctfmon,
  taskhostw, RuntimeBroker, audiodg, spoolsv, WUDFHost, conhost, dllhost, WmiPrvSE, SearchIndexer,
  TrustedInstaller, TiWorker, Defender/SmartScreen/Security Health processes, consent, WerFault, vmmem, …
* `ESSENTIAL_PROCESSES` (12): explorer, StartMenuExperienceHost, SearchHost/SearchApp,
  ShellExperienceHost, TextInputHost, ApplicationFrameHost, SystemSettings, LockApp, WLANExt, dasHost,
  Taskmgr.
* `SECURITY_PROCESSES` (54): Microsoft Defender / Defender for Endpoint and common third-party antivirus
  and EDR engines (Kaspersky, ESET, Bitdefender, Avast/AVG, Norton/Symantec, McAfee, Trend Micro, Sophos,
  CrowdStrike, SentinelOne, Cylance, Carbon Black, Malwarebytes, F-Secure, Comodo, ZoneAlarm).
* `DRIVER_PROCESSES` (24): NVIDIA/AMD/Intel display containers, Realtek/Nahimic audio, touchpad and pen
  input hosts.
* `ANTI_CHEAT_PROCESSES` (11): EasyAntiCheat, BattlEye, Riot Vanguard, FACEIT, GameGuard, XIGNCODE,
  Ricochet.

A process with a protected **name** whose path is **not** in the expected Windows location is flagged as
*suspicious* rather than trusted. It is still never terminated automatically.

Additional rules:

* PID 0 and 4, Windows-folder processes running in session 0 or under SYSTEM / LOCAL SERVICE /
  NETWORK SERVICE, session-0 processes whose path cannot be read, and the WinCore process itself are
  protected.
* Processes that Windows refuses to open (protected processes / PPL) are reported as limited access;
  WinCore does not try to bypass this.

## Protected services and tasks

The 86 services in `PROTECTED_SERVICES` — e.g. RpcSs, DcomLaunch, LSM, SamSs, EventLog, PlugPlay, Power,
Schedule, Winmgmt, WinDefend, WdNisSvc, Sense, wscsvc, mpssvc (firewall), BFE, CryptSvc, Dhcp, Dnscache,
wuauserv/UsoSvc/WaaSMedicSvc (Windows Update), BITS, TrustedInstaller, KeyIso, AppIDSvc, Appinfo (UAC),
AudioSrv, W32Time, VSS, sppsvc, Wlansvc — cannot be stopped, paused or reconfigured. A stop is also refused
if a protected service depends on the target.

Scheduled tasks in the 23 folders of `PROTECTED_TASK_PREFIXES` (Windows Defender, WindowsUpdate,
UpdateOrchestrator, WaaSMedic, TPM, BitLocker, Maintenance, Registry, SystemRestore, Time Synchronization,
ExploitGuard, AppID, Chkdsk, Servicing, Defrag, SecurityHealth, Setup, Recovery, …) cannot be changed.

## Actors

* `User` — interactive action with confirmation.
* `Optimizer` — Smart Optimizer; never touches Essential/Protected items or whitelisted apps.
* `Automation` — automation rules; additionally never acts on Unknown processes, and closing is only
  allowed for the explicit optional target named in the rule.

## svchost

Individual svchost processes are never terminated. Services they host are controlled only through the
Service Control Manager.

## Graceful shutdown

1. Validate identity (PID + creation time + path) and protection.
2. Send `WM_CLOSE` to top-level windows, or ask the Restart Manager to shut the application down.
3. Wait up to `gracefulTimeoutMs`.
4. If it is still running, report `needs_force`; forced termination requires a second, explicit consent.
