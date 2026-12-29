# Backend command reference

All commands are invoked from the frontend through `src/services/api.ts` (`invoke(name, args)`).
Argument names are camelCase on the JavaScript side. Errors are returned as `{ code, message, win32 }` where
`code` is one of `ACCESS_DENIED, PROTECTED, ELEVATION_REQUIRED, IDENTITY_MISMATCH, NOT_FOUND, INVALID_INPUT,
CONFIRMATION_REQUIRED, CONFLICT, UNSUPPORTED, TIMEOUT, WIN32, DATABASE, IO, OTHER`.

`ProcessRef = { pid, createTime, exePath }` identifies a process instance (PID-reuse safe).
`acknowledged: true` must be sent only after the user confirmed the risk dialog for Essential/Unknown items.

## backup

| Command | Arguments | Returns | Description |
| --- | --- | --- | --- |
| `list_snapshots` | — | `Vec<Snapshot>` |  |
| `list_backup_items` | snapshotId: i64 | `Vec<BackupItem>` |  |
| `create_snapshot` | label: String | `(i64, usize)` |  |
| `restore_backup_item` | id: i64, force: bool | `ActionOutcome` |  |
| `restore_snapshot` | id: i64, force: bool | `Vec<ActionOutcome>` |  |
| `export_backup` | id: i64, path: String | `()` |  |
| `import_backup` | path: String | `i64` |  |
| `pending_system_changes` | — | `i64` |  |
| `create_restore_point` | description: String | `ActionOutcome` | Creates a Windows System Restore point (optional, user-initiated, requires admin; uses the documented SRSetRestorePointW through the System Restore service). |

## dashboard

| Command | Arguments | Returns | Description |
| --- | --- | --- | --- |
| `get_dashboard` | — | `Dashboard` |  |
| `get_metrics` | — | `Metrics` |  |
| `get_history` | rangeSecs: u64, maxPoints: Option<usize> | `Vec<Point>` |  |
| `get_system_info` | — | `system_info::SystemInfo` |  |
| `export_system_info` | path: String, format: String | `()` |  |
| `set_ui_state` | visible: bool, page: String | `()` |  |

## data

| Command | Arguments | Returns | Description |
| --- | --- | --- | --- |
| `query_logs` | query: LogQuery | `LogPage` |  |
| `clear_logs` | — | `usize` |  |
| `export_logs` | path: String, format: String, query: LogQuery | `usize` |  |
| `clear_performance_history` | — | `usize` |  |
| `knowledge_base_status` | — | `KbStatus` |  |
| `import_knowledge_base` | path: String, sha256: Option<String> | `KbStatus` | Offline, validated knowledge-base update from a JSON file (optionally pinned by SHA-256). |

## optimizer

| Command | Arguments | Returns | Description |
| --- | --- | --- | --- |
| `optimizer_scan` | — | `Plan` |  |
| `optimizer_execute` | request: RunRequest | `RunResult` |  |
| `optimizer_history` | limit: Option<u32> | `Vec<optimizer::HistoryRow>` |  |
| `list_profiles` | — | `Vec<profiles::Profile>` |  |
| `get_active_profile` | — | `Option<ProfileSession>` |  |
| `apply_profile` | key: String | `ProfileSession` |  |
| `restore_profile` | — | `()` |  |
| `save_profile` | key: Option<String>, name: String, config: profiles::ProfileConfig | `profiles::Profile` |  |
| `delete_profile` | key: String | `()` |  |
| `reset_profile` | key: String | `()` |  |
| `list_rules` | — | `Vec<Rule>` |  |
| `save_rule` | rule: Rule | `Rule` |  |
| `delete_rule` | id: i64 | `()` |  |
| `automation_history` | limit: Option<u32> | `Vec<automation::HistoryEntry>` |  |
| `automation_examples` | — | `Vec<Rule>` |  |
| `set_automation_paused` | paused: bool | `()` |  |
| `list_whitelist` | — | `Vec<WhitelistEntry>` |  |
| `add_whitelist` | entry: WhitelistEntry, withHash: bool | `WhitelistEntry` |  |
| `remove_whitelist` | id: i64 | `()` |  |

## processes

| Command | Arguments | Returns | Description |
| --- | --- | --- | --- |
| `get_processes` | — | `Vec<ProcessInfo>` |  |
| `refresh_processes` | — | `Vec<ProcessInfo>` |  |
| `get_process_icon` | path: String | `Option<String>` |  |
| `get_process_details` | process: ProcessRef | `ProcessDetails` |  |
| `end_process` | process: ProcessRef, force: bool, acknowledged: bool | `EndResult` |  |
| `end_process_elevated` | process: ProcessRef, acknowledged: bool | `EndResult` |  |
| `end_process_tree` | process: ProcessRef, force: bool, acknowledged: bool | `Vec<models::ActionOutcome>` |  |
| `restart_process` | process: ProcessRef, force: bool, acknowledged: bool | `u32` |  |
| `suspend_process` | process: ProcessRef, acknowledged: bool | `u32` |  |
| `resume_process` | process: ProcessRef | `u32` |  |
| `set_process_priority` | process: ProcessRef, priority: String, acknowledged: bool | `String` |  |
| `set_process_affinity` | process: ProcessRef, mask: String, acknowledged: bool | `String` |  |
| `open_file_location` | path: String | `()` |  |
| `verify_signature` | path: String | `SignatureInfo` |  |
| `get_background_apps` | — | `Vec<BackgroundApp>` |  |
| `close_background_apps` | processes: Vec<ProcessRef>, force: bool | `Vec<models::ActionOutcome>` | Batch close for background apps that pass the safety policy (manual, user-confirmed). |
| `export_processes_csv` | path: String | `usize` |  |
| `get_protection_info` | — | `serde_json::Value` |  |

## services

| Command | Arguments | Returns | Description |
| --- | --- | --- | --- |
| `list_services` | — | `Vec<ServiceInfo>` |  |
| `preview_service_change` | name: String, action: String | `ServiceImpact` | Step 1-4 of the change workflow: status, dependencies, risk, impact (read-only). |
| `service_action` | name: String, action: String, acknowledged: bool | `ActionOutcome` | Steps 5-9: backup, (confirmation was done by the UI with `acknowledged`), execute, verify, log. |
| `set_service_start_type` | name: String, startType: String, acknowledged: bool | `ActionOutcome` |  |
| `restore_service` | name: String, force: bool | `ActionOutcome` | Restores the configuration captured before the most recent WinCore change to this service. |

## settings

| Command | Arguments | Returns | Description |
| --- | --- | --- | --- |
| `get_settings` | — | `AppSettings` |  |
| `save_settings` | newSettings: AppSettings | `AppSettings` |  |
| `export_settings` | path: String | `()` |  |
| `import_settings` | path: String | `AppSettings` |  |
| `get_app_info` | — | `AppInfo` |  |
| `check_for_updates` | — | `UpdateStatus` | The update server is intentionally not configured in this build: no endpoint and no signing key exist yet, so nothing is downloaded. See docs/BUILD_WINDOWS.md ("Enabling updates"). |
| `relaunch_as_admin` | — | `()` |  |
| `check_capabilities` | — | `Vec<Capability>` | First-run: read-only checks of what this Windows installation lets WinCore do. |
| `complete_first_run` | language: String, theme: String, applyBalanced: bool | `AppSettings` |  |

## startup

| Command | Arguments | Returns | Description |
| --- | --- | --- | --- |
| `list_startup` | — | `Vec<StartupEntry>` |  |
| `set_startup_enabled` | id: String, enabled: bool | `ActionOutcome` |  |
| `restore_startup` | id: String, force: bool | `ActionOutcome` |  |
| `export_startup_csv` | path: String | `usize` |  |

## storage

Storage Optimizer (`src-tauri/src/commands/storage.rs`). Scans run as background jobs: start one, then poll
`storage_job_status` (or listen to `wincore://storage-job`). File actions refer to items of a **completed** scan
by `jobId` + item ids; the backend re-validates every item before acting.

| Command | Arguments | Returns |
| --- | --- | --- |
| `storage_overview` | — | `Overview` |
| `storage_drives` | — | `Vec<drives::Drive>` |
| `storage_drive_history` | days: u32 | `Vec<history::DrivePoint>` |
| `storage_start_scan` | request: ScanRequest | `JobStatus` |
| `storage_jobs` | — | `Vec<JobStatus>` |
| `storage_job_status` | jobId: String | `JobStatus` |
| `storage_job_control` | jobId: String, action: String | `JobStatus` |
| `storage_tree` | jobId: String, nodeId: Option<u32>, path: Option<String>, limit: Option<usize> | `TreeLevel` |
| `storage_files` | jobId: String | `Vec<finders::FileEntry>` |
| `storage_duplicates` | jobId: String | `Vec<finders::DupGroup>` |
| `storage_empty_folders` | jobId: String | `Vec<finders::EmptyFolder>` |
| `storage_cleaner_result` | jobId: String | `CleanerView` |
| `storage_cleaner_items` | jobId: String, ruleId: String | `Vec<cleaner::CleanItem>` |
| `storage_cleaner_rules` | — | `Vec<cleaner::Rule>` |
| `storage_clean` | request: cleaner::CleanRequest | `cleaner::CleanReport` |
| `storage_file_action` | request: cleaner::FileActionRequest | `cleaner::CleanReport` |
| `storage_reveal` | path: String | `()` |
| `storage_quarantine_list` | query: quarantine::QQuery | `Vec<quarantine::QItem>` |
| `storage_quarantine_summary` | — | `quarantine::QSummary` |
| `storage_quarantine_restore` | ids: Vec<i64>, mode: quarantine::RestoreMode, folder: Option<String> | `BulkOutcome` |
| `storage_quarantine_delete` | ids: Vec<i64> | `BulkOutcome` |
| `storage_exclusions` | — | `Vec<storage::ExclusionRow>` |
| `storage_add_exclusion` | kind: String, value: String, note: Option<String> | `storage::ExclusionRow` |
| `storage_remove_exclusion` | id: i64 | `()` |
| `storage_health` | refresh: bool | `Option<health::HealthReport>` |
| `storage_health_history` | days: u32 | `Vec<health::HealthPoint>` |
| `storage_optimize_overview` | — | `optimize::OptOverview` |
| `storage_optimize_start` | drive: String, operation: optimize::OpKind | `optimize::OpStatus` |
| `storage_optimize_status` | — | `Option<optimize::OpStatus>` |
| `storage_optimize_cancel` | — | `()` |
| `storage_optimize_history` | — | `Vec<optimize::OptRecord>` |
| `storage_schedules` | — | `Vec<automation::Schedule>` |
| `storage_save_schedule` | schedule: automation::Schedule | `i64` |
| `storage_delete_schedule` | id: i64 | `()` |
| `storage_run_schedule` | id: i64 | `String` |
| `storage_history` | query: history::HistoryQuery | `Vec<history::CleanRecord>` |
| `storage_history_items` | id: i64 | `Vec<history::CleanItemRow>` |
| `storage_history_clear` | confirm: bool | `usize` |
| `storage_history_export` | path: String, query: history::HistoryQuery | `usize` |
| `storage_get_settings` | — | `storage::StorageSettings` |
| `storage_save_settings` | settings: storage::StorageSettings | `storage::StorageSettings` |
| `storage_reset_settings` | — | `storage::StorageSettings` |
| `storage_export_config` | path: String | `()` |
| `storage_import_config` | path: String | `storage::StorageSettings` |

## tasks

| Command | Arguments | Returns | Description |
| --- | --- | --- | --- |
| `list_tasks` | — | `Vec<TaskInfo>` |  |
| `get_task` | path: String | `TaskInfo` |  |
| `set_task_enabled` | path: String, enabled: bool, acknowledged: bool | `ActionOutcome` |  |
| `run_task` | path: String | `ActionOutcome` |  |
| `restore_task` | path: String, force: bool | `ActionOutcome` |  |

## Events (backend → frontend)

| Event | Payload |
| --- | --- |
| `wincore://notice` | `{ title, body, level }` |
| `wincore://navigate` | `{ page, action }` (tray menu) |
| `wincore://profile` | `{ active }` |
| `wincore://automation` | `{ ruleId, result, message }` |
| `wincore://automation-state` | `{ paused }` |
| `wincore://settings` | `AppSettings` |
| `wincore://storage-job` | `JobStatus` (scan finished) |
| `wincore://storage-health` | `{}` (background health check stored) |
| `wincore://storage-schedule` | `{ id, result }` |
| `wincore://storage-cleaned` | `{ historyId }` |
| `wincore://storage-optimize` | `OpStatus` (drive optimization finished) |

## Command-line modes

| Arguments | Purpose |
| --- | --- |
| `--minimized` | start hidden in the tray (used by the Run-at-sign-in entry) |
| `--wincore-helper <payload> <result>` | one-shot elevated helper (started by WinCore through UAC only) |
| `--pending-changes` | exit code = number of unrestored system changes (uninstaller) |
| `--restore-pending [--quiet]` | restore all pending system changes, conflict-aware (uninstaller) |
| `--wait-pid <pid>` | wait for a previous instance to exit (relaunch as administrator) |
