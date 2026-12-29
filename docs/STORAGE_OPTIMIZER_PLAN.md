# Storage Optimizer — Implementation Plan

Module tagline: **Analyze. Clean. Optimize. Recover.**

## Baseline (before any change)

| Check | Result |
|---|---|
| `cargo test --lib` (src-tauri) | 70 passed, 0 failed |
| `vitest run` | 15 passed (3 files) |
| `tsc -b --noEmit` | clean |

## Existing architecture reused

| Concern | Existing mechanism | How Storage Optimizer uses it |
|---|---|---|
| Frontend | React 19 + Vite + Tailwind 4, Radix, Recharts, TanStack Virtual, zustand, sonner | One new lazy page `storage` with 12 tabs; reuses `Card`, `DataTable`, `Modal`, `confirm`, `Tabs`, `Badge`, `Notice`, `Meter` |
| Navigation | `NAV` in `layouts/AppLayout.tsx`, `PageKey`, `pages` map in `App.tsx` | One sidebar entry (HardDrive icon) in the *Optimize* group |
| i18n | `locales/en.ts` + `id.ts` (tsc enforces every key) | `locales/storage.en.ts` / `storage.id.ts` spread into both |
| Backend commands | `commands/*` + `blocking()` + `AppResult` | `commands/storage.rs` |
| Errors | `AppError` with wire codes | Reused (PROTECTED, CONFLICT, ACCESS_DENIED, UNSUPPORTED…) |
| Database | SQLite WAL, `MIGRATIONS` array + `PRAGMA user_version` | Migration `0002_storage.sql` (storage_* tables) |
| Settings | `app_settings` key/value JSON | Key `storage.settings.v1` |
| Activity Log | `logging::record` / `record_raw` | module `storage` for every scan/clean/quarantine/restore/optimize |
| Restore Settings | `backup::TargetKind` + `record_change` | New `TargetKind::StorageConfig` (settings + exclusions + schedules) |
| Privilege | UAC one-shot helper with typed `PrivilegedOp` allow-list | New typed ops: delete validated files, defrag (analyze/optimize/retrim), chkdsk (scan/read-only/schedule), official cleanups (DISM, Delivery Optimization) — no free-form commands |
| Background work | One sampler thread (`state.tick`) | Storage automation check every ~60 ticks; heavy work spawned on dedicated low-priority job threads only when scheduled or user-started |
| Disk metrics | `monitoring::pdh` (PhysicalDisk `_Total` counters) in `Monitor.latest` | Read/write activity + throttling input; no duplicate collector |
| Notifications | `state.notify` (toast when visible, Windows notification when in tray) | Storage alerts with per-key deduplication + cooldown |

## Backend layout (`src-tauri/src/storage/`)

* `mod.rs` – shared types, `StorageSettings`, job registry
* `drives.rs` – volumes (GetLogicalDriveStrings / GetVolumeInformation / GetDiskFreeSpaceEx), volume→physical disk extents, media/bus type & TRIM via `IOCTL_STORAGE_QUERY_PROPERTY`
* `safety.rs` – **single** validation gate for every file operation (canonical path, protected roots, exclusions, reparse points, scope, identity = volume serial + file index + size + mtime)
* `walker.rs` – `FindFirstFileExW` (basic info, large fetch, `\\?\` long paths), reparse/cloud handling, pause/cancel, adaptive throttling, background I/O priority
* `analyzer.rs` – folder tree (arena), categories without double counting, large-file top-N, treemap data
* `finders.rs` – large / old / empty folders / duplicates (size → 64 KiB partial SHA-256 → full streaming SHA-256, hard-link aware)
* `cleaner.rs` – cleaning rules with risk classes, preview, re-validation, execution, report
* `quarantine.rs` – move/copy+verify, restore with conflict handling, retention
* `health.rs` – WMI `MSFT_PhysicalDisk` / `MSFT_StorageReliabilityCounter`, NVMe health log + temperature via IOCTL, status rules
* `optimize.rs` – `defrag.exe` (official Optimize Drives engine) analyze/optimize/retrim, `chkdsk` online scan, last-run from the event log
* `automation.rs` – schedules, idle/battery/threshold conditions, cooldown, alerts
* `history.rs` – cleaning history, export CSV/JSON, retention

## Stages
1. Foundation – nav, drives, overview, settings, migration
2. Analysis engine – walker, analyzer, treemap, large files, cancel/pause
3. Smart Cleaner – categories, preview, protection, execution, report, activity log
4. Advanced analysis – duplicates, empty folders, old files, exclusions
5. Recovery – quarantine, restore, conflicts, retention
6. Disk health & optimization
7. Automation – schedules, alerts, history, Smart Optimizer recommendations
8. Finalization – tests (unit + integration on temp dirs only), benchmark, docs, build
