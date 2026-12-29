-- WinCore Manager schema v2: Storage Optimizer.
-- Only summaries, bounded result sets and user-relevant records are stored permanently;
-- full scan trees live in memory (scan result cache) and are discarded with retention.

CREATE TABLE IF NOT EXISTS storage_scan_sessions (
    id              INTEGER PRIMARY KEY AUTOINCREMENT,
    kind            TEXT NOT NULL,          -- analyzer | large | old | duplicates | empty | cleaner
    scan_type       TEXT NOT NULL,          -- quick | full | drive | folder | custom
    target          TEXT NOT NULL,
    source          TEXT NOT NULL DEFAULT 'manual',
    started_at      INTEGER NOT NULL,
    finished_at     INTEGER,
    status          TEXT NOT NULL,          -- running | completed | cancelled | failed
    files           INTEGER NOT NULL DEFAULT 0,
    folders         INTEGER NOT NULL DEFAULT 0,
    bytes           INTEGER NOT NULL DEFAULT 0,
    errors          INTEGER NOT NULL DEFAULT 0,
    result_count    INTEGER NOT NULL DEFAULT 0,
    result_bytes    INTEGER NOT NULL DEFAULT 0,
    details         TEXT
);
CREATE INDEX IF NOT EXISTS idx_storage_scan_kind ON storage_scan_sessions(kind, started_at);

-- Top folders of an analyzer session (bounded, for the overview after restart).
CREATE TABLE IF NOT EXISTS storage_scan_results (
    id              INTEGER PRIMARY KEY AUTOINCREMENT,
    session_id      INTEGER NOT NULL REFERENCES storage_scan_sessions(id) ON DELETE CASCADE,
    path            TEXT NOT NULL,
    depth           INTEGER NOT NULL,
    size            INTEGER NOT NULL,
    allocated       INTEGER,
    files           INTEGER NOT NULL,
    folders         INTEGER NOT NULL,
    modified        INTEGER
);
CREATE INDEX IF NOT EXISTS idx_storage_results_session ON storage_scan_results(session_id);

-- Category distribution of an analyzer session.
CREATE TABLE IF NOT EXISTS storage_category_stats (
    session_id      INTEGER NOT NULL REFERENCES storage_scan_sessions(id) ON DELETE CASCADE,
    category        TEXT NOT NULL,
    bytes           INTEGER NOT NULL,
    files           INTEGER NOT NULL,
    PRIMARY KEY (session_id, category)
);

CREATE TABLE IF NOT EXISTS storage_drive_history (
    id              INTEGER PRIMARY KEY AUTOINCREMENT,
    ts              INTEGER NOT NULL,
    drive           TEXT NOT NULL,
    total           INTEGER NOT NULL,
    free            INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_storage_drive_history ON storage_drive_history(drive, ts);

CREATE TABLE IF NOT EXISTS storage_cleaning_history (
    id              INTEGER PRIMARY KEY AUTOINCREMENT,
    started_at      INTEGER NOT NULL,
    finished_at     INTEGER NOT NULL,
    scan_type       TEXT NOT NULL,          -- cleaner | large | old | duplicates | empty | recycle_bin | official
    categories      TEXT NOT NULL,
    target          TEXT NOT NULL,
    files_scanned   INTEGER NOT NULL DEFAULT 0,
    files_selected  INTEGER NOT NULL DEFAULT 0,
    files_cleaned   INTEGER NOT NULL DEFAULT 0,
    files_skipped   INTEGER NOT NULL DEFAULT 0,
    files_failed    INTEGER NOT NULL DEFAULT 0,
    files_deleted   INTEGER NOT NULL DEFAULT 0,
    files_recycled  INTEGER NOT NULL DEFAULT 0,
    files_quarantined INTEGER NOT NULL DEFAULT 0,
    bytes_selected  INTEGER NOT NULL DEFAULT 0,
    bytes_cleaned   INTEGER NOT NULL DEFAULT 0,
    reclaimed       INTEGER,                -- measured free-space delta; NULL when not measurable
    duration_ms     INTEGER NOT NULL DEFAULT 0,
    source          TEXT NOT NULL,          -- manual | scheduled | smart_optimizer
    status          TEXT NOT NULL,          -- success | partial | failed | cancelled | skipped
    details         TEXT
);
CREATE INDEX IF NOT EXISTS idx_storage_cleaning_started ON storage_cleaning_history(started_at);

CREATE TABLE IF NOT EXISTS storage_cleaning_items (
    id              INTEGER PRIMARY KEY AUTOINCREMENT,
    history_id      INTEGER NOT NULL REFERENCES storage_cleaning_history(id) ON DELETE CASCADE,
    path            TEXT NOT NULL,
    size            INTEGER NOT NULL,
    category        TEXT NOT NULL,
    action          TEXT NOT NULL,          -- delete | recycle | quarantine | official
    result          TEXT NOT NULL,          -- cleaned | skipped | failed
    message         TEXT
);
CREATE INDEX IF NOT EXISTS idx_storage_cleaning_items ON storage_cleaning_items(history_id);

CREATE TABLE IF NOT EXISTS storage_duplicate_groups (
    id              INTEGER PRIMARY KEY AUTOINCREMENT,
    session_id      INTEGER NOT NULL REFERENCES storage_scan_sessions(id) ON DELETE CASCADE,
    sha256          TEXT NOT NULL,
    size            INTEGER NOT NULL,
    file_count      INTEGER NOT NULL,
    reclaimable     INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_storage_dup_groups ON storage_duplicate_groups(session_id);

CREATE TABLE IF NOT EXISTS storage_duplicate_items (
    id              INTEGER PRIMARY KEY AUTOINCREMENT,
    group_id        INTEGER NOT NULL REFERENCES storage_duplicate_groups(id) ON DELETE CASCADE,
    path            TEXT NOT NULL,
    created         INTEGER,
    modified        INTEGER
);
CREATE INDEX IF NOT EXISTS idx_storage_dup_items ON storage_duplicate_items(group_id);

CREATE TABLE IF NOT EXISTS storage_quarantine (
    id              INTEGER PRIMARY KEY AUTOINCREMENT,
    original_path   TEXT NOT NULL,
    quarantine_path TEXT NOT NULL,
    file_name       TEXT NOT NULL,
    size            INTEGER NOT NULL,
    sha256          TEXT NOT NULL,
    quarantined_at  INTEGER NOT NULL,
    created_at_orig INTEGER,
    modified_at_orig INTEGER,
    attributes      INTEGER,
    category        TEXT NOT NULL,
    retention_until INTEGER NOT NULL,
    same_volume     INTEGER NOT NULL,
    status          TEXT NOT NULL,          -- quarantined | restored | deleted | missing
    restored_path   TEXT,
    restored_at     INTEGER
);
CREATE INDEX IF NOT EXISTS idx_storage_quarantine_status ON storage_quarantine(status);

CREATE TABLE IF NOT EXISTS storage_exclusions (
    id              INTEGER PRIMARY KEY AUTOINCREMENT,
    kind            TEXT NOT NULL,          -- file | folder | drive
    value           TEXT NOT NULL,
    note            TEXT,
    created_at      INTEGER NOT NULL,
    UNIQUE(kind, value)
);

CREATE TABLE IF NOT EXISTS storage_health_history (
    id              INTEGER PRIMARY KEY AUTOINCREMENT,
    ts              INTEGER NOT NULL,
    disk_id         TEXT NOT NULL,
    model           TEXT,
    status          TEXT NOT NULL,
    temperature_c   REAL,
    percentage_used REAL,
    power_on_hours  INTEGER,
    data_written    INTEGER,
    data_read       INTEGER,
    media_errors    INTEGER
);
CREATE INDEX IF NOT EXISTS idx_storage_health_disk ON storage_health_history(disk_id, ts);

CREATE TABLE IF NOT EXISTS storage_optimization_history (
    id              INTEGER PRIMARY KEY AUTOINCREMENT,
    ts              INTEGER NOT NULL,
    drive           TEXT NOT NULL,
    operation       TEXT NOT NULL,          -- analyze | optimize | retrim | chkdsk_scan | chkdsk_readonly | chkdsk_schedule
    result          TEXT NOT NULL,          -- success | failed | cancelled
    message         TEXT,
    output          TEXT,
    duration_ms     INTEGER NOT NULL,
    source          TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS storage_schedules (
    id              INTEGER PRIMARY KEY AUTOINCREMENT,
    name            TEXT NOT NULL,
    enabled         INTEGER NOT NULL DEFAULT 0,
    config          TEXT NOT NULL,
    last_run_at     INTEGER,
    last_result     TEXT,
    created_at      INTEGER NOT NULL,
    updated_at      INTEGER NOT NULL
);

-- Notification deduplication / cooldown state.
CREATE TABLE IF NOT EXISTS storage_alert_state (
    key             TEXT PRIMARY KEY,
    last_sent_at    INTEGER NOT NULL,
    level           TEXT NOT NULL
);
