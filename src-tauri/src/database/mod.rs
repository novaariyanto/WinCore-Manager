//! SQLite persistence: connection management, versioned migrations, settings.

pub mod settings;

use crate::error::AppResult;
use parking_lot::Mutex;
use rusqlite::Connection;
use std::path::{Path, PathBuf};

/// Ordered migrations. Each entry runs once inside a transaction and bumps `user_version`.
const MIGRATIONS: &[(i64, &str)] = &[
    (1, include_str!("../../migrations/0001_init.sql")),
    (2, include_str!("../../migrations/0002_storage.sql")),
];

pub const SCHEMA_VERSION: i64 = 2;

pub struct Db {
    conn: Mutex<Connection>,
    path: PathBuf,
}

impl Db {
    pub fn open(path: &Path) -> AppResult<Db> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let conn = Connection::open(path)?;
        Self::configure(&conn)?;
        let db = Db { conn: Mutex::new(conn), path: path.to_path_buf() };
        db.migrate()?;
        Ok(db)
    }

    pub fn open_in_memory() -> AppResult<Db> {
        let conn = Connection::open_in_memory()?;
        Self::configure(&conn)?;
        let db = Db { conn: Mutex::new(conn), path: PathBuf::from(":memory:") };
        db.migrate()?;
        Ok(db)
    }

    fn configure(conn: &Connection) -> AppResult<()> {
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        conn.pragma_update(None, "temp_store", "MEMORY")?;
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        conn.set_prepared_statement_cache_capacity(64);
        Ok(())
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn schema_version(&self) -> AppResult<i64> {
        Ok(self.conn.lock().query_row("PRAGMA user_version", [], |r| r.get(0))?)
    }

    fn migrate(&self) -> AppResult<()> {
        let mut conn = self.conn.lock();
        let current: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        for (version, sql) in MIGRATIONS {
            if *version > current {
                let tx = conn.transaction()?;
                tx.execute_batch(sql)?;
                tx.pragma_update(None, "user_version", version)?;
                tx.commit()?;
                tracing::info!(version, "applied database migration");
            }
        }
        Ok(())
    }

    /// Runs a closure with exclusive access to the connection.
    pub fn with<T>(&self, f: impl FnOnce(&Connection) -> AppResult<T>) -> AppResult<T> {
        let conn = self.conn.lock();
        f(&conn)
    }

    /// Runs a closure inside a transaction; commits on Ok, rolls back on Err.
    pub fn tx<T>(&self, f: impl FnOnce(&rusqlite::Transaction<'_>) -> AppResult<T>) -> AppResult<T> {
        let mut conn = self.conn.lock();
        let tx = conn.transaction()?;
        let out = f(&tx)?;
        tx.commit()?;
        Ok(out)
    }

    pub fn vacuum(&self) -> AppResult<()> {
        self.conn.lock().execute_batch("PRAGMA wal_checkpoint(TRUNCATE); VACUUM;")?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn migrations_apply_and_are_idempotent() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("t.db");
        {
            let db = Db::open(&p).unwrap();
            assert_eq!(db.schema_version().unwrap(), SCHEMA_VERSION);
        }
        let db = Db::open(&p).unwrap();
        assert_eq!(db.schema_version().unwrap(), SCHEMA_VERSION);
        let tables: i64 = db.with(|c| Ok(c.query_row("SELECT count(*) FROM sqlite_master WHERE type='table'", [], |r| r.get(0))?)).unwrap();
        assert!(tables >= 30, "expected all tables, got {tables}");
    }

    #[test]
    fn tx_rolls_back_on_error() {
        let db = Db::open_in_memory().unwrap();
        let r: AppResult<()> = db.tx(|tx| {
            tx.execute("INSERT INTO app_settings(key,value,updated_at) VALUES('a','1',0)", [])?;
            Err(crate::error::AppError::Other("fail".into()))
        });
        assert!(r.is_err());
        let n: i64 = db.with(|c| Ok(c.query_row("SELECT count(*) FROM app_settings", [], |r| r.get(0))?)).unwrap();
        assert_eq!(n, 0);
    }
}
