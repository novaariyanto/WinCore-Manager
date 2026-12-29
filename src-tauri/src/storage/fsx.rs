//! Low-level Win32 filesystem primitives used by every Storage Optimizer component.
//!
//! * Paths are always passed to Win32 in `\\?\` form so long paths (> MAX_PATH) work.
//! * Directory enumeration uses `FindFirstFileExW(FindExInfoBasic, LARGE_FETCH)`: it never
//!   opens the files themselves, so cloud placeholders are not hydrated.
//! * Destructive operations work **on a handle** that was validated first (identity, final
//!   path, attributes) — delete-by-handle / rename-by-handle — so a file cannot be swapped
//!   between validation and deletion.

use crate::error::{AppError, AppResult};
use crate::utils::win::{to_wide, OwnedHandle};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{GetLastError, FILETIME, HANDLE};
use windows::Win32::Storage::FileSystem::*;

pub const ATTR_READONLY: u32 = 0x1;
pub const ATTR_HIDDEN: u32 = 0x2;
pub const ATTR_SYSTEM: u32 = 0x4;
pub const ATTR_DIRECTORY: u32 = 0x10;
pub const ATTR_SPARSE: u32 = 0x200;
pub const ATTR_REPARSE: u32 = 0x400;
pub const ATTR_COMPRESSED: u32 = 0x800;
pub const ATTR_OFFLINE: u32 = 0x1000;
pub const ATTR_RECALL_ON_OPEN: u32 = 0x40000;
pub const ATTR_RECALL_ON_DATA_ACCESS: u32 = 0x400000;

pub const TAG_MOUNT_POINT: u32 = 0xA000_0003;
pub const TAG_SYMLINK: u32 = 0xA000_000C;
pub const TAG_DEDUP: u32 = 0x8000_0013;

/// Cloud Files reparse tags (OneDrive & co.): 0x9000x01A.
pub fn is_cloud_tag(tag: u32) -> bool {
    (tag & 0xFFFF_0FFF) == 0x9000_001A
}

/// A cloud placeholder whose data is not (fully) local. Must never be opened for reading.
pub fn is_cloud_placeholder(attrs: u32, tag: u32) -> bool {
    attrs & (ATTR_RECALL_ON_DATA_ACCESS | ATTR_RECALL_ON_OPEN | ATTR_OFFLINE) != 0 || (attrs & ATTR_REPARSE != 0 && is_cloud_tag(tag))
}

/// Whether a directory with this reparse tag may be descended into. Junctions, symbolic links,
/// mount points and unknown reparse points are **not** followed (no loops, no redirection).
/// Cloud-sync folders are ordinary local folders carrying a cloud tag and are followed.
pub fn may_descend(attrs: u32, tag: u32) -> bool {
    attrs & ATTR_REPARSE == 0 || is_cloud_tag(tag)
}

/// `C:\x` -> `\\?\C:\x`, `\\srv\share\x` -> `\\?\UNC\srv\share\x`.
pub fn long_path(p: &str) -> String {
    let p = p.replace('/', "\\");
    if p.starts_with(r"\\?\") || p.starts_with(r"\\.\") {
        p
    } else if let Some(rest) = p.strip_prefix(r"\\") {
        format!(r"\\?\UNC\{rest}")
    } else {
        format!(r"\\?\{p}")
    }
}

/// Strips `\\?\` / `\\?\UNC\` for display and comparison.
pub fn display_path(p: &str) -> String {
    if let Some(rest) = p.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{rest}")
    } else if let Some(rest) = p.strip_prefix(r"\\?\") {
        rest.to_string()
    } else {
        p.to_string()
    }
}

pub fn join(dir: &str, name: &str) -> String {
    if dir.ends_with('\\') {
        format!("{dir}{name}")
    } else {
        format!("{dir}\\{name}")
    }
}

pub fn ft_to_ms(ft: FILETIME) -> i64 {
    let v = ((ft.dwHighDateTime as u64) << 32) | ft.dwLowDateTime as u64;
    crate::utils::time::filetime_to_unix_ms(v).unwrap_or(0)
}

#[derive(Debug, Clone)]
pub struct DirEntry {
    pub name: String,
    pub attrs: u32,
    pub reparse_tag: u32,
    pub size: u64,
    pub created: i64,
    pub modified: i64,
    pub accessed: i64,
}

impl DirEntry {
    pub fn is_dir(&self) -> bool {
        self.attrs & ATTR_DIRECTORY != 0
    }
    pub fn is_reparse(&self) -> bool {
        self.attrs & ATTR_REPARSE != 0
    }
    pub fn is_cloud(&self) -> bool {
        is_cloud_placeholder(self.attrs, self.reparse_tag)
    }
    /// Symbolic-link files (not directories) occupy no data of their own.
    pub fn is_link_file(&self) -> bool {
        !self.is_dir() && self.is_reparse() && matches!(self.reparse_tag, TAG_SYMLINK | TAG_MOUNT_POINT)
    }
}

#[derive(Debug)]
pub enum ListError {
    AccessDenied,
    NotFound,
    Other(u32),
}

/// Enumerates one directory (not recursive). `.` and `..` are skipped.
pub fn list_dir(path: &str, mut f: impl FnMut(DirEntry)) -> Result<(), ListError> {
    let pattern = to_wide(&join(&long_path(path), "*"));
    let mut data = WIN32_FIND_DATAW::default();
    let h = unsafe {
        FindFirstFileExW(
            PCWSTR(pattern.as_ptr()),
            FindExInfoBasic,
            &mut data as *mut _ as *mut core::ffi::c_void,
            FindExSearchNameMatch,
            None,
            FIND_FIRST_EX_LARGE_FETCH,
        )
    };
    let h = match h {
        Ok(h) => h,
        Err(e) => {
            let code = (e.code().0 as u32) & 0xFFFF;
            return Err(match code {
                5 => ListError::AccessDenied,
                2 | 3 | 18 => ListError::NotFound,
                c => ListError::Other(c),
            });
        }
    };
    loop {
        let name = crate::utils::win::from_wide(&data.cFileName);
        if name != "." && name != ".." {
            let attrs = data.dwFileAttributes;
            f(DirEntry {
                name,
                attrs,
                reparse_tag: if attrs & ATTR_REPARSE != 0 { data.dwReserved0 } else { 0 },
                size: ((data.nFileSizeHigh as u64) << 32) | data.nFileSizeLow as u64,
                created: ft_to_ms(data.ftCreationTime),
                modified: ft_to_ms(data.ftLastWriteTime),
                accessed: ft_to_ms(data.ftLastAccessTime),
            });
        }
        if unsafe { FindNextFileW(h, &mut data) }.is_err() {
            break;
        }
    }
    unsafe {
        let _ = FindClose(h);
    }
    Ok(())
}

/// Attributes of a path without following a final reparse point.
pub fn attributes(path: &str) -> Option<u32> {
    let w = to_wide(&long_path(path));
    let a = unsafe { GetFileAttributesW(PCWSTR(w.as_ptr())) };
    (a != INVALID_FILE_ATTRIBUTES).then_some(a)
}

/// Bytes allocated on disk (compressed / sparse aware), rounded up to the cluster size.
/// Not called for cloud placeholders.
pub fn allocated_size(path: &str, cluster: u64) -> Option<u64> {
    let w = to_wide(&long_path(path));
    let mut high = 0u32;
    let low = unsafe { GetCompressedFileSizeW(PCWSTR(w.as_ptr()), Some(&mut high)) };
    if low == INVALID_FILE_SIZE && unsafe { GetLastError() }.0 != 0 {
        return None;
    }
    let v = ((high as u64) << 32) | low as u64;
    Some(if cluster > 0 { v.div_ceil(cluster) * cluster } else { v })
}

/// Identity of an open file: volume serial + file index + link count + size + times.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileId {
    pub volume: u32,
    pub index: u64,
    pub links: u32,
    pub size: u64,
    pub attrs: u32,
    pub created: i64,
    pub modified: i64,
}

pub struct OpenFile {
    pub handle: OwnedHandle,
}

impl std::fmt::Debug for OpenFile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "OpenFile({:?})", self.handle.raw().0)
    }
}

#[derive(Clone, Copy)]
pub enum Access {
    /// Read attributes only (identity checks, hard-link detection).
    Query,
    /// Read data (hashing, copying into quarantine).
    Read,
    /// Read attributes + delete (deletion / rename by handle).
    Delete,
    /// Read data + delete (cross-volume quarantine: copy then delete by the same handle).
    ReadDelete,
}

fn map_open_error(e: windows::core::Error, path: &str) -> AppError {
    match (e.code().0 as u32) & 0xFFFF {
        2 | 3 => AppError::NotFound(path.to_string()),
        5 => AppError::AccessDenied(format!("access denied: {path}")),
        32 | 33 => AppError::Conflict(format!("file is in use (locked): {path}")),
        _ => e.into(),
    }
}

/// Opens a file **without following a final reparse point** and without triggering cloud
/// recall for metadata-only access. Directories require `dir = true`.
pub fn open(path: &str, access: Access, dir: bool) -> AppResult<OpenFile> {
    let w = to_wide(&long_path(path));
    let desired: u32 = match access {
        Access::Query => 0x80,                       // FILE_READ_ATTRIBUTES
        Access::Read => 0x8000_0000 | 0x80,          // GENERIC_READ
        Access::Delete => 0x0001_0000 | 0x80,        // DELETE | FILE_READ_ATTRIBUTES
        Access::ReadDelete => 0x8000_0000 | 0x0001_0000,
    };
    let mut flags = FILE_FLAG_OPEN_REPARSE_POINT;
    if dir {
        flags |= FILE_FLAG_BACKUP_SEMANTICS;
    }
    if matches!(access, Access::Read | Access::ReadDelete) {
        flags |= FILE_FLAG_SEQUENTIAL_SCAN;
    }
    let h = unsafe {
        CreateFileW(
            PCWSTR(w.as_ptr()),
            desired,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            None,
            OPEN_EXISTING,
            flags,
            None,
        )
    }
    .map_err(|e| map_open_error(e, path))?;
    Ok(OpenFile { handle: OwnedHandle(h) })
}

impl OpenFile {
    pub fn raw(&self) -> HANDLE {
        self.handle.raw()
    }

    pub fn id(&self) -> AppResult<FileId> {
        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        unsafe { GetFileInformationByHandle(self.raw(), &mut info)? };
        Ok(FileId {
            volume: info.dwVolumeSerialNumber,
            index: ((info.nFileIndexHigh as u64) << 32) | info.nFileIndexLow as u64,
            links: info.nNumberOfLinks,
            size: ((info.nFileSizeHigh as u64) << 32) | info.nFileSizeLow as u64,
            attrs: info.dwFileAttributes,
            created: ft_to_ms(info.ftCreationTime),
            modified: ft_to_ms(info.ftLastWriteTime),
        })
    }

    /// Reparse tag of the opened object (0 if none).
    pub fn reparse_tag(&self) -> u32 {
        let mut info = FILE_ATTRIBUTE_TAG_INFO::default();
        let ok = unsafe {
            GetFileInformationByHandleEx(self.raw(), FileAttributeTagInfo, &mut info as *mut _ as *mut core::ffi::c_void, std::mem::size_of::<FILE_ATTRIBUTE_TAG_INFO>() as u32)
        };
        if ok.is_ok() {
            info.ReparseTag
        } else {
            0
        }
    }

    /// The real path Windows resolved for this handle (junctions/symlinks in parent folders
    /// and 8.3 short names are resolved), in display form.
    pub fn final_path(&self) -> AppResult<String> {
        let mut buf = vec![0u16; 1024];
        loop {
            let n = unsafe { GetFinalPathNameByHandleW(self.raw(), &mut buf, FILE_NAME_NORMALIZED) } as usize;
            if n == 0 {
                return Err(crate::utils::win::last_error().into());
            }
            if n < buf.len() {
                return Ok(display_path(&String::from_utf16_lossy(&buf[..n])));
            }
            buf.resize(n + 1, 0);
        }
    }

    /// Marks the opened file for deletion (removed when the last handle closes).
    pub fn delete(&self) -> AppResult<()> {
        let info = FILE_DISPOSITION_INFO { DeleteFile: true };
        unsafe {
            SetFileInformationByHandle(self.raw(), FileDispositionInfo, &info as *const _ as *const core::ffi::c_void, std::mem::size_of::<FILE_DISPOSITION_INFO>() as u32)
        }
        .map_err(|e| match (e.code().0 as u32) & 0xFFFF {
            5 => AppError::AccessDenied("Windows refused the deletion (access denied or read-only)".into()),
            32 => AppError::Conflict("file is in use".into()),
            _ => e.into(),
        })
    }

    /// Renames/moves the opened file on the **same volume** to `target` (never overwrites).
    pub fn rename_to(&self, target: &str) -> AppResult<()> {
        let wt: Vec<u16> = long_path(target).encode_utf16().collect();
        // FILE_RENAME_INFO is variable length: header + file name.
        let header = std::mem::size_of::<FILE_RENAME_INFO>();
        let total = header + wt.len() * 2;
        let mut buf = vec![0u8; total + 2];
        unsafe {
            let info = buf.as_mut_ptr() as *mut FILE_RENAME_INFO;
            (*info).Anonymous.ReplaceIfExists = false;
            (*info).RootDirectory = HANDLE::default();
            (*info).FileNameLength = (wt.len() * 2) as u32;
            let name_ptr = std::ptr::addr_of_mut!((*info).FileName) as *mut u16;
            std::ptr::copy_nonoverlapping(wt.as_ptr(), name_ptr, wt.len());
            SetFileInformationByHandle(self.raw(), FileRenameInfo, buf.as_ptr() as *const core::ffi::c_void, buf.len() as u32)
        }
        .map_err(|e| match (e.code().0 as u32) & 0xFFFF {
            183 | 80 => AppError::Conflict(format!("target already exists: {target}")),
            17 => AppError::Unsupported("different volume".into()),
            5 => AppError::AccessDenied("access denied".into()),
            _ => e.into(),
        })
    }

    /// Streams the whole file through `f` with a bounded buffer.
    pub fn read_all(&self, buf_size: usize, cancel: &dyn Fn() -> bool, mut f: impl FnMut(&[u8])) -> AppResult<u64> {
        use windows::Win32::Storage::FileSystem::ReadFile;
        let mut buf = vec![0u8; buf_size];
        let mut total = 0u64;
        loop {
            if cancel() {
                return Err(AppError::Other("cancelled".into()));
            }
            let mut read = 0u32;
            unsafe { ReadFile(self.raw(), Some(&mut buf), Some(&mut read), None)? };
            if read == 0 {
                return Ok(total);
            }
            total += read as u64;
            f(&buf[..read as usize]);
        }
    }

    /// Reads up to `len` bytes starting at `offset`.
    pub fn read_at(&self, offset: u64, len: usize) -> AppResult<Vec<u8>> {
        use windows::Win32::Storage::FileSystem::{ReadFile, SetFilePointerEx, FILE_BEGIN};
        unsafe { SetFilePointerEx(self.raw(), offset as i64, None, FILE_BEGIN)? };
        let mut out = vec![0u8; len];
        let mut filled = 0usize;
        while filled < len {
            let mut read = 0u32;
            unsafe { ReadFile(self.raw(), Some(&mut out[filled..]), Some(&mut read), None)? };
            if read == 0 {
                break;
            }
            filled += read as usize;
        }
        out.truncate(filled);
        Ok(out)
    }
}

/// Removes an **empty** directory. Windows refuses non-empty directories, so this can never
/// delete content recursively.
pub fn remove_empty_dir(path: &str) -> AppResult<()> {
    let w = to_wide(&long_path(path));
    unsafe { RemoveDirectoryW(PCWSTR(w.as_ptr())) }.map_err(|e| match (e.code().0 as u32) & 0xFFFF {
        145 => AppError::Conflict(format!("folder is not empty: {path}")),
        5 => AppError::AccessDenied(format!("access denied: {path}")),
        32 => AppError::Conflict(format!("folder is in use: {path}")),
        2 | 3 => AppError::NotFound(path.to_string()),
        _ => e.into(),
    })
}

pub fn create_dir_all(path: &str) -> AppResult<()> {
    std::fs::create_dir_all(long_path(path))?;
    Ok(())
}

/// Volume serial number + cluster size of the volume containing `path`.
pub fn volume_of(path: &str) -> Option<(u32, u64, String)> {
    let w = to_wide(&long_path(path));
    let mut root = vec![0u16; 1024];
    unsafe { GetVolumePathNameW(PCWSTR(w.as_ptr()), &mut root).ok()? };
    let root_s = crate::utils::win::from_wide(&root);
    let wr = to_wide(&root_s);
    let mut serial = 0u32;
    unsafe { GetVolumeInformationW(PCWSTR(wr.as_ptr()), None, Some(&mut serial), None, None, None).ok()? };
    let (mut spc, mut bps, mut fc, mut tc) = (0u32, 0u32, 0u32, 0u32);
    let cluster = if unsafe { GetDiskFreeSpaceW(PCWSTR(wr.as_ptr()), Some(&mut spc), Some(&mut bps), Some(&mut fc), Some(&mut tc)) }.is_ok() {
        spc as u64 * bps as u64
    } else {
        4096
    };
    Some((serial, cluster, display_path(&root_s)))
}

/// Free bytes available to the caller on the volume containing `path`.
pub fn free_space(path: &str) -> Option<u64> {
    let w = to_wide(&long_path(path));
    let mut free = 0u64;
    unsafe { GetDiskFreeSpaceExW(PCWSTR(w.as_ptr()), None, None, Some(&mut free)).ok()? };
    Some(free)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_paths() {
        assert_eq!(long_path(r"C:\a\b"), r"\\?\C:\a\b");
        assert_eq!(long_path(r"\\srv\share\x"), r"\\?\UNC\srv\share\x");
        assert_eq!(long_path(r"\\?\C:\a"), r"\\?\C:\a");
        assert_eq!(display_path(r"\\?\C:\a"), r"C:\a");
        assert_eq!(display_path(r"\\?\UNC\srv\s"), r"\\srv\s");
    }

    #[test]
    fn cloud_and_reparse_rules() {
        assert!(is_cloud_tag(0x9000_001A));
        assert!(is_cloud_tag(0x9000_601A));
        assert!(!is_cloud_tag(TAG_MOUNT_POINT));
        assert!(!may_descend(ATTR_DIRECTORY | ATTR_REPARSE, TAG_MOUNT_POINT), "junctions are not followed");
        assert!(!may_descend(ATTR_DIRECTORY | ATTR_REPARSE, TAG_SYMLINK), "symlinks are not followed");
        assert!(may_descend(ATTR_DIRECTORY | ATTR_REPARSE, 0x9000_301A), "cloud folders are local folders");
        assert!(may_descend(ATTR_DIRECTORY, 0));
        assert!(is_cloud_placeholder(ATTR_RECALL_ON_DATA_ACCESS, 0));
    }

    #[test]
    fn enumerate_unicode_and_long_paths() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_string_lossy().to_string();
        // Long path (> 260 chars) with Unicode names.
        let mut deep = root.clone();
        for i in 0..12 {
            deep = join(&deep, &format!("ディレクトリ_ünï_{i:02}_abcdefghij"));
        }
        assert!(deep.len() > 300);
        create_dir_all(&deep).unwrap();
        let file = join(&deep, "файл 📄.txt");
        std::fs::write(long_path(&file), b"hello").unwrap();
        let mut seen = Vec::new();
        list_dir(&deep, |e| seen.push((e.name.clone(), e.size))).unwrap();
        assert_eq!(seen, vec![("файл 📄.txt".to_string(), 5)]);
        let f = open(&file, Access::Delete, false).unwrap();
        assert_eq!(f.id().unwrap().size, 5);
        assert_eq!(crate::utils::normalize_path(&f.final_path().unwrap()), crate::utils::normalize_path(&file));
        f.delete().unwrap();
        drop(f);
        assert!(attributes(&file).is_none());
    }

    #[test]
    fn hard_links_share_identity() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("a.bin");
        let b = dir.path().join("b.bin");
        std::fs::write(&a, vec![7u8; 4096]).unwrap();
        std::fs::hard_link(&a, &b).unwrap();
        let ia = open(&a.to_string_lossy(), Access::Query, false).unwrap().id().unwrap();
        let ib = open(&b.to_string_lossy(), Access::Query, false).unwrap().id().unwrap();
        assert_eq!((ia.volume, ia.index), (ib.volume, ib.index));
        assert_eq!(ia.links, 2);
    }

    #[test]
    fn remove_dir_refuses_non_empty() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path().join("x");
        std::fs::create_dir(&d).unwrap();
        std::fs::write(d.join("f"), b"1").unwrap();
        assert!(remove_empty_dir(&d.to_string_lossy()).is_err());
        assert!(d.join("f").exists());
    }

    #[test]
    fn rename_by_handle_never_overwrites() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("a.txt");
        let b = dir.path().join("b.txt");
        std::fs::write(&a, b"a").unwrap();
        std::fs::write(&b, b"b").unwrap();
        let f = open(&a.to_string_lossy(), Access::Delete, false).unwrap();
        assert!(f.rename_to(&b.to_string_lossy()).is_err());
        let c = dir.path().join("c.txt");
        f.rename_to(&c.to_string_lossy()).unwrap();
        drop(f);
        assert_eq!(std::fs::read(&c).unwrap(), b"a");
        assert_eq!(std::fs::read(&b).unwrap(), b"b");
    }
}
