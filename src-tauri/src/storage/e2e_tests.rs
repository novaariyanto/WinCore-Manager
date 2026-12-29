//! End-to-end security tests of the storage pipeline: real scans and real file actions,
//! run only inside freshly created temporary folders (never on user data). Each test drives
//! the same functions the Tauri commands call (start_scan → execute_file_action).

use super::*;
use crate::database::Db;
use crate::error::AppError;
use crate::state::AppState;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Scratch folder under the crate's build directory (not under AppData, whose contents
/// are classified as application data and therefore protected from removal).
fn tmp() -> tempfile::TempDir {
    let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("target").join("e2e-scratch");
    std::fs::create_dir_all(&base).unwrap();
    tempfile::tempdir_in(base).unwrap()
}

fn app_with(tmp: &Path) -> Arc<AppState> {
    let app = AppState::new(Db::open_in_memory().unwrap()).unwrap();
    // Keep quarantine inside the test folder so nothing is written to the real profile.
    let q = tmp.join("quarantine");
    std::fs::create_dir_all(&q).unwrap();
    let s = StorageSettings { quarantine_location: q.to_string_lossy().to_string(), ..Default::default() };
    save_settings(&app.db, &s).unwrap();
    app
}

fn wait(app: &Arc<AppState>, id: &str) -> Arc<Job> {
    let j = app.storage.get(id).unwrap();
    let t0 = Instant::now();
    while !j.is_finished() {
        assert!(t0.elapsed() < Duration::from_secs(60), "scan did not finish");
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(j.state.load(std::sync::atomic::Ordering::Relaxed), ST_COMPLETED, "scan failed: {:?}", j.status());
    j
}

fn scan(app: &Arc<AppState>, kind: JobKind, root: &Path, min_size: u64) -> Arc<Job> {
    let st = start_scan(
        app,
        ScanRequest {
            kind,
            scan_type: "custom".into(),
            roots: vec![root.to_string_lossy().to_string()],
            consent_drives: vec![],
            min_size: Some(min_size),
            older_than_days: Some(1),
            time_basis: None,
            with_allocated: false,
            categories: vec![],
            limit: None,
        },
        "manual",
    )
    .unwrap();
    wait(app, &st.id)
}

fn files(j: &Job) -> Vec<finders::FileEntry> {
    match j.result.read().as_ref() {
        Some(JobResult::Files(f)) => f.as_ref().clone(),
        _ => panic!("no file result"),
    }
}

fn id_of(fs: &[finders::FileEntry], p: &Path) -> u32 {
    let name = p.file_name().unwrap().to_string_lossy().to_string();
    fs.iter().find(|f| f.name == name).unwrap_or_else(|| panic!("{name} not in scan result")).id
}

fn act(app: &Arc<AppState>, job: &Job, ids: Vec<u32>, action: cleaner::ActionMode) -> AppResult<cleaner::CleanReport> {
    cleaner::execute_file_action(app, &cleaner::FileActionRequest { job_id: job.id.clone(), item_ids: ids, action, ack_high_risk: true, confirm_permanent: true })
}

fn blob(p: &Path, n: usize, seed: u8) -> PathBuf {
    std::fs::write(p, vec![seed; n]).unwrap();
    // Back-date so the Old Files scan (minimum 1 day) lists it.
    let f = std::fs::OpenOptions::new().write(true).open(p).unwrap();
    f.set_modified(std::time::SystemTime::now() - Duration::from_secs(3 * 86_400)).unwrap();
    p.to_path_buf()
}

#[test]
fn permanent_delete_requires_explicit_confirmation() {
    let dir = tmp();
    let app = app_with(dir.path());
    let data = dir.path().join("data");
    std::fs::create_dir(&data).unwrap();
    let f = blob(&data.join("big.bin"), 4096, 1);
    let j = scan(&app, JobKind::Old, &data, 0);
    let id = id_of(&files(&j), &f);
    let r = cleaner::execute_file_action(&app, &cleaner::FileActionRequest { job_id: j.id.clone(), item_ids: vec![id], action: cleaner::ActionMode::Delete, ack_high_risk: true, confirm_permanent: false });
    assert!(matches!(r, Err(AppError::ConfirmationRequired(_))));
    assert!(f.exists());
    let r = act(&app, &j, vec![id], cleaner::ActionMode::Delete).unwrap();
    assert_eq!(r.record.files_cleaned, 1, "{:?}", r.items);
    assert!(!f.exists());
    // Recorded in the cleaning history.
    let h = history::query(&app.db, &history::HistoryQuery::default()).unwrap();
    assert_eq!(h.len(), 1);
    assert_eq!(h[0].files_cleaned, 1);
}

#[test]
fn file_changed_after_scan_is_skipped() {
    let dir = tmp();
    let app = app_with(dir.path());
    let data = dir.path().join("data");
    std::fs::create_dir(&data).unwrap();
    let f = blob(&data.join("doc.bin"), 4096, 2);
    let j = scan(&app, JobKind::Old, &data, 0);
    let id = id_of(&files(&j), &f);
    // The user edits the file between scan and delete (race).
    std::thread::sleep(Duration::from_millis(30));
    std::fs::write(&f, vec![9u8; 8192]).unwrap();
    let r = act(&app, &j, vec![id], cleaner::ActionMode::Delete).unwrap();
    assert_eq!(r.record.files_cleaned, 0);
    assert_eq!(r.items.len(), 1, "the refusal is reported");
    assert_eq!(std::fs::read(&f).unwrap().len(), 8192, "modified file must survive");
}

#[test]
fn file_replaced_by_junction_target_is_not_followed() {
    let dir = tmp();
    let app = app_with(dir.path());
    let data = dir.path().join("data");
    let sub = data.join("sub");
    std::fs::create_dir_all(&sub).unwrap();
    let f = blob(&sub.join("victim.bin"), 4096, 3);
    let j = scan(&app, JobKind::Old, &data, 0);
    let id = id_of(&files(&j), &f);
    // Attacker swaps the folder for a junction pointing at a different folder that holds a
    // file of the same name and size ("protected" data outside the scanned scope).
    let outside = dir.path().join("outside");
    std::fs::create_dir(&outside).unwrap();
    let keep = blob(&outside.join("victim.bin"), 4096, 3);
    std::fs::rename(&sub, data.join("sub_moved")).unwrap();
    let ok = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J", &sub.to_string_lossy(), &outside.to_string_lossy()])
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false);
    if !ok {
        eprintln!("mklink /J unavailable; skipping");
        return;
    }
    let r = act(&app, &j, vec![id], cleaner::ActionMode::Delete).unwrap();
    assert_eq!(r.record.files_cleaned, 0);
    assert_eq!(r.items.len(), 1, "the refusal is reported");
    assert!(keep.exists(), "file reached through a junction must never be deleted");
    assert!(data.join("sub_moved").join("victim.bin").exists());
}

#[test]
fn quarantine_and_restore_roundtrip_through_pipeline() {
    let dir = tmp();
    let app = app_with(dir.path());
    let data = dir.path().join("data");
    std::fs::create_dir(&data).unwrap();
    let f = blob(&data.join("photo.jpg"), 10_000, 4);
    let j = scan(&app, JobKind::Old, &data, 0);
    let r = act(&app, &j, vec![id_of(&files(&j), &f)], cleaner::ActionMode::Quarantine).unwrap();
    assert_eq!(r.record.files_cleaned, 1, "{:?}", r.items);
    assert!(!f.exists());
    let items = quarantine::list(&app.db, &quarantine::QQuery { search: None, status: None, category: None }).unwrap();
    assert_eq!(items.len(), 1);
    let settings = load_settings(&app.db).unwrap();
    let safety = safety::SafetyCtx::load(&app.db, &settings).unwrap();
    quarantine::restore(&app.db, &settings, &safety, items[0].id, quarantine::RestoreMode::Original, None).unwrap();
    assert_eq!(std::fs::read(&f).unwrap(), vec![4u8; 10_000]);
}

#[test]
fn duplicates_always_keep_one_copy() {
    let dir = tmp();
    let app = app_with(dir.path());
    let data = dir.path().join("data");
    std::fs::create_dir(&data).unwrap();
    let a = blob(&data.join("a.bin"), 50_000, 5);
    let b = blob(&data.join("b.bin"), 50_000, 5);
    let _c = blob(&data.join("c.bin"), 50_000, 6); // same size, different content
    let j = scan(&app, JobKind::Duplicates, &data, 1);
    let groups = match j.result.read().as_ref() {
        Some(JobResult::Duplicates(g)) => g.as_ref().clone(),
        _ => panic!(),
    };
    assert_eq!(groups.len(), 1, "only a and b are duplicates");
    let all: Vec<u32> = groups[0].files.iter().map(|f| f.id).collect();
    // Selecting every copy must be refused for the whole group.
    let r = act(&app, &j, all, cleaner::ActionMode::Delete).unwrap();
    assert_eq!(r.record.files_cleaned, 0);
    assert!(a.exists() && b.exists());
    // Selecting one copy works, and the other copy is re-verified first.
    let one = groups[0].files.iter().find(|f| f.path.to_lowercase().ends_with("b.bin")).unwrap().id;
    let r = act(&app, &j, vec![one], cleaner::ActionMode::Delete).unwrap();
    assert_eq!(r.record.files_cleaned, 1, "{:?}", r.items);
    assert!(a.exists() && !b.exists());
}

#[test]
fn duplicate_keeper_changed_blocks_deletion() {
    let dir = tmp();
    let app = app_with(dir.path());
    let data = dir.path().join("data");
    std::fs::create_dir(&data).unwrap();
    let a = blob(&data.join("a.bin"), 50_000, 7);
    let b = blob(&data.join("b.bin"), 50_000, 7);
    let j = scan(&app, JobKind::Duplicates, &data, 1);
    let groups = match j.result.read().as_ref() {
        Some(JobResult::Duplicates(g)) => g.as_ref().clone(),
        _ => panic!(),
    };
    let del = groups[0].files.iter().find(|f| f.path.to_lowercase().ends_with("b.bin")).unwrap().id;
    // The copy that would be kept is modified after the scan: deleting b would lose data.
    std::fs::write(&a, vec![8u8; 50_000]).unwrap();
    let r = act(&app, &j, vec![del], cleaner::ActionMode::Delete).unwrap();
    assert_eq!(r.record.files_cleaned, 0, "{:?}", r.items);
    assert!(b.exists());
}

#[test]
fn empty_folder_that_got_a_file_is_kept() {
    let dir = tmp();
    let app = app_with(dir.path());
    let data = dir.path().join("data");
    std::fs::create_dir_all(data.join("e1")).unwrap();
    std::fs::create_dir_all(data.join("e2").join("nested")).unwrap();
    let j = scan(&app, JobKind::Empty, &data, 1);
    let rows = match j.result.read().as_ref() {
        Some(JobResult::Empty(e)) => e.as_ref().clone(),
        _ => panic!(),
    };
    assert!(rows.len() >= 2, "{rows:?}");
    std::fs::write(data.join("e2").join("nested").join("new.txt"), b"x").unwrap();
    let ids = rows.iter().map(|r| r.id).collect();
    act(&app, &j, ids, cleaner::ActionMode::Delete).unwrap();
    assert!(!data.join("e1").exists());
    assert!(data.join("e2").join("nested").join("new.txt").exists(), "folder with new content must survive");
}

#[test]
fn scan_roots_are_validated() {
    let dir = tmp();
    let app = app_with(dir.path());
    for bad in [r"\\server\share", r"C:\x\..\Windows", "relative\\path", r"\\?\GLOBALROOT\Device\X", r"C:\does\not\exist\anywhere"] {
        let r = start_scan(
            &app,
            ScanRequest {
                kind: JobKind::Large,
                scan_type: "custom".into(),
                roots: vec![bad.into()],
                consent_drives: vec![],
                min_size: Some(1),
                older_than_days: None,
                time_basis: None,
                with_allocated: false,
                categories: vec![],
                limit: None,
            },
            "manual",
        );
        assert!(r.is_err(), "{bad} must be refused");
    }
}

#[test]
fn protected_system_files_are_never_actionable() {
    // Classification only: no deletion is attempted against real system files.
    let s = StorageSettings::default();
    let c = safety::SafetyCtx::load(&Db::open_in_memory().unwrap(), &s).unwrap();
    let sysroot = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
    let sd = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into());
    for p in [
        format!(r"{sysroot}\System32\kernel32.dll"),
        format!(r"{sysroot}\WinSxS\x.dll"),
        format!(r"{sysroot}\Installer\x.msi"),
        format!(r"{sd}\pagefile.sys"),
        format!(r"{sd}\hiberfil.sys"),
        format!(r"{sd}\System Volume Information\x"),
        format!(r"{sd}\Recovery\x"),
        format!(r"{sysroot}\System32\config\SYSTEM"),
        format!(r"{sd}\"),
        format!(r"{sysroot}"),
    ] {
        assert_eq!(c.classify(&p).level, safety::Level::Protected, "{p}");
    }
}

/// Read-only benchmark on real data (no file is modified). Run explicitly:
/// `cargo test --release --lib storage::e2e_tests::bench_real_scans -- --ignored --nocapture`
/// Optional env: WINCORE_BENCH_ROOT (default %USERPROFILE%).
#[test]
#[ignore]
fn bench_real_scans() {
    use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
    use windows::Win32::System::Threading::GetCurrentProcess;
    let peak = || {
        let mut c = PROCESS_MEMORY_COUNTERS::default();
        unsafe { GetProcessMemoryInfo(GetCurrentProcess(), &mut c, std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32).ok() };
        (c.PeakWorkingSetSize as f64 / 1048576.0, c.WorkingSetSize as f64 / 1048576.0)
    };
    let dir = tmp();
    let app = app_with(dir.path());
    let root = std::env::var("WINCORE_BENCH_ROOT").unwrap_or_else(|_| std::env::var("USERPROFILE").unwrap());
    let drives = drives::list();
    let kind = drives.iter().find(|d| root.to_uppercase().starts_with(&d.letter)).map(|d| format!("{:?}", d.kind)).unwrap_or_default();
    println!("BENCH root={root} media={kind} threads=auto priority=low");
    for (label, k) in [("analyzer", JobKind::Analyzer), ("analyzer_warm", JobKind::Analyzer), ("large>=100MB", JobKind::Large), ("duplicates>=1MB", JobKind::Duplicates), ("empty", JobKind::Empty)] {
        let t0 = Instant::now();
        let st = start_scan(
            &app,
            ScanRequest {
                kind: k,
                scan_type: "custom".into(),
                roots: vec![root.clone()],
                consent_drives: vec![],
                min_size: Some(if k == JobKind::Large { 100 << 20 } else { 1 << 20 }),
                older_than_days: None,
                time_basis: None,
                with_allocated: false,
                categories: vec![],
                limit: None,
            },
            "manual",
        )
        .unwrap();
        let j = app.storage.get(&st.id).unwrap();
        while !j.is_finished() {
            std::thread::sleep(Duration::from_millis(50));
        }
        let s = j.status();
        let secs = t0.elapsed().as_secs_f64();
        let extra = match j.result.read().as_ref() {
            Some(JobResult::Duplicates(g)) => format!(" groups={} reclaimable={}", g.len(), fmt_bytes(g.iter().map(|x| x.reclaimable).sum())),
            Some(JobResult::Files(f)) => format!(" results={}", f.len()),
            Some(JobResult::Empty(e)) => format!(" results={}", e.len()),
            _ => String::new(),
        };
        let (pk, ws) = peak();
        println!(
            "BENCH {label}: state={} files={} folders={} bytes={} errors={} secs={secs:.2} files_per_sec={:.0} ws_mb={ws:.0} peak_ws_mb={pk:.0}{extra}",
            s.state,
            s.files,
            s.folders,
            fmt_bytes(s.bytes),
            s.errors,
            s.files as f64 / secs.max(0.001)
        );
    }
    let t0 = Instant::now();
    let st = start_cleaner_scan(&app, vec![], "manual").unwrap();
    let j = app.storage.get(&st.id).unwrap();
    while !j.is_finished() {
        std::thread::sleep(Duration::from_millis(50));
    }
    let guard = j.result.read();
    if let Some(JobResult::Cleaner(c)) = guard.as_ref() {
        let safe: u64 = c.categories.iter().filter(|x| x.rule.risk == cleaner::Risk::Safe).map(|x| x.bytes).sum();
        println!("BENCH cleaner_scan: secs={:.2} categories={} items={} safe_bytes={}", t0.elapsed().as_secs_f64(), c.categories.len(), c.items.len(), fmt_bytes(safe));
    }
}
