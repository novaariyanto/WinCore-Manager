//! Quarantine & recovery.
//!
//! A quarantined file is moved (same volume: rename by handle) or copied-verified-deleted
//! (other volume) into the quarantine folder under a random name with the non-executable
//! extension `.wcq`, and recorded with its original path, SHA-256, size, times and
//! attributes. Restoring never overwrites: an existing file at the original location is a
//! conflict the user resolves (restore with a new name, or to another folder).
//!
//! Limitations shown to the user: a quarantine on the same drive frees no space until the
//! item is deleted; Recycle Bin emptying and Windows cleanup tools (DISM, Delivery
//! Optimization) cannot be quarantined.

use super::fsx::{self, Access, OpenFile};
use super::StorageSettings;
use crate::database::Db;
use crate::error::{AppError, AppResult};
use crate::utils::normalize_path;
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::io::Write;

pub fn quarantine_root(s: &StorageSettings) -> String {
    if s.quarantine_location.trim().is_empty() {
        crate::utils::app_data_dir().join("quarantine").to_string_lossy().to_string()
    } else {
        s.quarantine_location.trim().trim_end_matches('\\').to_string()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QItem {
    pub id: i64,
    pub original_path: String,
    pub quarantine_path: String,
    pub file_name: String,
    pub size: u64,
    pub sha256: String,
    pub quarantined_at: i64,
    pub created_at_orig: Option<i64>,
    pub modified_at_orig: Option<i64>,
    pub attributes: Option<u32>,
    pub category: String,
    pub retention_until: i64,
    pub same_volume: bool,
    pub status: String,
    pub restored_path: Option<String>,
    pub restored_at: Option<i64>,
}

fn row(r: &rusqlite::Row<'_>) -> rusqlite::Result<QItem> {
    Ok(QItem {
        id: r.get(0)?,
        original_path: r.get(1)?,
        quarantine_path: r.get(2)?,
        file_name: r.get(3)?,
        size: r.get::<_, i64>(4)? as u64,
        sha256: r.get(5)?,
        quarantined_at: r.get(6)?,
        created_at_orig: r.get(7)?,
        modified_at_orig: r.get(8)?,
        attributes: r.get::<_, Option<i64>>(9)?.map(|v| v as u32),
        category: r.get(10)?,
        retention_until: r.get(11)?,
        same_volume: r.get::<_, i64>(12)? != 0,
        status: r.get(13)?,
        restored_path: r.get(14)?,
        restored_at: r.get(15)?,
    })
}

const COLS: &str = "id,original_path,quarantine_path,file_name,size,sha256,quarantined_at,created_at_orig,modified_at_orig,attributes,category,retention_until,same_volume,status,restored_path,restored_at";

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn hash_handle(f: &OpenFile) -> AppResult<String> {
    let mut h = Sha256::new();
    f.read_all(1 << 20, &|| false, |c| h.update(c))?;
    Ok(hex(&h.finalize()))
}

fn hash_path(p: &str) -> AppResult<String> {
    let f = fsx::open(p, Access::Read, false)?;
    hash_handle(&f)
}

fn set_times(path: &str, created: Option<i64>, modified: Option<i64>) {
    use std::os::windows::fs::FileTimesExt;
    let Ok(f) = std::fs::OpenOptions::new().write(true).open(fsx::long_path(path)) else { return };
    let mut t = std::fs::FileTimes::new();
    let to_st = |ms: i64| std::time::UNIX_EPOCH + std::time::Duration::from_millis(ms.max(0) as u64);
    if let Some(m) = modified.filter(|m| *m > 0) {
        t = t.set_modified(to_st(m));
    }
    if let Some(c) = created.filter(|c| *c > 0) {
        t = t.set_created(to_st(c));
    }
    let _ = f.set_times(t);
}

/// Copies from an open handle into a new file (never overwriting), returning its SHA-256.
fn copy_new(src: &OpenFile, dst: &str) -> AppResult<String> {
    let mut out = std::fs::OpenOptions::new().write(true).create_new(true).open(fsx::long_path(dst))?;
    let mut h = Sha256::new();
    let mut werr: Option<std::io::Error> = None;
    let r = src.read_all(1 << 20, &|| false, |c| {
        if werr.is_none() {
            if let Err(e) = out.write_all(c) {
                werr = Some(e);
            }
            h.update(c);
        }
    });
    if let Some(e) = werr {
        drop(out);
        let _ = std::fs::remove_file(fsx::long_path(dst));
        return Err(e.into());
    }
    if let Err(e) = r {
        drop(out);
        let _ = std::fs::remove_file(fsx::long_path(dst));
        return Err(e);
    }
    out.sync_all()?;
    Ok(hex(&h.finalize()))
}

/// Moves a validated file (handle opened with `Access::ReadDelete`) into quarantine.
pub fn quarantine_file(db: &Db, settings: &StorageSettings, f: OpenFile, original: &str, category: &str) -> AppResult<QItem> {
    let id = f.id()?;
    let root = quarantine_root(settings);
    let month = chrono::Utc::now().format("%Y%m").to_string();
    let dir = fsx::join(&root, &month);
    fsx::create_dir_all(&dir)?;
    let qpath = fsx::join(&dir, &format!("{}.wcq", uuid::Uuid::new_v4().simple()));
    let same = match (fsx::volume_of(original), fsx::volume_of(&root)) {
        (Some(a), Some(b)) => a.0 == b.0,
        _ => false,
    };
    let sha = if same {
        let sha = hash_handle(&f)?;
        f.rename_to(&qpath)?;
        sha
    } else {
        let sha = copy_new(&f, &qpath)?;
        // Verify the copy before removing the source.
        let check = hash_path(&qpath)?;
        if check != sha {
            let _ = std::fs::remove_file(fsx::long_path(&qpath));
            return Err(AppError::Other("quarantine copy failed verification; source kept".into()));
        }
        if let Err(e) = f.delete() {
            let _ = std::fs::remove_file(fsx::long_path(&qpath));
            return Err(e);
        }
        sha
    };
    drop(f);
    let now = crate::utils::time::now_ms();
    let retention = now + settings.quarantine_retention_days as i64 * 86_400_000;
    let name = original.rsplit('\\').next().unwrap_or(original).to_string();
    let rid = db.with(|c| {
        c.execute(
            "INSERT INTO storage_quarantine(original_path,quarantine_path,file_name,size,sha256,quarantined_at,created_at_orig,modified_at_orig,attributes,category,retention_until,same_volume,status)
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,'quarantined')",
            params![original, qpath, name, id.size as i64, sha, now, id.created, id.modified, id.attrs as i64, category, retention, same as i64],
        )?;
        Ok(c.last_insert_rowid())
    })?;
    get(db, rid)
}

pub fn get(db: &Db, id: i64) -> AppResult<QItem> {
    db.with(|c| Ok(c.query_row(&format!("SELECT {COLS} FROM storage_quarantine WHERE id=?1"), [id], row).optional()?))?.ok_or_else(|| AppError::NotFound(format!("quarantine item {id}")))
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct QQuery {
    pub search: Option<String>,
    pub status: Option<String>,
    pub category: Option<String>,
}

pub fn list(db: &Db, q: &QQuery) -> AppResult<Vec<QItem>> {
    let mut w = vec!["1=1".to_string()];
    let mut args: Vec<rusqlite::types::Value> = Vec::new();
    if let Some(s) = q.search.as_ref().filter(|s| !s.trim().is_empty()) {
        w.push("(original_path LIKE ? OR file_name LIKE ?)".into());
        let p = format!("%{}%", s.trim());
        args.push(p.clone().into());
        args.push(p.into());
    }
    if let Some(s) = q.status.as_ref().filter(|s| !s.is_empty()) {
        w.push("status = ?".into());
        args.push(s.clone().into());
    }
    if let Some(s) = q.category.as_ref().filter(|s| !s.is_empty()) {
        w.push("category = ?".into());
        args.push(s.clone().into());
    }
    db.with(|c| {
        let mut st = c.prepare(&format!("SELECT {COLS} FROM storage_quarantine WHERE {} ORDER BY quarantined_at DESC LIMIT 20000", w.join(" AND ")))?;
        let r = st.query_map(rusqlite::params_from_iter(args.iter()), row)?.collect::<Result<Vec<_>, _>>()?;
        Ok(r)
    })
}

#[derive(Debug, Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RestoreMode {
    Original,
    /// Original folder, new name "name (restored N).ext".
    Rename,
    /// Another folder chosen by the user.
    Folder,
}

fn renamed(path: &str) -> String {
    let (dir, name) = path.rsplit_once('\\').unwrap_or(("", path));
    let (stem, ext) = match name.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() => (s.to_string(), format!(".{e}")),
        _ => (name.to_string(), String::new()),
    };
    for n in 1..10_000 {
        let cand = fsx::join(dir, &format!("{stem} (restored {n}){ext}"));
        if fsx::attributes(&cand).is_none() {
            return cand;
        }
    }
    fsx::join(dir, &format!("{stem} (restored {}){ext}", uuid::Uuid::new_v4().simple()))
}

fn inside_quarantine(settings: &StorageSettings, p: &str) -> bool {
    let root = normalize_path(&quarantine_root(settings));
    let n = normalize_path(p);
    super::safety::under_or_eq(&n, root.trim_end_matches('\\')) && n.ends_with(".wcq") && !n.contains(r"\..\")
}

/// Restores an item. Returns the path it was restored to.
pub fn restore(db: &Db, settings: &StorageSettings, safety: &super::safety::SafetyCtx, id: i64, mode: RestoreMode, folder: Option<&str>) -> AppResult<String> {
    let item = get(db, id)?;
    if item.status != "quarantined" {
        return Err(AppError::Conflict(format!("item is {}, not quarantined", item.status)));
    }
    if !inside_quarantine(settings, &item.quarantine_path) {
        return Err(AppError::Protected("quarantine record points outside the quarantine folder; refused".into()));
    }
    let src = fsx::open(&item.quarantine_path, Access::ReadDelete, false).map_err(|e| match e {
        AppError::NotFound(_) => {
            let _ = set_status(db, id, "missing", None);
            AppError::NotFound("the quarantined file is missing".into())
        }
        e => e,
    })?;
    let sid = src.id()?;
    if sid.attrs & fsx::ATTR_REPARSE != 0 || normalize_path(&src.final_path()?) != normalize_path(&item.quarantine_path) {
        return Err(AppError::Protected("quarantine file was replaced by a link; refused".into()));
    }
    if hash_handle(&src)? != item.sha256 {
        return Err(AppError::Conflict("quarantined file failed integrity verification (hash mismatch)".into()));
    }
    let target = match mode {
        RestoreMode::Original => item.original_path.clone(),
        RestoreMode::Rename => renamed(&item.original_path),
        RestoreMode::Folder => {
            let f = super::safety::check_syntax(folder.ok_or_else(|| AppError::invalid("choose a folder"))?)?;
            fsx::join(&f, &item.file_name)
        }
    };
    let target = super::safety::check_syntax(&target)?;
    let cls = safety.classify(&target);
    if cls.level == super::safety::Level::Protected && mode == RestoreMode::Folder {
        return Err(AppError::Protected(cls.reason.unwrap_or_default()));
    }
    if fsx::attributes(&target).is_some() {
        return Err(AppError::Conflict(format!("a file already exists at {target}")));
    }
    if let Some((parent, _)) = target.rsplit_once('\\') {
        fsx::create_dir_all(parent)?;
    }
    let same = match (fsx::volume_of(&item.quarantine_path), fsx::volume_of(&target)) {
        (Some(a), Some(b)) => a.0 == b.0,
        _ => false,
    };
    if same {
        src.rename_to(&target)?;
        drop(src);
    } else {
        let sha = copy_new(&src, &target)?;
        if sha != item.sha256 {
            let _ = std::fs::remove_file(fsx::long_path(&target));
            return Err(AppError::Other("restored copy failed verification".into()));
        }
        src.delete()?;
        drop(src);
    }
    set_times(&target, item.created_at_orig, item.modified_at_orig);
    // Re-apply hidden/read-only/archive attributes (never System).
    if let Some(a) = item.attributes {
        let keep = a & (fsx::ATTR_READONLY | fsx::ATTR_HIDDEN | 0x20);
        if keep != 0 {
            use windows::Win32::Storage::FileSystem::{SetFileAttributesW, FILE_FLAGS_AND_ATTRIBUTES};
            let w = crate::utils::win::to_wide(&fsx::long_path(&target));
            unsafe {
                let _ = SetFileAttributesW(windows::core::PCWSTR(w.as_ptr()), FILE_FLAGS_AND_ATTRIBUTES(keep));
            }
        }
    }
    set_status(db, id, "restored", Some(&target))?;
    Ok(target)
}

fn set_status(db: &Db, id: i64, status: &str, restored: Option<&str>) -> AppResult<()> {
    db.with(|c| {
        c.execute(
            "UPDATE storage_quarantine SET status=?2, restored_path=COALESCE(?3, restored_path), restored_at=CASE WHEN ?2='restored' THEN ?4 ELSE restored_at END WHERE id=?1",
            params![id, status, restored, crate::utils::time::now_ms()],
        )?;
        Ok(())
    })
}

/// Permanently deletes a quarantined item's file.
pub fn delete(db: &Db, settings: &StorageSettings, id: i64) -> AppResult<u64> {
    let item = get(db, id)?;
    if item.status != "quarantined" {
        return Err(AppError::Conflict(format!("item is {}", item.status)));
    }
    if !inside_quarantine(settings, &item.quarantine_path) {
        return Err(AppError::Protected("record points outside the quarantine folder; refused".into()));
    }
    match fsx::open(&item.quarantine_path, Access::Delete, false) {
        Ok(f) => {
            let fid = f.id()?;
            if fid.attrs & fsx::ATTR_REPARSE != 0 || normalize_path(&f.final_path()?) != normalize_path(&item.quarantine_path) {
                return Err(AppError::Protected("quarantine file was replaced by a link; refused".into()));
            }
            f.delete()?;
        }
        Err(AppError::NotFound(_)) => {
            set_status(db, id, "missing", None)?;
            return Ok(0);
        }
        Err(e) => return Err(e),
    }
    set_status(db, id, "deleted", None)?;
    Ok(item.size)
}

/// Deletes items whose retention date has passed. Returns (count, bytes).
pub fn apply_retention(db: &Db, settings: &StorageSettings) -> AppResult<(usize, u64)> {
    let ids: Vec<i64> = db.with(|c| {
        let mut st = c.prepare("SELECT id FROM storage_quarantine WHERE status='quarantined' AND retention_until < ?1")?;
        let r = st.query_map([crate::utils::time::now_ms()], |r| r.get(0))?.collect::<Result<Vec<_>, _>>()?;
        Ok(r)
    })?;
    let (mut n, mut bytes) = (0, 0);
    for id in ids {
        if let Ok(b) = delete(db, settings, id) {
            n += 1;
            bytes += b;
        }
    }
    Ok((n, bytes))
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QSummary {
    pub items: u64,
    pub bytes: u64,
    pub expiring_7d: u64,
    pub root: String,
}

pub fn summary(db: &Db, settings: &StorageSettings) -> AppResult<QSummary> {
    let soon = crate::utils::time::now_ms() + 7 * 86_400_000;
    db.with(|c| {
        let (items, bytes, exp): (i64, i64, i64) = c.query_row(
            "SELECT count(*), COALESCE(sum(size),0), COALESCE(sum(CASE WHEN retention_until < ?1 THEN 1 ELSE 0 END),0) FROM storage_quarantine WHERE status='quarantined'",
            [soon],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;
        Ok(QSummary { items: items as u64, bytes: bytes as u64, expiring_7d: exp as u64, root: quarantine_root(settings) })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::safety::{Exclusions, SafetyCtx};

    fn setup() -> (tempfile::TempDir, Db, StorageSettings, SafetyCtx) {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open_in_memory().unwrap();
        let s = StorageSettings { quarantine_location: dir.path().join("q").to_string_lossy().to_string(), ..Default::default() };
        let safety = SafetyCtx::new(Exclusions::default(), &[], &quarantine_root(&s));
        (dir, db, s, safety)
    }

    #[test]
    fn quarantine_restore_roundtrip_with_conflict() {
        let (dir, db, s, safety) = setup();
        let orig = dir.path().join("data").join("report.pdf");
        std::fs::create_dir_all(orig.parent().unwrap()).unwrap();
        std::fs::write(&orig, b"original content").unwrap();
        let op = orig.to_string_lossy().to_string();
        let f = fsx::open(&op, Access::ReadDelete, false).unwrap();
        let q = quarantine_file(&db, &s, f, &op, "large").unwrap();
        assert!(!orig.exists(), "source removed");
        assert!(q.same_volume);
        assert!(q.quarantine_path.ends_with(".wcq"), "never executable from quarantine");
        assert_eq!(q.sha256, hex(&Sha256::digest(b"original content")));
        // A new file now occupies the original path: restoring must not overwrite it.
        std::fs::write(&orig, b"new file").unwrap();
        assert!(matches!(restore(&db, &s, &safety, q.id, RestoreMode::Original, None), Err(AppError::Conflict(_))));
        assert_eq!(std::fs::read(&orig).unwrap(), b"new file");
        let to = restore(&db, &s, &safety, q.id, RestoreMode::Rename, None).unwrap();
        assert!(to.ends_with("report (restored 1).pdf"), "{to}");
        assert_eq!(std::fs::read(fsx::long_path(&to)).unwrap(), b"original content");
        assert_eq!(get(&db, q.id).unwrap().status, "restored");
    }

    #[test]
    fn tampered_quarantine_is_refused_and_retention_deletes() {
        let (dir, db, s, safety) = setup();
        let orig = dir.path().join("x.bin");
        std::fs::write(&orig, b"abc").unwrap();
        let op = orig.to_string_lossy().to_string();
        let q = quarantine_file(&db, &s, fsx::open(&op, Access::ReadDelete, false).unwrap(), &op, "old").unwrap();
        std::fs::write(fsx::long_path(&q.quarantine_path), b"evil").unwrap();
        assert!(restore(&db, &s, &safety, q.id, RestoreMode::Original, None).is_err(), "hash mismatch refused");
        // Path manipulation in the DB is refused.
        db.with(|c| Ok(c.execute("UPDATE storage_quarantine SET quarantine_path=?1 WHERE id=?2", params![op, q.id])?)).unwrap();
        assert!(matches!(delete(&db, &s, q.id), Err(AppError::Protected(_))));
        // Retention.
        let orig2 = dir.path().join("y.bin");
        std::fs::write(&orig2, b"y").unwrap();
        let op2 = orig2.to_string_lossy().to_string();
        let q2 = quarantine_file(&db, &s, fsx::open(&op2, Access::ReadDelete, false).unwrap(), &op2, "old").unwrap();
        db.with(|c| Ok(c.execute("UPDATE storage_quarantine SET retention_until=0 WHERE id=?1", [q2.id])?)).unwrap();
        let (n, _) = apply_retention(&db, &s).unwrap();
        assert_eq!(n, 1);
        assert!(fsx::attributes(&q2.quarantine_path).is_none());
    }
}
