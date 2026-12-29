use super::{blocking, St};
use crate::error::AppResult;
use crate::models::{AppCategory, ProcessInfo, SafetyClass};
use crate::monitoring::{Availability, Metrics, Point};
use parking_lot::Mutex;
use serde::Serialize;
use std::sync::OnceLock;
use std::time::Instant;

#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Counts {
    pub processes: usize,
    pub background: usize,
    pub services_running: usize,
    pub services_stopped: usize,
    pub startup_apps: usize,
    pub startup_enabled: usize,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TopProcess {
    pub pid: u32,
    pub name: String,
    pub cpu: f32,
    pub working_set: u64,
    pub exe_path: Option<String>,
    pub safety: SafetyClass,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Recommendation {
    pub kind: String,
    pub title: String,
    pub detail: String,
    pub severity: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Dashboard {
    pub metrics: Metrics,
    pub availability: Availability,
    pub counts: Counts,
    pub top_cpu: Vec<TopProcess>,
    pub top_ram: Vec<TopProcess>,
    pub recommendations: Vec<Recommendation>,
    pub active_profile: String,
    pub automation_enabled: bool,
    pub automation_paused: bool,
    pub is_admin: bool,
}

/// Service and startup counts are comparatively expensive: cached for 15 s.
type SlowCounts = (usize, usize, usize, usize);

fn slow_counts() -> SlowCounts {
    static C: OnceLock<Mutex<Option<(Instant, SlowCounts)>>> = OnceLock::new();
    let m = C.get_or_init(|| Mutex::new(None));
    if let Some((t, v)) = *m.lock() {
        if t.elapsed().as_secs() < 15 {
            return v;
        }
    }
    let (run, stop) = crate::service_manager::list()
        .map(|l| (l.iter().filter(|s| s.status == "running").count(), l.iter().filter(|s| s.status == "stopped").count()))
        .unwrap_or((0, 0));
    let (total, enabled) = crate::startup_manager::list(false).map(|l| (l.len(), l.iter().filter(|e| e.enabled).count())).unwrap_or((0, 0));
    let v = (run, stop, total, enabled);
    *m.lock() = Some((Instant::now(), v));
    v
}

fn top(list: &[ProcessInfo], by_cpu: bool) -> Vec<TopProcess> {
    let mut v: Vec<&ProcessInfo> = list.iter().filter(|p| p.pid != 0).collect();
    if by_cpu {
        v.sort_by(|a, b| b.cpu.partial_cmp(&a.cpu).unwrap_or(std::cmp::Ordering::Equal));
    } else {
        v.sort_by_key(|p| std::cmp::Reverse(p.working_set));
    }
    v.into_iter()
        .take(5)
        .map(|p| TopProcess {
            pid: p.pid,
            name: p.name.clone(),
            cpu: p.cpu,
            working_set: p.working_set,
            exe_path: p.exe_path.clone(),
            safety: p.classification.safety,
        })
        .collect()
}

fn recommendations(m: &Metrics, procs: &[ProcessInfo], counts: &Counts) -> Vec<Recommendation> {
    let mut r = Vec::new();
    let ram_pct = if m.ram_total > 0 { m.ram_used as f64 / m.ram_total as f64 * 100.0 } else { 0.0 };
    let heavy_bg: Vec<&ProcessInfo> = procs
        .iter()
        .filter(|p| {
            p.classification.safety == SafetyClass::ResourceIntensive && matches!(p.classification.category, AppCategory::Background | AppCategory::Updater)
        })
        .collect();
    if !heavy_bg.is_empty() {
        let ram: u64 = heavy_bg.iter().map(|p| p.working_set).sum();
        r.push(Recommendation {
            kind: "background".into(),
            title: format!("{} resource-intensive background process(es)", heavy_bg.len()),
            detail: format!("Using {:.0} MB RAM in total. Review them in Background Apps or run Smart Optimize.", ram as f64 / 1_048_576.0),
            severity: "warning".into(),
        });
    }
    if ram_pct >= 85.0 {
        r.push(Recommendation {
            kind: "memory".into(),
            title: format!("Memory usage is high ({ram_pct:.0}%)"),
            detail: "Close applications you are not using. WinCore does not force-empty RAM caches.".into(),
            severity: "warning".into(),
        });
    }
    if m.commit_limit > 0 && m.commit_used as f64 / m.commit_limit as f64 > 0.9 {
        r.push(Recommendation {
            kind: "commit".into(),
            title: "Committed memory is close to the limit".into(),
            detail: "Windows may become unstable when the commit limit is reached; close large applications.".into(),
            severity: "critical".into(),
        });
    }
    if counts.startup_enabled > 12 {
        r.push(Recommendation {
            kind: "startup".into(),
            title: format!("{} apps start with Windows", counts.startup_enabled),
            detail: "Disabling unneeded startup apps shortens sign-in time. Changes are reversible.".into(),
            severity: "info".into(),
        });
    }
    if m.battery.present && m.battery.ac_online == Some(false) && m.battery.percent.unwrap_or(100) < 30 {
        r.push(Recommendation {
            kind: "battery".into(),
            title: "Battery is low".into(),
            detail: "Consider Battery Saver Mode.".into(),
            severity: "warning".into(),
        });
    }
    if r.is_empty() {
        r.push(Recommendation {
            kind: "ok".into(),
            title: "No issues detected".into(),
            detail: "Resource usage is within your configured thresholds.".into(),
            severity: "ok".into(),
        });
    }
    r
}

#[tauri::command]
pub async fn get_dashboard(state: St<'_>) -> AppResult<Dashboard> {
    blocking(&state, |s| {
        let procs = s.engine.lock().list.clone();
        let (metrics, availability) = {
            let m = s.monitor.lock();
            (m.latest.clone(), m.availability())
        };
        let (run, stop, total, enabled) = slow_counts();
        let counts = Counts {
            processes: procs.len(),
            background: procs.iter().filter(|p| matches!(p.classification.category, AppCategory::Background | AppCategory::Updater)).count(),
            services_running: run,
            services_stopped: stop,
            startup_apps: total,
            startup_enabled: enabled,
        };
        let recs = recommendations(&metrics, &procs, &counts);
        Ok(Dashboard {
            top_cpu: top(&procs, true),
            top_ram: top(&procs, false),
            recommendations: recs,
            metrics,
            availability,
            counts,
            active_profile: s.active_profile_key(),
            automation_enabled: s.settings.read().automation_enabled,
            automation_paused: s.automation_paused.load(std::sync::atomic::Ordering::Relaxed),
            is_admin: crate::utils::win::is_elevated(),
        })
    })
    .await
}

#[tauri::command]
pub async fn get_metrics(state: St<'_>) -> AppResult<Metrics> {
    Ok(state.monitor.lock().latest.clone())
}

#[tauri::command]
pub async fn get_history(state: St<'_>, range_secs: u64, max_points: Option<usize>) -> AppResult<Vec<Point>> {
    if !(60..=7 * 86_400).contains(&range_secs) {
        return Err(crate::error::AppError::invalid("range must be 60 s .. 7 days"));
    }
    blocking(&state, move |s| s.monitor.lock().history(&s.db, range_secs, max_points.unwrap_or(300))).await
}

#[tauri::command]
pub async fn get_system_info(state: St<'_>) -> AppResult<crate::system_info::SystemInfo> {
    blocking(&state, |_| Ok(crate::system_info::collect())).await
}

#[tauri::command]
pub async fn export_system_info(state: St<'_>, path: String, format: String) -> AppResult<()> {
    blocking(&state, move |_| {
        let info = crate::system_info::collect();
        let data = match format.as_str() {
            "json" => serde_json::to_vec_pretty(&info)?,
            "txt" => crate::system_info::to_text(&info).into_bytes(),
            "csv" => {
                let v = serde_json::to_value(&info)?;
                let mut out = String::from("field,value\r\n");
                if let Some(o) = v.as_object() {
                    for (k, val) in o {
                        let s = match val {
                            serde_json::Value::String(s) => s.clone(),
                            serde_json::Value::Null => "Unavailable".into(),
                            other => other.to_string(),
                        };
                        out.push_str(&format!("{},{}\r\n", super::csv_escape(k), super::csv_escape(&s)));
                    }
                }
                out.into_bytes()
            }
            _ => return Err(crate::error::AppError::invalid("format must be json, txt or csv")),
        };
        super::write_user_file(&path, &["json", "txt", "csv"], &data)
    })
    .await
}

#[tauri::command]
pub async fn set_ui_state(state: St<'_>, visible: bool, page: String) -> AppResult<()> {
    if page.len() > 40 {
        return Err(crate::error::AppError::invalid("page"));
    }
    let was = state.ui_visible.swap(visible, std::sync::atomic::Ordering::Relaxed);
    *state.ui_page.write() = page;
    if visible && !was {
        state.wake();
    }
    Ok(())
}
