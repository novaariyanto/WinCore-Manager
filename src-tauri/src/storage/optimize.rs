//! Drive optimization and file-system checks through the official Windows tools only:
//! `defrag.exe` (Optimize Drives engine: analyze, optimize — which Windows maps to retrim on
//! SSDs and defragmentation on HDDs — and retrim) and `chkdsk.exe` (online scan, read-only
//! check, schedule a check at the next restart). There is no custom low-level engine and
//! traditional defragmentation (`/D`) is never requested.

use super::drives::{self, DriveKind};
use crate::database::Db;
use crate::error::{AppError, AppResult};
use serde::{Deserialize, Serialize};
use std::io::{Read, Write};
use std::os::windows::process::CommandExt;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use parking_lot::Mutex;
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OpKind {
    Analyze,
    Optimize,
    Retrim,
    ChkdskScan,
    ChkdskReadonly,
    ChkdskSchedule,
}

impl OpKind {
    pub fn as_str(self) -> &'static str {
        match self {
            OpKind::Analyze => "analyze",
            OpKind::Optimize => "optimize",
            OpKind::Retrim => "retrim",
            OpKind::ChkdskScan => "chkdsk_scan",
            OpKind::ChkdskReadonly => "chkdsk_readonly",
            OpKind::ChkdskSchedule => "chkdsk_schedule",
        }
    }
    pub fn is_chkdsk(self) -> bool {
        matches!(self, OpKind::ChkdskScan | OpKind::ChkdskReadonly | OpKind::ChkdskSchedule)
    }
}

/// `C:` style letter, validated against the live drive list.
pub fn validate_drive(drive: &str, op: OpKind) -> AppResult<drives::Drive> {
    let d = drive.trim().trim_end_matches('\\').to_uppercase();
    let b = d.as_bytes();
    if b.len() != 2 || !b[0].is_ascii_uppercase() || b[1] != b':' {
        return Err(AppError::invalid("drive must be a drive letter such as C:"));
    }
    let info = drives::list().into_iter().find(|x| x.letter.eq_ignore_ascii_case(&d)).ok_or_else(|| AppError::NotFound(format!("drive {d}")))?;
    if !info.ready {
        return Err(AppError::Conflict(format!("drive {d} is not ready")));
    }
    if info.drive_type != "fixed" && info.drive_type != "removable" {
        return Err(AppError::Unsupported(format!("{d} is a {} drive; only local drives can be optimized or checked", info.drive_type)));
    }
    let fs = info.file_system.clone().unwrap_or_default().to_uppercase();
    match op {
        OpKind::Retrim if !info.kind.is_ssd() => {
            return Err(AppError::Unsupported(format!("{d} is not reported as an SSD; retrim applies to SSDs only")));
        }
        OpKind::Analyze | OpKind::Optimize | OpKind::Retrim if !(fs == "NTFS" || fs == "REFS" || fs.starts_with("FAT") || fs == "EXFAT") => {
            return Err(AppError::Unsupported(format!("file system {fs} is not supported by Optimize Drives")));
        }
        OpKind::ChkdskScan if fs != "NTFS" => return Err(AppError::Unsupported("the online scan (/scan) requires NTFS".into())),
        OpKind::ChkdskSchedule if !info.is_system => {
            // Non-system volumes would be dismounted immediately by /f; we only offer the
            // safe "check at next restart" path for the system drive.
            return Err(AppError::Unsupported("scheduling a check at restart is offered for the system drive only".into()));
        }
        OpKind::ChkdskReadonly | OpKind::ChkdskSchedule if !(fs == "NTFS" || fs.starts_with("FAT") || fs == "EXFAT") => {
            return Err(AppError::Unsupported(format!("chkdsk does not support {fs}")));
        }
        _ => {}
    }
    Ok(info)
}

fn system32(exe: &str) -> String {
    let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
    format!(r"{root}\System32\{exe}")
}

fn args_for(drive: &str, op: OpKind) -> (String, Vec<String>) {
    let d = drive.to_string();
    match op {
        OpKind::Analyze => (system32("defrag.exe"), vec![d, "/A".into(), "/U".into(), "/V".into()]),
        OpKind::Optimize => (system32("defrag.exe"), vec![d, "/O".into(), "/U".into(), "/V".into()]),
        OpKind::Retrim => (system32("defrag.exe"), vec![d, "/L".into(), "/U".into(), "/V".into()]),
        OpKind::ChkdskScan => (system32("chkdsk.exe"), vec![d, "/scan".into()]),
        OpKind::ChkdskReadonly => (system32("chkdsk.exe"), vec![d]),
        OpKind::ChkdskSchedule => (system32("chkdsk.exe"), vec![d, "/f".into()]),
    }
}

/// Decodes console output written in the OEM code page.
pub fn decode_oem(bytes: &[u8]) -> String {
    use windows::Win32::Globalization::{MultiByteToWideChar, CP_OEMCP, MULTI_BYTE_TO_WIDE_CHAR_FLAGS};
    if bytes.is_empty() {
        return String::new();
    }
    if bytes.len() >= 2 && bytes[0] == 0xFF && bytes[1] == 0xFE {
        let u: Vec<u16> = bytes[2..].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        return String::from_utf16_lossy(&u);
    }
    unsafe {
        let n = MultiByteToWideChar(CP_OEMCP, MULTI_BYTE_TO_WIDE_CHAR_FLAGS(0), bytes, None);
        if n <= 0 {
            return String::from_utf8_lossy(bytes).into_owned();
        }
        let mut w = vec![0u16; n as usize];
        MultiByteToWideChar(CP_OEMCP, MULTI_BYTE_TO_WIDE_CHAR_FLAGS(0), bytes, Some(&mut w));
        String::from_utf16_lossy(&w)
    }
}

/// Progress percentage from a defrag/chkdsk progress line, e.g. "Analysis: 45% complete...".
pub fn parse_progress(line: &str) -> Option<f64> {
    let i = line.find('%')?;
    let head = &line[..i];
    let start = head.rfind(|c: char| !(c.is_ascii_digit() || c == '.' || c == ',')).map(|p| p + 1).unwrap_or(0);
    let v: f64 = head[start..].replace(',', ".").parse().ok()?;
    (0.0..=100.0).contains(&v).then_some(v)
}

/// "Fragmented space" / "Total fragmented space = 3%" from `defrag /A /V` output.
pub fn parse_fragmentation(out: &str) -> Option<f64> {
    out.lines().filter(|l| l.to_lowercase().contains("fragmented space")).find_map(|l| {
        let after = l.split(['=', ':']).nth(1)?;
        parse_progress(after)
    })
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OpStatus {
    pub id: String,
    pub drive: String,
    pub op: OpKind,
    pub state: String,
    pub progress: Option<f64>,
    pub via_helper: bool,
    pub cancellable: bool,
    pub started_at: i64,
    pub finished_at: Option<i64>,
    pub output: String,
    pub message: Option<String>,
    pub fragmentation_pct: Option<f64>,
}

pub struct OpRun {
    pub id: String,
    pub drive: String,
    pub op: OpKind,
    pub source: String,
    pub started: i64,
    pub via_helper: bool,
    pub cancel: AtomicBool,
    pub state: Mutex<String>,
    pub progress: Mutex<Option<f64>>,
    pub output: Mutex<String>,
    pub message: Mutex<Option<String>>,
    pub finished: AtomicI64,
    pub child: Mutex<Option<u32>>,
}

impl OpRun {
    pub fn status(&self) -> OpStatus {
        let out = self.output.lock().clone();
        let fin = self.finished.load(Ordering::Relaxed);
        OpStatus {
            id: self.id.clone(),
            drive: self.drive.clone(),
            op: self.op,
            state: self.state.lock().clone(),
            progress: *self.progress.lock(),
            via_helper: self.via_helper,
            cancellable: !self.via_helper && !matches!(self.op, OpKind::ChkdskSchedule) && fin == 0,
            started_at: self.started,
            finished_at: (fin > 0).then_some(fin),
            fragmentation_pct: if self.op == OpKind::Analyze { parse_fragmentation(&out) } else { None },
            output: out,
            message: self.message.lock().clone(),
        }
    }
    fn push_output(&self, s: &str) {
        let mut o = self.output.lock();
        o.push_str(s);
        if o.len() > 256 * 1024 {
            let cut = o.len() - 200 * 1024;
            let cut = (cut..o.len()).find(|i| o.is_char_boundary(*i)).unwrap_or(o.len());
            o.drain(..cut);
        }
    }
}

/// Runs the tool synchronously. `run` (in-process mode) receives live output, progress and
/// can be cancelled; in the helper `run` is None. Returns (exit code, output).
pub fn run_tool(drive: &str, op: OpKind, run: Option<&OpRun>) -> AppResult<(i32, String)> {
    validate_drive(drive, op)?;
    let (exe, args) = args_for(&drive.to_uppercase(), op);
    let mut child = Command::new(&exe)
        .args(&args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .creation_flags(0x0800_0000 | 0x0000_4000) // CREATE_NO_WINDOW | BELOW_NORMAL_PRIORITY_CLASS
        .spawn()
        .map_err(|e| AppError::Other(format!("cannot start {exe}: {e}")))?;
    if let Some(r) = run {
        *r.child.lock() = Some(child.id());
    }
    {
        let mut stdin = child.stdin.take();
        if op == OpKind::ChkdskSchedule {
            // Answer the "schedule this volume to be checked the next time the system
            // restarts? (Y/N)" prompt. Never "force a dismount".
            if let Some(s) = stdin.as_mut() {
                let _ = s.write_all(b"Y\r\n");
            }
        }
        drop(stdin);
    }
    let mut stdout = child.stdout.take().unwrap();
    let stderr = child.stderr.take();
    let err_thread = std::thread::spawn(move || {
        let mut b = Vec::new();
        if let Some(mut e) = stderr {
            let _ = e.read_to_end(&mut b);
        }
        b
    });
    let mut all = Vec::new();
    let mut buf = [0u8; 4096];
    let mut pending = Vec::new();
    loop {
        if let Some(r) = run {
            if r.cancel.load(Ordering::Relaxed) {
                let _ = child.kill();
                break;
            }
        }
        let n = match stdout.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => n,
        };
        all.extend_from_slice(&buf[..n]);
        if let Some(r) = run {
            pending.extend_from_slice(&buf[..n]);
            // Progress lines are terminated by CR; flush complete segments.
            if let Some(last) = pending.iter().rposition(|b| *b == b'\n' || *b == b'\r') {
                let seg: Vec<u8> = pending.drain(..=last).collect();
                let text = decode_oem(&seg);
                for line in text.split(['\r', '\n']).filter(|l| !l.trim().is_empty()) {
                    if let Some(p) = parse_progress(line) {
                        *r.progress.lock() = Some(p);
                    }
                }
                // Keep progress chatter out of the transcript.
                let clean: String = text
                    .split('\n')
                    .map(|l| l.rsplit('\r').find(|s| !s.trim().is_empty()).unwrap_or(""))
                    .filter(|l| !l.trim().is_empty() && !(l.contains('%') && l.len() < 80 && parse_progress(l).is_some() && !l.to_lowercase().contains("fragment")))
                    .collect::<Vec<_>>()
                    .join("\n");
                if !clean.is_empty() {
                    r.push_output(&clean);
                    r.push_output("\n");
                }
            }
        }
    }
    let status = child.wait().map_err(|e| AppError::Other(e.to_string()))?;
    let err = err_thread.join().unwrap_or_default();
    all.extend_from_slice(&err);
    let text = decode_oem(&all);
    let cleaned: String = text
        .split('\n')
        .map(|l| l.rsplit('\r').find(|s| !s.trim().is_empty()).unwrap_or("").trim_end())
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join("\n");
    Ok((status.code().unwrap_or(-1), cleaned))
}

/// Interprets an exit code. Returns (success, short message).
pub fn interpret(op: OpKind, code: i32, out: &str) -> (bool, String) {
    let low = out.to_lowercase();
    match op {
        OpKind::ChkdskSchedule => {
            let scheduled = low.contains("next time the system restarts") || low.contains("will be checked") || low.contains("restart");
            if scheduled {
                (true, "A file-system check is scheduled for the next restart. Nothing was changed now.".into())
            } else {
                (code == 0, format!("chkdsk exit code {code}"))
            }
        }
        OpKind::ChkdskScan | OpKind::ChkdskReadonly => match code {
            0 => (true, "No problems were found.".into()),
            1 => (true, "Errors were found and fixed.".into()),
            2 => (true, "Disk cleanup (such as garbage collection) was performed, or cleanup was not performed because /f was not specified.".into()),
            3 => (false, "The disk could not be checked, errors could not be fixed, or errors were not fixed because /f was not specified.".into()),
            c => (false, format!("chkdsk exit code {c}")),
        },
        _ => {
            if code == 0 {
                (true, "The operation completed successfully.".into())
            } else if low.contains("not supported") {
                (false, "The operation is not supported for this volume.".into())
            } else {
                (false, format!("Optimize Drives exit code {code:#x}"))
            }
        }
    }
}

/// Starts an operation in the background. One operation at a time.
pub fn start(app: Arc<crate::state::AppState>, drive: &str, op: OpKind, source: &str) -> AppResult<OpStatus> {
    let info = validate_drive(drive, op)?;
    if op == OpKind::Optimize && info.kind == DriveKind::Hdd {
        let busy = app.storage.running().into_iter().any(|j| j.roots.iter().any(|r| r.to_uppercase().starts_with(&info.letter)));
        if busy {
            return Err(AppError::Conflict("a scan is running on this drive; wait for it to finish".into()));
        }
    }
    let mut slot = app.storage.optimize.lock();
    if let Some(r) = slot.as_ref() {
        if r.finished.load(Ordering::Relaxed) == 0 {
            return Err(AppError::Conflict(format!("{} on {} is still running", r.op.as_str(), r.drive)));
        }
    }
    let elevated = crate::utils::win::is_elevated();
    let run = Arc::new(OpRun {
        id: uuid::Uuid::new_v4().simple().to_string(),
        drive: info.letter.clone(),
        op,
        source: source.into(),
        started: crate::utils::time::now_ms(),
        via_helper: !elevated,
        cancel: AtomicBool::new(false),
        state: Mutex::new("running".into()),
        progress: Mutex::new(None),
        output: Mutex::new(String::new()),
        message: Mutex::new(None),
        finished: AtomicI64::new(0),
        child: Mutex::new(None),
    });
    *slot = Some(run.clone());
    drop(slot);
    let r2 = run.clone();
    std::thread::Builder::new()
        .name("wincore-storage-optimize".into())
        .spawn(move || {
            let t0 = std::time::Instant::now();
            let res: AppResult<(i32, String)> = if elevated {
                run_tool(&r2.drive, r2.op, Some(&r2))
            } else {
                crate::security::run_elevated(vec![crate::ipc::PrivilegedOp::StorageDriveOp { drive: r2.drive.clone(), operation: r2.op }]).and_then(|o| {
                    let o = o.into_iter().next().ok_or_else(|| AppError::Other("no result".into()))?;
                    if !o.success {
                        return Err(AppError::Other(o.message));
                    }
                    // Helper message: "<code>\n<output>"
                    let (c, out) = o.message.split_once('\n').unwrap_or((&o.message, ""));
                    Ok((c.trim().parse().unwrap_or(-1), out.to_string()))
                })
            };
            let cancelled = r2.cancel.load(Ordering::Relaxed);
            let (state, msg) = match &res {
                _ if cancelled => ("cancelled".to_string(), "Cancelled by the user.".to_string()),
                Ok((code, out)) => {
                    if r2.via_helper {
                        r2.push_output(out);
                    }
                    let (ok, m) = interpret(r2.op, *code, out);
                    (if ok { "success" } else { "failed" }.to_string(), m)
                }
                Err(e) => ("failed".to_string(), e.to_string()),
            };
            if state == "success" {
                *r2.progress.lock() = Some(100.0);
            }
            *r2.state.lock() = state.clone();
            *r2.message.lock() = Some(msg.clone());
            r2.finished.store(crate::utils::time::now_ms(), Ordering::Relaxed);
            let out = r2.output.lock().clone();
            let _ = save_history(&app.db, &r2.drive, r2.op, &state, &msg, &out, t0.elapsed().as_millis() as i64, &r2.source);
            let ok: AppResult<()> = if state == "success" { Ok(()) } else { Err(AppError::Other(msg.clone())) };
            crate::logging::record(
                &app.db,
                crate::logging::Activity {
                    action: "storage_drive_op",
                    target: Some(format!("{} {}", r2.op.as_str(), r2.drive)),
                    executed_by: if r2.source == "manual" { "user" } else { "automation" },
                    module: "storage",
                    new_value: Some(msg.clone()),
                    risk: Some(if r2.op == OpKind::ChkdskSchedule { crate::logging::Risk::High } else { crate::logging::Risk::Medium }),
                    ..Default::default()
                },
                &ok,
            );
            app.emit("wincore://storage-optimize", serde_json::json!({ "id": r2.id, "state": state }));
            if super::load_settings(&app.db).map(|s| s.notifications).unwrap_or(true) {
                app.notify(&format!("{} — {}", r2.drive, r2.op.as_str()), &msg, if state == "success" { "info" } else { "warning" });
            }
        })
        .map_err(|e| AppError::Other(e.to_string()))?;
    Ok(run.status())
}

pub fn cancel(app: &crate::state::AppState) -> AppResult<()> {
    let slot = app.storage.optimize.lock();
    let Some(r) = slot.as_ref() else { return Err(AppError::NotFound("no running operation".into())) };
    if r.via_helper {
        return Err(AppError::Unsupported("the operation runs in the elevated helper and cannot be cancelled from here".into()));
    }
    if r.op == OpKind::ChkdskSchedule {
        return Err(AppError::Unsupported("scheduling cannot be cancelled".into()));
    }
    r.cancel.store(true, Ordering::Relaxed);
    Ok(())
}

pub fn save_history(db: &Db, drive: &str, op: OpKind, result: &str, msg: &str, output: &str, duration_ms: i64, source: &str) -> AppResult<()> {
    let out: String = output.chars().take(64_000).collect();
    db.with(|c| {
        c.execute(
            "INSERT INTO storage_optimization_history(ts,drive,operation,result,message,output,duration_ms,source) VALUES(?1,?2,?3,?4,?5,?6,?7,?8)",
            rusqlite::params![crate::utils::time::now_ms(), drive, op.as_str(), result, msg, out, duration_ms, source],
        )?;
        Ok(())
    })
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OptRecord {
    pub id: i64,
    pub ts: i64,
    pub drive: String,
    pub operation: String,
    pub result: String,
    pub message: Option<String>,
    pub output: Option<String>,
    pub duration_ms: i64,
    pub source: String,
}

pub fn history(db: &Db, limit: u32) -> AppResult<Vec<OptRecord>> {
    db.with(|c| {
        let mut st = c.prepare_cached("SELECT id,ts,drive,operation,result,message,output,duration_ms,source FROM storage_optimization_history ORDER BY ts DESC LIMIT ?1")?;
        let r = st
            .query_map([limit.min(1000)], |r| {
                Ok(OptRecord { id: r.get(0)?, ts: r.get(1)?, drive: r.get(2)?, operation: r.get(3)?, result: r.get(4)?, message: r.get(5)?, output: r.get(6)?, duration_ms: r.get(7)?, source: r.get(8)? })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(r)
    })
}

// ---------------------------------------------------------------------------------------
// Read-only status
// ---------------------------------------------------------------------------------------

/// Last runs of the Windows storage optimizer per drive, from the Application event log
/// (provider Microsoft-Windows-Defrag, event 258 "successfully completed <op> on (<vol>)").
pub fn last_windows_runs() -> Vec<(String, String, i64)> {
    use windows::core::PCWSTR;
    use windows::Win32::System::EventLog::*;
    let mut out: Vec<(String, String, i64)> = Vec::new();
    let path = crate::utils::win::to_wide("Application");
    let q = crate::utils::win::to_wide("*[System[Provider[@Name='Microsoft-Windows-Defrag'] and (EventID=258)]]");
    unsafe {
        let Ok(h) = EvtQuery(None, PCWSTR(path.as_ptr()), PCWSTR(q.as_ptr()), EvtQueryChannelPath.0 | EvtQueryReverseDirection.0) else { return out };
        let mut seen = 0;
        'outer: loop {
            let mut evs = [0isize; 16];
            let mut n = 0u32;
            if EvtNext(h, &mut evs, 1000, 0, &mut n).is_err() || n == 0 {
                break;
            }
            for e in &evs[..n as usize] {
                let ev = EVT_HANDLE(*e);
                let mut used = 0u32;
                let mut cnt = 0u32;
                let _ = EvtRender(None, ev, EvtRenderEventXml.0, 0, None, &mut used, &mut cnt);
                let mut buf = vec![0u16; used as usize / 2 + 1];
                if EvtRender(None, ev, EvtRenderEventXml.0, (buf.len() * 2) as u32, Some(buf.as_mut_ptr() as *mut core::ffi::c_void), &mut used, &mut cnt).is_ok() {
                    let xml = crate::utils::win::from_wide(&buf);
                    if let Some(rec) = parse_defrag_event(&xml) {
                        if !out.iter().any(|(d, o, _)| *d == rec.0 && *o == rec.1) {
                            out.push(rec);
                        }
                    }
                }
                let _ = EvtClose(ev);
                seen += 1;
                if seen > 400 {
                    break 'outer;
                }
            }
        }
        let _ = EvtClose(h);
    }
    out
}

fn xml_attr<'a>(xml: &'a str, tag: &str, attr: &str) -> Option<&'a str> {
    let i = xml.find(&format!("<{tag} "))?;
    let rest = &xml[i..];
    let j = rest.find(&format!("{attr}='")).map(|j| (j, '\'')).or_else(|| rest.find(&format!("{attr}=\"")).map(|j| (j, '"')))?;
    let v = &rest[j.0 + attr.len() + 2..];
    let k = v.find(j.1)?;
    Some(&v[..k])
}

/// Returns (drive letter "C:", operation, unix ms).
pub fn parse_defrag_event(xml: &str) -> Option<(String, String, i64)> {
    let t = xml_attr(xml, "TimeCreated", "SystemTime")?;
    let ms = chrono::DateTime::parse_from_rfc3339(t).ok()?.timestamp_millis();
    let datas: Vec<&str> = xml.split("<Data>").skip(1).filter_map(|s| s.split("</Data>").next()).collect();
    let op = datas.first()?.trim().to_lowercase();
    let vol = datas.get(1)?.trim();
    let letter = vol.trim_start_matches('(').trim_end_matches(')');
    let b = letter.as_bytes();
    if b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':' {
        Some((letter[..2].to_uppercase(), op, ms))
    } else {
        None
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DriveOptInfo {
    pub letter: String,
    pub label: String,
    pub kind: DriveKind,
    pub file_system: Option<String>,
    pub is_system: bool,
    pub trim_enabled: Option<bool>,
    pub supported_ops: Vec<OpKind>,
    pub recommended: Option<OpKind>,
    pub last_windows_runs: Vec<(String, i64)>,
    pub last_app_run: Option<OptRecord>,
    pub last_fragmentation_pct: Option<f64>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OptOverview {
    pub drives: Vec<DriveOptInfo>,
    /// Global TRIM setting (fsutil DisableDeleteNotify) for NTFS: Some(true) = enabled.
    pub trim_global_ntfs: Option<bool>,
    pub scheduled_optimization_enabled: Option<bool>,
    pub scheduled_optimization_last_run: Option<String>,
    pub scheduled_optimization_next_run: Option<String>,
    pub elevated: bool,
    pub running: Option<OpStatus>,
}

pub fn overview(app: &crate::state::AppState) -> AppResult<OptOverview> {
    let runs = last_windows_runs();
    let hist = history(&app.db, 500).unwrap_or_default();
    let trim_global = crate::utils::registry::RegKey::open(crate::utils::registry::Hive::LocalMachine, r"SYSTEM\CurrentControlSet\Control\FileSystem", false)
        .ok()
        .and_then(|k| k.get_u32("DisableDeleteNotification"))
        .map(|v| v == 0);
    let task = crate::scheduled_tasks::get(r"\Microsoft\Windows\Defrag\ScheduledDefrag").ok();
    let drives = drives::list()
        .into_iter()
        .filter(|d| d.drive_type == "fixed" && d.ready)
        .map(|d| {
            let ops: Vec<OpKind> = [OpKind::Analyze, OpKind::Optimize, OpKind::Retrim, OpKind::ChkdskScan, OpKind::ChkdskReadonly, OpKind::ChkdskSchedule]
                .into_iter()
                .filter(|o| validate_drive_static(&d, *o))
                .collect();
            let recommended = if d.kind.is_ssd() {
                ops.contains(&OpKind::Retrim).then_some(OpKind::Retrim)
            } else if d.kind == DriveKind::Hdd {
                Some(OpKind::Analyze)
            } else {
                None
            };
            let last_app_run = hist.iter().find(|h| h.drive.eq_ignore_ascii_case(&d.letter) && !h.operation.starts_with("chkdsk")).cloned();
            let last_frag = hist
                .iter()
                .find(|h| h.drive.eq_ignore_ascii_case(&d.letter) && h.operation == "analyze" && h.result == "success")
                .and_then(|h| h.output.as_deref().and_then(parse_fragmentation));
            DriveOptInfo {
                last_windows_runs: runs.iter().filter(|r| r.0 == d.letter).map(|r| (r.1.clone(), r.2)).collect(),
                letter: d.letter.clone(),
                label: d.label.clone(),
                kind: d.kind,
                file_system: d.file_system.clone(),
                is_system: d.is_system,
                trim_enabled: d.trim_enabled,
                supported_ops: ops,
                recommended,
                last_app_run,
                last_fragmentation_pct: last_frag,
            }
        })
        .collect();
    let running = app.storage.optimize.lock().as_ref().map(|r| r.status());
    Ok(OptOverview {
        drives,
        trim_global_ntfs: trim_global,
        scheduled_optimization_enabled: task.as_ref().map(|t| t.enabled),
        scheduled_optimization_last_run: task.as_ref().and_then(|t| t.last_run.clone()),
        scheduled_optimization_next_run: task.as_ref().and_then(|t| t.next_run.clone()),
        elevated: crate::utils::win::is_elevated(),
        running,
    })
}

fn validate_drive_static(d: &drives::Drive, op: OpKind) -> bool {
    let fs = d.file_system.clone().unwrap_or_default().to_uppercase();
    match op {
        OpKind::Retrim => d.kind.is_ssd() && (fs == "NTFS" || fs == "REFS"),
        OpKind::Analyze | OpKind::Optimize => fs == "NTFS" || fs == "REFS" || fs.starts_with("FAT") || fs == "EXFAT",
        OpKind::ChkdskScan => fs == "NTFS",
        OpKind::ChkdskReadonly => fs == "NTFS" || fs.starts_with("FAT") || fs == "EXFAT",
        OpKind::ChkdskSchedule => d.is_system && fs == "NTFS",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parsers() {
        assert_eq!(parse_progress("Analysis:  45% complete..."), Some(45.0));
        assert_eq!(parse_progress("Retrim:  100% complete."), Some(100.0));
        assert_eq!(parse_progress("no percent"), None);
        assert_eq!(parse_fragmentation("Volume C:\n\tTotal fragmented space\t= 3%\n"), Some(3.0));
        let xml = "<Event><System><Provider Name='Microsoft-Windows-Defrag'/><EventID>258</EventID><TimeCreated SystemTime='2026-12-01T10:00:00.1234567Z'/></System><EventData><Data>retrim</Data><Data>(C:)</Data></EventData></Event>";
        let r = parse_defrag_event(xml).unwrap();
        assert_eq!(r.0, "C:");
        assert_eq!(r.1, "retrim");
        assert!(r.2 > 0);
        let (ok, _) = interpret(OpKind::ChkdskReadonly, 3, "");
        assert!(!ok);
    }

    #[test]
    fn drive_validation() {
        assert!(validate_drive("C:\\..\\", OpKind::Analyze).is_err());
        assert!(validate_drive("C:; calc", OpKind::Analyze).is_err());
        assert!(validate_drive("\\\\server\\share", OpKind::Analyze).is_err());
        assert!(validate_drive("C:", OpKind::Analyze).is_ok(), "system drive can be analyzed");
        let nonsys = drives::list().into_iter().find(|d| !d.is_system && d.drive_type == "fixed" && d.ready);
        if let Some(d) = nonsys {
            assert!(validate_drive(&d.letter, OpKind::ChkdskSchedule).is_err(), "restart check offered for the system drive only");
        }
    }

    #[test]
    fn reads_windows_optimizer_history() {
        // Read-only: the event log query must not fail even when there are no events.
        let r = last_windows_runs();
        eprintln!("{r:?}");
    }
}
