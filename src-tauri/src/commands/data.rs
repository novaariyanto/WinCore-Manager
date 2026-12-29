use super::{blocking, St};
use crate::error::AppResult;
use crate::logging::{self, Activity, ActivityLog, LogQuery, Risk};
use serde::Serialize;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LogPage {
    pub rows: Vec<ActivityLog>,
    pub total: i64,
}

#[tauri::command]
pub async fn query_logs(state: St<'_>, query: LogQuery) -> AppResult<LogPage> {
    blocking(&state, move |s| logging::query(&s.db, &query).map(|(rows, total)| LogPage { rows, total })).await
}

#[tauri::command]
pub async fn clear_logs(state: St<'_>) -> AppResult<usize> {
    blocking(&state, |s| {
        let n = logging::clear(&s.db)?;
        // The clearing itself is recorded, so there is always a trace that logs were removed.
        logging::record_raw(
            &s.db,
            Activity {
                action: "clear_logs",
                executed_by: "user",
                module: "logs",
                new_value: Some(format!("{n} entries removed")),
                risk: Some(Risk::Medium),
                ..Default::default()
            },
            "success",
            None,
            None,
        );
        Ok(n)
    })
    .await
}

#[tauri::command]
pub async fn export_logs(state: St<'_>, path: String, format: String, query: LogQuery) -> AppResult<usize> {
    blocking(&state, move |s| {
        let mut q = query;
        q.limit = Some(100_000);
        q.offset = Some(0);
        let (rows, _) = logging::query(&s.db, &q)?;
        let data = match format.as_str() {
            "json" => serde_json::to_vec_pretty(&rows)?,
            "csv" => {
                use super::csv_escape as e;
                let mut out =
                    String::from("Timestamp,Action,Target,Target PID,Executed by,Module,Previous value,New value,Result,Error code,Error message,Risk\r\n");
                for r in &rows {
                    out.push_str(&format!(
                        "{},{},{},{},{},{},{},{},{},{},{},{}\r\n",
                        crate::utils::time::unix_ms_to_rfc3339(r.ts),
                        e(&r.action),
                        e(r.target.as_deref().unwrap_or("")),
                        r.target_pid.map(|p| p.to_string()).unwrap_or_default(),
                        e(&r.executed_by),
                        e(&r.module),
                        e(r.previous_value.as_deref().unwrap_or("")),
                        e(r.new_value.as_deref().unwrap_or("")),
                        e(&r.result),
                        e(r.error_code.as_deref().unwrap_or("")),
                        e(r.error_message.as_deref().unwrap_or("")),
                        e(&r.risk_level)
                    ));
                }
                out.into_bytes()
            }
            _ => return Err(crate::error::AppError::invalid("format must be csv or json")),
        };
        super::write_user_file(&path, &["csv", "json"], &data)?;
        Ok(rows.len())
    })
    .await
}

#[tauri::command]
pub async fn clear_performance_history(state: St<'_>) -> AppResult<usize> {
    blocking(&state, |s| {
        let n = crate::monitoring::clear_history(&s.db)?;
        s.monitor.lock().ring.clear();
        logging::record_raw(
            &s.db,
            Activity {
                action: "clear_performance_history",
                executed_by: "user",
                module: "monitoring",
                new_value: Some(format!("{n} rows")),
                ..Default::default()
            },
            "success",
            None,
            None,
        );
        Ok(n)
    })
    .await
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KbStatus {
    pub version: i64,
    pub entries: usize,
}

#[tauri::command]
pub async fn knowledge_base_status(state: St<'_>) -> AppResult<KbStatus> {
    let kb = state.kb.read();
    Ok(KbStatus { version: kb.version, entries: kb.len() })
}

/// Offline, validated knowledge-base update from a JSON file (optionally pinned by SHA-256).
#[tauri::command]
pub async fn import_knowledge_base(state: St<'_>, path: String, sha256: Option<String>) -> AppResult<KbStatus> {
    blocking(&state, move |s| {
        let bytes = super::read_user_file(&path, &["json"])?;
        let file = crate::process_classifier::knowledge::parse_verified(&bytes, sha256.as_deref())?;
        let r = crate::process_classifier::knowledge::import(&s.db, &file, "user");
        logging::record(
            &s.db,
            Activity {
                action: "import_knowledge_base",
                target: Some(path.clone()),
                executed_by: "user",
                module: "classifier",
                new_value: Some(format!("version {}", file.version)),
                ..Default::default()
            },
            &r,
        );
        r?;
        let kb = crate::process_classifier::KnowledgeBase::load(&s.db)?;
        let st = KbStatus { version: kb.version, entries: kb.len() };
        *s.kb.write() = kb;
        Ok(st)
    })
    .await
}
