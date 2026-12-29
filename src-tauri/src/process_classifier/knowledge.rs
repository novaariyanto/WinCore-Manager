//! Local, offline knowledge base for process classification.
//!
//! Shipped as `resources/knowledge_base.json`, imported into `process_knowledge_base` and kept
//! in memory for lookups. Updates are offline JSON files validated for schema and (optionally)
//! a SHA-256 checksum before import.

use crate::database::Db;
use crate::error::{AppError, AppResult};
use crate::utils::normalize_path;
use rusqlite::params;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KbEntry {
    pub exe_name: String,
    #[serde(default)]
    pub path_contains: Option<String>,
    #[serde(default)]
    pub publisher: Option<String>,
    pub category: String,
    pub safety_class: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub recommendation: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KbFile {
    pub format: String,
    pub version: i64,
    pub entries: Vec<KbEntry>,
}

const VALID_CATEGORIES: &[&str] = &["foreground", "background", "system", "service", "driver", "user", "security", "updater", "unknown"];
// "protected" is deliberately not importable: protection lives in code, not in data files,
// so a knowledge-base update can never weaken or extend core protection.
const VALID_CLASSES: &[&str] = &["essential", "optional", "resource_intensive", "unknown"];

#[derive(Debug, Default, Clone)]
pub struct KnowledgeBase {
    by_name: HashMap<String, Vec<KbEntry>>,
    pub version: i64,
}

impl KnowledgeBase {
    pub fn from_entries(entries: Vec<KbEntry>) -> Self {
        let mut by_name: HashMap<String, Vec<KbEntry>> = HashMap::new();
        for e in entries {
            by_name.entry(e.exe_name.to_lowercase()).or_default().push(e);
        }
        KnowledgeBase { by_name, version: 0 }
    }

    pub fn is_empty(&self) -> bool {
        self.by_name.is_empty()
    }

    pub fn len(&self) -> usize {
        self.by_name.values().map(|v| v.len()).sum()
    }

    pub fn lookup(&self, name: &str, path: Option<&str>, _publisher: Option<&str>) -> Option<&KbEntry> {
        let list = self.by_name.get(&name.to_lowercase())?;
        let np = path.map(normalize_path);
        // Prefer entries whose path constraint matches; then unconstrained entries.
        list.iter()
            .find(|e| match (&e.path_contains, &np) {
                (Some(pc), Some(p)) => p.contains(&pc.to_lowercase()),
                _ => false,
            })
            .or_else(|| list.iter().find(|e| e.path_contains.is_none()))
    }

    pub fn load(db: &Db) -> AppResult<Self> {
        let entries = db.with(|c| {
            let mut st =
                c.prepare_cached("SELECT exe_name,path_contains,publisher,category,safety_class,description,recommendation FROM process_knowledge_base")?;
            let rows = st
                .query_map([], |r| {
                    Ok(KbEntry {
                        exe_name: r.get(0)?,
                        path_contains: r.get(1)?,
                        publisher: r.get(2)?,
                        category: r.get(3)?,
                        safety_class: r.get(4)?,
                        description: r.get(5)?,
                        recommendation: r.get(6)?,
                    })
                })?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })?;
        let mut kb = Self::from_entries(entries);
        kb.version = crate::database::settings::get_kv(db, "kb.version")?.and_then(|v| v.parse().ok()).unwrap_or(0);
        Ok(kb)
    }
}

pub fn validate(file: &KbFile) -> AppResult<()> {
    if file.format != "wincore-kb/1" {
        return Err(AppError::invalid("unsupported knowledge base format (expected wincore-kb/1)"));
    }
    if file.entries.is_empty() || file.entries.len() > 50_000 {
        return Err(AppError::invalid("knowledge base must contain 1..50000 entries"));
    }
    for (i, e) in file.entries.iter().enumerate() {
        let n = e.exe_name.trim();
        if n.is_empty() || n.len() > 260 || n.contains(['\\', '/', ':']) {
            return Err(AppError::invalid(format!("entry {i}: invalid exeName")));
        }
        if !VALID_CATEGORIES.contains(&e.category.as_str()) {
            return Err(AppError::invalid(format!("entry {i}: invalid category '{}'", e.category)));
        }
        if !VALID_CLASSES.contains(&e.safety_class.as_str()) {
            return Err(AppError::invalid(format!("entry {i}: invalid safetyClass '{}'", e.safety_class)));
        }
        for s in [&e.description, &e.recommendation, &e.publisher, &e.path_contains].into_iter().flatten() {
            if s.len() > 1000 {
                return Err(AppError::invalid(format!("entry {i}: field too long")));
            }
        }
    }
    Ok(())
}

/// Parses and validates a KB file. If `expected_sha256` is given, the raw bytes must match.
pub fn parse_verified(bytes: &[u8], expected_sha256: Option<&str>) -> AppResult<KbFile> {
    if let Some(exp) = expected_sha256 {
        let got = hex(&Sha256::digest(bytes));
        if !got.eq_ignore_ascii_case(exp.trim()) {
            return Err(AppError::invalid("knowledge base checksum mismatch"));
        }
    }
    let f: KbFile = serde_json::from_slice(bytes)?;
    validate(&f)?;
    Ok(f)
}

pub fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// Replaces the KB rows from `source` in one transaction.
pub fn import(db: &Db, file: &KbFile, source: &str) -> AppResult<usize> {
    let n = db.tx(|tx| {
        tx.execute("DELETE FROM process_knowledge_base WHERE source=?1", [source])?;
        let mut st = tx.prepare_cached(
            "INSERT INTO process_knowledge_base(exe_name,path_contains,publisher,category,safety_class,description,recommendation,source,kb_version)
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9)",
        )?;
        for e in &file.entries {
            st.execute(params![
                e.exe_name.to_lowercase(),
                e.path_contains,
                e.publisher,
                e.category,
                e.safety_class,
                e.description,
                e.recommendation,
                source,
                file.version
            ])?;
        }
        tx.execute(
            "INSERT INTO app_settings(key,value,updated_at) VALUES('kb.version',?1,?2)
             ON CONFLICT(key) DO UPDATE SET value=excluded.value, updated_at=excluded.updated_at",
            params![file.version.to_string(), crate::utils::time::now_ms()],
        )?;
        Ok(file.entries.len())
    })?;
    Ok(n)
}

/// Imports the bundled KB if the database has none or an older version.
pub fn ensure_builtin(db: &Db, bundled: &[u8]) -> AppResult<()> {
    let file = parse_verified(bundled, None)?;
    let current: i64 = crate::database::settings::get_kv(db, "kb.version")?.and_then(|v| v.parse().ok()).unwrap_or(0);
    let count: i64 = db.with(|c| Ok(c.query_row("SELECT count(*) FROM process_knowledge_base WHERE source='builtin'", [], |r| r.get(0))?))?;
    if count == 0 || file.version > current {
        import(db, &file, "builtin")?;
        tracing::info!(version = file.version, entries = file.entries.len(), "imported builtin knowledge base");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const BUNDLED: &[u8] = include_bytes!("../../resources/knowledge_base.json");

    #[test]
    fn bundled_kb_is_valid() {
        let f = parse_verified(BUNDLED, None).unwrap();
        assert!(f.entries.len() > 50);
    }

    #[test]
    fn protected_class_cannot_be_imported() {
        let f = KbFile {
            format: "wincore-kb/1".into(),
            version: 9,
            entries: vec![KbEntry {
                exe_name: "x.exe".into(),
                path_contains: None,
                publisher: None,
                category: "system".into(),
                safety_class: "protected".into(),
                description: None,
                recommendation: None,
            }],
        };
        assert!(validate(&f).is_err());
    }

    #[test]
    fn checksum_is_enforced() {
        assert!(parse_verified(BUNDLED, Some("00")).is_err());
        let sum = hex(&Sha256::digest(BUNDLED));
        assert!(parse_verified(BUNDLED, Some(&sum)).is_ok());
    }

    #[test]
    fn import_and_lookup() {
        let db = Db::open_in_memory().unwrap();
        ensure_builtin(&db, BUNDLED).unwrap();
        let kb = KnowledgeBase::load(&db).unwrap();
        assert!(kb.len() > 50);
        assert!(kb.lookup("Code.exe", Some(r"C:\Users\u\AppData\Local\Programs\Microsoft VS Code\Code.exe"), None).is_some());
    }
}
