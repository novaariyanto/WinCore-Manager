# Architecture

```
┌──────────────────────── WebView2 (React + TypeScript) ────────────────────────┐
│ pages/  components/  stores/ (zustand)  services/api.ts (typed invoke wrappers)│
└───────────────────────────────▲───────────────────────────────────────────────┘
                                │ Tauri IPC (named commands only, strict CSP,
                                │ capability "main-capability": no shell/fs/http)
┌───────────────────────────────┴──────── Rust backend (wincore_lib) ───────────┐
│ commands/      thin async command layer → spawn_blocking                      │
│ state.rs       AppState, background worker (adaptive interval), tray events   │
│ protection/    Core Protection: lists + authorize(), checked by every action  │
│ process_manager/  Toolhelp/OpenProcess/Restart Manager/WinVerifyTrust/icons   │
│ process_classifier/ classification + local knowledge base                    │
│ service_manager/  SCM (OpenSCManager/ControlService/ChangeServiceConfig)      │
│ startup_manager/  Run/RunOnce + StartupApproved + startup folders + tasks     │
│ scheduled_tasks/  Task Scheduler 2.0 COM (ITaskService)                       │
│ monitoring/    sysinfo + PDH disk counters + ring buffer + SQLite aggregates  │
│ optimizer/     scan/plan/execute/measure, power schemes, profiles             │
│ automation/    rule engine (cooldown, retries, transitions)                   │
│ backup/        snapshots, typed backup items, conflict-aware restore          │
│ security/ ipc/ one-shot elevated helper (UAC) with allow-listed typed ops     │
│ database/      SQLite (WAL) + versioned migrations                            │
│ logging/       tracing file logs + activity_logs table                        │
└────────────────────────────────────────────────────────────────────────────────┘
```

## Process model

* **UI process** (`WinCoreManager.exe`) runs with the user's token (`asInvoker`).
* **Elevated helper**: the same executable started with `--wincore-helper <payload> <result>` through
  `ShellExecuteExW("runas")`. It validates the protocol tag, nonce, result path (must be
  `%LOCALAPPDATA%\WinCoreManager\helper\res-<nonce>.json`), the caller PID, the operation allow-list and
  re-runs Core Protection on fresh system state before acting. It exits after one batch.
* Operations are first attempted with the user's own token; only operations Windows refuses with
  "access denied" are batched into a single UAC prompt (least privilege).
* **Uninstaller helpers**: `--pending-changes` (exit code = number of unrestored changes) and
  `--restore-pending` (restore them through the backup engine, conflict-aware).

## Background worker

One thread ticks at `refreshIntervalMs` while the window is visible and `backgroundIntervalMs` while it is
hidden (tray). Each tick refreshes processes (sysinfo + Win32 metadata cache), samples metrics into a
3600-point ring buffer, flushes per-minute aggregates to `performance_history`, verifies a bounded number
of signatures, applies retention, maintains the active profile session and evaluates automation rules.

## Data

SQLite database `%LOCALAPPDATA%\WinCoreManager\wincore.db` (WAL), schema in
`src-tauri/migrations/0001_init.sql`, versioned with `PRAGMA user_version`. Tables: app_settings,
process_knowledge_base, process_whitelist, optimization_profiles, profile_rules, automation_rules,
automation_history, optimization_history, optimization_actions, service_snapshots, startup_snapshots,
scheduled_task_snapshots, backup_snapshots, backup_items, performance_history, activity_logs.
Daily rolling text logs in `%LOCALAPPDATA%\WinCoreManager\logs` (7 files kept).

## Identity of a process

`ProcessRef = { pid, createTime (FILETIME of process creation), exePath }`. Every action re-opens the
process, compares creation time and image path, checks that it has not exited, and only then acts.
A mismatch returns `IDENTITY_MISMATCH` and nothing is done.

## Frontend

React 19 + Vite + Tailwind 4, Radix primitives (dialog, context menu, switch, tabs, tooltip), Recharts,
TanStack Virtual for large tables, sonner toasts, zustand store. Pages are lazy-loaded. Strings live in
`src/locales/en.ts` and `id.ts`; TypeScript enforces that both languages have every key.

## Storage Optimizer

Backend module `src-tauri/src/storage/` (drives, safety, walker, analyzer, finders, cleaner, quarantine, health,
optimize, automation, history) with commands in `commands/storage.rs`, tables from migration
`0002_storage.sql`, and periodic work driven by the existing sampler thread (`storage::automation::tick`).
Scans are background jobs (one per kind) with bounded worker pools at background priority; results stay in
memory for follow-up actions and summaries are stored in SQLite. Frontend: `src/pages/storage/` (one lazy page,
twelve lazy tabs). See [STORAGE_OPTIMIZER.md](STORAGE_OPTIMIZER.md).
