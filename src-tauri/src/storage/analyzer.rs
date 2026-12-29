//! Storage Analyzer: folder-size tree, file-category distribution and treemap data.
//!
//! The tree is an arena of folder nodes; each worker locks it once per directory. Sizes are
//! aggregated bottom-up when the walk ends (children are always created after their parent,
//! so one reverse pass suffices). Each file is assigned to **exactly one** category, with a
//! fixed precedence (location first, then extension), so categories never double count.
//!
//! Logical size counts every directory entry; hard-linked files are therefore counted once per
//! link (as Explorer does). "Allocated" (Full Scan) uses GetCompressedFileSize rounded up to
//! the cluster size and accounts for NTFS compression and sparse files; cloud placeholders
//! contribute 0 allocated bytes and are never opened.

use super::fsx::{self, DirEntry};
use super::walker::{self, Visitor};
use super::Job;
use crate::utils::normalize_path;
use parking_lot::Mutex;
use serde::Serialize;
use std::sync::atomic::Ordering;

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum Category {
    WindowsSystem,
    Applications,
    Documents,
    Images,
    Videos,
    Audio,
    Downloads,
    Archives,
    Development,
    Temporary,
    RecycleBin,
    Other,
}

pub const CATEGORIES: [Category; 12] = [
    Category::WindowsSystem,
    Category::Applications,
    Category::Documents,
    Category::Images,
    Category::Videos,
    Category::Audio,
    Category::Downloads,
    Category::Archives,
    Category::Development,
    Category::Temporary,
    Category::RecycleBin,
    Category::Other,
];

impl Category {
    pub fn as_str(self) -> &'static str {
        match self {
            Category::WindowsSystem => "windows_system",
            Category::Applications => "applications",
            Category::Documents => "documents",
            Category::Images => "images",
            Category::Videos => "videos",
            Category::Audio => "audio",
            Category::Downloads => "downloads",
            Category::Archives => "archives",
            Category::Development => "development",
            Category::Temporary => "temporary",
            Category::RecycleBin => "recycle_bin",
            Category::Other => "other",
        }
    }
    fn idx(self) -> usize {
        CATEGORIES.iter().position(|c| *c == self).unwrap_or(11)
    }
}

pub fn ext_category(name: &str) -> Option<Category> {
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase())?;
    Some(match ext.as_str() {
        "jpg" | "jpeg" | "png" | "gif" | "bmp" | "tif" | "tiff" | "webp" | "heic" | "heif" | "raw" | "cr2" | "cr3" | "nef" | "arw" | "dng" | "psd" | "svg" | "ico" => Category::Images,
        "mp4" | "mkv" | "avi" | "mov" | "wmv" | "flv" | "webm" | "m4v" | "mpg" | "mpeg" | "3gp" | "m2ts" | "vob" => Category::Videos,
        "mp3" | "wav" | "flac" | "aac" | "ogg" | "wma" | "m4a" | "opus" | "aiff" | "mid" | "midi" => Category::Audio,
        "doc" | "docx" | "xls" | "xlsx" | "ppt" | "pptx" | "pdf" | "txt" | "rtf" | "odt" | "ods" | "odp" | "csv" | "md" | "epub" | "pages" | "numbers" | "key" | "one" => Category::Documents,
        "zip" | "rar" | "7z" | "tar" | "gz" | "bz2" | "xz" | "zst" | "iso" | "img" | "cab" | "tgz" | "lz" | "lzma" | "wim" | "esd" => Category::Archives,
        "rs" | "c" | "h" | "cpp" | "hpp" | "cs" | "java" | "kt" | "py" | "js" | "mjs" | "cjs" | "ts" | "tsx" | "jsx" | "go" | "php" | "rb" | "swift" | "sln" | "csproj" | "vcxproj" | "pdb" | "obj" | "o" | "lib" | "a" | "class" | "jar" | "whl" | "nupkg" | "crate" | "rlib" | "rmeta" | "ipynb" => {
            Category::Development
        }
        _ => return None,
    })
}

const DEV_DIRS: &[&str] = &["node_modules", ".git", ".svn", ".hg", ".venv", "venv", "__pycache__", ".gradle", ".m2", ".nuget", ".cargo", ".rustup", ".npm", "vendor", ".tox", ".next", ".nuxt"];

/// Location rules resolved once per scan.
pub struct Locations {
    sysroot: String,
    apps: Vec<String>,
    temps: Vec<String>,
    downloads: Vec<String>,
}

impl Locations {
    pub fn detect() -> Locations {
        let env = |v: &str| std::env::var(v).ok().map(|p| normalize_path(&p).trim_end_matches('\\').to_string());
        let mut apps: Vec<String> = ["ProgramFiles", "ProgramFiles(x86)", "ProgramW6432", "ProgramData"].iter().filter_map(|v| env(v)).collect();
        if let Some(l) = env("LOCALAPPDATA") {
            apps.push(format!(r"{l}\programs"));
        }
        let sysroot = env("SystemRoot").unwrap_or_else(|| r"c:\windows".into());
        let mut temps: Vec<String> = ["TEMP", "TMP"].iter().filter_map(|v| env(v)).collect();
        temps.push(format!(r"{sysroot}\temp"));
        if let Some(l) = env("LOCALAPPDATA") {
            temps.push(format!(r"{l}\temp"));
        }
        temps.sort();
        temps.dedup();
        let downloads = env("USERPROFILE").map(|p| vec![format!(r"{p}\downloads")]).unwrap_or_default();
        Locations { sysroot, apps, temps, downloads }
    }

    /// Category implied by a folder's location (inherited by everything inside it).
    pub fn of_dir(&self, norm: &str, name_lower: &str) -> Option<Category> {
        let is = |root: &str| super::safety::under_or_eq(norm, root);
        if name_lower == "$recycle.bin" || norm.contains(r"\$recycle.bin") {
            return Some(Category::RecycleBin);
        }
        if self.temps.iter().any(|t| is(t)) {
            return Some(Category::Temporary);
        }
        if is(&self.sysroot) {
            return Some(Category::WindowsSystem);
        }
        if self.apps.iter().any(|a| is(a)) {
            return Some(Category::Applications);
        }
        if self.downloads.iter().any(|d| is(d)) {
            return Some(Category::Downloads);
        }
        if DEV_DIRS.contains(&name_lower) {
            return Some(Category::Development);
        }
        None
    }

    /// Category of a file. `dir_cat` is the inherited location category of its folder.
    pub fn of_file(&self, dir_cat: Option<Category>, parent_norm: &str, name: &str) -> Category {
        if let Some(c) = dir_cat {
            return c;
        }
        // System files at a drive root (pagefile, hiberfil, swapfile).
        if parent_norm.len() == 2 && parent_norm.ends_with(':') {
            let n = name.to_ascii_lowercase();
            if matches!(n.as_str(), "pagefile.sys" | "hiberfil.sys" | "swapfile.sys" | "dumpstack.log" | "dumpstack.log.tmp") {
                return Category::WindowsSystem;
            }
        }
        ext_category(name).unwrap_or(Category::Other)
    }
}

pub const NODE_OK: u8 = 0;
pub const NODE_DENIED: u8 = 1;
pub const NODE_ERROR: u8 = 2;

#[derive(Debug, Clone)]
pub struct Node {
    pub name: Box<str>,
    pub parent: u32,
    pub depth: u16,
    pub children: Vec<u32>,
    pub own_size: u64,
    pub own_alloc: u64,
    pub own_files: u64,
    pub size: u64,
    pub alloc: u64,
    pub files: u64,
    pub folders: u64,
    pub modified: i64,
    pub status: u8,
    pub cloud_files: u64,
}

impl Node {
    fn new(name: &str, parent: u32, depth: u16, modified: i64) -> Node {
        Node {
            name: name.into(),
            parent,
            depth,
            children: Vec::new(),
            own_size: 0,
            own_alloc: 0,
            own_files: 0,
            size: 0,
            alloc: 0,
            files: 0,
            folders: 0,
            modified,
            status: NODE_OK,
            cloud_files: 0,
        }
    }
}

pub struct Tree {
    pub nodes: Vec<Node>,
    pub categories: Vec<(Category, u64, u64)>,
    pub with_alloc: bool,
    pub total_size: u64,
    pub total_alloc: u64,
    pub finished_at: i64,
}

struct Inner {
    nodes: Vec<Node>,
    cats: [(u64, u64); 12],
}

struct AnalyzerVisitor<'a> {
    inner: Mutex<Inner>,
    loc: &'a Locations,
    ex: &'a super::safety::Exclusions,
    with_alloc: bool,
    cluster: u64,
}

#[derive(Clone)]
struct Ctx {
    node: u32,
    depth: u16,
    cat: Option<Category>,
}

impl Visitor for AnalyzerVisitor<'_> {
    type Ctx = Ctx;

    fn visit(&self, job: &Job, path: &str, ctx: &Ctx, entries: Vec<DirEntry>) -> Vec<(String, Ctx)> {
        let parent_norm = normalize_path(path);
        let parent_norm = parent_norm.trim_end_matches('\\');
        let (mut size, mut alloc, mut files, mut cloud) = (0u64, 0u64, 0u64, 0u64);
        let mut cats = [(0u64, 0u64); 12];
        let mut subdirs: Vec<(String, String, i64, Option<Category>)> = Vec::new();
        for e in &entries {
            if e.is_dir() {
                if let Some(p) = walker::descend(job, self.ex, path, e) {
                    let lname = e.name.to_lowercase();
                    let cat = ctx.cat.or_else(|| self.loc.of_dir(&normalize_path(&p), &lname));
                    subdirs.push((p, e.name.clone(), e.modified, cat));
                }
                continue;
            }
            if e.is_link_file() {
                job.skipped.fetch_add(1, Ordering::Relaxed);
                continue;
            }
            files += 1;
            size += e.size;
            let a = if e.is_cloud() {
                cloud += 1;
                0
            } else if self.with_alloc {
                fsx::allocated_size(&fsx::join(path, &e.name), self.cluster).unwrap_or(e.size)
            } else {
                0
            };
            alloc += a;
            let c = self.loc.of_file(ctx.cat, parent_norm, &e.name).idx();
            cats[c].0 += e.size;
            cats[c].1 += 1;
        }
        job.files.fetch_add(files, Ordering::Relaxed);
        job.bytes.fetch_add(size, Ordering::Relaxed);
        let mut out = Vec::with_capacity(subdirs.len());
        let mut g = self.inner.lock();
        {
            let n = &mut g.nodes[ctx.node as usize];
            n.own_size = size;
            n.own_alloc = alloc;
            n.own_files = files;
            n.cloud_files = cloud;
        }
        for (i, (s, c)) in cats.iter().enumerate() {
            g.cats[i].0 += s;
            g.cats[i].1 += c;
        }
        for (p, name, modified, cat) in subdirs {
            let id = g.nodes.len() as u32;
            g.nodes.push(Node::new(&name, ctx.node, ctx.depth + 1, modified));
            g.nodes[ctx.node as usize].children.push(id);
            out.push((p, Ctx { node: id, depth: ctx.depth + 1, cat }));
        }
        out
    }

    fn failed(&self, _path: &str, ctx: &Ctx, denied: bool) {
        self.inner.lock().nodes[ctx.node as usize].status = if denied { NODE_DENIED } else { NODE_ERROR };
    }
}

/// Scans `roots` and builds the folder tree.
pub fn run(job: &Job, roots: &[String], opts: &walker::WalkOptions, with_alloc: bool) -> Tree {
    let loc = Locations::detect();
    let cluster = roots.first().and_then(|r| fsx::volume_of(r)).map(|v| v.1).unwrap_or(4096);
    let mut nodes = vec![Node::new(&job.target, u32::MAX, 0, 0)];
    let mut start = Vec::new();
    for r in roots {
        let id = nodes.len() as u32;
        let display = fsx::display_path(r);
        let name_lower = display.trim_end_matches('\\').rsplit('\\').next().unwrap_or("").to_lowercase();
        nodes.push(Node::new(&display, 0, 1, 0));
        nodes[0].children.push(id);
        start.push((display.clone(), Ctx { node: id, depth: 1, cat: loc.of_dir(&normalize_path(&display), &name_lower) }));
    }
    let v = AnalyzerVisitor { inner: Mutex::new(Inner { nodes, cats: [(0, 0); 12] }), loc: &loc, ex: &opts.exclusions, with_alloc, cluster };
    walker::walk(job, start, opts, &v);
    let Inner { mut nodes, cats } = v.inner.into_inner();
    // Bottom-up aggregation.
    for n in nodes.iter_mut() {
        n.size = n.own_size;
        n.alloc = n.own_alloc;
        n.files = n.own_files;
        n.folders = 0;
    }
    for i in (1..nodes.len()).rev() {
        let (size, alloc, files, folders, modified, parent) = {
            let n = &nodes[i];
            (n.size, n.alloc, n.files, n.folders, n.modified, n.parent)
        };
        if parent != u32::MAX {
            let p = &mut nodes[parent as usize];
            p.size += size;
            p.alloc += alloc;
            p.files += files;
            p.folders += folders + 1;
            p.modified = p.modified.max(modified);
        }
    }
    let total_size = nodes[0].size;
    let total_alloc = nodes[0].alloc;
    Tree {
        categories: CATEGORIES.iter().enumerate().map(|(i, c)| (*c, cats[i].0, cats[i].1)).collect(),
        nodes,
        with_alloc,
        total_size,
        total_alloc,
        finished_at: crate::utils::time::now_ms(),
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NodeView {
    pub id: u32,
    pub name: String,
    pub path: String,
    pub size: u64,
    pub allocated: Option<u64>,
    pub files: u64,
    pub folders: u64,
    pub own_files_size: u64,
    pub percent: f64,
    pub modified: i64,
    pub status: String,
    pub has_children: bool,
    pub cloud_files: u64,
}

impl Tree {
    pub fn path_of(&self, id: u32) -> String {
        let mut parts = Vec::new();
        let mut cur = id;
        while cur != 0 && cur != u32::MAX {
            let n = &self.nodes[cur as usize];
            parts.push(n.name.to_string());
            cur = n.parent;
        }
        parts.reverse();
        let mut out = String::new();
        for p in parts {
            out = if out.is_empty() { p } else { fsx::join(&out, &p) };
        }
        out
    }

    pub fn view(&self, id: u32) -> Option<NodeView> {
        let n = self.nodes.get(id as usize)?;
        Some(NodeView {
            id,
            name: n.name.to_string(),
            path: if id == 0 { String::new() } else { self.path_of(id) },
            size: n.size,
            allocated: self.with_alloc.then_some(n.alloc),
            files: n.files,
            folders: n.folders,
            own_files_size: n.own_size,
            percent: if self.total_size > 0 { n.size as f64 * 100.0 / self.total_size as f64 } else { 0.0 },
            modified: n.modified,
            status: match n.status {
                NODE_DENIED => "access_denied",
                NODE_ERROR => "error",
                _ => "ok",
            }
            .into(),
            has_children: !n.children.is_empty(),
            cloud_files: n.cloud_files,
        })
    }

    pub fn children(&self, id: u32) -> Vec<NodeView> {
        let Some(n) = self.nodes.get(id as usize) else { return Vec::new() };
        let mut v: Vec<NodeView> = n.children.iter().filter_map(|c| self.view(*c)).collect();
        v.sort_by(|a, b| b.size.cmp(&a.size));
        v
    }

    pub fn ancestors(&self, id: u32) -> Vec<NodeView> {
        let mut out = Vec::new();
        let mut cur = id;
        while cur != u32::MAX && (cur as usize) < self.nodes.len() {
            if let Some(v) = self.view(cur) {
                out.push(v);
            }
            cur = self.nodes[cur as usize].parent;
        }
        out.reverse();
        out
    }

    /// Largest folders up to `max_depth` (for persistence / overview).
    pub fn top_folders(&self, max_depth: u16, limit: usize) -> Vec<NodeView> {
        let mut ids: Vec<u32> = (1..self.nodes.len() as u32).filter(|i| self.nodes[*i as usize].depth <= max_depth).collect();
        ids.sort_by(|a, b| self.nodes[*b as usize].size.cmp(&self.nodes[*a as usize].size));
        ids.truncate(limit);
        ids.into_iter().filter_map(|i| self.view(i)).collect()
    }

    /// Node id for a path inside the tree (used by "analyze folder").
    pub fn find(&self, path: &str) -> Option<u32> {
        let target = normalize_path(path);
        let target = target.trim_end_matches('\\');
        let mut cur = 0u32;
        loop {
            let here = if cur == 0 { String::new() } else { normalize_path(&self.path_of(cur)) };
            if here.trim_end_matches('\\') == target {
                return Some(cur);
            }
            let next = self.nodes[cur as usize].children.iter().copied().find(|c| {
                let p = normalize_path(&self.path_of(*c));
                let p = p.trim_end_matches('\\');
                super::safety::under_or_eq(target, p)
            })?;
            cur = next;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::{safety::Exclusions, walker::Throttle, JobKind};

    #[test]
    fn categories_never_double_count() {
        let loc = Locations::detect();
        assert_eq!(loc.of_file(None, r"d:\x", "movie.MKV"), Category::Videos);
        assert_eq!(loc.of_file(Some(Category::Downloads), r"d:\x", "movie.mkv"), Category::Downloads, "location wins over extension");
        assert_eq!(loc.of_file(None, "c:", "pagefile.sys"), Category::WindowsSystem);
        assert_eq!(loc.of_file(None, r"d:\x", "noext"), Category::Other);
        assert_eq!(loc.of_dir(r"c:\$recycle.bin\s-1-5", "s-1-5"), Some(Category::RecycleBin));
        assert_eq!(loc.of_dir(r"d:\proj\node_modules", "node_modules"), Some(Category::Development));
    }

    #[test]
    fn sizes_aggregate_and_match_real_files() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("scan");
        std::fs::create_dir_all(root.join("a").join("b")).unwrap();
        std::fs::create_dir_all(root.join("c")).unwrap();
        std::fs::write(root.join("top.txt"), vec![0u8; 100]).unwrap();
        std::fs::write(root.join("a").join("x.jpg"), vec![0u8; 1000]).unwrap();
        std::fs::write(root.join("a").join("b").join("y.mp4"), vec![0u8; 10_000]).unwrap();
        std::fs::write(root.join("c").join("z.zip"), vec![0u8; 500]).unwrap();
        let job = Job::new(JobKind::Analyzer, "full", "test", vec![], "manual");
        let opts = walker::WalkOptions { threads: 2, low_priority: false, exclusions: Exclusions::default(), throttle: Throttle::none() };
        let t = run(&job, &[root.to_string_lossy().to_string()], &opts, true);
        assert_eq!(t.total_size, 11_600);
        assert!(t.total_alloc >= 11_600, "allocated rounds up to clusters");
        let top = t.children(0);
        assert_eq!(top.len(), 1);
        let kids = t.children(top[0].id);
        assert_eq!(kids[0].name, "a", "sorted by size");
        assert_eq!(kids[0].size, 11_000);
        assert_eq!(kids[0].files, 2);
        assert_eq!(kids[0].folders, 1);
        let total_cat: u64 = t.categories.iter().map(|c| c.1).sum();
        assert_eq!(total_cat, t.total_size, "category totals equal the scanned total");
        let b = t.find(&root.join("a").join("b").to_string_lossy()).unwrap();
        assert_eq!(t.nodes[b as usize].size, 10_000);
        assert_eq!(t.ancestors(b).len(), 4);
    }
}
