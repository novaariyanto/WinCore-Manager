pub mod registry;
pub mod time;
pub mod win;

use std::path::{Path, PathBuf};

/// Normalizes a Windows path for comparisons: lowercase, backslashes, no `\\?\` prefix.
pub fn normalize_path(p: &str) -> String {
    let mut s = p.trim().trim_matches('"').replace('/', "\\");
    if let Some(rest) = s.strip_prefix(r"\\?\") {
        s = rest.to_string();
    }
    if let Some(rest) = s.strip_prefix(r"\??\") {
        s = rest.to_string();
    }
    s.to_lowercase()
}

/// `%SystemRoot%` in normalized form, e.g. `c:\windows`.
pub fn system_root() -> String {
    let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
    normalize_path(&root)
}

pub fn file_name_lower(path: &str) -> String {
    Path::new(path).file_name().map(|s| s.to_string_lossy().to_lowercase()).unwrap_or_else(|| path.to_lowercase())
}

/// Extracts the executable path from a command line as found in Run keys / service ImagePath /
/// task actions. Handles quoting and unquoted paths that contain spaces.
pub fn executable_from_command(cmd: &str) -> Option<String> {
    let cmd = cmd.trim();
    if cmd.is_empty() {
        return None;
    }
    let expanded = expand_env(cmd);
    let c = expanded.trim();
    if let Some(rest) = c.strip_prefix('"') {
        return rest.split('"').next().map(|s| s.to_string());
    }
    let lower = c.to_lowercase();
    for ext in [".exe", ".com", ".bat", ".cmd", ".lnk", ".dll", ".ps1", ".vbs"] {
        if let Some(i) = lower.find(&format!("{ext} ")).or_else(|| lower.ends_with(ext).then(|| lower.len() - ext.len())) {
            return Some(c[..i + ext.len()].to_string());
        }
    }
    c.split_whitespace().next().map(|s| s.to_string())
}

/// Expands `%VAR%` environment references.
pub fn expand_env(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        if let Some(end) = after.find('%') {
            let name = &after[..end];
            match std::env::var(name) {
                Ok(v) if !name.is_empty() => out.push_str(&v),
                _ => {
                    out.push('%');
                    out.push_str(name);
                    out.push('%');
                }
            }
            rest = &after[end + 1..];
        } else {
            out.push_str(&rest[start..]);
            rest = "";
        }
    }
    out.push_str(rest);
    out
}

pub fn app_data_dir() -> PathBuf {
    let base = std::env::var("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(|_| std::env::temp_dir());
    base.join("WinCoreManager")
}

/// Writes a file atomically: write to a temp file in the same directory, flush, then rename.
pub fn atomic_write(path: &Path, data: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension(format!("tmp-{}", uuid::Uuid::new_v4().simple()));
    {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(data)?;
        f.sync_all()?;
    }
    std::fs::rename(&tmp, path).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exe_from_quoted_command() {
        assert_eq!(executable_from_command(r#""C:\Program Files\App\app.exe" --min"#).as_deref(), Some(r"C:\Program Files\App\app.exe"));
    }

    #[test]
    fn exe_from_unquoted_command_with_spaces() {
        assert_eq!(executable_from_command(r"C:\Program Files\App\app.exe /background").as_deref(), Some(r"C:\Program Files\App\app.exe"));
        assert_eq!(executable_from_command(r"C:\x\y.exe").as_deref(), Some(r"C:\x\y.exe"));
    }

    #[test]
    fn normalize() {
        assert_eq!(normalize_path(r"\\?\C:\Windows\System32\"), r"c:\windows\system32\");
        assert_eq!(normalize_path("C:/A/b.EXE"), r"c:\a\b.exe");
    }

    #[test]
    fn env_expansion_keeps_unknown() {
        assert_eq!(expand_env("%WINCORE_NOPE_VAR%\\x"), "%WINCORE_NOPE_VAR%\\x");
    }

    #[test]
    fn atomic_write_works() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("a.json");
        atomic_write(&p, b"one").unwrap();
        atomic_write(&p, b"two").unwrap();
        assert_eq!(std::fs::read(&p).unwrap(), b"two");
    }
}
