//! Typed Tauri commands. There is no generic executor: each command does one specific thing,
//! validates its input, goes through the protection engine where it changes the system, and
//! writes an activity log entry.

pub mod backup;
pub mod dashboard;
pub mod data;
pub mod optimizer;
pub mod processes;
pub mod services;
pub mod settings;
pub mod startup;
pub mod storage;
pub mod tasks;

use crate::error::{AppError, AppResult};
use crate::state::AppState;
use std::sync::Arc;

pub type St<'a> = tauri::State<'a, Arc<AppState>>;

/// Runs blocking work (Win32 / COM / SQLite) off the async runtime threads.
pub async fn blocking<T, F>(state: &St<'_>, f: F) -> AppResult<T>
where
    T: Send + 'static,
    F: FnOnce(Arc<AppState>) -> AppResult<T> + Send + 'static,
{
    let s = Arc::clone(state.inner());
    tauri::async_runtime::spawn_blocking(move || f(s)).await.map_err(|e| AppError::Other(format!("worker failed: {e}")))?
}

/// Validates a path chosen by the user through the native save/open dialog for exports and
/// imports: only data file types, never inside Windows or Program Files.
pub fn validate_user_file(path: &str, allowed_ext: &[&str]) -> AppResult<std::path::PathBuf> {
    let p = std::path::PathBuf::from(path);
    if !p.is_absolute() {
        return Err(AppError::invalid("path must be absolute"));
    }
    let ext = p.extension().and_then(|e| e.to_str()).map(|e| e.to_lowercase()).unwrap_or_default();
    if !allowed_ext.contains(&ext.as_str()) {
        return Err(AppError::invalid(format!("file type must be one of: {}", allowed_ext.join(", "))));
    }
    let n = crate::utils::normalize_path(path);
    let root = crate::utils::system_root();
    let pf = crate::utils::normalize_path(&std::env::var("ProgramFiles").unwrap_or_else(|_| r"C:\Program Files".into()));
    let pf86 = crate::utils::normalize_path(&std::env::var("ProgramFiles(x86)").unwrap_or_else(|_| r"C:\Program Files (x86)".into()));
    for forbidden in [root, pf, pf86] {
        if n.starts_with(&format!("{forbidden}\\")) {
            return Err(AppError::AccessDenied("exports cannot be written to system folders".into()));
        }
    }
    Ok(p)
}

pub fn write_user_file(path: &str, allowed_ext: &[&str], data: &[u8]) -> AppResult<()> {
    let p = validate_user_file(path, allowed_ext)?;
    if data.len() > 200 * 1024 * 1024 {
        return Err(AppError::invalid("export too large"));
    }
    crate::utils::atomic_write(&p, data)?;
    Ok(())
}

pub fn read_user_file(path: &str, allowed_ext: &[&str]) -> AppResult<Vec<u8>> {
    let p = validate_user_file(path, allowed_ext)?;
    let md = std::fs::metadata(&p)?;
    if md.len() > 50 * 1024 * 1024 {
        return Err(AppError::invalid("file too large"));
    }
    Ok(std::fs::read(&p)?)
}

pub fn csv_escape(s: &str) -> String {
    let s = if s.starts_with(['=', '+', '-', '@']) { format!("'{s}") } else { s.to_string() };
    if s.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn export_paths_are_restricted() {
        std::env::set_var("SystemRoot", r"C:\Windows");
        assert!(validate_user_file(r"C:\Windows\System32\x.csv", &["csv"]).is_err());
        assert!(validate_user_file(r"C:\Program Files\x.csv", &["csv"]).is_err());
        assert!(validate_user_file(r"C:\Users\u\Documents\x.exe", &["csv"]).is_err());
        assert!(validate_user_file("relative.csv", &["csv"]).is_err());
        assert!(validate_user_file(r"C:\Users\u\Documents\x.csv", &["csv"]).is_ok());
    }

    #[test]
    fn csv_injection_is_neutralized() {
        assert_eq!(csv_escape("=cmd()"), "'=cmd()");
        assert_eq!(csv_escape("a,b"), "\"a,b\"");
    }
}
