# WinCore Manager

A Windows system optimizer, background process controller, process manager, service manager and
performance monitor. It is built with Rust + Tauri 2 + React + TypeScript and runs fully offline.

**Publisher:** PT Altech Sistem Indonesia · **License:** MIT · **Targets:** Windows 10 22H2 / Windows 11 x64
(ARM64 build is in the release workflow but has not been tested on hardware).

## What it does

| Area | What WinCore does (real Windows APIs, no mock data) |
| --- | --- |
| Dashboard | CPU, RAM, commit, disk (PDH), network, GPU, battery, uptime, top processes, recommendations |
| Processes | Every process with classification, signature, protection; end/tree/restart/suspend/resume/priority/affinity; CSV export |
| Background Apps | Windowless apps grouped per application, closed gracefully (WM_CLOSE / Restart Manager) |
| Services | Service Control Manager list; start/stop/restart/pause/resume/startup type with a 9-step workflow |
| Startup | HKCU/HKLM Run & RunOnce, startup folders, logon/boot tasks; reversible enable/disable |
| Scheduled Tasks | Task Scheduler COM; enable/disable/run with protection of Windows maintenance/security tasks |
| Smart Optimizer | Scan → plan → backup → execute → real before/after measurement → report |
| Profiles | Balanced, Performance, Gaming, Developer, Battery Saver, Custom |
| Automation | Rules with cooldown and retry limits, disabled by default |
| Backup & Restore | Every system change backed up first, conflict-aware restore, export/import, System Restore Point |
| Logs | Activity log with search, filters, CSV/JSON export, retention |
| System Info | OS, CPU, RAM, board, BIOS, firmware, Secure Boot, TPM, GPU, storage, network; TXT/JSON/CSV export |

## Safety in one paragraph

Core Protection runs in the backend for every command and **cannot be disabled**: Windows kernel/session
processes, security software, drivers, anti-cheat and critical services are refused. Every target process
is identified by PID **and** creation time **and** path, so a reused PID is never touched. Apps are asked to
close gracefully before any forced termination, and forced termination always needs explicit consent.
Privileged operations go through a one-shot, UAC-elevated helper that accepts only an allow-listed set of
typed operations. No kernel driver, no UAC bypass, no PPL bypass, no undocumented APIs, no registry cleaner,
no "RAM cleaner", no telemetry. See [docs/SECURITY.md](docs/SECURITY.md) and
[docs/PROCESS_PROTECTION.md](docs/PROCESS_PROTECTION.md).

## Quick start (development)

```powershell
npm install
npm run tauri dev
```

Requirements and full build steps: [docs/BUILD_WINDOWS.md](docs/BUILD_WINDOWS.md).

## Release build

```powershell
npm run tauri build
powershell -ExecutionPolicy Bypass -File scripts/package-portable.ps1
powershell -ExecutionPolicy Bypass -File scripts/checksums.ps1
```

Outputs in `release/`: `WinCoreManager-<ver>-Setup-x64.exe` (NSIS), `WinCoreManager-<ver>-x64.msi`,
`WinCoreManager-<ver>-Portable-x64.zip`, `WinCoreManager-<ver>-Source.zip`, `SHA256SUMS.txt`.

Artifacts are **not code-signed** unless you sign them with an official certificate
(`scripts/sign.ps1`). Windows SmartScreen may warn about unsigned installers.

## Documentation

- [User guide](docs/USER_GUIDE.md)
- [Developer guide](docs/DEVELOPER_GUIDE.md)
- [Building on Windows](docs/BUILD_WINDOWS.md)
- [Architecture](docs/ARCHITECTURE.md)
- [Security](docs/SECURITY.md)
- [Process protection](docs/PROCESS_PROTECTION.md)
- [Backend command reference](docs/API_COMMANDS.md)
- [Test report](docs/TEST_REPORT.md)
- [Changelog](CHANGELOG.md)
