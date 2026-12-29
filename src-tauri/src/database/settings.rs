//! Application settings stored in `app_settings` as JSON values.

use super::Db;
use crate::error::{AppError, AppResult};
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct AppSettings {
    // General
    pub language: String,
    pub theme: String,
    pub compact_mode: bool,
    pub start_minimized: bool,
    pub run_on_startup: bool,
    pub minimize_to_tray: bool,
    pub close_to_tray: bool,
    // Monitoring
    pub refresh_interval_ms: u64,
    pub background_interval_ms: u64,
    pub enable_gpu_monitoring: bool,
    pub enable_network_monitoring: bool,
    pub history_retention_hours: u32,
    // Optimization
    pub default_profile: String,
    pub auto_optimize: bool,
    pub require_confirmation: bool,
    pub cpu_threshold_percent: f64,
    pub ram_threshold_mb: u64,
    pub graceful_timeout_ms: u64,
    // Automation
    pub automation_enabled: bool,
    // Security
    pub backup_before_changes: bool,
    // Data
    pub log_retention_days: u32,
    pub backup_location: String,
    // Update
    pub update_channel: String,
    // First run
    pub first_run_completed: bool,
}

impl Default for AppSettings {
    fn default() -> Self {
        AppSettings {
            language: "en".into(),
            theme: "system".into(),
            compact_mode: false,
            start_minimized: false,
            run_on_startup: false,
            minimize_to_tray: true,
            close_to_tray: true,
            refresh_interval_ms: 1000,
            background_interval_ms: 5000,
            enable_gpu_monitoring: true,
            enable_network_monitoring: true,
            history_retention_hours: 24,
            default_profile: "balanced".into(),
            auto_optimize: false,
            require_confirmation: true,
            cpu_threshold_percent: 25.0,
            ram_threshold_mb: 300,
            graceful_timeout_ms: 5000,
            automation_enabled: false,
            backup_before_changes: true,
            log_retention_days: 30,
            backup_location: String::new(),
            update_channel: "stable".into(),
            first_run_completed: false,
        }
    }
}

impl AppSettings {
    /// Backend-side validation of values coming from the UI.
    pub fn validate(&self) -> AppResult<()> {
        if !matches!(self.language.as_str(), "en" | "id") {
            return Err(AppError::invalid("language must be 'en' or 'id'"));
        }
        if !matches!(self.theme.as_str(), "light" | "dark" | "system") {
            return Err(AppError::invalid("theme must be light, dark or system"));
        }
        if !(250..=60_000).contains(&self.refresh_interval_ms) {
            return Err(AppError::invalid("refresh interval must be 250..60000 ms"));
        }
        if !(1000..=300_000).contains(&self.background_interval_ms) {
            return Err(AppError::invalid("background interval must be 1000..300000 ms"));
        }
        if !(1..=24 * 30).contains(&self.history_retention_hours) {
            return Err(AppError::invalid("history retention must be 1..720 hours"));
        }
        if !(1..=3650).contains(&self.log_retention_days) {
            return Err(AppError::invalid("log retention must be 1..3650 days"));
        }
        if !(1000..=60_000).contains(&self.graceful_timeout_ms) {
            return Err(AppError::invalid("graceful timeout must be 1000..60000 ms"));
        }
        if !(1.0..=100.0).contains(&self.cpu_threshold_percent) {
            return Err(AppError::invalid("CPU threshold must be 1..100"));
        }
        if !(10..=65_536).contains(&self.ram_threshold_mb) {
            return Err(AppError::invalid("RAM threshold must be 10..65536 MB"));
        }
        if !matches!(self.update_channel.as_str(), "stable" | "beta") {
            return Err(AppError::invalid("update channel must be stable or beta"));
        }
        Ok(())
    }
}

const SETTINGS_KEY: &str = "settings.v1";

pub fn load(db: &Db) -> AppResult<AppSettings> {
    let raw: Option<String> = db.with(|c| Ok(c.query_row("SELECT value FROM app_settings WHERE key=?1", [SETTINGS_KEY], |r| r.get(0)).optional()?))?;
    Ok(match raw {
        Some(s) => serde_json::from_str(&s).unwrap_or_default(),
        None => AppSettings::default(),
    })
}

pub fn save(db: &Db, s: &AppSettings) -> AppResult<()> {
    s.validate()?;
    let json = serde_json::to_string(s)?;
    db.with(|c| {
        c.execute(
            "INSERT INTO app_settings(key,value,updated_at) VALUES(?1,?2,?3)
             ON CONFLICT(key) DO UPDATE SET value=excluded.value, updated_at=excluded.updated_at",
            params![SETTINGS_KEY, json, crate::utils::time::now_ms()],
        )?;
        Ok(())
    })
}

pub fn get_kv(db: &Db, key: &str) -> AppResult<Option<String>> {
    db.with(|c| Ok(c.query_row("SELECT value FROM app_settings WHERE key=?1", [key], |r| r.get(0)).optional()?))
}

pub fn set_kv(db: &Db, key: &str, value: &str) -> AppResult<()> {
    db.with(|c| {
        c.execute(
            "INSERT INTO app_settings(key,value,updated_at) VALUES(?1,?2,?3)
             ON CONFLICT(key) DO UPDATE SET value=excluded.value, updated_at=excluded.updated_at",
            params![key, value, crate::utils::time::now_ms()],
        )?;
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_valid_and_roundtrip() {
        let db = Db::open_in_memory().unwrap();
        let s = load(&db).unwrap();
        assert_eq!(s, AppSettings::default());
        assert!(!s.automation_enabled, "automation must be disabled by default");
        assert!(!s.run_on_startup, "run on startup must be opt-in");
        let mut s2 = s.clone();
        s2.language = "id".into();
        save(&db, &s2).unwrap();
        assert_eq!(load(&db).unwrap().language, "id");
    }

    #[test]
    fn invalid_settings_rejected() {
        let db = Db::open_in_memory().unwrap();
        let s = AppSettings { refresh_interval_ms: 10, ..Default::default() };
        assert!(save(&db, &s).is_err());
        let s = AppSettings { language: "fr".into(), ..Default::default() };
        assert!(save(&db, &s).is_err());
    }
}
