-- WinCore Manager schema v1

CREATE TABLE IF NOT EXISTS app_settings (
    key         TEXT PRIMARY KEY,
    value       TEXT NOT NULL,
    updated_at  INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS process_knowledge_base (
    id              INTEGER PRIMARY KEY AUTOINCREMENT,
    exe_name        TEXT NOT NULL,
    path_contains   TEXT,
    publisher       TEXT,
    category        TEXT NOT NULL,
    safety_class    TEXT NOT NULL,
    description     TEXT,
    recommendation  TEXT,
    source          TEXT NOT NULL DEFAULT 'builtin',
    kb_version      INTEGER NOT NULL DEFAULT 1
);
CREATE INDEX IF NOT EXISTS idx_kb_exe ON process_knowledge_base(exe_name);

CREATE TABLE IF NOT EXISTS process_whitelist (
    id              INTEGER PRIMARY KEY AUTOINCREMENT,
    exe_path        TEXT,
    exe_name        TEXT,
    publisher       TEXT,
    file_hash       TEXT,
    profile_id      INTEGER,
    note            TEXT,
    created_at      INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_wl_path ON process_whitelist(exe_path);

CREATE TABLE IF NOT EXISTS optimization_profiles (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    key         TEXT NOT NULL UNIQUE,
    name        TEXT NOT NULL,
    builtin     INTEGER NOT NULL DEFAULT 0,
    config      TEXT NOT NULL,
    created_at  INTEGER NOT NULL,
    updated_at  INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS profile_rules (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    profile_id  INTEGER NOT NULL REFERENCES optimization_profiles(id) ON DELETE CASCADE,
    rule_type   TEXT NOT NULL,
    target      TEXT NOT NULL,
    value       TEXT
);
CREATE INDEX IF NOT EXISTS idx_profile_rules_profile ON profile_rules(profile_id);

CREATE TABLE IF NOT EXISTS automation_rules (
    id                  INTEGER PRIMARY KEY AUTOINCREMENT,
    name                TEXT NOT NULL,
    enabled             INTEGER NOT NULL DEFAULT 0,
    target_exe          TEXT,
    target_path         TEXT,
    condition           TEXT NOT NULL,
    threshold           REAL,
    min_duration_secs   INTEGER NOT NULL DEFAULT 0,
    action              TEXT NOT NULL,
    action_param        TEXT,
    cooldown_secs       INTEGER NOT NULL DEFAULT 300,
    max_retries         INTEGER NOT NULL DEFAULT 3,
    last_executed_at    INTEGER,
    execution_count     INTEGER NOT NULL DEFAULT 0,
    risk_level          TEXT NOT NULL DEFAULT 'low',
    created_at          INTEGER NOT NULL,
    updated_at          INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS automation_history (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    rule_id     INTEGER NOT NULL,
    executed_at INTEGER NOT NULL,
    target      TEXT,
    action      TEXT NOT NULL,
    result      TEXT NOT NULL,
    message     TEXT
);
CREATE INDEX IF NOT EXISTS idx_auto_hist_rule ON automation_history(rule_id, executed_at);

CREATE TABLE IF NOT EXISTS optimization_history (
    id                  INTEGER PRIMARY KEY AUTOINCREMENT,
    started_at          INTEGER NOT NULL,
    finished_at         INTEGER,
    profile_key         TEXT,
    cpu_before          REAL,
    cpu_after           REAL,
    ram_before          INTEGER,
    ram_after           INTEGER,
    processes_closed    INTEGER NOT NULL DEFAULT 0,
    services_changed    INTEGER NOT NULL DEFAULT 0,
    startup_changed     INTEGER NOT NULL DEFAULT 0,
    tasks_changed       INTEGER NOT NULL DEFAULT 0,
    failed_actions      INTEGER NOT NULL DEFAULT 0,
    skipped_protected   INTEGER NOT NULL DEFAULT 0,
    duration_ms         INTEGER
);

CREATE TABLE IF NOT EXISTS optimization_actions (
    id              INTEGER PRIMARY KEY AUTOINCREMENT,
    history_id      INTEGER NOT NULL REFERENCES optimization_history(id) ON DELETE CASCADE,
    kind            TEXT NOT NULL,
    target          TEXT NOT NULL,
    result          TEXT NOT NULL,
    message         TEXT
);
CREATE INDEX IF NOT EXISTS idx_opt_actions_hist ON optimization_actions(history_id);

CREATE TABLE IF NOT EXISTS service_snapshots (
    id              INTEGER PRIMARY KEY AUTOINCREMENT,
    backup_item_id  INTEGER,
    service_name    TEXT NOT NULL,
    start_type      INTEGER NOT NULL,
    delayed_auto    INTEGER NOT NULL,
    was_running     INTEGER NOT NULL,
    created_at      INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_svc_snap_name ON service_snapshots(service_name);

CREATE TABLE IF NOT EXISTS startup_snapshots (
    id              INTEGER PRIMARY KEY AUTOINCREMENT,
    backup_item_id  INTEGER,
    entry_id        TEXT NOT NULL,
    location        TEXT NOT NULL,
    value_name      TEXT NOT NULL,
    reg_type        INTEGER,
    reg_data        BLOB,
    approved_data   BLOB,
    created_at      INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_startup_snap_entry ON startup_snapshots(entry_id);

CREATE TABLE IF NOT EXISTS scheduled_task_snapshots (
    id              INTEGER PRIMARY KEY AUTOINCREMENT,
    backup_item_id  INTEGER,
    task_path       TEXT NOT NULL,
    enabled         INTEGER NOT NULL,
    created_at      INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_task_snap_path ON scheduled_task_snapshots(task_path);

CREATE TABLE IF NOT EXISTS backup_snapshots (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    uuid        TEXT NOT NULL UNIQUE,
    created_at  INTEGER NOT NULL,
    label       TEXT NOT NULL,
    kind        TEXT NOT NULL,
    item_count  INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE IF NOT EXISTS backup_items (
    id              INTEGER PRIMARY KEY AUTOINCREMENT,
    snapshot_id     INTEGER NOT NULL REFERENCES backup_snapshots(id) ON DELETE CASCADE,
    created_at      INTEGER NOT NULL,
    operation       TEXT NOT NULL,
    target_kind     TEXT NOT NULL,
    target_id       TEXT NOT NULL,
    previous_value  TEXT NOT NULL,
    new_value       TEXT,
    restore_status  TEXT NOT NULL DEFAULT 'pending',
    restored_at     INTEGER,
    message         TEXT
);
CREATE INDEX IF NOT EXISTS idx_backup_items_snap ON backup_items(snapshot_id);
CREATE INDEX IF NOT EXISTS idx_backup_items_target ON backup_items(target_kind, target_id);

CREATE TABLE IF NOT EXISTS performance_history (
    ts              INTEGER NOT NULL,
    resolution      INTEGER NOT NULL,
    cpu             REAL NOT NULL,
    ram_used        INTEGER NOT NULL,
    ram_total       INTEGER NOT NULL,
    commit_used     INTEGER,
    disk_read       REAL,
    disk_write      REAL,
    net_rx          REAL,
    net_tx          REAL,
    gpu             REAL,
    process_count   INTEGER,
    PRIMARY KEY (resolution, ts)
) WITHOUT ROWID;

CREATE TABLE IF NOT EXISTS activity_logs (
    id              INTEGER PRIMARY KEY AUTOINCREMENT,
    ts              INTEGER NOT NULL,
    action          TEXT NOT NULL,
    target          TEXT,
    target_pid      INTEGER,
    executed_by     TEXT NOT NULL,
    module          TEXT NOT NULL,
    previous_value  TEXT,
    new_value       TEXT,
    result          TEXT NOT NULL,
    error_code      TEXT,
    error_message   TEXT,
    risk_level      TEXT NOT NULL DEFAULT 'low'
);
CREATE INDEX IF NOT EXISTS idx_logs_ts ON activity_logs(ts);
CREATE INDEX IF NOT EXISTS idx_logs_module ON activity_logs(module, ts);
CREATE INDEX IF NOT EXISTS idx_logs_result ON activity_logs(result, ts);
