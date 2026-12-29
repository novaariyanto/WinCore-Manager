use super::{blocking, St};
use crate::backup::{self, TargetKind};
use crate::database::settings::{self, AppSettings};
use crate::error::{AppError, AppResult};
use crate::logging::{self, Activity};
use crate::utils::registry::{Hive, RegKey, RegValue};
use serde::{Deserialize, Serialize};
use windows::Win32::System::Registry::REG_SZ;

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const RUN_VALUE: &str = "WinCore Manager";

#[tauri::command]
pub async fn get_settings(state: St<'_>) -> AppResult<AppSettings> {
    Ok(state.settings.read().clone())
}

fn apply_run_on_startup(enabled: bool) -> AppResult<()> {
    let k = RegKey::open(Hive::CurrentUser, RUN_KEY, true)?;
    if enabled {
        let exe = std::env::current_exe()?;
        k.set(RUN_VALUE, &RegValue::string(REG_SZ, &format!("\"{}\" --minimized", exe.display())))
    } else {
        k.delete_value(RUN_VALUE)
    }
}

pub fn run_on_startup_registered() -> bool {
    RegKey::open(Hive::CurrentUser, RUN_KEY, false).ok().and_then(|k| k.get_string(RUN_VALUE)).is_some()
}

#[tauri::command]
pub async fn save_settings(state: St<'_>, new_settings: AppSettings) -> AppResult<AppSettings> {
    blocking(&state, move |s| {
        new_settings.validate()?;
        let old = s.settings.read().clone();
        if old == new_settings {
            return Ok(old);
        }
        if old.backup_before_changes {
            let _ = backup::record_change(
                &s.db,
                "Settings",
                "update",
                TargetKind::Settings,
                "settings",
                &serde_json::to_value(&old)?,
                &serde_json::to_value(&new_settings)?,
            );
        }
        if old.run_on_startup != new_settings.run_on_startup || new_settings.run_on_startup != run_on_startup_registered() {
            apply_run_on_startup(new_settings.run_on_startup)?;
        }
        let r = settings::save(&s.db, &new_settings);
        logging::record(&s.db, Activity { action: "save_settings", executed_by: "user", module: "settings", ..Default::default() }, &r);
        r?;
        {
            let mut m = s.monitor.lock();
            m.gpu_enabled = new_settings.enable_gpu_monitoring;
            m.net_enabled = new_settings.enable_network_monitoring;
        }
        *s.settings.write() = new_settings.clone();
        s.wake();
        s.emit("wincore://settings", new_settings.clone());
        Ok(new_settings)
    })
    .await
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingsExport {
    pub format: String,
    pub settings: AppSettings,
    pub profiles: Vec<crate::optimizer::profiles::Profile>,
    pub rules: Vec<crate::automation::Rule>,
    pub whitelist: Vec<crate::whitelist::WhitelistEntry>,
}

#[tauri::command]
pub async fn export_settings(state: St<'_>, path: String) -> AppResult<()> {
    blocking(&state, move |s| {
        let ex = SettingsExport {
            format: "wincore-settings/1".into(),
            settings: s.settings.read().clone(),
            profiles: crate::optimizer::profiles::list(&s.db)?,
            rules: crate::automation::list_rules(&s.db)?,
            whitelist: crate::whitelist::list(&s.db)?,
        };
        super::write_user_file(&path, &["json"], &serde_json::to_vec_pretty(&ex)?)
    })
    .await
}

#[tauri::command]
pub async fn import_settings(state: St<'_>, path: String) -> AppResult<AppSettings> {
    blocking(&state, move |s| {
        let data = super::read_user_file(&path, &["json"])?;
        let ex: SettingsExport = serde_json::from_slice(&data)?;
        if ex.format != "wincore-settings/1" {
            return Err(AppError::invalid("unsupported settings file"));
        }
        ex.settings.validate()?;
        // Imported automation rules arrive disabled; the user re-enables them consciously.
        let rules: Vec<crate::automation::Rule> = ex
            .rules
            .into_iter()
            .map(|mut r| {
                r.enabled = false;
                r
            })
            .collect();
        let snap = backup::create_snapshot(&s.db, "Before settings import", "change")?;
        for kind in [TargetKind::Settings, TargetKind::AutomationRules, TargetKind::Profiles] {
            let v = backup::current_value(kind, kind.as_str(), &s.db)?;
            backup::add_item(&s.db, snap, "import", kind, kind.as_str(), &v, None)?;
        }
        let mut new_settings = ex.settings;
        new_settings.automation_enabled = false;
        new_settings.first_run_completed = true;
        settings::save(&s.db, &new_settings)?;
        crate::automation::replace_rules(&s.db, &rules)?;
        crate::optimizer::profiles::replace_custom(&s.db, &ex.profiles)?;
        for w in ex.whitelist {
            let _ = crate::whitelist::add(&s.db, crate::whitelist::WhitelistEntry { id: 0, ..w }, false);
        }
        *s.settings.write() = new_settings.clone();
        s.rebuild_whitelist()?;
        logging::record_raw(
            &s.db,
            Activity { action: "import_settings", target: Some(path.clone()), executed_by: "user", module: "settings", ..Default::default() },
            "success",
            None,
            None,
        );
        Ok(new_settings)
    })
    .await
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppInfo {
    pub version: String,
    pub name: String,
    pub publisher: String,
    pub data_dir: String,
    pub database_path: String,
    pub schema_version: i64,
    pub is_admin: bool,
    pub exe_path: String,
    pub run_on_startup_registered: bool,
    pub kb_version: i64,
    pub update_configured: bool,
    pub webview_version: Option<String>,
    pub uptime_secs: u64,
    pub process_memory: Option<u64>,
}

#[tauri::command]
pub async fn get_app_info(state: St<'_>, app: tauri::AppHandle) -> AppResult<AppInfo> {
    let webview = tauri::webview_version().ok();
    let pkg = app.package_info().clone();
    blocking(&state, move |s| {
        let mem = crate::process_manager::win::query_extra(std::process::id(), false).private_bytes;
        Ok(AppInfo {
            version: pkg.version.to_string(),
            name: pkg.name.clone(),
            publisher: "PT Altech Sistem Indonesia".into(),
            data_dir: crate::utils::app_data_dir().display().to_string(),
            database_path: s.db.path().display().to_string(),
            schema_version: s.db.schema_version()?,
            is_admin: crate::utils::win::is_elevated(),
            exe_path: std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_default(),
            run_on_startup_registered: run_on_startup_registered(),
            kb_version: s.kb.read().version,
            update_configured: false,
            webview_version: webview,
            uptime_secs: s.started_at.elapsed().as_secs(),
            process_memory: mem,
        })
    })
    .await
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateStatus {
    pub configured: bool,
    pub current_version: String,
    pub channel: String,
    pub message: String,
}

/// The update server is intentionally not configured in this build: no endpoint and no signing
/// key exist yet, so nothing is downloaded. See docs/BUILD_WINDOWS.md ("Enabling updates").
#[tauri::command]
pub async fn check_for_updates(state: St<'_>, app: tauri::AppHandle) -> AppResult<UpdateStatus> {
    Ok(UpdateStatus {
        configured: false,
        current_version: app.package_info().version.to_string(),
        channel: state.settings.read().update_channel.clone(),
        message: "Automatic updates are disabled until a signed update endpoint is configured. Download new versions from the official release page.".into(),
    })
}

#[tauri::command]
pub async fn relaunch_as_admin(app: tauri::AppHandle) -> AppResult<()> {
    crate::security::relaunch_as_admin()?;
    app.exit(0);
    Ok(())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Capability {
    pub key: String,
    pub ok: bool,
    pub detail: String,
}

/// First-run: read-only checks of what this Windows installation lets WinCore do.
#[tauri::command]
pub async fn check_capabilities(state: St<'_>) -> AppResult<Vec<Capability>> {
    blocking(&state, |s| {
        let mut out = Vec::new();
        let procs = s.engine.lock().list.clone();
        let accessible = procs.iter().filter(|p| p.accessible).count();
        out.push(Capability {
            key: "process_enumeration".into(),
            ok: !procs.is_empty(),
            detail: format!("{} processes, {} with full details", procs.len(), accessible),
        });
        let svc = crate::service_manager::list();
        out.push(Capability {
            key: "service_control_manager".into(),
            ok: svc.is_ok(),
            detail: svc.map(|l| format!("{} services", l.len())).unwrap_or_else(|e| e.to_string()),
        });
        let tasks = crate::scheduled_tasks::list();
        out.push(Capability {
            key: "task_scheduler".into(),
            ok: tasks.is_ok(),
            detail: tasks.map(|l| format!("{} tasks", l.len())).unwrap_or_else(|e| e.to_string()),
        });
        let st = crate::startup_manager::list(false);
        out.push(Capability {
            key: "startup_registry".into(),
            ok: st.is_ok(),
            detail: st.map(|l| format!("{} entries", l.len())).unwrap_or_else(|e| e.to_string()),
        });
        let av = s.monitor.lock().availability();
        out.push(Capability {
            key: "performance_counters".into(),
            ok: av.disk_counters.is_none(),
            detail: av.disk_counters.unwrap_or_else(|| "PDH disk counters available".into()),
        });
        out.push(Capability { key: "gpu_counters".into(), ok: av.gpu.is_none(), detail: av.gpu.unwrap_or_else(|| "GPU usage available".into()) });
        out.push(Capability {
            key: "temperature".into(),
            ok: av.cpu_temp.is_none(),
            detail: av.cpu_temp.unwrap_or_else(|| "CPU temperature sensor available".into()),
        });
        let admin = crate::utils::win::is_elevated();
        out.push(Capability {
            key: "administrator".into(),
            ok: true,
            detail: if admin {
                "Running as Administrator".into()
            } else {
                "Standard user: changes to services and machine-wide settings will ask for UAC".into()
            },
        });
        Ok(out)
    })
    .await
}

#[tauri::command]
pub async fn complete_first_run(state: St<'_>, language: String, theme: String, apply_balanced: bool) -> AppResult<AppSettings> {
    blocking(&state, move |s| {
        let mut ns = s.settings.read().clone();
        ns.language = language;
        ns.theme = theme;
        ns.first_run_completed = true;
        ns.validate()?;
        // Initial configuration snapshot (read-only capture of current state).
        if crate::database::settings::get_kv(&s.db, "first_run.snapshot")?.is_none() {
            if let Ok((id, n)) = backup::create_full_snapshot(&s.db, "Initial configuration (first run)") {
                let _ = crate::database::settings::set_kv(&s.db, "first_run.snapshot", &id.to_string());
                logging::record_raw(
                    &s.db,
                    Activity {
                        action: "initial_snapshot",
                        executed_by: "system",
                        module: "backup",
                        new_value: Some(format!("{n} items")),
                        ..Default::default()
                    },
                    "success",
                    None,
                    None,
                );
            }
        }
        if apply_balanced {
            ns.default_profile = "balanced".into();
        }
        settings::save(&s.db, &ns)?;
        *s.settings.write() = ns.clone();
        Ok(ns)
    })
    .await
}
