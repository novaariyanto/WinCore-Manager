// Storage Optimizer types (mirror src-tauri/src/storage, camelCase).

export type DriveKind = "hdd" | "sata_ssd" | "nvme_ssd" | "ssd" | "external" | "usb_flash" | "removable" | "network" | "virtual" | "optical" | "unknown";

export interface Drive {
  letter: string;
  root: string;
  label: string;
  kind: DriveKind;
  driveType: string;
  fileSystem: string | null;
  total: number;
  free: number;
  used: number;
  usagePct: number;
  ready: boolean;
  readOnly: boolean;
  serial: number | null;
  busType: string | null;
  diskNumbers: number[];
  model: string | null;
  seekPenalty: boolean | null;
  trimEnabled: boolean | null;
  isSystem: boolean;
  requiresConsent: boolean;
  status: string;
}

export type JobKind = "analyzer" | "large" | "old" | "duplicates" | "empty" | "cleaner";

export interface JobStatus {
  id: string;
  kind: JobKind;
  scanType: string;
  target: string;
  roots: string[];
  source: string;
  state: "running" | "paused" | "completed" | "cancelled" | "failed" | string;
  files: number;
  folders: number;
  bytes: number;
  errors: number;
  skipped: number;
  phase: string;
  phaseDone: number;
  phaseTotal: number;
  percent: number | null;
  percentIsEstimate: boolean;
  etaSecs: number | null;
  current: string;
  startedAt: number;
  finishedAt: number | null;
  elapsedMs: number;
  error: string | null;
  warnings: string[];
  sessionId: number | null;
}

export interface ScanRequest {
  kind: JobKind;
  scanType?: string;
  roots?: string[];
  consentDrives?: string[];
  minSize?: number;
  olderThanDays?: number;
  timeBasis?: "created" | "modified" | "accessed";
  withAllocated?: boolean;
  categories?: string[];
  limit?: number;
}

export interface SessionRow {
  id: number;
  kind: string;
  scanType: string;
  target: string;
  source: string;
  startedAt: number;
  finishedAt: number | null;
  status: string;
  files: number;
  folders: number;
  bytes: number;
  errors: number;
  resultCount: number;
  resultBytes: number;
}

export interface CategoryStat {
  category: string;
  bytes: number;
  files: number;
}

export interface VolumeIo {
  volume: string;
  readBps: number;
  writeBps: number;
}

export interface Recommendation {
  id: string;
  level: string;
  title: string;
  detail: string;
  tab: string;
}

export interface Alert {
  key: string;
  level: string;
  title: string;
  body: string;
}

export interface QSummary {
  items: number;
  bytes: number;
  expiring7d: number;
  root: string;
}

export interface NvmeHealth {
  criticalWarning: number;
  criticalWarningFlags: string[];
  temperatureC: number | null;
  availableSpare: number;
  availableSpareThreshold: number;
  percentageUsed: number;
  dataReadBytes: number;
  dataWrittenBytes: number;
  powerCycles: number;
  powerOnHours: number;
  unsafeShutdowns: number;
  mediaErrors: number;
  errorLogEntries: number;
  warningTempMinutes: number;
  criticalTempMinutes: number;
}

export interface SmartAttr {
  id: number;
  name: string;
  current: number;
  worst: number;
  rawHex: string;
  rawCount: number | null;
}

export interface DiskHealth {
  diskNumber: number;
  model: string | null;
  manufacturer: string | null;
  mediaType: string | null;
  busType: string | null;
  firmware: string | null;
  size: number | null;
  volumes: string[];
  status: "healthy" | "warning" | "critical" | "unknown" | "unsupported" | string;
  statusReasons: string[];
  windowsHealth: string | null;
  temperatureC: number | null;
  temperatureMaxC: number | null;
  temperatureWarningC: number | null;
  temperatureCriticalC: number | null;
  powerOnHours: number | null;
  powerCycles: number | null;
  startStopCycles: number | null;
  wearPct: number | null;
  readErrorsTotal: number | null;
  readErrorsUncorrected: number | null;
  writeErrorsTotal: number | null;
  writeErrorsUncorrected: number | null;
  reallocatedSectors: number | null;
  pendingSectors: number | null;
  uncorrectableSectors: number | null;
  nvme: NvmeHealth | null;
  smart: SmartAttr[];
  sources: string[];
  notes: string[];
}

export interface HealthReport {
  disks: DiskHealth[];
  checkedAt: number;
  elevated: boolean;
  notes: string[];
}

export interface HealthPoint {
  ts: number;
  diskId: string;
  status: string;
  temperatureC: number | null;
  percentageUsed: number | null;
}

export interface Overview {
  drives: Drive[];
  volumeIo: VolumeIo[];
  categories: [SessionRow, CategoryStat[]] | null;
  lastScans: { analyzer: SessionRow | null; cleaner: SessionRow | null; duplicates: SessionRow | null; large: SessionRow | null };
  cleanableSafe: number | null;
  cleanableAll: number | null;
  cleanerScannedAt: number | null;
  quarantine: QSummary;
  totalCleaned: number;
  totalReclaimed: number | null;
  health: HealthReport | null;
  alerts: Alert[];
  running: JobStatus[];
  recommendations: Recommendation[];
  elevated: boolean;
}

export interface DrivePoint {
  ts: number;
  drive: string;
  total: number;
  free: number;
}

export interface NodeView {
  id: number;
  name: string;
  path: string;
  size: number;
  allocated: number | null;
  files: number;
  folders: number;
  ownFilesSize: number;
  percent: number;
  modified: number;
  status: "ok" | "access_denied" | "error" | string;
  hasChildren: boolean;
  cloudFiles: number;
}

export interface TreeLevel {
  node: NodeView;
  ancestors: NodeView[];
  children: NodeView[];
  totalChildren: number;
  categories: CategoryStat[];
  withAllocated: boolean;
  totalSize: number;
  totalAllocated: number;
  finishedAt: number;
}

export type Protection = "normal" | "review" | "high_risk" | "protected";

export interface FileEntry {
  id: number;
  path: string;
  name: string;
  size: number;
  allocated: number | null;
  fileType: string;
  created: number;
  modified: number;
  accessed: number;
  drive: string;
  protection: Protection;
  protectionReason: string | null;
  cloud: boolean;
  hidden: boolean;
}

export interface DupFile {
  id: number;
  path: string;
  created: number;
  modified: number;
  protection: Protection;
  protectionReason: string | null;
  hardLinks: string[];
}

export interface DupGroup {
  id: number;
  sha256: string;
  size: number;
  files: DupFile[];
  reclaimable: number;
}

export interface EmptyFolder {
  id: number;
  path: string;
  name: string;
  parent: string;
  created: number;
  modified: number;
  nested: string[];
  protection: Protection;
  protectionReason: string | null;
}

export type CleanRisk = "safe" | "review" | "high";
export type CleanMethod = "files" | "recycle_bin" | "official" | "tool";

export interface CleanRule {
  id: string;
  group: string;
  name: string;
  description: string;
  risk: CleanRisk;
  method: CleanMethod;
  roots: string[];
  patterns: string[];
  recursive: boolean;
  minAgeHours: number;
  defaultSelected: boolean;
  requiresAdmin: boolean;
  canQuarantine: boolean;
  warning: string | null;
  processes: string[];
}

export interface CleanCategory {
  rule: CleanRule;
  files: number;
  bytes: number;
  sizeKnown: boolean;
  denied: number;
  note: string | null;
  running: string[];
  toolAvailable: boolean | null;
}

export interface RecycleInfo {
  drive: string;
  items: number;
  bytes: number;
}

export interface CleanerView {
  jobId: string;
  categories: CleanCategory[];
  recycle: RecycleInfo[];
  createdAt: number;
  itemCount: number;
}

export interface CleanItem {
  id: number;
  rule: number;
  path: string;
  size: number;
  modified: number;
  created: number;
}

export type ActionMode = "delete" | "recycle" | "quarantine";

export interface CleanRecord {
  id: number;
  startedAt: number;
  finishedAt: number;
  scanType: string;
  categories: string;
  target: string;
  filesScanned: number;
  filesSelected: number;
  filesCleaned: number;
  filesSkipped: number;
  filesFailed: number;
  filesDeleted: number;
  filesRecycled: number;
  filesQuarantined: number;
  bytesSelected: number;
  bytesCleaned: number;
  reclaimed: number | null;
  durationMs: number;
  source: string;
  status: string;
  details: { notes?: string[] } | null;
}

export interface CleanItemRow {
  path: string;
  size: number;
  category: string;
  action: string;
  result: string;
  message: string | null;
}

export interface CleanReport {
  record: CleanRecord;
  items: CleanItemRow[];
  notes: string[];
  elevationUsed: boolean;
}

export interface HistoryQuery {
  search?: string;
  category?: string;
  status?: string;
  fromTs?: number;
  toTs?: number;
  limit?: number;
}

export interface QItem {
  id: number;
  originalPath: string;
  quarantinePath: string;
  fileName: string;
  size: number;
  sha256: string;
  quarantinedAt: number;
  createdAtOrig: number | null;
  modifiedAtOrig: number | null;
  attributes: number | null;
  category: string;
  retentionUntil: number;
  status: string;
  [k: string]: unknown;
}

export interface BulkOutcome {
  ok: [number, string][];
  failed: [number, string][];
}

export interface ExclusionRow {
  id: number;
  kind: "file" | "folder" | "drive";
  value: string;
  note: string | null;
  createdAt: number;
}

export type OpKind = "analyze" | "optimize" | "retrim" | "chkdsk_scan" | "chkdsk_readonly" | "chkdsk_schedule";

export interface OpStatus {
  id: string;
  drive: string;
  op: OpKind;
  state: string;
  progress: number | null;
  viaHelper: boolean;
  cancellable: boolean;
  startedAt: number;
  finishedAt: number | null;
  output: string;
  message: string | null;
  fragmentationPct: number | null;
}

export interface OptRecord {
  id: number;
  ts: number;
  drive: string;
  operation: string;
  result: string;
  message: string | null;
  output: string | null;
  durationMs: number;
  source: string;
}

export interface DriveOptInfo {
  letter: string;
  label: string;
  kind: DriveKind;
  fileSystem: string | null;
  isSystem: boolean;
  trimEnabled: boolean | null;
  supportedOps: OpKind[];
  recommended: OpKind | null;
  lastWindowsRuns: [string, number][];
  lastAppRun: OptRecord | null;
  lastFragmentationPct: number | null;
}

export interface OptOverview {
  drives: DriveOptInfo[];
  trimGlobalNtfs: boolean | null;
  scheduledOptimizationEnabled: boolean | null;
  scheduledOptimizationLastRun: string | null;
  scheduledOptimizationNextRun: string | null;
  elevated: boolean;
  running: OpStatus | null;
}

export interface ScheduleConfig {
  trigger: "daily" | "weekly" | "monthly" | "idle" | "startup" | "low_space";
  time: string;
  weekday: number;
  dayOfMonth: number;
  idleMinutes: number;
  thresholdPct: number;
  drive: string | null;
  mode: "scan_only" | "safe_auto" | "manual_review";
  categories: string[];
  skipOnBattery: boolean;
  cooldownMin: number;
  maxDurationMin: number;
}

export interface Schedule {
  id: number;
  name: string;
  enabled: boolean;
  config: ScheduleConfig;
  lastRunAt: number | null;
  lastResult: string | null;
  nextRunAt: number | null;
  running: boolean;
}

export interface StorageSettings {
  defaultScanLocation: string;
  defaultScanType: string;
  scanConcurrency: number;
  scanPriority: string;
  minLargeFileMb: number;
  duplicateMinSizeKb: number;
  duplicatePartialKb: number;
  duplicateVerifyBytes: boolean;
  defaultOldFileDays: number;
  protectedDirectories: string[];
  quarantineLocation: string;
  quarantineRetentionDays: number;
  historyRetentionDays: number;
  healthIntervalMin: number;
  warningFreePct: number;
  criticalFreePct: number;
  usageWarningPct: number;
  tempWarningC: number;
  tempAccumulationMb: number;
  backgroundScanning: boolean;
  batteryRestriction: boolean;
  automaticCleaning: boolean;
  notifications: boolean;
  alertCooldownMin: number;
}
