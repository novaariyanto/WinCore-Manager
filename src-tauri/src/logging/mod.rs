//! Diagnostic logging (tracing, rolling file) and the user-facing activity log (SQLite).

use crate::database::Db;
use crate::error::{AppError, AppResult};
use rusqlite::{params, params_from_iter, types::Value};
use serde::{Deserialize, Serialize};
use std::path::Path;
use tracing_appender::non_blocking::WorkerGuard;

/// Initializes tracing to a daily-rolling file in `<data>/logs`. The returned guard must be
/// kept alive for the lifetime of the app so buffered lines are flushed.
pub fn init_tracing(dir: &Path) -> Option<WorkerGuard> {
    let logs = dir.join("logs");
    std::fs::create_dir_all(&logs).ok()?;
    let appender = tracing_appender::rolling::Builder::new()
        .rotation(tracing_appender::rolling::Rotation::DAILY)
        .filename_prefix("wincore")
        .filename_suffix("log")
        .max_log_files(7)
        .build(&logs)
        .ok()?;
    let (writer, guard) = tracing_appender::non_blocking(appender);
    let filter = tracing_subscriber::EnvFilter::try_from_env("WINCORE_LOG").unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info"));
    let _ = tracing_subscriber::fmt().with_env_filter(filter).with_writer(writer).with_ansi(false).try_init();
    Some(guard)
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Risk {
    Low,
    Medium,
    High,
    Critical,
}

impl Risk {
    pub fn as_str(self) -> &'static str {
        match self {
            Risk::Low => "low",
            Risk::Medium => "medium",
            Risk::High => "high",
            Risk::Critical => "critical",
        }
    }
}

/// One entry to write to `activity_logs`.
#[derive(Debug, Clone, Default)]
pub struct Activity<'a> {
    pub action: &'a str,
    pub target: Option<String>,
    pub target_pid: Option<u32>,
    pub executed_by: &'a str,
    pub module: &'a str,
    pub previous_value: Option<String>,
    pub new_value: Option<String>,
    pub risk: Option<Risk>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActivityLog {
    pub id: i64,
    pub ts: i64,
    pub action: String,
    pub target: Option<String>,
    pub target_pid: Option<i64>,
    pub executed_by: String,
    pub module: String,
    pub previous_value: Option<String>,
    pub new_value: Option<String>,
    pub result: String,
    pub error_code: Option<String>,
    pub error_message: Option<String>,
    pub risk_level: String,
}

/// Records the outcome of an operation. Never stores secrets: callers pass only identifiers
/// and configuration values.
pub fn record<T>(db: &Db, a: Activity<'_>, result: &AppResult<T>) {
    let (res, code, msg) = match result {
        Ok(_) => ("success", None, None),
        Err(AppError::Protected(m)) => ("blocked", Some("PROTECTED".to_string()), Some(m.clone())),
        Err(e) => ("failed", Some(e.code().to_string()), Some(e.to_string())),
    };
    record_raw(db, a, res, code, msg);
}

pub fn record_raw(db: &Db, a: Activity<'_>, result: &str, code: Option<String>, msg: Option<String>) {
    let r = db.with(|c| {
        c.execute(
            "INSERT INTO activity_logs(ts,action,target,target_pid,executed_by,module,previous_value,new_value,result,error_code,error_message,risk_level)
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12)",
            params![
                crate::utils::time::now_ms(),
                a.action,
                a.target,
                a.target_pid,
                a.executed_by,
                a.module,
                a.previous_value,
                a.new_value,
                result,
                code,
                msg,
                a.risk.unwrap_or(Risk::Low).as_str()
            ],
        )?;
        Ok(())
    });
    if let Err(e) = r {
        tracing::error!("failed to write activity log: {e}");
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct LogQuery {
    pub search: Option<String>,
    pub module: Option<String>,
    pub result: Option<String>,
    pub from_ts: Option<i64>,
    pub to_ts: Option<i64>,
    pub limit: Option<u32>,
    pub offset: Option<u32>,
}

pub fn query(db: &Db, q: &LogQuery) -> AppResult<(Vec<ActivityLog>, i64)> {
    let mut where_ = vec!["1=1".to_string()];
    let mut args: Vec<Value> = Vec::new();
    if let Some(s) = q.search.as_ref().filter(|s| !s.trim().is_empty()) {
        where_.push("(action LIKE ? OR target LIKE ? OR error_message LIKE ?)".into());
        let pat = format!("%{}%", s.trim());
        args.extend([Value::Text(pat.clone()), Value::Text(pat.clone()), Value::Text(pat)]);
    }
    if let Some(m) = q.module.as_ref().filter(|s| !s.is_empty()) {
        where_.push("module = ?".into());
        args.push(Value::Text(m.clone()));
    }
    if let Some(r) = q.result.as_ref().filter(|s| !s.is_empty()) {
        where_.push("result = ?".into());
        args.push(Value::Text(r.clone()));
    }
    if let Some(f) = q.from_ts {
        where_.push("ts >= ?".into());
        args.push(Value::Integer(f));
    }
    if let Some(t) = q.to_ts {
        where_.push("ts <= ?".into());
        args.push(Value::Integer(t));
    }
    let w = where_.join(" AND ");
    let limit = q.limit.unwrap_or(200).min(10_000);
    let offset = q.offset.unwrap_or(0);
    db.with(|c| {
        let total: i64 = c.query_row(&format!("SELECT count(*) FROM activity_logs WHERE {w}"), params_from_iter(args.iter()), |r| r.get(0))?;
        let mut stmt = c.prepare_cached(&format!(
            "SELECT id,ts,action,target,target_pid,executed_by,module,previous_value,new_value,result,error_code,error_message,risk_level
             FROM activity_logs WHERE {w} ORDER BY ts DESC, id DESC LIMIT {limit} OFFSET {offset}"
        ))?;
        let rows = stmt
            .query_map(params_from_iter(args.iter()), |r| {
                Ok(ActivityLog {
                    id: r.get(0)?,
                    ts: r.get(1)?,
                    action: r.get(2)?,
                    target: r.get(3)?,
                    target_pid: r.get(4)?,
                    executed_by: r.get(5)?,
                    module: r.get(6)?,
                    previous_value: r.get(7)?,
                    new_value: r.get(8)?,
                    result: r.get(9)?,
                    error_code: r.get(10)?,
                    error_message: r.get(11)?,
                    risk_level: r.get(12)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok((rows, total))
    })
}

pub fn clear(db: &Db) -> AppResult<usize> {
    db.with(|c| Ok(c.execute("DELETE FROM activity_logs", [])?))
}

pub fn apply_retention(db: &Db, days: u32) -> AppResult<usize> {
    let cutoff = crate::utils::time::now_ms() - (days as i64) * 86_400_000;
    db.with(|c| Ok(c.execute("DELETE FROM activity_logs WHERE ts < ?1", [cutoff])?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn record_and_query() {
        let db = Db::open_in_memory().unwrap();
        let ok: AppResult<()> = Ok(());
        record(&db, Activity { action: "end_process", target: Some("x.exe".into()), executed_by: "user", module: "process", ..Default::default() }, &ok);
        let err: AppResult<()> = Err(AppError::Protected("lsass".into()));
        record(&db, Activity { action: "end_process", target: Some("lsass.exe".into()), executed_by: "user", module: "process", ..Default::default() }, &err);
        let (rows, total) = query(&db, &LogQuery::default()).unwrap();
        assert_eq!(total, 2);
        assert_eq!(rows.iter().filter(|r| r.result == "blocked").count(), 1);
        let (rows, _) = query(&db, &LogQuery { search: Some("lsass".into()), ..Default::default() }).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(clear(&db).unwrap(), 2);
    }
}
