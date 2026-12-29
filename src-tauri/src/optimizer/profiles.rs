//! Optimization profiles (Balanced, Performance, Gaming, Developer, Battery Saver, Custom).

use crate::database::Db;
use crate::error::{AppError, AppResult};
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct ProfileConfig {
    pub description: String,
    /// Lower optional background apps to Below Normal while the profile is active (reversible).
    pub lower_background_priority: bool,
    /// Executables raised to Above Normal while the profile is active (never High/Realtime).
    pub boost_apps: Vec<String>,
    /// Executables never closed or deprioritized while the profile is active.
    pub protect_apps: Vec<String>,
    /// Smart Optimizer may suggest closing optional background apps.
    pub suggest_closing: bool,
    /// balanced | power_saver | high_performance | (none)
    pub power_scheme: Option<String>,
    /// Override of the background polling interval.
    pub polling_interval_ms: Option<u64>,
    /// Game executables (Gaming Mode).
    pub game_executables: Vec<String>,
    /// Profile-specific whitelist (exe names).
    pub whitelist: Vec<String>,
    pub cpu_threshold_percent: Option<f64>,
    pub ram_threshold_mb: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Profile {
    pub id: i64,
    pub key: String,
    pub name: String,
    pub builtin: bool,
    pub config: ProfileConfig,
}

pub const DEV_APPS: &[&str] = &[
    "code.exe",
    "cursor.exe",
    "devenv.exe",
    "msbuild.exe",
    "git.exe",
    "mysqld.exe",
    "mariadbd.exe",
    "postgres.exe",
    "php.exe",
    "php-cgi.exe",
    "nginx.exe",
    "httpd.exe",
    "node.exe",
    "docker desktop.exe",
    "com.docker.backend.exe",
    "wsl.exe",
    "wslhost.exe",
    "wslservice.exe",
    "vmmem",
    "vmmemwsl",
    "studio64.exe",
    "qemu-system-x86_64.exe",
    "dart.exe",
    "flutter.exe",
    "java.exe",
    "cargo.exe",
    "rustc.exe",
    "rust-analyzer.exe",
    "windowsterminal.exe",
    "openconsole.exe",
    "pwsh.exe",
    "powershell.exe",
    "cmd.exe",
    "heidisql.exe",
    "dbeaver.exe",
    "tableplus.exe",
    "navicat.exe",
    "ssms.exe",
    "idea64.exe",
    "phpstorm64.exe",
    "rider64.exe",
    "webstorm64.exe",
    "pycharm64.exe",
    "redis-server.exe",
    "mongod.exe",
    "python.exe",
    "go.exe",
    "dotnet.exe",
    "gradle.exe",
    "adb.exe",
    "conhost.exe",
];

fn builtins() -> Vec<(&'static str, &'static str, ProfileConfig)> {
    vec![
        (
            "balanced",
            "Balanced Mode",
            ProfileConfig {
                description: "Default. Suggests closing optional background apps; keeps every Windows function; safety first.".into(),
                suggest_closing: true,
                power_scheme: Some("balanced".into()),
                ..Default::default()
            },
        ),
        (
            "performance",
            "Performance Mode",
            ProfileConfig {
                description: "Prioritizes the active application and lowers optional background apps to Below Normal priority.".into(),
                lower_background_priority: true,
                suggest_closing: true,
                power_scheme: Some("high_performance".into()),
                ..Default::default()
            },
        ),
        (
            "gaming",
            "Gaming Mode",
            ProfileConfig {
                description: "Boosts your registered games, lowers optional background apps, protects GPU drivers and anti-cheat. No memory modification or injection; reverted when the game closes.".into(),
                lower_background_priority: true,
                suggest_closing: true,
                power_scheme: Some("high_performance".into()),
                protect_apps: crate::protection::ANTI_CHEAT_PROCESSES.iter().chain(crate::protection::DRIVER_PROCESSES).map(|s| s.to_string()).collect(),
                ..Default::default()
            },
        ),
        (
            "developer",
            "Developer Mode",
            ProfileConfig {
                description: "Keeps IDEs, compilers, database servers, containers, WSL and dev servers untouched and slightly prioritized.".into(),
                lower_background_priority: false,
                boost_apps: vec!["code.exe".into(), "cursor.exe".into(), "devenv.exe".into(), "studio64.exe".into(), "idea64.exe".into()],
                protect_apps: DEV_APPS.iter().map(|s| s.to_string()).collect(),
                suggest_closing: true,
                ..Default::default()
            },
        ),
        (
            "battery_saver",
            "Battery Saver Mode",
            ProfileConfig {
                description: "Lowers background activity, reduces WinCore's own polling and switches to the Power saver plan where available.".into(),
                lower_background_priority: true,
                suggest_closing: true,
                power_scheme: Some("power_saver".into()),
                polling_interval_ms: Some(15_000),
                ..Default::default()
            },
        ),
    ]
}

pub fn ensure_builtins(db: &Db) -> AppResult<()> {
    let now = crate::utils::time::now_ms();
    db.tx(|tx| {
        for (key, name, cfg) in builtins() {
            let exists: Option<i64> = tx.query_row("SELECT id FROM optimization_profiles WHERE key=?1", [key], |r| r.get(0)).optional()?;
            if exists.is_none() {
                tx.execute(
                    "INSERT INTO optimization_profiles(key,name,builtin,config,created_at,updated_at) VALUES(?1,?2,1,?3,?4,?4)",
                    params![key, name, serde_json::to_string(&cfg)?, now],
                )?;
            }
        }
        Ok(())
    })
}

pub fn list(db: &Db) -> AppResult<Vec<Profile>> {
    db.with(|c| {
        let mut st = c.prepare_cached("SELECT id,key,name,builtin,config FROM optimization_profiles ORDER BY builtin DESC, id")?;
        let rows = st
            .query_map([], |r| {
                let cfg: String = r.get(4)?;
                Ok(Profile {
                    id: r.get(0)?,
                    key: r.get(1)?,
                    name: r.get(2)?,
                    builtin: r.get::<_, i64>(3)? != 0,
                    config: serde_json::from_str(&cfg).unwrap_or_default(),
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    })
}

pub fn get(db: &Db, key: &str) -> AppResult<Profile> {
    list(db)?.into_iter().find(|p| p.key == key).ok_or_else(|| AppError::NotFound(format!("profile {key}")))
}

fn validate(name: &str, cfg: &ProfileConfig) -> AppResult<()> {
    if name.trim().is_empty() || name.len() > 80 {
        return Err(AppError::invalid("profile name must be 1..80 characters"));
    }
    if let Some(p) = &cfg.power_scheme {
        if !matches!(p.as_str(), "balanced" | "power_saver" | "high_performance") {
            return Err(AppError::invalid("power scheme must be balanced, power_saver or high_performance"));
        }
    }
    if let Some(i) = cfg.polling_interval_ms {
        if !(1000..=300_000).contains(&i) {
            return Err(AppError::invalid("polling interval must be 1000..300000 ms"));
        }
    }
    for list in [&cfg.boost_apps, &cfg.protect_apps, &cfg.game_executables, &cfg.whitelist] {
        if list.len() > 500 {
            return Err(AppError::invalid("too many entries"));
        }
        for e in list {
            if e.trim().is_empty() || e.len() > 260 || e.contains(['\\', '/', ':', '\0']) {
                return Err(AppError::invalid(format!("'{e}' must be an executable file name (e.g. game.exe)")));
            }
        }
    }
    Ok(())
}

pub fn upsert_custom(db: &Db, key: Option<&str>, name: &str, cfg: &ProfileConfig) -> AppResult<Profile> {
    validate(name, cfg)?;
    let now = crate::utils::time::now_ms();
    let json = serde_json::to_string(cfg)?;
    let key = match key {
        Some(k) => {
            let p = get(db, k)?;
            // Built-in profiles keep their key but users may tune their settings.
            db.with(|c| {
                c.execute(
                    "UPDATE optimization_profiles SET name=?2, config=?3, updated_at=?4 WHERE key=?1",
                    params![k, if p.builtin { p.name.as_str() } else { name }, json, now],
                )?;
                Ok(())
            })?;
            k.to_string()
        }
        None => {
            let k = format!("custom_{}", uuid::Uuid::new_v4().simple());
            db.with(|c| {
                c.execute(
                    "INSERT INTO optimization_profiles(key,name,builtin,config,created_at,updated_at) VALUES(?1,?2,0,?3,?4,?4)",
                    params![k, name, json, now],
                )?;
                Ok(())
            })?;
            k
        }
    };
    get(db, &key)
}

pub fn delete_custom(db: &Db, key: &str) -> AppResult<()> {
    let p = get(db, key)?;
    if p.builtin {
        return Err(AppError::invalid("built-in profiles cannot be deleted"));
    }
    db.with(|c| {
        c.execute("DELETE FROM optimization_profiles WHERE key=?1", [key])?;
        Ok(())
    })
}

pub fn reset_builtin(db: &Db, key: &str) -> AppResult<()> {
    let (_, _, cfg) = builtins().into_iter().find(|b| b.0 == key).ok_or_else(|| AppError::invalid("not a built-in profile"))?;
    db.with(|c| {
        c.execute(
            "UPDATE optimization_profiles SET config=?2, updated_at=?3 WHERE key=?1",
            params![key, serde_json::to_string(&cfg)?, crate::utils::time::now_ms()],
        )?;
        Ok(())
    })
}

/// Restores custom profiles + built-in configs from a backup.
pub fn replace_custom(db: &Db, profiles: &[Profile]) -> AppResult<()> {
    for p in profiles {
        validate(&p.name, &p.config)?;
    }
    let now = crate::utils::time::now_ms();
    db.tx(|tx| {
        tx.execute("DELETE FROM optimization_profiles WHERE builtin=0", [])?;
        for p in profiles {
            if p.builtin {
                tx.execute("UPDATE optimization_profiles SET config=?2, updated_at=?3 WHERE key=?1", params![p.key, serde_json::to_string(&p.config)?, now])?;
            } else {
                tx.execute(
                    "INSERT INTO optimization_profiles(key,name,builtin,config,created_at,updated_at) VALUES(?1,?2,0,?3,?4,?4)",
                    params![p.key, p.name, serde_json::to_string(&p.config)?, now],
                )?;
            }
        }
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtins_and_custom_profiles() {
        let db = Db::open_in_memory().unwrap();
        ensure_builtins(&db).unwrap();
        ensure_builtins(&db).unwrap();
        let l = list(&db).unwrap();
        assert_eq!(l.iter().filter(|p| p.builtin).count(), 5);
        let dev = get(&db, "developer").unwrap();
        assert!(dev.config.protect_apps.iter().any(|a| a == "mysqld.exe"));
        let c = upsert_custom(&db, None, "My Mode", &ProfileConfig { game_executables: vec!["game.exe".into()], ..Default::default() }).unwrap();
        assert!(!c.builtin);
        assert!(upsert_custom(&db, None, "Bad", &ProfileConfig { boost_apps: vec![r"C:\x\y.exe".into()], ..Default::default() }).is_err());
        assert!(delete_custom(&db, "balanced").is_err());
        delete_custom(&db, &c.key).unwrap();
    }
}
