//! WinCore Manager backend.

pub mod automation;
pub mod backup;
pub mod commands;
pub mod database;
pub mod error;
pub mod ipc;
pub mod logging;
pub mod models;
pub mod monitoring;
pub mod optimizer;
pub mod process_classifier;
pub mod process_manager;
pub mod protection;
pub mod scheduled_tasks;
pub mod security;
pub mod service_manager;
pub mod startup_manager;
pub mod storage;
pub mod state;
pub mod system_info;
pub mod tray;
pub mod utils;
pub mod whitelist;

use state::AppState;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use tauri::{Manager, WindowEvent};

/// Entry point for the elevated helper mode. Returns Some(exit code) if this process was
/// started as the helper.
pub fn try_helper(args: &[String]) -> Option<i32> {
    match args.get(1).map(|a| a.as_str()) {
        Some(security::HELPER_FLAG) => Some(security::helper_main(args)),
        Some("--pending-changes") => Some(cli_pending_changes()),
        Some("--restore-pending") => Some(cli_restore_pending(args)),
        _ => None,
    }
}

fn cli_db_path(args: &[String]) -> std::path::PathBuf {
    // `--db <path>` is accepted only if it points at a WinCore database file.
    if let Some(i) = args.iter().position(|a| a == "--db") {
        if let Some(p) = args.get(i + 1).map(std::path::PathBuf::from) {
            let name_ok = p.file_name().map(|n| n == "wincore.db").unwrap_or(false);
            let dir_ok = p.parent().and_then(|d| d.file_name()).map(|n| n == "WinCoreManager").unwrap_or(false);
            if name_ok && dir_ok && p.is_absolute() {
                return p;
            }
        }
    }
    utils::app_data_dir().join("wincore.db")
}

/// Used by the uninstaller: exit code = number of WinCore system changes not yet restored.
fn cli_pending_changes() -> i32 {
    let path = utils::app_data_dir().join("wincore.db");
    if !path.exists() {
        return 0;
    }
    database::Db::open(&path).and_then(|db| backup::pending_system_changes(&db)).map(|n| n.clamp(0, 250) as i32).unwrap_or(0)
}

/// Used by the uninstaller ("restore changes before removing"). Restores every pending change
/// recorded by WinCore with conflict detection (conflicting items are left untouched).
fn cli_restore_pending(args: &[String]) -> i32 {
    let db_path = cli_db_path(args);
    let quiet = args.iter().any(|a| a == "--quiet");
    if !utils::win::is_elevated() && !args.iter().any(|a| a == "--no-elevate") {
        // One UAC prompt for the whole restore; fall back to a non-elevated run if declined.
        if let Some(code) =
            security::run_self_elevated_wait(&format!("--restore-pending --db \"{}\"{}", db_path.display(), if quiet { " --quiet" } else { "" }))
        {
            return code;
        }
    }
    if !db_path.exists() {
        return 0;
    }
    let result = database::Db::open(&db_path).and_then(|db| {
        let ids = backup::pending_system_item_ids(&db)?;
        let outcomes = backup::restore_many(&db, &ids, false)?;
        for o in &outcomes {
            logging::record_raw(
                &db,
                logging::Activity {
                    action: "uninstall_restore",
                    target: Some(o.target.clone()),
                    executed_by: "uninstaller",
                    module: "backup",
                    ..Default::default()
                },
                if o.success { "success" } else { "failed" },
                o.code.clone(),
                if o.success { None } else { Some(o.message.clone()) },
            );
        }
        Ok(outcomes)
    });
    match result {
        Ok(outcomes) => {
            let failed: Vec<_> = outcomes.iter().filter(|o| !o.success).collect();
            if !quiet {
                let mut msg = format!("Restored {} of {} changes made by WinCore Manager.", outcomes.len() - failed.len(), outcomes.len());
                if !failed.is_empty() {
                    msg.push_str("\n\nNot restored (changed by something else, missing or denied):\n");
                    for f in failed.iter().take(15) {
                        msg.push_str(&format!("- {}: {}\n", f.target, f.message));
                    }
                }
                show_info(&msg);
            }
            failed.len().min(250) as i32
        }
        Err(e) => {
            if !quiet {
                show_fatal(&format!("Restoring changes failed:\n{e}"));
            }
            251
        }
    }
}

pub fn run() {
    security::wait_for_parent_exit(&std::env::args().collect::<Vec<_>>());
    let data_dir = utils::app_data_dir();
    let _guard = logging::init_tracing(&data_dir);
    tracing::info!(version = env!("CARGO_PKG_VERSION"), admin = utils::win::is_elevated(), "WinCore Manager starting");

    let db = match database::Db::open(&data_dir.join("wincore.db")) {
        Ok(db) => db,
        Err(e) => {
            tracing::error!("database open failed: {e}");
            show_fatal(&format!("WinCore Manager could not open its database:\n{e}"));
            return;
        }
    };
    let state = match AppState::new(db) {
        Ok(s) => s,
        Err(e) => {
            tracing::error!("state init failed: {e}");
            show_fatal(&format!("WinCore Manager failed to start:\n{e}"));
            return;
        }
    };
    let start_minimized = std::env::args().any(|a| a == "--minimized") || state.settings.read().start_minimized;
    state.ui_visible.store(!start_minimized, Ordering::Relaxed);
    state.start_worker();

    let st = Arc::clone(&state);
    let result = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| tray::show_main(app)))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_notification::init())
        .manage(Arc::clone(&state))
        .setup(move |app| {
            let _ = st.app.set(app.handle().clone());
            tray::setup(app.handle())?;
            if let Some(w) = app.get_webview_window("main") {
                if !start_minimized {
                    let _ = w.show();
                }
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            let state = window.state::<Arc<AppState>>();
            match event {
                WindowEvent::CloseRequested { api, .. } => {
                    if state.settings.read().close_to_tray {
                        api.prevent_close();
                        let _ = window.hide();
                        state.ui_visible.store(false, Ordering::Relaxed);
                    } else {
                        state.stop();
                        window.app_handle().exit(0);
                    }
                }
                WindowEvent::Resized(_) => {
                    if window.is_minimized().unwrap_or(false) {
                        state.ui_visible.store(false, Ordering::Relaxed);
                        if state.settings.read().minimize_to_tray {
                            let _ = window.hide();
                        }
                    }
                }
                WindowEvent::Focused(true) if !state.ui_visible.swap(true, Ordering::Relaxed) => {
                    state.wake();
                }
                _ => {}
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::dashboard::get_dashboard,
            commands::dashboard::get_metrics,
            commands::dashboard::get_history,
            commands::dashboard::get_system_info,
            commands::dashboard::export_system_info,
            commands::dashboard::set_ui_state,
            commands::processes::get_processes,
            commands::processes::refresh_processes,
            commands::processes::get_process_icon,
            commands::processes::get_process_details,
            commands::processes::end_process,
            commands::processes::end_process_elevated,
            commands::processes::end_process_tree,
            commands::processes::restart_process,
            commands::processes::suspend_process,
            commands::processes::resume_process,
            commands::processes::set_process_priority,
            commands::processes::set_process_affinity,
            commands::processes::open_file_location,
            commands::processes::verify_signature,
            commands::processes::get_background_apps,
            commands::processes::close_background_apps,
            commands::processes::export_processes_csv,
            commands::processes::get_protection_info,
            commands::services::list_services,
            commands::services::preview_service_change,
            commands::services::service_action,
            commands::services::set_service_start_type,
            commands::services::restore_service,
            commands::startup::list_startup,
            commands::startup::set_startup_enabled,
            commands::startup::restore_startup,
            commands::startup::export_startup_csv,
            commands::tasks::list_tasks,
            commands::tasks::get_task,
            commands::tasks::set_task_enabled,
            commands::tasks::run_task,
            commands::tasks::restore_task,
            commands::optimizer::optimizer_scan,
            commands::optimizer::optimizer_execute,
            commands::optimizer::optimizer_history,
            commands::optimizer::list_profiles,
            commands::optimizer::get_active_profile,
            commands::optimizer::apply_profile,
            commands::optimizer::restore_profile,
            commands::optimizer::save_profile,
            commands::optimizer::delete_profile,
            commands::optimizer::reset_profile,
            commands::optimizer::list_rules,
            commands::optimizer::save_rule,
            commands::optimizer::delete_rule,
            commands::optimizer::automation_history,
            commands::optimizer::automation_examples,
            commands::optimizer::set_automation_paused,
            commands::optimizer::list_whitelist,
            commands::optimizer::add_whitelist,
            commands::optimizer::remove_whitelist,
            commands::backup::list_snapshots,
            commands::backup::list_backup_items,
            commands::backup::create_snapshot,
            commands::backup::restore_backup_item,
            commands::backup::restore_snapshot,
            commands::backup::export_backup,
            commands::backup::import_backup,
            commands::backup::pending_system_changes,
            commands::backup::create_restore_point,
            commands::data::query_logs,
            commands::data::clear_logs,
            commands::data::export_logs,
            commands::data::clear_performance_history,
            commands::data::knowledge_base_status,
            commands::data::import_knowledge_base,
            commands::storage::storage_overview,
            commands::storage::storage_drives,
            commands::storage::storage_drive_history,
            commands::storage::storage_start_scan,
            commands::storage::storage_jobs,
            commands::storage::storage_job_status,
            commands::storage::storage_job_control,
            commands::storage::storage_tree,
            commands::storage::storage_files,
            commands::storage::storage_duplicates,
            commands::storage::storage_empty_folders,
            commands::storage::storage_cleaner_result,
            commands::storage::storage_cleaner_items,
            commands::storage::storage_cleaner_rules,
            commands::storage::storage_clean,
            commands::storage::storage_file_action,
            commands::storage::storage_reveal,
            commands::storage::storage_quarantine_list,
            commands::storage::storage_quarantine_summary,
            commands::storage::storage_quarantine_restore,
            commands::storage::storage_quarantine_delete,
            commands::storage::storage_exclusions,
            commands::storage::storage_add_exclusion,
            commands::storage::storage_remove_exclusion,
            commands::storage::storage_health,
            commands::storage::storage_health_history,
            commands::storage::storage_optimize_overview,
            commands::storage::storage_optimize_start,
            commands::storage::storage_optimize_status,
            commands::storage::storage_optimize_cancel,
            commands::storage::storage_optimize_history,
            commands::storage::storage_schedules,
            commands::storage::storage_save_schedule,
            commands::storage::storage_delete_schedule,
            commands::storage::storage_run_schedule,
            commands::storage::storage_history,
            commands::storage::storage_history_items,
            commands::storage::storage_history_clear,
            commands::storage::storage_history_export,
            commands::storage::storage_get_settings,
            commands::storage::storage_save_settings,
            commands::storage::storage_reset_settings,
            commands::storage::storage_export_config,
            commands::storage::storage_import_config,
            commands::settings::get_settings,
            commands::settings::save_settings,
            commands::settings::export_settings,
            commands::settings::import_settings,
            commands::settings::get_app_info,
            commands::settings::check_for_updates,
            commands::settings::relaunch_as_admin,
            commands::settings::check_capabilities,
            commands::settings::complete_first_run,
        ])
        .build(tauri::generate_context!());

    match result {
        Ok(app) => app.run(move |_app, ev| {
            if let tauri::RunEvent::ExitRequested { .. } | tauri::RunEvent::Exit = ev {
                state.stop();
            }
        }),
        Err(e) => {
            tracing::error!("tauri failed: {e}");
            show_fatal(&format!("WinCore Manager failed to start the user interface.\n\nMicrosoft Edge WebView2 Runtime may be missing.\n\n{e}"));
        }
    }
}

fn show_info(msg: &str) {
    use windows::core::PCWSTR;
    use windows::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONINFORMATION, MB_OK};
    let m = utils::win::to_wide(msg);
    let t = utils::win::to_wide("WinCore Manager");
    unsafe {
        MessageBoxW(None, PCWSTR(m.as_ptr()), PCWSTR(t.as_ptr()), MB_OK | MB_ICONINFORMATION);
    }
}

fn show_fatal(msg: &str) {
    use windows::core::PCWSTR;
    use windows::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR, MB_OK};
    let m = utils::win::to_wide(msg);
    let t = utils::win::to_wide("WinCore Manager");
    unsafe {
        MessageBoxW(None, PCWSTR(m.as_ptr()), PCWSTR(t.as_ptr()), MB_OK | MB_ICONERROR);
    }
}
