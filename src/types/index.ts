// Types mirroring the Rust backend's serialized structures (serde camelCase).

export type SafetyClass = "protected" | "essential" | "optional" | "resource_intensive" | "unknown";
export type AppCategory = "foreground" | "background" | "system" | "service" | "driver" | "user" | "security" | "updater" | "unknown";
export type SignatureState = "unchecked" | "signed" | "unsigned" | "invalid" | "untrusted" | "unavailable";
export type Risk = "low" | "medium" | "high" | "critical";
export type ProtectionLevel = "none" | "essential" | "protected";

export interface AppErrorPayload {
  code: string;
  message: string;
  win32?: number | null;
}

export interface SignatureInfo {
  state: SignatureState;
  signer?: string | null;
  catalogSigned: boolean;
  detail?: string | null;
}

export interface ProcessRef {
  pid: number;
  createTime: string;
  exePath?: string | null;
}

export interface Classification {
  category: AppCategory;
  safety: SafetyClass;
  protected: boolean;
  reasons: string[];
  recommendation?: string | null;
  description?: string | null;
}

export interface ProcessInfo {
  pid: number;
  ppid?: number | null;
  name: string;
  exePath?: string | null;
  publisher?: string | null;
  description?: string | null;
  user?: string | null;
  sessionId?: number | null;
  cpu: number;
  workingSet: number;
  privateBytes?: number | null;
  diskReadBps: number;
  diskWriteBps: number;
  threads: number;
  handles?: number | null;
  startTime?: number | null;
  createTime: string;
  priority?: string | null;
  architecture?: string | null;
  signature: SignatureInfo;
  classification: Classification;
  status: string;
  hasWindow: boolean;
  isForeground: boolean;
  services: string[];
  whitelisted: boolean;
  accessible: boolean;
}

export interface ActionOutcome {
  target: string;
  success: boolean;
  code?: string | null;
  message: string;
}

export interface Verdict {
  level: ProtectionLevel;
  reason?: string | null;
  suspicious: boolean;
}

export interface VersionInfo {
  company?: string | null;
  description?: string | null;
  product?: string | null;
  version?: string | null;
}

export interface ProcessDetails {
  info: ProcessInfo;
  commandLine: string[];
  version: VersionInfo;
  signature: SignatureInfo;
  affinity?: number | null;
  systemAffinity?: number | null;
  parentName?: string | null;
  children: [number, string][];
  protection: Verdict;
  observedSecs: number;
}

export interface EndResult {
  result: "closed" | "terminated" | "needs_force" | "needs_elevation" | string;
  message: string;
}

export interface BackgroundApp {
  key: string;
  name: string;
  exePath?: string | null;
  publisher?: string | null;
  processCount: number;
  childCount: number;
  cpu: number;
  workingSet: number;
  backgroundSecs: number;
  category: AppCategory;
  safety: SafetyClass;
  protected: boolean;
  whitelisted: boolean;
  recommendation: string;
  reasons: string[];
  risk: Risk;
  processes: ProcessRef[];
  hasWindow: boolean;
}

export interface Battery {
  present: boolean;
  percent?: number | null;
  charging: boolean;
  acOnline?: boolean | null;
  secondsLeft?: number | null;
  saverOn: boolean;
}

export interface GpuSample {
  name: string;
  usage?: number | null;
  memoryUsed?: number | null;
  memoryTotal?: number | null;
}

export interface Metrics {
  ts: number;
  cpu: number;
  cpuCores: number[];
  cpuFreqMhz?: number | null;
  cpuTempC?: number | null;
  ramTotal: number;
  ramUsed: number;
  ramAvailable: number;
  commitUsed: number;
  commitLimit: number;
  diskReadBps?: number | null;
  diskWriteBps?: number | null;
  diskActivePct?: number | null;
  netRxBps?: number | null;
  netTxBps?: number | null;
  gpu: GpuSample[];
  gpuUsage?: number | null;
  battery: Battery;
  uptimeSecs: number;
  processCount: number;
}

export interface Point {
  ts: number;
  cpu: number;
  ramUsed: number;
  ramTotal: number;
  commitUsed: number;
  diskRead: number;
  diskWrite: number;
  diskActive: number;
  netRx: number;
  netTx: number;
  gpu: number;
  processCount: number;
}

export interface Availability {
  cpuTemp?: string | null;
  gpu?: string | null;
  gpuTemp: string;
  diskCounters?: string | null;
  battery?: string | null;
  processNetwork: string;
}

export interface TopProcess {
  pid: number;
  name: string;
  cpu: number;
  workingSet: number;
  exePath?: string | null;
  safety: SafetyClass;
}

export interface Recommendation {
  kind: string;
  title: string;
  detail: string;
  severity: "info" | "warning" | "critical" | string;
}

export interface Dashboard {
  metrics: Metrics;
  availability: Availability;
  counts: {
    processes: number;
    background: number;
    servicesRunning: number;
    servicesStopped: number;
    startupApps: number;
    startupEnabled: number;
  };
  topCpu: TopProcess[];
  topRam: TopProcess[];
  recommendations: Recommendation[];
  activeProfile: string;
  automationEnabled: boolean;
  automationPaused: boolean;
  isAdmin: boolean;
}

export type StartType = "boot" | "system" | "automatic" | "automatic_delayed" | "manual" | "disabled" | "unknown";

export interface ServiceInfo {
  name: string;
  displayName: string;
  description?: string | null;
  status: string;
  startType: StartType;
  delayedStart: boolean;
  binaryPath?: string | null;
  account?: string | null;
  pid?: number | null;
  dependencies: string[];
  dependents: string[];
  publisher?: string | null;
  canStop: boolean;
  canPause: boolean;
  sharedProcess: boolean;
  protection: Verdict;
  risk: Risk | string;
}

export interface ServiceImpact {
  service: ServiceInfo;
  affectedDependents: string[];
  requiresAdmin: boolean;
  risk: string;
  impact: string;
  allowed: boolean;
  blockedReason?: string | null;
}

export type StartupLocation =
  | "hkcu_run"
  | "hkcu_run_once"
  | "hklm_run"
  | "hklm_run_once"
  | "hklm_run32"
  | "hklm_run_once32"
  | "user_startup_folder"
  | "common_startup_folder"
  | "scheduled_task";

export interface StartupEntry {
  id: string;
  name: string;
  command: string;
  executable?: string | null;
  publisher?: string | null;
  location: StartupLocation;
  locationLabel: string;
  startupType: string;
  enabled: boolean;
  requiresAdmin: boolean;
  impact?: string | null;
  lastDetected: string;
  exists: boolean;
  recommendation: string;
  protected: boolean;
}

export interface TaskInfo {
  name: string;
  path: string;
  folder: string;
  description?: string | null;
  author?: string | null;
  status: string;
  enabled: boolean;
  triggers: string[];
  logonOrBoot: boolean;
  nextRun?: string | null;
  lastRun?: string | null;
  lastResult: number;
  lastResultText: string;
  action?: string | null;
  publisher?: string | null;
  protection: Verdict;
  risk: string;
}

export type PlanKind = "close_app" | "disable_startup" | "service_manual" | "disable_task";

export interface PlanItem {
  id: string;
  kind: PlanKind;
  title: string;
  target: string;
  reason: string;
  impact: string;
  risk: Risk;
  selected: boolean;
  requiresAdmin: boolean;
  estRamBytes: number;
  estCpu: number;
  processes: ProcessRef[];
  publisher?: string | null;
}

export interface Plan {
  createdAt: number;
  profile: string;
  items: PlanItem[];
  skippedProtected: number;
  skippedWhitelisted: number;
  scannedProcesses: number;
  scannedServices: number;
  scannedStartup: number;
  scannedTasks: number;
  cpuNow: number;
  ramUsedNow: number;
  ramTotal: number;
  notes: string[];
}

export interface ActionResult {
  id: string;
  kind: PlanKind;
  target: string;
  result: string;
  message: string;
}

export interface RunResult {
  historyId: number;
  cpuBefore: number;
  cpuAfter: number;
  ramBefore: number;
  ramAfter: number;
  processesClosed: number;
  servicesChanged: number;
  startupChanged: number;
  tasksChanged: number;
  failed: number;
  skippedProtected: number;
  durationMs: number;
  actions: ActionResult[];
}

export interface HistoryRow {
  id: number;
  startedAt: number;
  profileKey?: string | null;
  cpuBefore?: number | null;
  cpuAfter?: number | null;
  ramBefore?: number | null;
  ramAfter?: number | null;
  processesClosed: number;
  servicesChanged: number;
  startupChanged: number;
  tasksChanged: number;
  failedActions: number;
  skippedProtected: number;
  durationMs?: number | null;
}

export interface ProfileConfig {
  description: string;
  lowerBackgroundPriority: boolean;
  boostApps: string[];
  protectApps: string[];
  suggestClosing: boolean;
  powerScheme?: string | null;
  pollingIntervalMs?: number | null;
  gameExecutables: string[];
  whitelist: string[];
  cpuThresholdPercent?: number | null;
  ramThresholdMb?: number | null;
}

export interface Profile {
  id: number;
  key: string;
  name: string;
  builtin: boolean;
  config: ProfileConfig;
}

export interface ProfileSession {
  key: string;
  name: string;
  previousKey?: string | null;
  previousPower?: string | null;
  appliedPower?: string | null;
  appliedAt: number;
  adjustedCount: number;
}

export type Condition = "cpu_above" | "ram_above_idle" | "process_started" | "process_exited" | "on_battery" | "on_ac";
export type RuleAction = "notify" | "set_priority" | "request_close" | "apply_profile" | "restore_profile";

export interface Rule {
  id: number;
  name: string;
  enabled: boolean;
  targetExe?: string | null;
  targetPath?: string | null;
  condition: Condition;
  threshold?: number | null;
  minDurationSecs: number;
  action: RuleAction;
  actionParam?: string | null;
  cooldownSecs: number;
  maxRetries: number;
  lastExecutedAt?: number | null;
  executionCount: number;
  riskLevel: string;
}

export interface AutomationHistoryEntry {
  id: number;
  ruleId: number;
  executedAt: number;
  target?: string | null;
  action: string;
  result: string;
  message?: string | null;
}

export interface WhitelistEntry {
  id: number;
  exePath?: string | null;
  exeName?: string | null;
  publisher?: string | null;
  fileHash?: string | null;
  profileId?: number | null;
  note?: string | null;
  createdAt: number;
}

export interface Snapshot {
  id: number;
  uuid: string;
  createdAt: number;
  label: string;
  kind: string;
  itemCount: number;
  pending: number;
}

export interface BackupItem {
  id: number;
  snapshotId: number;
  createdAt: number;
  operation: string;
  targetKind: string;
  targetId: string;
  previousValue: unknown;
  newValue?: unknown;
  restoreStatus: string;
  restoredAt?: number | null;
  message?: string | null;
}

export interface ActivityLog {
  id: number;
  ts: number;
  action: string;
  target?: string | null;
  targetPid?: number | null;
  executedBy: string;
  module: string;
  previousValue?: string | null;
  newValue?: string | null;
  result: string;
  errorCode?: string | null;
  errorMessage?: string | null;
  riskLevel: string;
}

export interface LogQuery {
  search?: string | null;
  module?: string | null;
  result?: string | null;
  fromTs?: number | null;
  toTs?: number | null;
  limit?: number | null;
  offset?: number | null;
}

export interface LogPage {
  rows: ActivityLog[];
  total: number;
}

export interface KbStatus {
  version: number;
  entries: number;
}

export interface AppSettings {
  language: "en" | "id" | string;
  theme: "system" | "dark" | "light" | string;
  compactMode: boolean;
  startMinimized: boolean;
  runOnStartup: boolean;
  minimizeToTray: boolean;
  closeToTray: boolean;
  refreshIntervalMs: number;
  backgroundIntervalMs: number;
  enableGpuMonitoring: boolean;
  enableNetworkMonitoring: boolean;
  historyRetentionHours: number;
  defaultProfile: string;
  autoOptimize: boolean;
  requireConfirmation: boolean;
  cpuThresholdPercent: number;
  ramThresholdMb: number;
  gracefulTimeoutMs: number;
  automationEnabled: boolean;
  backupBeforeChanges: boolean;
  logRetentionDays: number;
  backupLocation: string;
  updateChannel: string;
  firstRunCompleted: boolean;
}

export interface AppInfo {
  version: string;
  name: string;
  publisher: string;
  dataDir: string;
  databasePath: string;
  schemaVersion: number;
  isAdmin: boolean;
  exePath: string;
  runOnStartupRegistered: boolean;
  kbVersion: number;
  updateConfigured: boolean;
  webviewVersion?: string | null;
  uptimeSecs: number;
  processMemory?: number | null;
}

export interface UpdateStatus {
  configured: boolean;
  currentVersion: string;
  channel: string;
  message: string;
}

export interface Capability {
  key: string;
  ok: boolean;
  detail: string;
}

export interface GpuInfo {
  name: string;
  dedicatedMemory: number;
  sharedMemory: number;
  vendorId: number;
}

export interface StorageInfo {
  name: string;
  mountPoint: string;
  fileSystem: string;
  kind: string;
  total: number;
  available: number;
  removable: boolean;
}

export interface NetAdapter {
  name: string;
  description: string;
  mac?: string | null;
  ipv4: string[];
  ipv6: string[];
  up: boolean;
  speedMbps?: number | null;
}

export interface SystemInfo {
  computerName?: string | null;
  windowsEdition?: string | null;
  windowsVersion?: string | null;
  windowsBuild?: string | null;
  architecture: string;
  processor?: string | null;
  physicalCores?: number | null;
  logicalProcessors: number;
  totalRam: number;
  availableRam: number;
  motherboard?: string | null;
  systemModel?: string | null;
  biosVendor?: string | null;
  biosVersion?: string | null;
  biosDate?: string | null;
  firmwareType?: string | null;
  gpus: GpuInfo[];
  storage: StorageInfo[];
  network: NetAdapter[];
  batteryPresent: boolean;
  batteryPercent?: number | null;
  secureBoot?: boolean | null;
  tpm?: string | null;
  isAdmin: boolean;
  bootTime?: number | null;
}

export interface ProtectionInfo {
  criticalProcesses: string[];
  securityProcesses: string[];
  driverProcesses: string[];
  antiCheatProcesses: string[];
  protectedServices: string[];
  protectedTaskFolders: string[];
  canBeDisabled: false;
}

export interface Notice {
  title: string;
  body: string;
  level: "info" | "success" | "warning" | "error" | string;
}

export type PageKey =
  | "dashboard"
  | "processes"
  | "background"
  | "services"
  | "startup"
  | "tasks"
  | "optimizer"
  | "storage"
  | "performance"
  | "profiles"
  | "automation"
  | "system"
  | "logs"
  | "backup"
  | "settings"
  | "about";
