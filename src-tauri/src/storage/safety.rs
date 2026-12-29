//! Centralized safety validation for every Storage Optimizer file operation.
//!
//! Nothing in the module deletes, recycles, quarantines or restores a file without passing
//! through [`SafetyCtx::validate_file`] (files) or [`SafetyCtx::validate_dir`] (empty folders):
//!
//! 1. syntactic checks (absolute, no `..`, no device namespace, no alternate data streams);
//! 2. protection classification (Windows, boot, recovery, registry hives, WinCore data,
//!    user exclusions, user-protected folders, drive roots, profile roots);
//! 3. approved scope (the operation must stay inside the roots that were scanned);
//! 4. open the object **without following reparse points** and check it is not one;
//! 5. resolve the final path of the handle and require it to equal the requested path
//!    (defeats junction / symbolic-link redirection of a parent folder);
//! 6. compare identity (size + modification time [+ creation time]) with the scan result
//!    (detects replacement or modification between scan and action).
//!
//! The caller then acts **on the returned handle** (delete-by-handle / rename-by-handle).

use super::fsx::{self, Access, OpenFile};
use crate::error::{AppError, AppResult};
use crate::utils::normalize_path;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum Level {
    /// Ordinary user or cache file.
    Normal,
    /// User should look before acting (large/personal data).
    Review,
    /// Application data, configuration or installed programs: never auto-selected and
    /// only acted on with an explicit risk acknowledgement.
    HighRisk,
    /// Never touched by the Storage Optimizer.
    Protected,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Classification {
    pub level: Level,
    pub reason: Option<String>,
}

impl Classification {
    fn new(level: Level, reason: impl Into<String>) -> Self {
        Classification { level, reason: Some(reason.into()) }
    }
    fn normal() -> Self {
        Classification { level: Level::Normal, reason: None }
    }
}

#[derive(Debug, Clone, Default)]
pub struct Exclusions {
    pub files: HashSet<String>,
    pub folders: Vec<String>,
    pub drives: HashSet<char>,
}

impl Exclusions {
    pub fn load(db: &crate::database::Db) -> AppResult<Exclusions> {
        let rows: Vec<(String, String)> = db.with(|c| {
            let mut st = c.prepare_cached("SELECT kind, value FROM storage_exclusions")?;
            let r = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<Vec<_>, _>>()?;
            Ok(r)
        })?;
        let mut ex = Exclusions::default();
        for (k, v) in rows {
            match k.as_str() {
                "file" => {
                    ex.files.insert(normalize_path(&v));
                }
                "folder" => ex.folders.push(trim_slash(&normalize_path(&v))),
                "drive" => {
                    if let Some(c) = v.chars().next() {
                        ex.drives.insert(c.to_ascii_lowercase());
                    }
                }
                _ => {}
            }
        }
        Ok(ex)
    }

    pub fn excludes(&self, norm: &str) -> bool {
        if let Some(c) = norm.chars().next() {
            if norm.get(1..2) == Some(":") && self.drives.contains(&c) {
                return true;
            }
        }
        self.files.contains(norm) || self.folders.iter().any(|f| under_or_eq(norm, f))
    }

    /// Whether a directory is excluded (so the walker skips it entirely).
    pub fn excludes_dir(&self, norm: &str) -> bool {
        self.excludes(norm)
    }
}

fn trim_slash(s: &str) -> String {
    if s.len() > 3 {
        s.trim_end_matches('\\').to_string()
    } else {
        s.to_string()
    }
}

/// `p` equals `root` or is inside it (both normalized).
pub fn under_or_eq(p: &str, root: &str) -> bool {
    let root = root.trim_end_matches('\\');
    p == root || (p.len() > root.len() && p.starts_with(root) && p.as_bytes()[root.len()] == b'\\')
}

fn under(p: &str, root: &str) -> bool {
    let root = root.trim_end_matches('\\');
    p.len() > root.len() && p.starts_with(root) && p.as_bytes()[root.len()] == b'\\'
}

fn env_norm(var: &str, fallback: &str) -> String {
    trim_slash(&normalize_path(&std::env::var(var).unwrap_or_else(|_| fallback.into())))
}

/// Syntactic validation shared by every path-taking operation.
pub fn check_syntax(path: &str) -> AppResult<String> {
    if path.is_empty() || path.len() > 32_000 || path.contains('\0') {
        return Err(AppError::invalid("invalid path"));
    }
    let p = fsx::display_path(path.trim()).replace('/', "\\");
    if p.starts_with(r"\\.\") || p.starts_with(r"\\?\") || p.starts_with(r"\??\") {
        return Err(AppError::invalid("device paths are not accepted"));
    }
    let bytes = p.as_bytes();
    let drive_abs = bytes.len() >= 3 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' && bytes[2] == b'\\';
    let unc = p.starts_with(r"\\") && p[2..].contains('\\');
    if !drive_abs && !unc {
        return Err(AppError::invalid("path must be absolute"));
    }
    // A ':' after the drive letter means an alternate data stream.
    let rest = if drive_abs { &p[2..] } else { &p[2..] };
    if rest.contains(':') {
        return Err(AppError::invalid("alternate data streams are not accepted"));
    }
    for comp in p.split('\\').skip(1) {
        if comp == ".." || comp == "." {
            return Err(AppError::invalid("relative path components (.. / .) are not accepted"));
        }
        if comp.ends_with(' ') || (comp.ends_with('.') && !comp.is_empty()) {
            return Err(AppError::invalid("path components ending with a space or dot are not accepted"));
        }
    }
    Ok(p)
}

#[derive(Debug, Clone)]
pub struct SafetyCtx {
    sysroot: String,
    allowed_in_sysroot: Vec<String>,
    program_files: Vec<String>,
    program_data: String,
    users_root: String,
    profile: String,
    appdata_roaming: String,
    appdata_local: String,
    app_data: String,
    pub quarantine_dir: String,
    extra_protected: Vec<String>,
    pub exclusions: Exclusions,
}

const ROOT_PROTECTED_NAMES: &[&str] = &[
    "pagefile.sys",
    "hiberfil.sys",
    "swapfile.sys",
    "bootmgr",
    "bootnxt",
    "bootsect.bak",
    "system volume information",
    "recovery",
    "boot",
    "efi",
    "config.msi",
    "msocache",
    "documents and settings",
];

const DB_EXT: &[&str] = &["db", "sqlite", "sqlite3", "mdf", "ldf", "ndf", "accdb", "mdb", "edb", "db-wal", "db-shm", "ldb"];

impl SafetyCtx {
    pub fn new(exclusions: Exclusions, extra_protected: &[String], quarantine_dir: &str) -> SafetyCtx {
        let sysroot = env_norm("SystemRoot", r"C:\Windows");
        let profile = env_norm("USERPROFILE", r"C:\Users\Default");
        let users_root = trim_slash(&normalize_path(&std::path::Path::new(&profile).parent().map(|p| p.to_string_lossy().to_string()).unwrap_or_else(|| r"C:\Users".into())));
        SafetyCtx {
            allowed_in_sysroot: vec![format!(r"{sysroot}\temp"), format!(r"{sysroot}\minidump"), format!(r"{sysroot}\memory.dmp"), format!(r"{sysroot}\logs\cbs")],
            sysroot,
            program_files: vec![env_norm("ProgramFiles", r"C:\Program Files"), env_norm("ProgramFiles(x86)", r"C:\Program Files (x86)"), env_norm("ProgramW6432", r"C:\Program Files")],
            program_data: env_norm("ProgramData", r"C:\ProgramData"),
            users_root,
            appdata_roaming: env_norm("APPDATA", r"C:\Users\Default\AppData\Roaming"),
            appdata_local: env_norm("LOCALAPPDATA", r"C:\Users\Default\AppData\Local"),
            profile,
            app_data: trim_slash(&normalize_path(&crate::utils::app_data_dir().to_string_lossy())),
            quarantine_dir: trim_slash(&normalize_path(quarantine_dir)),
            extra_protected: extra_protected.iter().map(|p| trim_slash(&normalize_path(p))).filter(|p| !p.is_empty()).collect(),
            exclusions,
        }
    }

    pub fn load(db: &crate::database::Db, settings: &super::StorageSettings) -> AppResult<SafetyCtx> {
        Ok(SafetyCtx::new(Exclusions::load(db)?, &settings.protected_directories, &super::quarantine::quarantine_root(settings)))
    }

    /// Classifies a path (file or folder). Pure string logic — no I/O.
    pub fn classify(&self, path: &str) -> Classification {
        let n = trim_slash(&normalize_path(path));
        let name = n.rsplit('\\').next().unwrap_or("");
        // Drive roots and their protected top-level entries.
        if n.len() <= 3 && n.get(1..2) == Some(":") {
            return Classification::new(Level::Protected, "drive root");
        }
        if n.starts_with(r"\\") && n[2..].matches('\\').count() <= 1 {
            return Classification::new(Level::Protected, "network share root");
        }
        // First component below a drive root (C:\<top>\...): boot, recovery and NTFS
        // metadata folders are protected with everything inside them.
        let top = if n.get(1..3) == Some(":\\") { n[3..].split('\\').next().unwrap_or("") } else { "" };
        if !top.is_empty() && (ROOT_PROTECTED_NAMES.contains(&top) || top.starts_with('$')) {
            return Classification::new(Level::Protected, "boot / recovery / system file at the drive root");
        }
        if n.contains(r"\system volume information") || n.contains(r"\$recycle.bin") {
            return Classification::new(Level::Protected, "System Restore / Recycle Bin storage (managed by Windows)");
        }
        if self.exclusions.excludes(&n) {
            return Classification::new(Level::Protected, "in the exclusion list");
        }
        if let Some(p) = self.extra_protected.iter().find(|p| under_or_eq(&n, p)) {
            return Classification::new(Level::Protected, format!("inside protected folder {p}"));
        }
        if under_or_eq(&n, &self.app_data) {
            return Classification::new(Level::Protected, "WinCore Manager database, configuration and quarantine");
        }
        if !self.quarantine_dir.is_empty() && under_or_eq(&n, &self.quarantine_dir) {
            return Classification::new(Level::Protected, "WinCore Manager quarantine (managed by the Quarantine tab)");
        }
        if under_or_eq(&n, &self.sysroot) {
            if self.allowed_in_sysroot.iter().any(|a| under_or_eq(&n, a)) && n != format!(r"{}\temp", self.sysroot) {
                return Classification::new(Level::Review, "Windows temporary / diagnostic data");
            }
            return Classification::new(Level::Protected, "Windows system directory (System32, WinSxS, Installer, servicing...)");
        }
        // Registry hives and transaction logs.
        if name.starts_with("ntuser.") || name.starts_with("usrclass.dat") || name.ends_with(".regtrans-ms") {
            return Classification::new(Level::Protected, "registry hive");
        }
        if n == self.users_root || (under(&n, &self.users_root) && !n[self.users_root.len() + 1..].contains('\\')) {
            return Classification::new(Level::Protected, "user profile folder");
        }
        let ext = name.rsplit_once('.').map(|(_, e)| e).unwrap_or("");
        let in_app_data = under_or_eq(&n, &self.appdata_roaming) || under_or_eq(&n, &self.appdata_local) || under_or_eq(&n, &self.program_data);
        // Known regenerable caches that happen to use a .db extension.
        let known_cache_db = name.starts_with("thumbcache_") && n.contains(r"\microsoft\windows\explorer\");
        if in_app_data && DB_EXT.contains(&ext) && !known_cache_db {
            return Classification::new(Level::Protected, "application database");
        }
        if self.program_files.iter().any(|p| under_or_eq(&n, p)) {
            return Classification::new(Level::HighRisk, "installed application files");
        }
        if in_app_data {
            return Classification::new(Level::HighRisk, "application data / user configuration");
        }
        if under(&n, &format!(r"{}\appdata", self.profile)) {
            return Classification::new(Level::HighRisk, "application data / user configuration");
        }
        if DB_EXT.contains(&ext) {
            return Classification::new(Level::HighRisk, "database file");
        }
        Classification::normal()
    }

    /// Validates a file before a destructive action and returns the open handle to act on.
    pub fn validate_file(&self, path: &str, expect: &Expect, scope: &[String], allow_high_risk: bool, access: Access) -> AppResult<OpenFile> {
        let p = check_syntax(path)?;
        let n = normalize_path(&p);
        self.check_level(&n, allow_high_risk)?;
        if !scope.is_empty() && !scope.iter().any(|r| under(&n, &trim_slash(&normalize_path(r)))) {
            return Err(AppError::Protected(format!("outside the approved scan scope: {p}")));
        }
        let f = fsx::open(&p, access, false)?;
        let id = f.id()?;
        if id.attrs & fsx::ATTR_DIRECTORY != 0 {
            return Err(AppError::invalid("expected a file, found a folder"));
        }
        if id.attrs & fsx::ATTR_REPARSE != 0 {
            let tag = f.reparse_tag();
            if !(tag == fsx::TAG_DEDUP) {
                return Err(AppError::Protected("reparse point / link: not deleted (it may redirect elsewhere)".into()));
            }
        }
        if fsx::is_cloud_placeholder(id.attrs, 0) {
            return Err(AppError::Protected("cloud placeholder: not touched (content is not local)".into()));
        }
        if id.attrs & fsx::ATTR_SYSTEM != 0 && !allow_high_risk {
            return Err(AppError::Protected("file has the System attribute".into()));
        }
        let final_n = normalize_path(&f.final_path()?);
        if final_n != n {
            return Err(AppError::Protected(format!("path is redirected (junction / link) to {final_n}; refused")));
        }
        self.check_level(&final_n, allow_high_risk)?;
        if let Some(sz) = expect.size {
            if sz != id.size {
                return Err(AppError::Conflict(format!("file changed since the scan (size {} → {})", sz, id.size)));
            }
        }
        if let Some(m) = expect.modified {
            if (m - id.modified).abs() > 2_000 {
                return Err(AppError::Conflict("file was modified since the scan".into()));
            }
        }
        if let Some(c) = expect.created {
            if c != 0 && (c - id.created).abs() > 2_000 {
                return Err(AppError::Conflict("file was replaced since the scan".into()));
            }
        }
        Ok(f)
    }

    /// Validates an (expected empty) directory before removal.
    pub fn validate_dir(&self, path: &str, scope: &[String]) -> AppResult<String> {
        let p = check_syntax(path)?;
        let n = normalize_path(&p);
        self.check_level(&n, false)?;
        if !scope.is_empty() && !scope.iter().any(|r| under(&n, &trim_slash(&normalize_path(r)))) {
            return Err(AppError::Protected(format!("outside the approved scan scope: {p}")));
        }
        let f = fsx::open(&p, Access::Query, true)?;
        let id = f.id()?;
        if id.attrs & fsx::ATTR_DIRECTORY == 0 {
            return Err(AppError::invalid("expected a folder"));
        }
        if id.attrs & (fsx::ATTR_REPARSE | fsx::ATTR_SYSTEM) != 0 {
            return Err(AppError::Protected("folder is a reparse point or has the System attribute".into()));
        }
        let final_n = normalize_path(&f.final_path()?);
        if trim_slash(&final_n) != trim_slash(&n) {
            return Err(AppError::Protected("folder path is redirected; refused".into()));
        }
        Ok(p)
    }

    fn check_level(&self, n: &str, allow_high_risk: bool) -> AppResult<()> {
        let c = self.classify(n);
        match c.level {
            Level::Protected => Err(AppError::Protected(c.reason.unwrap_or_default())),
            Level::HighRisk if !allow_high_risk => Err(AppError::ConfirmationRequired(format!("{} — explicit risk acknowledgement required", c.reason.unwrap_or_default()))),
            _ => Ok(()),
        }
    }
}

/// What the scan saw; compared again right before the action.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Expect {
    pub size: Option<u64>,
    pub modified: Option<i64>,
    pub created: Option<i64>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ctx() -> SafetyCtx {
        std::env::set_var("SystemRoot", r"C:\Windows");
        std::env::set_var("ProgramFiles", r"C:\Program Files");
        std::env::set_var("ProgramData", r"C:\ProgramData");
        let mut ex = Exclusions::default();
        ex.folders.push(r"d:\keep".into());
        ex.files.insert(r"d:\data\important.iso".into());
        ex.drives.insert('z');
        SafetyCtx::new(ex, &[r"E:\Vault".to_string()], r"C:\Users\u\AppData\Local\WinCoreManager\quarantine")
    }

    #[test]
    fn syntax_rejects_traversal_devices_and_streams() {
        assert!(check_syntax(r"C:\a\..\Windows\System32\x.dll").is_err());
        assert!(check_syntax(r"C:\a\.\b").is_err());
        assert!(check_syntax(r"\\.\PhysicalDrive0").is_err());
        assert!(check_syntax(r"relative\x.txt").is_err());
        assert!(check_syntax(r"C:\a\b.txt:stream").is_err());
        assert!(check_syntax(r"C:\a\b. ").is_err());
        assert!(check_syntax("").is_err());
        assert!(check_syntax(r"C:\Users\u\Downloads\x.zip").is_ok());
    }

    #[test]
    fn protected_locations() {
        let c = ctx();
        for p in [
            r"C:\",
            r"D:\",
            r"C:\Windows\System32\kernel32.dll",
            r"C:\Windows\WinSxS\x\y.dll",
            r"C:\Windows\Installer\abc.msi",
            r"C:\Windows",
            r"C:\Windows\Temp",
            r"C:\pagefile.sys",
            r"C:\hiberfil.sys",
            r"C:\$Recycle.Bin\S-1\x",
            r"C:\System Volume Information\x",
            r"C:\Recovery\x",
            r"C:\Boot\BCD",
            r"C:\Users",
            r"C:\Users\u",
            r"C:\Users\u\NTUSER.DAT",
            r"D:\keep\a.txt",
            r"D:\data\important.iso",
            r"Z:\any\file.bin",
            r"E:\Vault\secret.docx",
        ] {
            assert_eq!(c.classify(p).level, Level::Protected, "{p} should be protected");
        }
        // Paths that depend on the real profile of the account running the tests.
        let own_db = crate::utils::app_data_dir().join("wincore.db");
        let roaming = std::env::var("APPDATA").unwrap();
        for p in [own_db.to_string_lossy().to_string(), format!(r"{roaming}\SomeApp\state.sqlite")] {
            assert_eq!(c.classify(&p).level, Level::Protected, "{p} should be protected");
        }
    }

    #[test]
    fn allowed_and_risky_locations() {
        let c = ctx();
        assert_eq!(c.classify(r"C:\Windows\Temp\x.tmp").level, Level::Review);
        assert_eq!(c.classify(r"C:\Windows\Minidump\a.dmp").level, Level::Review);
        assert_eq!(c.classify(r"C:\Program Files\App\app.exe").level, Level::HighRisk);
        assert_eq!(c.classify(r"C:\ProgramData\Vendor\cfg.json").level, Level::HighRisk);
        assert_eq!(c.classify(r"C:\Users\u\Downloads\big.iso").level, Level::Normal);
        assert_eq!(c.classify(r"D:\Media\movie.mkv").level, Level::Normal);
        assert_eq!(c.classify(r"D:\Backup\old.db").level, Level::HighRisk);
    }

    #[test]
    fn scope_and_identity_are_enforced() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_string_lossy().to_string();
        let f = dir.path().join("a.tmp");
        std::fs::write(&f, b"12345").unwrap();
        let c = SafetyCtx::new(Exclusions::default(), &[], r"C:\nonexistent\q");
        let fp = f.to_string_lossy().to_string();
        // Outside scope.
        assert!(matches!(c.validate_file(&fp, &Expect::default(), &[r"C:\elsewhere".into()], true, Access::Delete), Err(AppError::Protected(_))));
        // Size changed since scan.
        let e = Expect { size: Some(3), ..Default::default() };
        assert!(matches!(c.validate_file(&fp, &e, &[root.clone()], true, Access::Delete), Err(AppError::Conflict(_))));
        // Correct identity.
        let md = std::fs::metadata(&f).unwrap();
        let e = Expect { size: Some(md.len()), ..Default::default() };
        let h = c.validate_file(&fp, &e, &[root.clone()], true, Access::Delete).unwrap();
        h.delete().unwrap();
        drop(h);
        assert!(!f.exists());
    }

    #[test]
    fn junction_redirection_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("target");
        std::fs::create_dir(&target).unwrap();
        std::fs::write(target.join("victim.txt"), b"keep me").unwrap();
        let link = dir.path().join("link");
        // Create a directory junction with mklink (no admin needed for junctions).
        let ok = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J", &link.to_string_lossy(), &target.to_string_lossy()])
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false);
        if !ok {
            eprintln!("mklink /J unavailable; skipping");
            return;
        }
        let c = SafetyCtx::new(Exclusions::default(), &[], r"C:\nonexistent\q");
        let via_link = link.join("victim.txt").to_string_lossy().to_string();
        let r = c.validate_file(&via_link, &Expect::default(), &[dir.path().to_string_lossy().to_string()], true, Access::Delete);
        assert!(matches!(r, Err(AppError::Protected(_))), "redirected path must be refused: {r:?}");
        assert!(target.join("victim.txt").exists());
        // The junction itself is a reparse point and may not be removed as an "empty folder".
        assert!(c.validate_dir(&link.to_string_lossy(), &[]).is_err());
    }
}
