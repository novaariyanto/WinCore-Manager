# Storage Optimizer

**Analyze. Clean. Optimize. Recover.**

Storage Optimizer is one sidebar entry (*Optimize → Storage Optimizer*, hard-drive icon) with twelve tabs.
Every number comes from the running computer: volumes, files, SMART/NVMe data and Windows event logs.
Nothing is estimated unless it is labelled as an estimate.

## Tabs

| Tab | What it does | Changes anything? |
| --- | --- | --- |
| Overview | Drives (capacity, free, live read/write), space by category from the last analysis, safe cleanable total, quarantine, total cleaned (and measured free-space gain), alerts, recommendations, disk health summary, 30-day usage trend. | No |
| Storage Analyzer | Folder tree with treemap, breadcrumb, sizes, file counts, categories (no double counting), optional size on disk. Quick (user profile), whole drive(s) or chosen folders. | No |
| Smart Cleaner | Scans cleanup categories (temp, Windows caches/reports, browser caches, app caches, logs, developer caches, Recycle Bin, official Windows cleanups). You pick categories; you can exclude individual files. Delete or move to quarantine. | Only after confirmation |
| Large Files | Largest files above a size. Recycle Bin / quarantine / permanent delete. | Only after confirmation |
| Duplicate Files | Same content groups (size → first/last blocks → full SHA-256, optional byte compare). Hard links recognised. | Only after confirmation; at least one copy kept |
| Empty Folders | Top-most empty folders (with nested empties). | Only after confirmation |
| Old Files | Not modified / opened / created for N days. | Only after confirmation |
| Disk Health | Windows health status, temperature, NVMe SMART log, SATA SMART attributes (admin), reliability counters (admin), history. | No |
| Drive Optimizer | Windows Optimize Drives (`defrag.exe`): analyze, optimize, retrim; `chkdsk` online scan / read-only / repair at next restart. Last Windows runs from the event log. | Only after confirmation |
| Quarantine | Restore to original place, with new name, or to a folder; permanent delete. | Only after confirmation |
| Cleaning History | Every cleaning with files, sizes, skipped/failed items; filter, CSV/JSON export, clear. | Clear only after confirmation |
| Settings | Scanning, protection & exclusions, quarantine & history, alerts, automation & schedules; save, reset, import, export. | — |

## Safety model

* **One validation gate** (`storage/safety.rs`) is used by every file action, including the elevated helper:
  * path syntax: absolute drive paths only; `..`, device namespaces (`\\?\GLOBALROOT`, `\\.\`), alternate data
    streams, UNC and relative paths are refused;
  * the file is opened by handle **without following reparse points**; the final path of the handle must be
    inside the scanned scope (defeats junction/symlink redirection and TOCTOU swaps);
  * identity re-check: size, modification and creation time must equal the scan result, otherwise the file is
    skipped as *changed since the scan*;
  * deletion uses the opened handle (`FILE_DISPOSITION_INFO`), so the object checked is the object removed;
  * protected locations can never be acted on: drive roots, `Windows` (System32, WinSxS, Installer, config…),
    boot files, `pagefile.sys`, `hiberfil.sys`, `swapfile.sys`, `System Volume Information`, `Recovery`,
    `$Recycle.Bin` internals, `Boot`, everything under a root-level `$…` folder, WinCore's own database and
    configuration, user-defined protected folders and exclusions.
  * application data, program folders, databases and backups are *High risk*: an extra acknowledgement is
    needed, and they are never part of automatic cleaning.
* No ownership or ACL is ever changed. Files that cannot be opened are reported as skipped.
* No arbitrary command is run. Elevated work goes through the existing UAC helper with a **typed allow-list**
  (`StorageDeleteFiles` limited to the admin cleanup roots, `StorageOfficialCleanup` = DISM component cleanup /
  Delivery Optimization cache, `StorageDriveOp` = fixed `defrag`/`chkdsk` arguments for a validated drive letter).
* Browsers: only cache folders. Cookies, passwords, sessions, history, bookmarks, autofill and profiles are not
  part of any rule (tested). Running browsers/apps are never closed; files in use are skipped.
* Developer caches: only package download caches (npm, Yarn, pip, Composer, NuGet HTTP cache, Cargo registry cache), using the tool's own clean command when it is installed. Source
  code, `node_modules`, `vendor` and databases are not touched.
* Recycle Bin is never pre-selected, is shown with a permanent-deletion warning, and is emptied through the
  Windows Shell API.
* Large, old and duplicate files are never selected automatically. Duplicate *Select duplicates* only selects
  copies the user reviewed and always leaves one copy per group; the backend refuses any group where no
  verified copy would remain and re-hashes both the copy to delete and the copy that stays.
* Removable, external and network drives are never scanned without per-request consent.

## Quarantine

Files are moved (same volume: rename by handle; other volume: copy, SHA-256 verify, then delete the original).
Metadata (original path, size, dates, attributes, SHA-256, category) is stored in SQLite. Restore verifies the
SHA-256, never overwrites, and supports *original*, *new name* and *another folder*. Items expire after the
retention period (default 30 days); expired items are deleted by the background maintenance.

## Automation

* Uses WinCore's existing background sampler thread (no second scheduler).
* Triggers: daily, weekly, monthly, idle (no input for N minutes), after start, low free space.
* Modes: **Scan only** (default), *Scan then review* (notification), *Safe auto clean* (only Safe,
  file-based, non-admin categories whose applications are closed; requires the separate *Allow automatic
  cleaning* setting).
* Every schedule starts disabled; background scans themselves are off by default. Battery restriction,
  cooldown and maximum duration apply; scans run at low CPU and background I/O priority.
* Alerts (low space warning/critical, disk health, temperature, temporary-file accumulation) are de-duplicated
  per key with a cooldown, escalate warning → critical once, and clear when resolved.

## Performance design

* `FindFirstFileExW` with `FindExInfoBasic` + `FIND_FIRST_EX_LARGE_FETCH`, `\\?\` long paths.
* Bounded worker pool per scan; default threads by media (HDD 1, SATA SSD 3, NVMe 6), configurable.
* Thread background mode (`THREAD_MODE_BACKGROUND_BEGIN`) for low I/O and CPU priority.
* Pause / resume / cancel are checked per directory and per hashing block.
* Hashing streams with a bounded 1 MiB buffer; partial hash before full hash.
* UI polls job status at 700 ms; tables are virtualised; the analyzer tree is paged (`limit`).
* Idle: no scanning; the sampler only checks schedules once a minute and samples drive space every 30 minutes.

## Measured results

See [STORAGE_OPTIMIZER_TEST_REPORT.md](STORAGE_OPTIMIZER_TEST_REPORT.md).

## Known limitations

* Analyzer *logical size* counts every hard link of a file; *size on disk* (optional) is per link as well.
  Duplicates correctly treat hard links as one physical file.
* Online-only cloud files (OneDrive placeholders) are listed with their logical size but never opened or
  hashed, so they are excluded from duplicates.
* Defrag/chkdsk started through the UAC helper (app not elevated) shows indeterminate progress and cannot be
  cancelled from WinCore; run WinCore as administrator for live progress and cancel.
* SATA SMART attributes and `MSFT_StorageReliabilityCounter` (wear, error counters) need administrator rights.
  Drives behind some USB bridges / RAID controllers report nothing; the UI then shows *Not supported* rather
  than an invented value.
* *Last opened* dates depend on NTFS last-access updates, which Windows may disable.
* A custom quarantine location keeps the ACL of that folder; WinCore does not change permissions.
* Sizes use 1024-based units (KB/MB/GB = KiB/MiB/GiB), the same as Windows Explorer.
* Schedules only run while WinCore Manager is running (tray included).
