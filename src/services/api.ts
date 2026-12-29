// Typed wrappers around the backend commands. The frontend never builds shell commands:
// every privileged action is a named, validated backend command.
import { invoke } from "@tauri-apps/api/core";
import type * as T from "@/types";

export class ApiError extends Error {
  code: string;
  win32?: number | null;
  constructor(p: T.AppErrorPayload) {
    super(p.message);
    this.code = p.code;
    this.win32 = p.win32;
  }
}

export function toApiError(e: unknown): ApiError {
  if (e instanceof ApiError) return e;
  if (e && typeof e === "object" && "code" in e && "message" in e) {
    const p = e as T.AppErrorPayload;
    return new ApiError({ code: String(p.code).toLowerCase(), message: String(p.message), win32: p.win32 ?? null });
  }
  return new ApiError({ code: "other", message: e instanceof Error ? e.message : String(e) });
}

export const isTauri = (): boolean => typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;

export async function call<R>(cmd: string, args?: Record<string, unknown>): Promise<R> {
  if (!isTauri()) {
    throw new ApiError({ code: "unsupported", message: "WinCore Manager backend is not available (running outside the desktop app)." });
  }
  try {
    return await invoke<R>(cmd, args);
  } catch (e) {
    throw toApiError(e);
  }
}

export const api = {
  // dashboard / monitoring
  getDashboard: () => call<T.Dashboard>("get_dashboard"),
  getMetrics: () => call<T.Metrics>("get_metrics"),
  getHistory: (rangeSecs: number, maxPoints?: number) => call<T.Point[]>("get_history", { rangeSecs, maxPoints }),
  getSystemInfo: () => call<T.SystemInfo>("get_system_info"),
  exportSystemInfo: (path: string, format: "json" | "txt" | "csv") => call<void>("export_system_info", { path, format }),
  setUiState: (visible: boolean, page: string) => call<void>("set_ui_state", { visible, page }),

  // processes
  getProcesses: () => call<T.ProcessInfo[]>("get_processes"),
  refreshProcesses: () => call<T.ProcessInfo[]>("refresh_processes"),
  getProcessIcon: (path: string) => call<string | null>("get_process_icon", { path }),
  getProcessDetails: (process: T.ProcessRef) => call<T.ProcessDetails>("get_process_details", { process }),
  endProcess: (process: T.ProcessRef, force: boolean, acknowledged: boolean) => call<T.EndResult>("end_process", { process, force, acknowledged }),
  endProcessElevated: (process: T.ProcessRef, acknowledged: boolean) => call<T.EndResult>("end_process_elevated", { process, acknowledged }),
  endProcessTree: (process: T.ProcessRef, force: boolean, acknowledged: boolean) => call<T.ActionOutcome[]>("end_process_tree", { process, force, acknowledged }),
  restartProcess: (process: T.ProcessRef, force: boolean, acknowledged: boolean) => call<number>("restart_process", { process, force, acknowledged }),
  suspendProcess: (process: T.ProcessRef, acknowledged: boolean) => call<number>("suspend_process", { process, acknowledged }),
  resumeProcess: (process: T.ProcessRef) => call<number>("resume_process", { process }),
  setProcessPriority: (process: T.ProcessRef, priority: string, acknowledged: boolean) => call<string>("set_process_priority", { process, priority, acknowledged }),
  setProcessAffinity: (process: T.ProcessRef, mask: string, acknowledged: boolean) => call<string>("set_process_affinity", { process, mask, acknowledged }),
  openFileLocation: (path: string) => call<void>("open_file_location", { path }),
  verifySignature: (path: string) => call<T.SignatureInfo>("verify_signature", { path }),
  getBackgroundApps: () => call<T.BackgroundApp[]>("get_background_apps"),
  closeBackgroundApps: (processes: T.ProcessRef[], force: boolean) => call<T.ActionOutcome[]>("close_background_apps", { processes, force }),
  exportProcessesCsv: (path: string) => call<number>("export_processes_csv", { path }),
  getProtectionInfo: () => call<T.ProtectionInfo>("get_protection_info"),

  // services
  listServices: () => call<T.ServiceInfo[]>("list_services"),
  previewServiceChange: (name: string, action: string) => call<T.ServiceImpact>("preview_service_change", { name, action }),
  serviceAction: (name: string, action: string, acknowledged: boolean) => call<T.ActionOutcome>("service_action", { name, action, acknowledged }),
  setServiceStartType: (name: string, startType: string, acknowledged: boolean) => call<T.ActionOutcome>("set_service_start_type", { name, startType, acknowledged }),
  restoreService: (name: string, force: boolean) => call<T.ActionOutcome>("restore_service", { name, force }),

  // startup
  listStartup: () => call<T.StartupEntry[]>("list_startup"),
  setStartupEnabled: (id: string, enabled: boolean) => call<T.ActionOutcome>("set_startup_enabled", { id, enabled }),
  restoreStartup: (id: string, force: boolean) => call<T.ActionOutcome>("restore_startup", { id, force }),
  exportStartupCsv: (path: string) => call<number>("export_startup_csv", { path }),

  // scheduled tasks
  listTasks: () => call<T.TaskInfo[]>("list_tasks"),
  getTask: (path: string) => call<T.TaskInfo>("get_task", { path }),
  setTaskEnabled: (path: string, enabled: boolean, acknowledged: boolean) => call<T.ActionOutcome>("set_task_enabled", { path, enabled, acknowledged }),
  runTask: (path: string) => call<T.ActionOutcome>("run_task", { path }),
  restoreTask: (path: string, force: boolean) => call<T.ActionOutcome>("restore_task", { path, force }),

  // optimizer, profiles, automation, whitelist
  optimizerScan: () => call<T.Plan>("optimizer_scan"),
  optimizerExecute: (request: { items: T.PlanItem[]; allowForce: boolean; profile?: string | null }) => call<T.RunResult>("optimizer_execute", { request }),
  optimizerHistory: (limit?: number) => call<T.HistoryRow[]>("optimizer_history", { limit }),
  listProfiles: () => call<T.Profile[]>("list_profiles"),
  getActiveProfile: () => call<T.ProfileSession | null>("get_active_profile"),
  applyProfile: (key: string) => call<T.ProfileSession>("apply_profile", { key }),
  restoreProfile: () => call<void>("restore_profile"),
  saveProfile: (key: string | null, name: string, config: T.ProfileConfig) => call<T.Profile>("save_profile", { key, name, config }),
  deleteProfile: (key: string) => call<void>("delete_profile", { key }),
  resetProfile: (key: string) => call<void>("reset_profile", { key }),
  listRules: () => call<T.Rule[]>("list_rules"),
  saveRule: (rule: T.Rule) => call<T.Rule>("save_rule", { rule }),
  deleteRule: (id: number) => call<void>("delete_rule", { id }),
  automationHistory: (limit?: number) => call<T.AutomationHistoryEntry[]>("automation_history", { limit }),
  automationExamples: () => call<T.Rule[]>("automation_examples"),
  setAutomationPaused: (paused: boolean) => call<void>("set_automation_paused", { paused }),
  listWhitelist: () => call<T.WhitelistEntry[]>("list_whitelist"),
  addWhitelist: (entry: Partial<T.WhitelistEntry>, withHash: boolean) =>
    call<T.WhitelistEntry>("add_whitelist", { entry: { id: 0, createdAt: 0, exePath: null, exeName: null, publisher: null, fileHash: null, profileId: null, note: null, ...entry }, withHash }),
  removeWhitelist: (id: number) => call<void>("remove_whitelist", { id }),

  // backup
  listSnapshots: () => call<T.Snapshot[]>("list_snapshots"),
  listBackupItems: (snapshotId: number) => call<T.BackupItem[]>("list_backup_items", { snapshotId }),
  createSnapshot: (label: string) => call<[number, number]>("create_snapshot", { label }),
  restoreBackupItem: (id: number, force: boolean) => call<T.ActionOutcome>("restore_backup_item", { id, force }),
  restoreSnapshot: (id: number, force: boolean) => call<T.ActionOutcome[]>("restore_snapshot", { id, force }),
  exportBackup: (id: number, path: string) => call<void>("export_backup", { id, path }),
  importBackup: (path: string) => call<number>("import_backup", { path }),
  pendingSystemChanges: () => call<number>("pending_system_changes"),
  createRestorePoint: (description: string) => call<T.ActionOutcome>("create_restore_point", { description }),

  // logs and data
  queryLogs: (query: T.LogQuery) => call<T.LogPage>("query_logs", { query }),
  clearLogs: () => call<number>("clear_logs"),
  exportLogs: (path: string, format: "csv" | "json", query: T.LogQuery) => call<number>("export_logs", { path, format, query }),
  clearPerformanceHistory: () => call<number>("clear_performance_history"),
  knowledgeBaseStatus: () => call<T.KbStatus>("knowledge_base_status"),
  importKnowledgeBase: (path: string, sha256?: string | null) => call<T.KbStatus>("import_knowledge_base", { path, sha256: sha256 || null }),

  // settings / app
  getSettings: () => call<T.AppSettings>("get_settings"),
  saveSettings: (newSettings: T.AppSettings) => call<T.AppSettings>("save_settings", { newSettings }),
  exportSettings: (path: string) => call<void>("export_settings", { path }),
  importSettings: (path: string) => call<T.AppSettings>("import_settings", { path }),
  getAppInfo: () => call<T.AppInfo>("get_app_info"),
  checkForUpdates: () => call<T.UpdateStatus>("check_for_updates"),
  relaunchAsAdmin: () => call<void>("relaunch_as_admin"),
  checkCapabilities: () => call<T.Capability[]>("check_capabilities"),
  completeFirstRun: (language: string, theme: string, applyBalanced: boolean) => call<T.AppSettings>("complete_first_run", { language, theme, applyBalanced }),
};

export const refOf = (p: { pid: number; createTime: string; exePath?: string | null }): T.ProcessRef => ({
  pid: p.pid,
  createTime: p.createTime,
  exePath: p.exePath ?? null,
});
