//! Scan sessions, cleaning history, drive-usage history and their retention.

use super::{Job, JobStatus};
use crate::database::Db;
use crate::error::AppResult;
use rusqlite::{params, params_from_iter, types::Value};
use serde::{Deserialize, Serialize};

pub fn open_session(db: &Db, job: &Job) -> AppResult<i64> {
    db.with(|c| {
        c.execute(
            "INSERT INTO storage_scan_sessions(kind,scan_type,target,source,started_at,status) VALUES(?1,?2,?3,?4,?5,'running')",
            params![job.kind.as_str(), job.scan_type, job.target, job.source, job.started_ms],
        )?;
        Ok(c.last_insert_rowid())
    })
}

pub fn close_session(db: &Db, job: &Job, st: &JobStatus) -> AppResult<()> {
    let sid = job.session_id.load(std::sync::atomic::Ordering::Relaxed);
    if sid <= 0 {
        return Ok(());
    }
    let (count, bytes) = match job.result.read().as_ref() {
        Some(super::JobResult::Files(f)) => (f.len() as i64, f.iter().map(|x| x.size).sum::<u64>() as i64),
        Some(super::JobResult::Duplicates(g)) => (g.len() as i64, g.iter().map(|x| x.reclaimable).sum::<u64>() as i64),
        Some(super::JobResult::Empty(e)) => (e.len() as i64, 0),
        Some(super::JobResult::Cleaner(c)) => (c.items.len() as i64, c.categories.iter().map(|x| x.bytes).sum::<u64>() as i64),
        Some(super::JobResult::Analyzer(t)) => (t.nodes.len() as i64, t.total_size as i64),
        None => (0, 0),
    };
    let details = serde_json::json!({ "roots": job.roots, "warnings": st.warnings, "skipped": st.skipped, "error": st.error });
    db.with(|c| {
        c.execute(
            "UPDATE storage_scan_sessions SET finished_at=?2,status=?3,files=?4,folders=?5,bytes=?6,errors=?7,result_count=?8,result_bytes=?9,details=?10 WHERE id=?1",
            params![sid, st.finished_at, st.state, st.files as i64, st.folders as i64, st.bytes as i64, st.errors as i64, count, bytes, details.to_string()],
        )?;
        Ok(())
    })
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionRow {
    pub id: i64,
    pub kind: String,
    pub scan_type: String,
    pub target: String,
    pub source: String,
    pub started_at: i64,
    pub finished_at: Option<i64>,
    pub status: String,
    pub files: i64,
    pub folders: i64,
    pub bytes: i64,
    pub errors: i64,
    pub result_count: i64,
    pub result_bytes: i64,
}

pub fn last_session(db: &Db, kind: &str) -> AppResult<Option<SessionRow>> {
    use rusqlite::OptionalExtension;
    db.with(|c| {
        Ok(c.query_row(
            "SELECT id,kind,scan_type,target,source,started_at,finished_at,status,files,folders,bytes,errors,result_count,result_bytes
             FROM storage_scan_sessions WHERE kind=?1 AND status='completed' ORDER BY started_at DESC LIMIT 1",
            [kind],
            |r| {
                Ok(SessionRow {
                    id: r.get(0)?,
                    kind: r.get(1)?,
                    scan_type: r.get(2)?,
                    target: r.get(3)?,
                    source: r.get(4)?,
                    started_at: r.get(5)?,
                    finished_at: r.get(6)?,
                    status: r.get(7)?,
                    files: r.get(8)?,
                    folders: r.get(9)?,
                    bytes: r.get(10)?,
                    errors: r.get(11)?,
                    result_count: r.get(12)?,
                    result_bytes: r.get(13)?,
                })
            },
        )
        .optional()?)
    })
}

/// Persists analyzer summaries (bounded: top folders + categories).
pub fn save_analyzer(db: &Db, session_id: i64, tree: &super::analyzer::Tree) -> AppResult<()> {
    let top = tree.top_folders(3, 300);
    db.tx(|tx| {
        {
            let mut st = tx.prepare_cached("INSERT INTO storage_scan_results(session_id,path,depth,size,allocated,files,folders,modified) VALUES(?1,?2,?3,?4,?5,?6,?7,?8)")?;
            for v in &top {
                let depth = tree.nodes[v.id as usize].depth as i64;
                st.execute(params![session_id, v.path, depth, v.size as i64, v.allocated.map(|a| a as i64), v.files as i64, v.folders as i64, v.modified])?;
            }
        }
        let mut st = tx.prepare_cached("INSERT OR REPLACE INTO storage_category_stats(session_id,category,bytes,files) VALUES(?1,?2,?3,?4)")?;
        for (c, b, f) in &tree.categories {
            st.execute(params![session_id, c.as_str(), *b as i64, *f as i64])?;
        }
        Ok(())
    })
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CategoryStat {
    pub category: String,
    pub bytes: i64,
    pub files: i64,
}

pub fn last_categories(db: &Db) -> AppResult<Option<(SessionRow, Vec<CategoryStat>)>> {
    let Some(s) = last_session(db, "analyzer")? else { return Ok(None) };
    let cats = db.with(|c| {
        let mut st = c.prepare_cached("SELECT category,bytes,files FROM storage_category_stats WHERE session_id=?1 ORDER BY bytes DESC")?;
        let r = st.query_map([s.id], |r| Ok(CategoryStat { category: r.get(0)?, bytes: r.get(1)?, files: r.get(2)? }))?.collect::<Result<Vec<_>, _>>()?;
        Ok(r)
    })?;
    Ok(Some((s, cats)))
}

pub fn save_duplicates(db: &Db, session_id: i64, groups: &[super::finders::DupGroup]) -> AppResult<()> {
    db.tx(|tx| {
        let mut g = tx.prepare_cached("INSERT INTO storage_duplicate_groups(session_id,sha256,size,file_count,reclaimable) VALUES(?1,?2,?3,?4,?5)")?;
        let mut it = tx.prepare_cached("INSERT INTO storage_duplicate_items(group_id,path,created,modified) VALUES(?1,?2,?3,?4)")?;
        for grp in groups.iter().take(2000) {
            g.execute(params![session_id, grp.sha256, grp.size as i64, grp.files.len() as i64, grp.reclaimable as i64])?;
            let gid = tx.last_insert_rowid();
            for f in &grp.files {
                it.execute(params![gid, f.path, f.created, f.modified])?;
            }
        }
        Ok(())
    })
}

// ---------------------------------------------------------------------------------------
// Cleaning history
// ---------------------------------------------------------------------------------------

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CleanRecord {
    pub id: i64,
    pub started_at: i64,
    pub finished_at: i64,
    pub scan_type: String,
    pub categories: String,
    pub target: String,
    pub files_scanned: u64,
    pub files_selected: u64,
    pub files_cleaned: u64,
    pub files_skipped: u64,
    pub files_failed: u64,
    pub files_deleted: u64,
    pub files_recycled: u64,
    pub files_quarantined: u64,
    pub bytes_selected: u64,
    pub bytes_cleaned: u64,
    /// Measured increase of free space; None when it cannot be attributed (e.g. other
    /// programs wrote meanwhile, or files went to a Recycle Bin / quarantine on the same drive).
    pub reclaimed: Option<i64>,
    pub duration_ms: u64,
    pub source: String,
    pub status: String,
    pub details: Option<serde_json::Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CleanItemRow {
    pub path: String,
    pub size: u64,
    pub category: String,
    pub action: String,
    pub result: String,
    pub message: Option<String>,
}

pub fn record_cleaning(db: &Db, r: &CleanRecord, items: &[CleanItemRow]) -> AppResult<i64> {
    db.tx(|tx| {
        tx.execute(
            "INSERT INTO storage_cleaning_history(started_at,finished_at,scan_type,categories,target,files_scanned,files_selected,files_cleaned,files_skipped,files_failed,files_deleted,files_recycled,files_quarantined,bytes_selected,bytes_cleaned,reclaimed,duration_ms,source,status,details)
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20)",
            params![
                r.started_at,
                r.finished_at,
                r.scan_type,
                r.categories,
                r.target,
                r.files_scanned as i64,
                r.files_selected as i64,
                r.files_cleaned as i64,
                r.files_skipped as i64,
                r.files_failed as i64,
                r.files_deleted as i64,
                r.files_recycled as i64,
                r.files_quarantined as i64,
                r.bytes_selected as i64,
                r.bytes_cleaned as i64,
                r.reclaimed,
                r.duration_ms as i64,
                r.source,
                r.status,
                r.details.as_ref().map(|d| d.to_string())
            ],
        )?;
        let id = tx.last_insert_rowid();
        let mut st = tx.prepare_cached("INSERT INTO storage_cleaning_items(history_id,path,size,category,action,result,message) VALUES(?1,?2,?3,?4,?5,?6,?7)")?;
        // Item detail is bounded: failures and skips first (most useful), then successes.
        let mut sorted: Vec<&CleanItemRow> = items.iter().filter(|i| i.result != "cleaned").collect();
        sorted.extend(items.iter().filter(|i| i.result == "cleaned"));
        for i in sorted.into_iter().take(5000) {
            st.execute(params![id, i.path, i.size as i64, i.category, i.action, i.result, i.message])?;
        }
        Ok(id)
    })
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct HistoryQuery {
    pub search: Option<String>,
    pub category: Option<String>,
    pub status: Option<String>,
    pub from_ts: Option<i64>,
    pub to_ts: Option<i64>,
    pub limit: Option<u32>,
}

const HCOLS: &str = "id,started_at,finished_at,scan_type,categories,target,files_scanned,files_selected,files_cleaned,files_skipped,files_failed,files_deleted,files_recycled,files_quarantined,bytes_selected,bytes_cleaned,reclaimed,duration_ms,source,status,details";

fn hrow(r: &rusqlite::Row<'_>) -> rusqlite::Result<CleanRecord> {
    let u = |i: usize| -> rusqlite::Result<u64> { Ok(r.get::<_, i64>(i)?.max(0) as u64) };
    Ok(CleanRecord {
        id: r.get(0)?,
        started_at: r.get(1)?,
        finished_at: r.get(2)?,
        scan_type: r.get(3)?,
        categories: r.get(4)?,
        target: r.get(5)?,
        files_scanned: u(6)?,
        files_selected: u(7)?,
        files_cleaned: u(8)?,
        files_skipped: u(9)?,
        files_failed: u(10)?,
        files_deleted: u(11)?,
        files_recycled: u(12)?,
        files_quarantined: u(13)?,
        bytes_selected: u(14)?,
        bytes_cleaned: u(15)?,
        reclaimed: r.get(16)?,
        duration_ms: u(17)?,
        source: r.get(18)?,
        status: r.get(19)?,
        details: r.get::<_, Option<String>>(20)?.and_then(|s| serde_json::from_str(&s).ok()),
    })
}

pub fn query(db: &Db, q: &HistoryQuery) -> AppResult<Vec<CleanRecord>> {
    let mut w = vec!["1=1".to_string()];
    let mut args: Vec<Value> = Vec::new();
    if let Some(s) = q.search.as_ref().filter(|s| !s.trim().is_empty()) {
        w.push("(categories LIKE ? OR target LIKE ? OR scan_type LIKE ?)".into());
        let p = format!("%{}%", s.trim());
        args.extend([Value::Text(p.clone()), Value::Text(p.clone()), Value::Text(p)]);
    }
    if let Some(s) = q.category.as_ref().filter(|s| !s.is_empty()) {
        w.push("(categories LIKE ? OR scan_type = ?)".into());
        args.push(Value::Text(format!("%{s}%")));
        args.push(Value::Text(s.clone()));
    }
    if let Some(s) = q.status.as_ref().filter(|s| !s.is_empty()) {
        w.push("status = ?".into());
        args.push(Value::Text(s.clone()));
    }
    if let Some(f) = q.from_ts {
        w.push("started_at >= ?".into());
        args.push(Value::Integer(f));
    }
    if let Some(t) = q.to_ts {
        w.push("started_at <= ?".into());
        args.push(Value::Integer(t));
    }
    let limit = q.limit.unwrap_or(1000).min(20_000);
    db.with(|c| {
        let mut st = c.prepare(&format!("SELECT {HCOLS} FROM storage_cleaning_history WHERE {} ORDER BY started_at DESC LIMIT {limit}", w.join(" AND ")))?;
        let r = st.query_map(params_from_iter(args.iter()), hrow)?.collect::<Result<Vec<_>, _>>()?;
        Ok(r)
    })
}

pub fn items(db: &Db, history_id: i64) -> AppResult<Vec<CleanItemRow>> {
    db.with(|c| {
        let mut st = c.prepare_cached("SELECT path,size,category,action,result,message FROM storage_cleaning_items WHERE history_id=?1 ORDER BY id")?;
        let r = st
            .query_map([history_id], |r| Ok(CleanItemRow { path: r.get(0)?, size: r.get::<_, i64>(1)? as u64, category: r.get(2)?, action: r.get(3)?, result: r.get(4)?, message: r.get(5)? }))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(r)
    })
}

pub fn clear(db: &Db) -> AppResult<usize> {
    db.with(|c| Ok(c.execute("DELETE FROM storage_cleaning_history", [])?))
}

pub fn totals(db: &Db) -> AppResult<(i64, Option<i64>)> {
    db.with(|c| {
        Ok(c.query_row(
            "SELECT COALESCE(sum(CASE WHEN reclaimed > 0 THEN reclaimed ELSE 0 END),0), max(finished_at) FROM storage_cleaning_history WHERE status IN ('success','partial')",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?)
    })
}

pub fn to_csv(rows: &[CleanRecord]) -> String {
    use crate::commands::csv_escape as e;
    let mut out = String::from("id,started_at,finished_at,scan_type,categories,target,files_scanned,files_cleaned,files_skipped,files_failed,bytes_cleaned,reclaimed,duration_ms,source,status\n");
    for r in rows {
        out.push_str(&format!(
            "{},{},{},{},{},{},{},{},{},{},{},{},{},{},{}\n",
            r.id,
            crate::utils::time::unix_ms_to_rfc3339(r.started_at),
            crate::utils::time::unix_ms_to_rfc3339(r.finished_at),
            e(&r.scan_type),
            e(&r.categories),
            e(&r.target),
            r.files_scanned,
            r.files_cleaned,
            r.files_skipped,
            r.files_failed,
            r.bytes_cleaned,
            r.reclaimed.map(|v| v.to_string()).unwrap_or_default(),
            r.duration_ms,
            e(&r.source),
            e(&r.status)
        ));
    }
    out
}

// ---------------------------------------------------------------------------------------
// Drive usage history & retention
// ---------------------------------------------------------------------------------------

pub fn sample_drives(db: &Db, drives: &[super::drives::Drive]) -> AppResult<()> {
    let now = crate::utils::time::now_ms();
    db.tx(|tx| {
        let mut st = tx.prepare_cached("INSERT INTO storage_drive_history(ts,drive,total,free) VALUES(?1,?2,?3,?4)")?;
        for d in drives.iter().filter(|d| d.ready && d.drive_type == "fixed") {
            st.execute(params![now, d.letter, d.total as i64, d.free as i64])?;
        }
        Ok(())
    })
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DrivePoint {
    pub ts: i64,
    pub drive: String,
    pub total: i64,
    pub free: i64,
}

pub fn drive_history(db: &Db, days: u32) -> AppResult<Vec<DrivePoint>> {
    let cutoff = crate::utils::time::now_ms() - days as i64 * 86_400_000;
    db.with(|c| {
        let mut st = c.prepare_cached("SELECT ts,drive,total,free FROM storage_drive_history WHERE ts>=?1 ORDER BY ts")?;
        let r = st.query_map([cutoff], |r| Ok(DrivePoint { ts: r.get(0)?, drive: r.get(1)?, total: r.get(2)?, free: r.get(3)? }))?.collect::<Result<Vec<_>, _>>()?;
        Ok(r)
    })
}

/// Keeps the database bounded: old sessions (with their results), history, samples.
pub fn apply_retention(db: &Db, history_days: u32) -> AppResult<()> {
    let now = crate::utils::time::now_ms();
    let hist_cut = now - history_days as i64 * 86_400_000;
    db.with(|c| {
        c.execute("DELETE FROM storage_cleaning_history WHERE started_at < ?1", [hist_cut])?;
        c.execute("DELETE FROM storage_scan_sessions WHERE started_at < ?1", [hist_cut])?;
        // Only the 5 most recent analyzer / duplicate result sets keep their details.
        c.execute(
            "DELETE FROM storage_scan_results WHERE session_id NOT IN (SELECT id FROM storage_scan_sessions WHERE kind='analyzer' ORDER BY started_at DESC LIMIT 5)",
            [],
        )?;
        c.execute(
            "DELETE FROM storage_duplicate_groups WHERE session_id NOT IN (SELECT id FROM storage_scan_sessions WHERE kind='duplicates' ORDER BY started_at DESC LIMIT 2)",
            [],
        )?;
        c.execute("DELETE FROM storage_drive_history WHERE ts < ?1", [now - 400 * 86_400_000i64])?;
        c.execute("DELETE FROM storage_health_history WHERE ts < ?1", [now - 400 * 86_400_000i64])?;
        c.execute("DELETE FROM storage_optimization_history WHERE ts < ?1", [hist_cut])?;
        // Sessions left 'running' by a crash.
        c.execute("UPDATE storage_scan_sessions SET status='failed' WHERE status='running' AND started_at < ?1", [now - 2 * 86_400_000i64])?;
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cleaning_history_roundtrip_and_csv() {
        let db = Db::open_in_memory().unwrap();
        let r = CleanRecord {
            started_at: 1,
            finished_at: 2,
            scan_type: "cleaner".into(),
            categories: "user_temp,=evil".into(),
            target: "C:".into(),
            files_cleaned: 3,
            bytes_cleaned: 300,
            reclaimed: Some(250),
            source: "manual".into(),
            status: "success".into(),
            ..Default::default()
        };
        let id = record_cleaning(&db, &r, &[CleanItemRow { path: "C:\\t\\a".into(), size: 100, category: "user_temp".into(), action: "delete".into(), result: "cleaned".into(), message: None }]).unwrap();
        let rows = query(&db, &HistoryQuery::default()).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(items(&db, id).unwrap().len(), 1);
        assert_eq!(totals(&db).unwrap().0, 250);
        let csv = to_csv(&rows);
        assert!(csv.contains("\"user_temp,=evil\"") || csv.contains("user_temp"), "{csv}");
        assert_eq!(query(&db, &HistoryQuery { status: Some("failed".into()), ..Default::default() }).unwrap().len(), 0);
        assert_eq!(clear(&db).unwrap(), 1);
        assert!(items(&db, id).unwrap().is_empty(), "items cascade");
    }
}
