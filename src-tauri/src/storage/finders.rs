//! Large File Finder, Old File Finder, Empty Folder Finder and Duplicate File Finder.
//!
//! Finders only *report*. Nothing is selected for deletion automatically; actions go through
//! `cleaner::execute_file_action`, which re-validates every file with the safety module.

use super::fsx::{self, Access, DirEntry};
use super::safety::{Level, SafetyCtx};
use super::walker::{self, Visitor};
use super::Job;
use crate::utils::normalize_path;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BinaryHeap, HashMap};
use std::sync::atomic::{AtomicUsize, Ordering};

/// File-type groups used by the Large / Old file filters.
pub fn file_type(name: &str) -> &'static str {
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
    match ext.as_str() {
        "iso" | "img" | "dmg" => "iso",
        "exe" | "msi" | "msix" | "appx" | "dll" | "com" | "bat" | "cmd" => "executables",
        "db" | "sqlite" | "sqlite3" | "mdf" | "ldf" | "ndf" | "accdb" | "mdb" | "edb" => "database",
        "bak" | "bkp" | "backup" | "old" | "vbk" | "wbcat" | "tib" | "mrimg" => "backup",
        "vmdk" | "vhd" | "vhdx" | "avhdx" | "vdi" | "qcow2" | "ova" | "ovf" | "vmem" | "vmsn" | "hdd" => "vm",
        _ => match super::analyzer::ext_category(name) {
            Some(super::analyzer::Category::Videos) => "videos",
            Some(super::analyzer::Category::Images) => "images",
            Some(super::analyzer::Category::Documents) => "documents",
            Some(super::analyzer::Category::Archives) => "archives",
            Some(super::analyzer::Category::Audio) => "audio",
            _ => "other",
        },
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileEntry {
    pub id: u32,
    pub path: String,
    pub name: String,
    pub size: u64,
    pub allocated: Option<u64>,
    pub file_type: String,
    pub created: i64,
    pub modified: i64,
    pub accessed: i64,
    pub drive: String,
    pub protection: Level,
    pub protection_reason: Option<String>,
    pub cloud: bool,
    pub hidden: bool,
}

fn entry_of(id: u32, dir: &str, e: &DirEntry, safety: &SafetyCtx) -> FileEntry {
    let path = fsx::join(dir, &e.name);
    let c = safety.classify(&path);
    let mut level = c.level;
    let mut reason = c.reason;
    if e.attrs & fsx::ATTR_SYSTEM != 0 && level < Level::HighRisk {
        level = Level::HighRisk;
        reason = Some("file has the System attribute".into());
    }
    if e.is_cloud() {
        level = Level::Protected;
        reason = Some("cloud placeholder (content is online only)".into());
    }
    FileEntry {
        id,
        drive: path.get(..2).unwrap_or("").to_uppercase(),
        name: e.name.clone(),
        size: e.size,
        allocated: None,
        file_type: file_type(&e.name).into(),
        created: e.created,
        modified: e.modified,
        accessed: e.accessed,
        protection: level,
        protection_reason: reason,
        cloud: e.is_cloud(),
        hidden: e.attrs & fsx::ATTR_HIDDEN != 0,
        path,
    }
}

// ---------------------------------------------------------------------------------------
// Large & old files
// ---------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TimeBasis {
    Created,
    Modified,
    Accessed,
}

pub struct FileFilter {
    pub min_size: u64,
    /// Only files whose chosen timestamp is older than this (unix ms).
    pub older_than: Option<(TimeBasis, i64)>,
    pub limit: usize,
}

struct BySize(u64, FileEntry);
impl PartialEq for BySize {
    fn eq(&self, o: &Self) -> bool {
        self.0 == o.0
    }
}
impl Eq for BySize {}
impl PartialOrd for BySize {
    fn partial_cmp(&self, o: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(o))
    }
}
impl Ord for BySize {
    // Reversed: BinaryHeap becomes a min-heap on size (keeps the largest `limit` files).
    fn cmp(&self, o: &Self) -> std::cmp::Ordering {
        o.0.cmp(&self.0)
    }
}

struct FileVisitor<'a> {
    filter: &'a FileFilter,
    safety: &'a SafetyCtx,
    heap: Mutex<BinaryHeap<BySize>>,
    matched: AtomicUsize,
}

impl Visitor for FileVisitor<'_> {
    type Ctx = ();
    fn visit(&self, job: &Job, path: &str, _: &(), entries: Vec<DirEntry>) -> Vec<(String, ())> {
        let mut out = Vec::new();
        let mut found = Vec::new();
        let (mut n, mut bytes) = (0u64, 0u64);
        for e in &entries {
            if e.is_dir() {
                if let Some(p) = walker::descend(job, &self.safety.exclusions, path, e) {
                    out.push((p, ()));
                }
                continue;
            }
            if e.is_link_file() {
                continue;
            }
            n += 1;
            bytes += e.size;
            if e.size < self.filter.min_size {
                continue;
            }
            if let Some((basis, cutoff)) = self.filter.older_than {
                let ts = match basis {
                    TimeBasis::Created => e.created,
                    TimeBasis::Modified => e.modified,
                    TimeBasis::Accessed => e.accessed,
                };
                if ts == 0 || ts >= cutoff {
                    continue;
                }
            }
            found.push(entry_of(0, path, e, self.safety));
        }
        job.files.fetch_add(n, Ordering::Relaxed);
        job.bytes.fetch_add(bytes, Ordering::Relaxed);
        if !found.is_empty() {
            self.matched.fetch_add(found.len(), Ordering::Relaxed);
            let mut h = self.heap.lock();
            for f in found {
                h.push(BySize(f.size, f));
                if h.len() > self.filter.limit {
                    h.pop();
                }
            }
        }
        out
    }
}

pub fn find_files(job: &Job, roots: &[String], opts: &walker::WalkOptions, safety: &SafetyCtx, filter: &FileFilter) -> Vec<FileEntry> {
    let v = FileVisitor { filter, safety, heap: Mutex::new(BinaryHeap::new()), matched: AtomicUsize::new(0) };
    walker::walk(job, roots.iter().map(|r| (r.clone(), ())).collect(), opts, &v);
    let matched = v.matched.load(Ordering::Relaxed);
    if matched > filter.limit {
        job.warn(format!("{matched} files matched; showing the largest {}", filter.limit));
    }
    let mut out: Vec<FileEntry> = v.heap.into_inner().into_iter().map(|b| b.1).collect();
    out.sort_by(|a, b| b.size.cmp(&a.size));
    // Allocated size only for the reported files (cheap: bounded list).
    let cluster = roots.first().and_then(|r| fsx::volume_of(r)).map(|v| v.1).unwrap_or(4096);
    for (i, f) in out.iter_mut().enumerate() {
        f.id = i as u32;
        if !f.cloud && !job.cancelled() {
            f.allocated = fsx::allocated_size(&f.path, cluster);
        }
    }
    out
}

// ---------------------------------------------------------------------------------------
// Empty folders
// ---------------------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EmptyFolder {
    pub id: u32,
    pub path: String,
    pub name: String,
    pub parent: String,
    pub created: i64,
    pub modified: i64,
    /// Empty sub-folders that are removed first (deepest first).
    pub nested: Vec<String>,
    pub protection: Level,
    pub protection_reason: Option<String>,
}

const PROJECT_MARKERS: &[&str] = &[
    ".git",
    ".svn",
    ".hg",
    "package.json",
    "cargo.toml",
    "composer.json",
    "pyproject.toml",
    "requirements.txt",
    "go.mod",
    "pom.xml",
    "build.gradle",
    "build.gradle.kts",
    "cmakelists.txt",
    "makefile",
    ".vscode",
    ".idea",
];

struct ENode {
    path: String,
    parent: u32,
    created: i64,
    modified: i64,
    /// Entries other than sub-folders we descended into (files, hidden/system files, links,
    /// excluded or reparse folders) — any of these makes the folder non-empty.
    blockers: u32,
    children: Vec<u32>,
    readable: bool,
    system: bool,
    in_project: bool,
}

struct EmptyVisitor<'a> {
    nodes: Mutex<Vec<ENode>>,
    safety: &'a SafetyCtx,
}

#[derive(Clone)]
struct ECtx {
    node: u32,
    in_project: bool,
}

impl Visitor for EmptyVisitor<'_> {
    type Ctx = ECtx;
    fn visit(&self, job: &Job, path: &str, ctx: &ECtx, entries: Vec<DirEntry>) -> Vec<(String, ECtx)> {
        let mut blockers = 0u32;
        let mut subs = Vec::new();
        let mut project = ctx.in_project;
        let mut files = 0u64;
        for e in &entries {
            let lname = e.name.to_lowercase();
            if PROJECT_MARKERS.contains(&lname.as_str()) || lname.ends_with(".sln") || lname.ends_with(".csproj") {
                project = true;
            }
            if e.is_dir() {
                match walker::descend(job, &self.safety.exclusions, path, e) {
                    Some(p) => subs.push((p, e.created, e.modified, e.attrs)),
                    None => blockers += 1,
                }
            } else {
                files += 1;
                blockers += 1;
            }
        }
        job.files.fetch_add(files, Ordering::Relaxed);
        let mut g = self.nodes.lock();
        g[ctx.node as usize].blockers = blockers;
        g[ctx.node as usize].readable = true;
        g[ctx.node as usize].in_project = project;
        let mut out = Vec::new();
        for (p, c, m, attrs) in subs {
            let id = g.len() as u32;
            g.push(ENode { path: p.clone(), parent: ctx.node, created: c, modified: m, blockers: 0, children: Vec::new(), readable: false, system: attrs & fsx::ATTR_SYSTEM != 0, in_project: project });
            g[ctx.node as usize].children.push(id);
            out.push((p, ECtx { node: id, in_project: project }));
        }
        out
    }
}

fn subtree_has_system(nodes: &[ENode], i: u32) -> bool {
    let n = &nodes[i as usize];
    n.system || n.children.iter().any(|c| subtree_has_system(nodes, *c))
}

pub fn find_empty(job: &Job, roots: &[String], opts: &walker::WalkOptions, safety: &SafetyCtx) -> Vec<EmptyFolder> {
    let mut nodes = Vec::new();
    let mut start = Vec::new();
    for r in roots {
        start.push((r.clone(), ECtx { node: nodes.len() as u32, in_project: false }));
        nodes.push(ENode { path: r.clone(), parent: u32::MAX, created: 0, modified: 0, blockers: 0, children: Vec::new(), readable: false, system: false, in_project: false });
    }
    let v = EmptyVisitor { nodes: Mutex::new(nodes), safety };
    walker::walk(job, start, opts, &v);
    let nodes = v.nodes.into_inner();
    if job.cancelled() {
        return Vec::new();
    }
    // empty[i]: readable, no blockers, all children empty. Children have larger indices.
    let mut empty = vec![false; nodes.len()];
    for i in (0..nodes.len()).rev() {
        let n = &nodes[i];
        empty[i] = n.readable && n.blockers == 0 && n.children.iter().all(|c| empty[*c as usize]);
    }
    let mut out = Vec::new();
    for (i, n) in nodes.iter().enumerate() {
        // Report top-most empty folders only (never the scan roots themselves).
        if n.parent == u32::MAX || !empty[i] || empty[n.parent as usize] && nodes[n.parent as usize].parent != u32::MAX {
            continue;
        }
        let mut nested = Vec::new();
        let mut stack: Vec<u32> = n.children.clone();
        let mut order = Vec::new();
        while let Some(c) = stack.pop() {
            order.push(c);
            stack.extend(nodes[c as usize].children.iter().copied());
        }
        // Deepest first.
        order.sort_by_key(|c| std::cmp::Reverse(nodes[*c as usize].path.matches('\\').count()));
        for c in order {
            nested.push(nodes[c as usize].path.clone());
        }
        let c = safety.classify(&n.path);
        let (mut level, mut reason) = (c.level, c.reason);
        let any_system = n.system || n.children.iter().any(|c| subtree_has_system(&nodes, *c));
        if any_system {
            level = Level::Protected;
            reason = Some("folder has the System attribute".into());
        } else if n.in_project && level < Level::HighRisk {
            level = Level::HighRisk;
            reason = Some("inside a development project (build tools may expect this folder)".into());
        } else if level == Level::HighRisk {
            level = Level::Protected;
            reason = Some("application directory (programs may require it)".into());
        }
        let display = fsx::display_path(&n.path);
        out.push(EmptyFolder {
            id: out.len() as u32,
            name: display.rsplit('\\').next().unwrap_or("").to_string(),
            parent: display.rsplit_once('\\').map(|(p, _)| p.to_string()).unwrap_or_default(),
            path: display,
            created: n.created,
            modified: n.modified,
            nested,
            protection: level,
            protection_reason: reason,
        });
    }
    out
}

// ---------------------------------------------------------------------------------------
// Duplicates
// ---------------------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DupFile {
    pub id: u32,
    pub path: String,
    pub created: i64,
    pub modified: i64,
    pub protection: Level,
    pub protection_reason: Option<String>,
    /// Other paths that are hard links to this same physical file.
    pub hard_links: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DupGroup {
    pub id: u32,
    pub sha256: String,
    pub size: u64,
    pub files: Vec<DupFile>,
    /// size × (physical copies − 1)
    pub reclaimable: u64,
}

pub struct DupOptions {
    pub min_size: u64,
    pub partial_bytes: u64,
    pub verify_bytes: bool,
    pub threads: usize,
}

#[derive(Clone)]
struct Cand {
    path: String,
    size: u64,
    created: i64,
    modified: i64,
}

struct SizeVisitor<'a> {
    min: u64,
    safety: &'a SafetyCtx,
    by_size: Mutex<HashMap<u64, Vec<Cand>>>,
}

impl Visitor for SizeVisitor<'_> {
    type Ctx = ();
    fn visit(&self, job: &Job, path: &str, _: &(), entries: Vec<DirEntry>) -> Vec<(String, ())> {
        let mut out = Vec::new();
        let mut found = Vec::new();
        let (mut n, mut bytes) = (0u64, 0u64);
        for e in &entries {
            if e.is_dir() {
                if let Some(p) = walker::descend(job, &self.safety.exclusions, path, e) {
                    out.push((p, ()));
                }
                continue;
            }
            n += 1;
            bytes += e.size;
            // Never open cloud placeholders, links or reparse files.
            if e.size < self.min || e.is_cloud() || (e.is_reparse() && e.reparse_tag != fsx::TAG_DEDUP) {
                continue;
            }
            found.push(Cand { path: fsx::join(path, &e.name), size: e.size, created: e.created, modified: e.modified });
        }
        job.files.fetch_add(n, Ordering::Relaxed);
        job.bytes.fetch_add(bytes, Ordering::Relaxed);
        if !found.is_empty() {
            let mut m = self.by_size.lock();
            for c in found {
                m.entry(c.size).or_default().push(c);
            }
        }
        out
    }
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// SHA-256 of the first and last `n` bytes (whole file if small).
pub fn partial_hash(path: &str, size: u64, n: u64) -> Option<String> {
    let f = fsx::open(path, Access::Read, false).ok()?;
    let mut h = Sha256::new();
    let head = f.read_at(0, n.min(size) as usize).ok()?;
    h.update(&head);
    if size > n * 2 {
        let tail = f.read_at(size - n, n as usize).ok()?;
        h.update(&tail);
    }
    Some(hex(&h.finalize()))
}

/// Streaming SHA-256 with a bounded 1 MiB buffer (never loads the whole file into RAM).
pub fn full_hash(path: &str, cancel: &dyn Fn() -> bool, progress: &dyn Fn(u64)) -> Option<String> {
    let f = fsx::open(path, Access::Read, false).ok()?;
    let mut h = Sha256::new();
    f.read_all(1 << 20, cancel, |chunk| {
        h.update(chunk);
        progress(chunk.len() as u64);
    })
    .ok()?;
    Some(hex(&h.finalize()))
}

fn same_bytes(a: &str, b: &str, cancel: &dyn Fn() -> bool) -> bool {
    let (Ok(fa), Ok(fb)) = (fsx::open(a, Access::Read, false), fsx::open(b, Access::Read, false)) else { return false };
    let mut off = 0u64;
    loop {
        if cancel() {
            return false;
        }
        let (Ok(x), Ok(y)) = (fa.read_at(off, 1 << 20), fb.read_at(off, 1 << 20)) else { return false };
        if x != y {
            return false;
        }
        if x.is_empty() {
            return true;
        }
        off += x.len() as u64;
    }
}

/// Runs `f` over `items` with `threads` workers; results keep input order.
fn par_map<T: Sync, R: Send>(items: &[T], threads: usize, job: &Job, f: impl Fn(&T) -> R + Sync) -> Vec<Option<R>> {
    let next = AtomicUsize::new(0);
    let out: Mutex<Vec<Option<R>>> = Mutex::new((0..items.len()).map(|_| None).collect());
    std::thread::scope(|s| {
        for _ in 0..threads.clamp(1, 8) {
            s.spawn(|| {
                use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_MODE_BACKGROUND_BEGIN, THREAD_MODE_BACKGROUND_END};
                let bg = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_BEGIN) }.is_ok();
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    if i >= items.len() || !job.checkpoint() {
                        break;
                    }
                    let r = f(&items[i]);
                    out.lock()[i] = Some(r);
                }
                if bg {
                    unsafe {
                        let _ = SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_END);
                    }
                }
            });
        }
    });
    out.into_inner()
}

pub fn find_duplicates(job: &Job, roots: &[String], wopts: &walker::WalkOptions, safety: &SafetyCtx, o: &DupOptions) -> Vec<DupGroup> {
    // 1. Enumerate + 2. group by size.
    let v = SizeVisitor { min: o.min_size.max(1), safety, by_size: Mutex::new(HashMap::new()) };
    walker::walk(job, roots.iter().map(|r| (r.clone(), ())).collect(), wopts, &v);
    if job.cancelled() {
        return Vec::new();
    }
    // 3. Drop sizes with a single file.
    let groups: Vec<Vec<Cand>> = v.by_size.into_inner().into_values().filter(|g| g.len() > 1).collect();
    let cands: Vec<Cand> = groups.into_iter().flatten().collect();

    // Hard-link detection: one identity per physical file.
    job.set_phase("identifying", cands.len() as u64);
    let ids = par_map(&cands, o.threads, job, |c| {
        let r = fsx::open(&c.path, Access::Query, false).ok().and_then(|f| f.id().ok()).map(|id| (id.volume, id.index));
        job.phase_done.fetch_add(1, Ordering::Relaxed);
        r
    });
    let mut physical: HashMap<(u32, u64), (Cand, Vec<String>)> = HashMap::new();
    for (c, id) in cands.into_iter().zip(ids) {
        match id.flatten() {
            Some(k) => match physical.get_mut(&k) {
                Some((_, links)) => links.push(c.path),
                None => {
                    physical.insert(k, (c, Vec::new()));
                }
            },
            None => {
                job.errors.fetch_add(1, Ordering::Relaxed);
            }
        }
    }
    let mut by_size: HashMap<u64, Vec<(Cand, Vec<String>)>> = HashMap::new();
    for (_, v) in physical {
        by_size.entry(v.0.size).or_default().push(v);
    }
    let cands: Vec<(Cand, Vec<String>)> = by_size.into_values().filter(|g| g.len() > 1).flatten().collect();
    if job.cancelled() {
        return Vec::new();
    }

    // 4. Partial hash.
    job.set_phase("partial_hash", cands.len() as u64);
    let partials = par_map(&cands, o.threads, job, |(c, _)| {
        *job.current.lock() = c.path.clone();
        let r = partial_hash(&c.path, c.size, o.partial_bytes);
        job.phase_done.fetch_add(1, Ordering::Relaxed);
        r
    });
    let mut by_partial: HashMap<(u64, String), Vec<(Cand, Vec<String>)>> = HashMap::new();
    for (c, p) in cands.into_iter().zip(partials) {
        match p.flatten() {
            Some(h) => by_partial.entry((c.0.size, h)).or_default().push(c),
            None => {
                job.errors.fetch_add(1, Ordering::Relaxed);
            }
        }
    }
    let cands: Vec<(Cand, Vec<String>)> = by_partial.into_values().filter(|g| g.len() > 1).flatten().collect();
    if job.cancelled() {
        return Vec::new();
    }

    // 5. Full SHA-256 (progress in bytes).
    let total: u64 = cands.iter().map(|c| c.0.size).sum();
    job.set_phase("full_hash", total);
    let cancel = || job.cancelled();
    let fulls = par_map(&cands, o.threads, job, |(c, _)| {
        *job.current.lock() = c.path.clone();
        full_hash(&c.path, &cancel, &|n| {
            job.phase_done.fetch_add(n, Ordering::Relaxed);
        })
    });
    let mut by_full: HashMap<(u64, String), Vec<(Cand, Vec<String>)>> = HashMap::new();
    for (c, h) in cands.into_iter().zip(fulls) {
        match h.flatten() {
            Some(h) => by_full.entry((c.0.size, h)).or_default().push(c),
            None => {
                job.errors.fetch_add(1, Ordering::Relaxed);
            }
        }
    }
    if job.cancelled() {
        return Vec::new();
    }

    // 6. Optional byte-for-byte verification against the first file of each group.
    let mut groups: Vec<((u64, String), Vec<(Cand, Vec<String>)>)> = by_full.into_iter().filter(|(_, g)| g.len() > 1).collect();
    if o.verify_bytes {
        job.set_phase("verifying", groups.len() as u64);
        for (_, g) in groups.iter_mut() {
            let first = g[0].0.path.clone();
            let keep: Vec<bool> = g.iter().enumerate().map(|(i, c)| i == 0 || same_bytes(&first, &c.0.path, &cancel)).collect();
            let mut it = keep.into_iter();
            g.retain(|_| it.next().unwrap_or(false));
            job.phase_done.fetch_add(1, Ordering::Relaxed);
        }
        groups.retain(|(_, g)| g.len() > 1);
    }

    // 7. Build groups.
    let mut out: Vec<DupGroup> = groups
        .into_iter()
        .map(|((size, hash), files)| {
            let n = files.len() as u64;
            let mut files: Vec<DupFile> = files
                .into_iter()
                .map(|(c, links)| {
                    let cl = safety.classify(&c.path);
                    DupFile { id: 0, path: fsx::display_path(&c.path), created: c.created, modified: c.modified, protection: cl.level, protection_reason: cl.reason, hard_links: links }
                })
                .collect();
            files.sort_by(|a, b| a.path.cmp(&b.path));
            DupGroup { id: 0, sha256: hash, size, reclaimable: size * (n - 1), files }
        })
        .collect();
    out.sort_by(|a, b| b.reclaimable.cmp(&a.reclaimable));
    if out.len() > 20_000 {
        job.warn(format!("{} duplicate groups found; showing the 20000 with the most reclaimable space", out.len()));
        out.truncate(20_000);
    }
    let mut fid = 0u32;
    for (gi, g) in out.iter_mut().enumerate() {
        g.id = gi as u32;
        for f in g.files.iter_mut() {
            f.id = fid;
            fid += 1;
        }
    }
    out
}

/// True when `path` is inside a folder that is protected/excluded or the scan is not allowed
/// there (used to pre-filter auto-selection rules in the UI).
pub fn normalize(p: &str) -> String {
    normalize_path(p)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::{safety::Exclusions, walker::Throttle, JobKind};

    fn opts() -> walker::WalkOptions {
        walker::WalkOptions { threads: 2, low_priority: false, exclusions: Exclusions::default(), throttle: Throttle::none() }
    }
    fn safety() -> SafetyCtx {
        SafetyCtx::new(Exclusions::default(), &[], r"C:\nonexistent\quarantine")
    }

    #[test]
    fn duplicates_by_content_not_name_or_size() {
        let dir = tempfile::tempdir().unwrap();
        let r = dir.path();
        let data: Vec<u8> = (0..300_000u32).map(|i| (i % 251) as u8).collect();
        std::fs::create_dir_all(r.join("a")).unwrap();
        std::fs::create_dir_all(r.join("b")).unwrap();
        std::fs::write(r.join("a").join("one.bin"), &data).unwrap();
        std::fs::write(r.join("b").join("other-name.bin"), &data).unwrap();
        // Same size, same head and tail, different middle: must NOT be a duplicate.
        let mut tricky = data.clone();
        tricky[150_000] ^= 0xFF;
        std::fs::write(r.join("b").join("tricky.bin"), &tricky).unwrap();
        // Same name, different content.
        std::fs::write(r.join("b").join("one.bin"), vec![1u8; 300_000]).unwrap();
        // Hard link to one.bin: same physical file, not a duplicate copy.
        std::fs::hard_link(r.join("a").join("one.bin"), r.join("a").join("link.bin")).unwrap();
        let job = Job::new(JobKind::Duplicates, "folder", "t", vec![], "manual");
        let g = find_duplicates(&job, &[r.to_string_lossy().to_string()], &opts(), &safety(), &DupOptions { min_size: 1, partial_bytes: 4096, verify_bytes: true, threads: 2 });
        assert_eq!(g.len(), 1, "exactly one duplicate group: {g:#?}");
        assert_eq!(g[0].files.len(), 2, "two physical copies");
        assert_eq!(g[0].reclaimable, 300_000);
        let links: usize = g[0].files.iter().map(|f| f.hard_links.len()).sum();
        assert_eq!(links, 1, "hard link reported as a link, not a copy");
        let expected = hex(&Sha256::digest(&data));
        assert_eq!(g[0].sha256, expected);
    }

    #[test]
    fn large_and_old_files() {
        let dir = tempfile::tempdir().unwrap();
        let r = dir.path();
        std::fs::write(r.join("big.iso"), vec![0u8; 2_000_000]).unwrap();
        std::fs::write(r.join("small.txt"), vec![0u8; 10]).unwrap();
        let job = Job::new(JobKind::Large, "folder", "t", vec![], "manual");
        let f = find_files(&job, &[r.to_string_lossy().to_string()], &opts(), &safety(), &FileFilter { min_size: 1_000_000, older_than: None, limit: 100 });
        assert_eq!(f.len(), 1);
        assert_eq!(f[0].name, "big.iso");
        assert_eq!(f[0].file_type, "iso");
        assert!(f[0].allocated.unwrap() >= 2_000_000);
        // Nothing is older than one year (files were just created).
        let cutoff = crate::utils::time::now_ms() - 365 * 86_400_000;
        let job = Job::new(JobKind::Old, "folder", "t", vec![], "manual");
        let f = find_files(&job, &[r.to_string_lossy().to_string()], &opts(), &safety(), &FileFilter { min_size: 0, older_than: Some((TimeBasis::Modified, cutoff)), limit: 100 });
        assert!(f.is_empty());
        // Everything is older than "now + 1 minute".
        let job = Job::new(JobKind::Old, "folder", "t", vec![], "manual");
        let f = find_files(&job, &[r.to_string_lossy().to_string()], &opts(), &safety(), &FileFilter { min_size: 0, older_than: Some((TimeBasis::Modified, crate::utils::time::now_ms() + 60_000)), limit: 100 });
        assert_eq!(f.len(), 2);
    }

    #[test]
    fn empty_folders_respect_hidden_files_and_projects() {
        let dir = tempfile::tempdir().unwrap();
        let r = dir.path();
        std::fs::create_dir_all(r.join("e1").join("e2").join("e3")).unwrap();
        std::fs::create_dir_all(r.join("hidden_file_inside")).unwrap();
        let h = r.join("hidden_file_inside").join("desktop.ini");
        std::fs::write(&h, b"x").unwrap();
        let _ = std::process::Command::new("attrib").args(["+h", "+s", &h.to_string_lossy()]).output();
        std::fs::create_dir_all(r.join("proj").join("empty_build_dir")).unwrap();
        std::fs::write(r.join("proj").join("package.json"), b"{}").unwrap();
        let job = Job::new(JobKind::Empty, "folder", "t", vec![], "manual");
        let e = find_empty(&job, &[r.to_string_lossy().to_string()], &opts(), &safety());
        let names: Vec<&str> = e.iter().map(|x| x.name.as_str()).collect();
        assert!(names.contains(&"e1"), "{names:?}");
        assert!(!names.contains(&"e2"), "nested empties are folded into the top-most one");
        assert!(!names.contains(&"hidden_file_inside"), "hidden/system files make a folder non-empty");
        let e1 = e.iter().find(|x| x.name == "e1").unwrap();
        assert_eq!(e1.nested.len(), 2);
        assert!(e1.nested[0].ends_with("e3"), "deepest first");
        let pb = e.iter().find(|x| x.name == "empty_build_dir").unwrap();
        assert!(pb.protection >= Level::HighRisk, "development project folders are not auto-removable");
    }
}
