// Storage Optimizer command wrappers. Every destructive call references items of a scan the
// backend ran itself (job id + item ids); paths from the UI are never deleted directly.
import { call } from "@/services/api";
import type * as S from "@/types/storage";

export const storageApi = {
  overview: () => call<S.Overview>("storage_overview"),
  drives: () => call<S.Drive[]>("storage_drives"),
  driveHistory: (days: number) => call<S.DrivePoint[]>("storage_drive_history", { days }),

  startScan: (request: S.ScanRequest) => call<S.JobStatus>("storage_start_scan", { request }),
  jobs: () => call<S.JobStatus[]>("storage_jobs"),
  jobStatus: (jobId: string) => call<S.JobStatus>("storage_job_status", { jobId }),
  jobControl: (jobId: string, action: "pause" | "resume" | "cancel") => call<S.JobStatus>("storage_job_control", { jobId, action }),

  tree: (jobId: string, nodeId?: number, path?: string, limit?: number) => call<S.TreeLevel>("storage_tree", { jobId, nodeId, path, limit }),
  files: (jobId: string) => call<S.FileEntry[]>("storage_files", { jobId }),
  duplicates: (jobId: string) => call<S.DupGroup[]>("storage_duplicates", { jobId }),
  emptyFolders: (jobId: string) => call<S.EmptyFolder[]>("storage_empty_folders", { jobId }),
  cleanerResult: (jobId: string) => call<S.CleanerView>("storage_cleaner_result", { jobId }),
  cleanerItems: (jobId: string, ruleId: string) => call<S.CleanItem[]>("storage_cleaner_items", { jobId, ruleId }),
  cleanerRules: () => call<S.CleanRule[]>("storage_cleaner_rules"),

  clean: (request: { jobId: string; ruleIds: string[]; excludedItems: number[]; mode: S.ActionMode }) => call<S.CleanReport>("storage_clean", { request }),
  fileAction: (request: { jobId: string; itemIds: number[]; action: S.ActionMode; ackHighRisk: boolean; confirmPermanent: boolean }) =>
    call<S.CleanReport>("storage_file_action", { request }),
  reveal: (path: string) => call<void>("storage_reveal", { path }),

  quarantineList: (query: { search?: string; status?: string; category?: string }) => call<S.QItem[]>("storage_quarantine_list", { query }),
  quarantineSummary: () => call<S.QSummary>("storage_quarantine_summary"),
  quarantineRestore: (ids: number[], mode: "original" | "rename" | "folder", folder?: string) => call<S.BulkOutcome>("storage_quarantine_restore", { ids, mode, folder }),
  quarantineDelete: (ids: number[]) => call<S.BulkOutcome>("storage_quarantine_delete", { ids }),

  exclusions: () => call<S.ExclusionRow[]>("storage_exclusions"),
  addExclusion: (kind: string, value: string, note?: string) => call<S.ExclusionRow>("storage_add_exclusion", { kind, value, note }),
  removeExclusion: (id: number) => call<void>("storage_remove_exclusion", { id }),

  health: (refresh: boolean) => call<S.HealthReport | null>("storage_health", { refresh }),
  healthHistory: (days: number) => call<S.HealthPoint[]>("storage_health_history", { days }),

  optimizeOverview: () => call<S.OptOverview>("storage_optimize_overview"),
  optimizeStart: (drive: string, operation: S.OpKind) => call<S.OpStatus>("storage_optimize_start", { drive, operation }),
  optimizeStatus: () => call<S.OpStatus | null>("storage_optimize_status"),
  optimizeCancel: () => call<void>("storage_optimize_cancel"),
  optimizeHistory: () => call<S.OptRecord[]>("storage_optimize_history"),

  schedules: () => call<S.Schedule[]>("storage_schedules"),
  saveSchedule: (schedule: Partial<S.Schedule> & { name: string; enabled: boolean; config: S.ScheduleConfig }) => call<number>("storage_save_schedule", { schedule }),
  deleteSchedule: (id: number) => call<void>("storage_delete_schedule", { id }),
  runSchedule: (id: number) => call<string>("storage_run_schedule", { id }),

  history: (query: S.HistoryQuery) => call<S.CleanRecord[]>("storage_history", { query }),
  historyItems: (id: number) => call<S.CleanItemRow[]>("storage_history_items", { id }),
  historyClear: () => call<number>("storage_history_clear", { confirm: true }),
  historyExport: (path: string, query: S.HistoryQuery) => call<number>("storage_history_export", { path, query }),

  getSettings: () => call<S.StorageSettings>("storage_get_settings"),
  saveSettings: (settings: S.StorageSettings) => call<S.StorageSettings>("storage_save_settings", { settings }),
  resetSettings: () => call<S.StorageSettings>("storage_reset_settings"),
  exportConfig: (path: string) => call<void>("storage_export_config", { path }),
  importConfig: (path: string) => call<S.StorageSettings>("storage_import_config", { path }),
};
