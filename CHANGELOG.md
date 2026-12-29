# Changelog

## 1.1.0 — 2026-12-29 — Storage Optimizer (Module 01)

### Added
- **Storage Optimizer** page (*Optimize* group) — *Analyze. Clean. Optimize. Recover.* — with Overview, Storage
  Analyzer (treemap), Smart Cleaner, Large Files, Duplicate Files, Empty Folders, Old Files, Disk Health, Drive
  Optimizer, Quarantine, Cleaning History and Settings tabs (English and Bahasa Indonesia).
- Backend module `storage` (44 commands): parallel low-priority file walker with long-path, reparse-point and
  cloud-placeholder handling; single safety gate for all file actions; quarantine with SHA-256 verified restore;
  NVMe health log / SATA SMART / Windows storage WMI health; Windows Optimize Drives (`defrag.exe`) and `chkdsk`
  integration with event-log history; schedules and de-duplicated alerts on the existing background thread;
  cleaning history with CSV/JSON export; settings/exclusions/schedules import-export and Backup & Restore target.
- Migration 2 (`0002_storage.sql`): storage scan, cleaning, quarantine, exclusion, health, optimization,
  schedule and alert tables.
- New typed elevated-helper operations: delete validated files under admin cleanup roots, official Windows
  cleanups (DISM component store, Delivery Optimization cache), drive optimization / chkdsk. Large helper
  requests use a private request file.
- Smart Optimizer shows (read-only) hints for low free space and large safe cleanup totals.
- Docs: `docs/STORAGE_OPTIMIZER.md`, `docs/STORAGE_OPTIMIZER_TEST_REPORT.md`; storage sections in the API,
  user, security and architecture documents.

### Changed
- Sampler thread also runs `storage::automation::tick` (time-gated; no work when nothing is due) and enables
  per-volume I/O counters only while the Storage page is visible.

## 1.0.0 — 2026-12-29

First release.

### Added
- Dashboard with live metrics (CPU, per-core, frequency, RAM, commit, disk via PDH, network, GPU via
  sysinfo/PDH, battery, uptime), top processes and recommendations.
- Process manager: classification, signature verification (embedded + catalog), real icons, graceful
  close (WM_CLOSE / Restart Manager), force with consent, end tree, restart, suspend/resume, priority,
  affinity, open location, CSV export, PID-reuse protection.
- Background apps view with grouped graceful closing.
- Service manager (SCM) with dependency/risk/impact preview, backup, verification and restore.
- Startup manager (HKCU/HKLM Run, RunOnce, WOW6432Node, startup folders, logon/boot tasks) using
  `StartupApproved`, reversible.
- Scheduled tasks via Task Scheduler COM with protected folders.
- Smart Optimizer with plan, backup, single-UAC execution and measured before/after report; history.
- Profiles: Balanced, Performance, Gaming (auto-revert), Developer, Battery Saver, Custom; power plans.
- Automation engine (off by default) with cooldown, retry limits and history.
- Whitelist (path, name, publisher, optional SHA-256 pin, per profile).
- Performance monitor with ring buffer and per-minute SQLite history (1m–24h).
- System information with TXT/JSON/CSV export.
- Backup & Restore: typed snapshots, conflict detection, batch restore with one UAC prompt,
  export/import, System Restore Point.
- Activity logs with filters, export and retention.
- Settings, first-run wizard, tray menu, run at sign-in (opt-in), English and Bahasa Indonesia,
  dark/light/system theme, compact mode.
- NSIS installer (per-user or per-machine, English/Indonesian) with uninstall restore offer and optional
  data removal; MSI; portable ZIP; SHA256SUMS.
