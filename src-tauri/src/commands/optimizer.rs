use super::{blocking, St};
use crate::automation::{self, Rule};
use crate::backup::{self, TargetKind};
use crate::error::{AppError, AppResult};
use crate::logging::{self, Activity, Risk};
use crate::optimizer::{self, profiles, Plan, RunRequest, RunResult};
use crate::protection::Actor;
use crate::state::ProfileSession;
use crate::whitelist::{self, WhitelistEntry};

#[tauri::command]
pub async fn optimizer_scan(state: St<'_>) -> AppResult<Plan> {
    blocking(&state, |s| optimizer::scan(&s)).await
}

#[tauri::command]
pub async fn optimizer_execute(state: St<'_>, request: RunRequest) -> AppResult<RunResult> {
    blocking(&state, move |s| {
        let r = optimizer::execute(&s, request);
        logging::record(
            &s.db,
            Activity {
                action: "smart_optimize",
                executed_by: "user",
                module: "optimizer",
                new_value: r.as_ref().ok().map(|x| {
                    format!(
                        "closed {}, startup {}, services {}, tasks {}, failed {}",
                        x.processes_closed, x.startup_changed, x.services_changed, x.tasks_changed, x.failed
                    )
                }),
                risk: Some(Risk::Medium),
                ..Default::default()
            },
            &r,
        );
        r
    })
    .await
}

#[tauri::command]
pub async fn optimizer_history(state: St<'_>, limit: Option<u32>) -> AppResult<Vec<optimizer::HistoryRow>> {
    blocking(&state, move |s| optimizer::history(&s, limit.unwrap_or(50))).await
}

#[tauri::command]
pub async fn list_profiles(state: St<'_>) -> AppResult<Vec<profiles::Profile>> {
    blocking(&state, |s| profiles::list(&s.db)).await
}

#[tauri::command]
pub async fn get_active_profile(state: St<'_>) -> AppResult<Option<ProfileSession>> {
    Ok(state.session.lock().clone())
}

#[tauri::command]
pub async fn apply_profile(state: St<'_>, key: String) -> AppResult<ProfileSession> {
    blocking(&state, move |s| s.apply_profile(&key, Actor::User)).await
}

#[tauri::command]
pub async fn restore_profile(state: St<'_>) -> AppResult<()> {
    blocking(&state, |s| s.restore_profile(Actor::User)).await
}

fn backup_profiles(s: &crate::state::AppState, op: &str) -> AppResult<()> {
    if s.settings.read().backup_before_changes {
        let prev = serde_json::to_value(profiles::list(&s.db)?)?;
        let sid = backup::create_snapshot(&s.db, "Optimization profiles", "change")?;
        backup::add_item(&s.db, sid, op, TargetKind::Profiles, "profiles", &prev, None)?;
    }
    Ok(())
}

#[tauri::command]
pub async fn save_profile(state: St<'_>, key: Option<String>, name: String, config: profiles::ProfileConfig) -> AppResult<profiles::Profile> {
    blocking(&state, move |s| {
        backup_profiles(&s, "save")?;
        let r = profiles::upsert_custom(&s.db, key.as_deref(), &name, &config);
        logging::record(
            &s.db,
            Activity { action: "save_profile", target: Some(name.clone()), executed_by: "user", module: "profiles", ..Default::default() },
            &r,
        );
        let _ = s.rebuild_whitelist();
        r
    })
    .await
}

#[tauri::command]
pub async fn delete_profile(state: St<'_>, key: String) -> AppResult<()> {
    blocking(&state, move |s| {
        if s.session.lock().as_ref().map(|x| x.key == key).unwrap_or(false) {
            return Err(AppError::Conflict("restore the profile before deleting it".into()));
        }
        backup_profiles(&s, "delete")?;
        let r = profiles::delete_custom(&s.db, &key);
        logging::record(
            &s.db,
            Activity { action: "delete_profile", target: Some(key.clone()), executed_by: "user", module: "profiles", ..Default::default() },
            &r,
        );
        r
    })
    .await
}

#[tauri::command]
pub async fn reset_profile(state: St<'_>, key: String) -> AppResult<()> {
    blocking(&state, move |s| {
        backup_profiles(&s, "reset")?;
        profiles::reset_builtin(&s.db, &key)
    })
    .await
}

// ---- automation ----

#[tauri::command]
pub async fn list_rules(state: St<'_>) -> AppResult<Vec<Rule>> {
    blocking(&state, |s| automation::list_rules(&s.db)).await
}

fn backup_rules(s: &crate::state::AppState) -> AppResult<()> {
    if s.settings.read().backup_before_changes {
        let prev = serde_json::to_value(automation::list_rules(&s.db)?)?;
        let sid = backup::create_snapshot(&s.db, "Automation rules", "change")?;
        backup::add_item(&s.db, sid, "update", TargetKind::AutomationRules, "automation_rules", &prev, None)?;
    }
    Ok(())
}

#[tauri::command]
pub async fn save_rule(state: St<'_>, rule: Rule) -> AppResult<Rule> {
    blocking(&state, move |s| {
        backup_rules(&s)?;
        let r = automation::save_rule(&s.db, &rule);
        logging::record(
            &s.db,
            Activity {
                action: "save_rule",
                target: Some(rule.name.clone()),
                executed_by: "user",
                module: "automation",
                new_value: Some(format!("{:?} -> {:?}, enabled={}", rule.condition, rule.action, rule.enabled)),
                risk: Some(rule.compute_risk()),
                ..Default::default()
            },
            &r,
        );
        r
    })
    .await
}

#[tauri::command]
pub async fn delete_rule(state: St<'_>, id: i64) -> AppResult<()> {
    blocking(&state, move |s| {
        backup_rules(&s)?;
        let r = automation::delete_rule(&s.db, id);
        logging::record(
            &s.db,
            Activity { action: "delete_rule", target: Some(id.to_string()), executed_by: "user", module: "automation", ..Default::default() },
            &r,
        );
        r
    })
    .await
}

#[tauri::command]
pub async fn automation_history(state: St<'_>, limit: Option<u32>) -> AppResult<Vec<automation::HistoryEntry>> {
    blocking(&state, move |s| automation::history(&s.db, limit.unwrap_or(200))).await
}

#[tauri::command]
pub async fn automation_examples() -> AppResult<Vec<Rule>> {
    Ok(automation::examples())
}

#[tauri::command]
pub async fn set_automation_paused(state: St<'_>, paused: bool) -> AppResult<()> {
    state.automation_paused.store(paused, std::sync::atomic::Ordering::Relaxed);
    state.emit("wincore://automation-state", serde_json::json!({ "paused": paused }));
    logging::record_raw(
        &state.db,
        Activity { action: if paused { "pause_automation" } else { "resume_automation" }, executed_by: "user", module: "automation", ..Default::default() },
        "success",
        None,
        None,
    );
    Ok(())
}

// ---- whitelist ----

#[tauri::command]
pub async fn list_whitelist(state: St<'_>) -> AppResult<Vec<WhitelistEntry>> {
    blocking(&state, |s| whitelist::list(&s.db)).await
}

#[tauri::command]
pub async fn add_whitelist(state: St<'_>, entry: WhitelistEntry, with_hash: bool) -> AppResult<WhitelistEntry> {
    blocking(&state, move |s| {
        let r = whitelist::add(&s.db, entry, with_hash);
        logging::record(
            &s.db,
            Activity {
                action: "whitelist_add",
                target: r.as_ref().ok().and_then(|e| e.exe_path.clone().or(e.exe_name.clone()).or(e.publisher.clone())),
                executed_by: "user",
                module: "whitelist",
                ..Default::default()
            },
            &r,
        );
        s.rebuild_whitelist()?;
        r
    })
    .await
}

#[tauri::command]
pub async fn remove_whitelist(state: St<'_>, id: i64) -> AppResult<()> {
    blocking(&state, move |s| {
        let r = whitelist::remove(&s.db, id);
        logging::record(
            &s.db,
            Activity { action: "whitelist_remove", target: Some(id.to_string()), executed_by: "user", module: "whitelist", ..Default::default() },
            &r,
        );
        s.rebuild_whitelist()?;
        r
    })
    .await
}
