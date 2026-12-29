//! Application whitelist (executable path, name, verified publisher, optional SHA-256,
//! profile membership). Whitelisted apps are never closed by the optimizer or automation.

use crate::database::Db;
use crate::error::{AppError, AppResult};
use crate::process_manager::WhitelistMatcher;
use crate::utils::normalize_path;
use rusqlite::params;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct WhitelistEntry {
    #[serde(default)]
    pub id: i64,
    pub exe_path: Option<String>,
    pub exe_name: Option<String>,
    pub publisher: Option<String>,
    pub file_hash: Option<String>,
    pub profile_id: Option<i64>,
    pub note: Option<String>,
    #[serde(default)]
    pub created_at: i64,
}

pub fn list(db: &Db) -> AppResult<Vec<WhitelistEntry>> {
    db.with(|c| {
        let mut st = c.prepare_cached("SELECT id,exe_path,exe_name,publisher,file_hash,profile_id,note,created_at FROM process_whitelist ORDER BY id DESC")?;
        let r = st
            .query_map([], |r| {
                Ok(WhitelistEntry {
                    id: r.get(0)?,
                    exe_path: r.get(1)?,
                    exe_name: r.get(2)?,
                    publisher: r.get(3)?,
                    file_hash: r.get(4)?,
                    profile_id: r.get(5)?,
                    note: r.get(6)?,
                    created_at: r.get(7)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(r)
    })
}

pub fn hash_file(path: &str) -> AppResult<String> {
    use std::io::Read;
    let mut f = std::fs::File::open(path)?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 16];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(crate::process_classifier::knowledge::hex(&h.finalize()))
}

pub fn add(db: &Db, mut e: WhitelistEntry, with_hash: bool) -> AppResult<WhitelistEntry> {
    let empty = |o: &Option<String>| o.as_deref().map(|s| s.trim().is_empty()).unwrap_or(true);
    if empty(&e.exe_path) && empty(&e.exe_name) && empty(&e.publisher) {
        return Err(AppError::invalid("whitelist entry needs a path, executable name or publisher"));
    }
    if let Some(n) = &e.exe_name {
        if n.contains(['\\', '/', ':']) || n.len() > 260 {
            return Err(AppError::invalid("executable name must be a file name"));
        }
    }
    if let Some(p) = &e.exe_path {
        if p.len() > 1024 {
            return Err(AppError::invalid("path too long"));
        }
        if with_hash {
            e.file_hash = Some(hash_file(p)?);
        }
    }
    e.note = e.note.map(|n| n.chars().take(500).collect());
    let now = crate::utils::time::now_ms();
    db.with(|c| {
        c.execute(
            "INSERT INTO process_whitelist(exe_path,exe_name,publisher,file_hash,profile_id,note,created_at) VALUES(?1,?2,?3,?4,?5,?6,?7)",
            params![e.exe_path, e.exe_name.as_ref().map(|s| s.to_lowercase()), e.publisher, e.file_hash, e.profile_id, e.note, now],
        )?;
        e.id = c.last_insert_rowid();
        e.created_at = now;
        Ok(e)
    })
}

pub fn remove(db: &Db, id: i64) -> AppResult<()> {
    db.with(|c| {
        c.execute("DELETE FROM process_whitelist WHERE id=?1", [id])?;
        Ok(())
    })
}

/// Builds the matcher for global entries plus the given active profile's entries/names.
/// Hash-pinned entries only match while the file still has the recorded hash.
pub fn matcher(db: &Db, active_profile_id: Option<i64>, profile_names: &[String]) -> AppResult<WhitelistMatcher> {
    let mut m = WhitelistMatcher::default();
    for e in list(db)? {
        if e.profile_id.is_some() && e.profile_id != active_profile_id {
            continue;
        }
        if let Some(p) = &e.exe_path {
            if let Some(h) = &e.file_hash {
                match hash_file(p) {
                    Ok(cur) if cur.eq_ignore_ascii_case(h) => {}
                    _ => continue,
                }
            }
            m.paths.insert(normalize_path(p));
        }
        if let Some(n) = &e.exe_name {
            m.names.insert(n.to_lowercase());
        }
        if let Some(p) = &e.publisher {
            m.publishers.push(p.to_lowercase());
        }
    }
    for n in profile_names {
        m.names.insert(n.to_lowercase());
    }
    Ok(m)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn add_list_match_remove() {
        let db = Db::open_in_memory().unwrap();
        let e = add(
            &db,
            WhitelistEntry {
                id: 0,
                exe_path: Some(r"C:\Apps\Keep.exe".into()),
                exe_name: None,
                publisher: None,
                file_hash: None,
                profile_id: None,
                note: None,
                created_at: 0,
            },
            false,
        )
        .unwrap();
        add(
            &db,
            WhitelistEntry {
                id: 0,
                exe_path: None,
                exe_name: Some("Tool.EXE".into()),
                publisher: None,
                file_hash: None,
                profile_id: Some(42),
                note: None,
                created_at: 0,
            },
            false,
        )
        .unwrap();
        let m = matcher(&db, None, &[]).unwrap();
        assert!(m.matches("keep.exe", Some(r"c:\apps\keep.exe"), None, None));
        assert!(!m.matches("tool.exe", None, None, None), "profile-scoped entry inactive");
        let m = matcher(&db, Some(42), &[]).unwrap();
        assert!(m.matches("tool.exe", None, None, None));
        remove(&db, e.id).unwrap();
        assert_eq!(list(&db).unwrap().len(), 1);
        assert!(add(
            &db,
            WhitelistEntry { id: 0, exe_path: None, exe_name: None, publisher: None, file_hash: None, profile_id: None, note: None, created_at: 0 },
            false
        )
        .is_err());
    }

    #[test]
    fn hash_pinning() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("a.exe");
        std::fs::write(&p, b"v1").unwrap();
        let db = Db::open_in_memory().unwrap();
        let ps = p.to_string_lossy().to_string();
        add(
            &db,
            WhitelistEntry { id: 0, exe_path: Some(ps.clone()), exe_name: None, publisher: None, file_hash: None, profile_id: None, note: None, created_at: 0 },
            true,
        )
        .unwrap();
        assert!(matcher(&db, None, &[]).unwrap().matches("a.exe", Some(&ps), None, None));
        std::fs::write(&p, b"v2-modified").unwrap();
        assert!(!matcher(&db, None, &[]).unwrap().matches("a.exe", Some(&ps), None, None), "modified binary no longer whitelisted");
    }
}
