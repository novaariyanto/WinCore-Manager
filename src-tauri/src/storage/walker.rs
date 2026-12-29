//! Bounded, cancellable, throttled parallel directory traversal.
//!
//! * A fixed number of worker threads (per media type: 1 for HDD/USB/network, more for SSD
//!   and NVMe) share one LIFO queue of directories (depth-first keeps reads local on HDDs).
//! * Workers run at background I/O priority when scan priority is "low".
//! * Adaptive throttling: workers back off when CPU or disk activity is high, on battery,
//!   or under memory pressure — reading the figures already collected by the app's monitor.
//! * Junctions, symbolic links and mount points are never followed (no loops, no
//!   redirection); cloud placeholders are never opened.

use super::fsx::{self, DirEntry, ListError};
use super::safety::Exclusions;
use super::Job;
use crate::state::AppState;
use parking_lot::{Condvar, Mutex};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

pub struct Throttle {
    pub app: Option<Arc<AppState>>,
    pub battery_restricted: bool,
}

impl Throttle {
    pub fn none() -> Throttle {
        Throttle { app: None, battery_restricted: false }
    }

    /// How long to back off given current system load (None = full speed).
    pub fn pace(&self) -> Option<Duration> {
        let app = self.app.as_ref()?;
        let m = app.monitor.try_lock()?;
        let l = &m.latest;
        let mut ms = 0u64;
        if l.cpu > 85.0 {
            ms += 25;
        }
        if l.disk_active_pct.unwrap_or(0.0) > 90.0 {
            ms += 25;
        }
        if l.ram_total > 0 && l.ram_available * 100 / l.ram_total < 5 {
            ms += 50;
        }
        if self.battery_restricted && l.battery.ac_online == Some(false) {
            ms += 10;
        }
        (ms > 0).then(|| Duration::from_millis(ms))
    }
}

pub struct WalkOptions {
    pub threads: usize,
    pub low_priority: bool,
    pub exclusions: Exclusions,
    pub throttle: Throttle,
}

pub trait Visitor: Sync {
    type Ctx: Send + Clone;
    /// Called once per directory with all of its entries. Returns the sub-directories to
    /// descend into (use [`descend`] to apply the reparse / exclusion rules).
    fn visit(&self, job: &Job, path: &str, ctx: &Self::Ctx, entries: Vec<DirEntry>) -> Vec<(String, Self::Ctx)>;
    /// A directory could not be read (access denied / vanished / I/O error).
    fn failed(&self, _path: &str, _ctx: &Self::Ctx, _denied: bool) {}
}

/// Whether `e` (a directory inside `parent`) should be traversed. Counts skipped reparse
/// points / excluded folders on the job.
pub fn descend(job: &Job, ex: &Exclusions, parent: &str, e: &DirEntry) -> Option<String> {
    if !e.is_dir() {
        return None;
    }
    if !fsx::may_descend(e.attrs, e.reparse_tag) {
        job.skipped.fetch_add(1, Ordering::Relaxed);
        return None;
    }
    let p = fsx::join(parent, &e.name);
    if ex.excludes_dir(&crate::utils::normalize_path(&p)) {
        job.skipped.fetch_add(1, Ordering::Relaxed);
        return None;
    }
    Some(p)
}

struct Queue<C> {
    items: Vec<(String, C)>,
    active: usize,
}

struct BgPriority(bool);
impl BgPriority {
    fn enter(low: bool) -> BgPriority {
        use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_MODE_BACKGROUND_BEGIN};
        if low {
            // Lowers CPU, I/O and memory priority of this thread.
            let ok = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_BEGIN) }.is_ok();
            return BgPriority(ok);
        }
        BgPriority(false)
    }
}
impl Drop for BgPriority {
    fn drop(&mut self) {
        use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_MODE_BACKGROUND_END};
        if self.0 {
            unsafe {
                let _ = SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_END);
            }
        }
    }
}

/// Walks `roots` with `opts.threads` workers. Returns when everything was visited or the job
/// was cancelled.
pub fn walk<V: Visitor>(job: &Job, roots: Vec<(String, V::Ctx)>, opts: &WalkOptions, v: &V) {
    let q = Mutex::new(Queue { items: roots, active: 0 });
    let cv = Condvar::new();
    let threads = opts.threads.clamp(1, 8);
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| {
                let _prio = BgPriority::enter(opts.low_priority);
                let mut n = 0u64;
                loop {
                    let task = {
                        let mut g = q.lock();
                        loop {
                            if job.cancelled() {
                                g.items.clear();
                                cv.notify_all();
                                break None;
                            }
                            if let Some(t) = g.items.pop() {
                                g.active += 1;
                                break Some(t);
                            }
                            if g.active == 0 {
                                cv.notify_all();
                                break None;
                            }
                            cv.wait_for(&mut g, Duration::from_millis(200));
                        }
                    };
                    let Some((path, ctx)) = task else { break };
                    n += 1;
                    let children = if job.checkpoint() {
                        if n % 32 == 1 {
                            *job.current.lock() = path.clone();
                        }
                        if n % 16 == 0 {
                            if let Some(d) = opts.throttle.pace() {
                                std::thread::sleep(d);
                            }
                        }
                        let mut entries = Vec::new();
                        match fsx::list_dir(&path, |e| entries.push(e)) {
                            Ok(()) => {
                                job.folders.fetch_add(1, Ordering::Relaxed);
                                v.visit(job, &path, &ctx, entries)
                            }
                            Err(ListError::AccessDenied) => {
                                job.errors.fetch_add(1, Ordering::Relaxed);
                                v.failed(&path, &ctx, true);
                                Vec::new()
                            }
                            Err(ListError::NotFound) => {
                                // Deleted while scanning, or the drive was disconnected.
                                job.skipped.fetch_add(1, Ordering::Relaxed);
                                v.failed(&path, &ctx, false);
                                Vec::new()
                            }
                            Err(ListError::Other(code)) => {
                                job.errors.fetch_add(1, Ordering::Relaxed);
                                if code == 21 || code == 1117 || code == 1167 {
                                    job.warn(format!("device not ready / removed while scanning ({path})"));
                                }
                                v.failed(&path, &ctx, false);
                                Vec::new()
                            }
                        }
                    } else {
                        Vec::new()
                    };
                    let mut g = q.lock();
                    g.items.extend(children);
                    g.active -= 1;
                    cv.notify_all();
                }
            });
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicU64;

    struct Count {
        files: AtomicU64,
        ex: Exclusions,
    }
    impl Visitor for Count {
        type Ctx = ();
        fn visit(&self, job: &Job, path: &str, _: &(), entries: Vec<DirEntry>) -> Vec<(String, ())> {
            let mut out = Vec::new();
            for e in &entries {
                if e.is_dir() {
                    if let Some(p) = descend(job, &self.ex, path, e) {
                        out.push((p, ()));
                    }
                } else {
                    self.files.fetch_add(1, Ordering::Relaxed);
                }
            }
            out
        }
    }

    fn opts(threads: usize) -> WalkOptions {
        WalkOptions { threads, low_priority: true, exclusions: Exclusions::default(), throttle: Throttle::none() }
    }

    #[test]
    fn walks_all_files_in_parallel() {
        let dir = tempfile::tempdir().unwrap();
        for i in 0..20 {
            let d = dir.path().join(format!("d{i}")).join("sub");
            std::fs::create_dir_all(&d).unwrap();
            for k in 0..5 {
                std::fs::write(d.join(format!("f{k}.txt")), b"x").unwrap();
            }
        }
        for threads in [1, 4] {
            let job = Job::new(super::super::JobKind::Analyzer, "folder", "t", vec![], "manual");
            let v = Count { files: AtomicU64::new(0), ex: Exclusions::default() };
            walk(&job, vec![(dir.path().to_string_lossy().to_string(), ())], &opts(threads), &v);
            assert_eq!(v.files.load(Ordering::Relaxed), 100);
            assert_eq!(job.folders.load(Ordering::Relaxed), 41);
        }
    }

    #[test]
    fn junction_loops_are_not_followed() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("a");
        std::fs::create_dir(&a).unwrap();
        std::fs::write(a.join("f.txt"), b"x").unwrap();
        // a\loop -> a  (would recurse forever if followed)
        let link = a.join("loop");
        let ok = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J", &link.to_string_lossy(), &a.to_string_lossy()])
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false);
        if !ok {
            return;
        }
        let job = Job::new(super::super::JobKind::Analyzer, "folder", "t", vec![], "manual");
        let v = Count { files: AtomicU64::new(0), ex: Exclusions::default() };
        walk(&job, vec![(dir.path().to_string_lossy().to_string(), ())], &opts(2), &v);
        assert_eq!(v.files.load(Ordering::Relaxed), 1);
        assert_eq!(job.skipped.load(Ordering::Relaxed), 1, "the junction is reported as skipped");
    }

    #[test]
    fn exclusions_and_cancellation() {
        let dir = tempfile::tempdir().unwrap();
        for n in ["keep", "skip"] {
            let d = dir.path().join(n);
            std::fs::create_dir(&d).unwrap();
            std::fs::write(d.join("f"), b"x").unwrap();
        }
        let mut ex = Exclusions::default();
        ex.folders.push(crate::utils::normalize_path(&dir.path().join("skip").to_string_lossy()));
        let job = Job::new(super::super::JobKind::Analyzer, "folder", "t", vec![], "manual");
        let v = Count { files: AtomicU64::new(0), ex };
        walk(&job, vec![(dir.path().to_string_lossy().to_string(), ())], &opts(1), &v);
        assert_eq!(v.files.load(Ordering::Relaxed), 1);

        let job = Job::new(super::super::JobKind::Analyzer, "folder", "t", vec![], "manual");
        job.cancel.store(true, Ordering::Relaxed);
        let v = Count { files: AtomicU64::new(0), ex: Exclusions::default() };
        walk(&job, vec![(dir.path().to_string_lossy().to_string(), ())], &opts(2), &v);
        assert_eq!(v.files.load(Ordering::Relaxed), 0, "cancelled job does no work");
    }

    #[test]
    fn vanished_root_is_reported_not_fatal() {
        let job = Job::new(super::super::JobKind::Analyzer, "folder", "t", vec![], "manual");
        let v = Count { files: AtomicU64::new(0), ex: Exclusions::default() };
        walk(&job, vec![(r"C:\wincore-definitely-missing-dir-9f3a".into(), ())], &opts(1), &v);
        assert_eq!(job.skipped.load(Ordering::Relaxed), 1);
    }
}
