//! System tray icon and menu.

use crate::protection::Actor;
use crate::state::AppState;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager};

pub fn show_main(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
    }
    if let Some(s) = app.try_state::<Arc<AppState>>() {
        s.ui_visible.store(true, Ordering::Relaxed);
        s.wake();
    }
}

pub fn setup(app: &AppHandle) -> tauri::Result<()> {
    let item = |id: &str, label: &str| MenuItem::with_id(app, id, label, true, None::<&str>);
    let sep = || PredefinedMenuItem::separator(app);
    let menu = Menu::with_items(
        app,
        &[
            &item("open", "Open WinCore Manager")?,
            &sep()?,
            &item("quick_scan", "Quick Scan")?,
            &item("smart_optimize", "Smart Optimize")?,
            &sep()?,
            &item("profile:balanced", "Balanced Mode")?,
            &item("profile:developer", "Developer Mode")?,
            &item("profile:gaming", "Gaming Mode")?,
            &item("profile:battery_saver", "Battery Saver Mode")?,
            &item("profile:restore", "Restore previous profile")?,
            &sep()?,
            &item("automation:pause", "Pause Automation")?,
            &item("automation:resume", "Resume Automation")?,
            &sep()?,
            &item("exit", "Exit")?,
        ],
    )?;
    let icon = app.default_window_icon().cloned().ok_or_else(|| tauri::Error::AssetNotFound("icon".into()))?;
    TrayIconBuilder::with_id("main")
        .icon(icon)
        .tooltip("WinCore Manager")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, ev| {
            let id = ev.id().as_ref().to_string();
            let state = app.state::<Arc<AppState>>().inner().clone();
            match id.as_str() {
                "open" => show_main(app),
                "quick_scan" | "smart_optimize" => {
                    show_main(app);
                    let _ = app.emit("wincore://navigate", serde_json::json!({ "page": "optimizer", "action": id }));
                }
                "automation:pause" => {
                    state.automation_paused.store(true, Ordering::Relaxed);
                    state.notify("Automation paused", "Automation rules will not run until resumed.", "info");
                }
                "automation:resume" => {
                    state.automation_paused.store(false, Ordering::Relaxed);
                    state.notify("Automation resumed", "Enabled automation rules are active again.", "info");
                }
                "exit" => {
                    state.stop();
                    app.exit(0);
                }
                other if other.starts_with("profile:") => {
                    let key = other.trim_start_matches("profile:").to_string();
                    std::thread::spawn(move || {
                        let r = if key == "restore" {
                            state.restore_profile(Actor::User).map(|_| "Previous profile restored".to_string())
                        } else {
                            state.apply_profile(&key, Actor::User).map(|s| format!("{} active ({} adjustments)", s.name, s.adjusted_count))
                        };
                        match r {
                            Ok(m) => state.notify("Profile", &m, "success"),
                            Err(e) => state.notify("Profile", &e.to_string(), "error"),
                        }
                    });
                }
                _ => {}
            }
        })
        .on_tray_icon_event(|tray, ev| {
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = ev {
                show_main(tray.app_handle());
            }
        })
        .build(app)?;
    Ok(())
}
