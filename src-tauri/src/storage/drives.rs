//! Drive detection: every volume with a drive letter, its capacity, file system, media and
//! bus type, and the physical disk(s) it lives on. All values come from Windows APIs:
//! GetLogicalDriveStrings / GetDriveType / GetVolumeInformation / GetDiskFreeSpaceEx and
//! `IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS` + `IOCTL_STORAGE_QUERY_PROPERTY` (opened with no
//! access rights, which Windows permits for standard users).

use crate::utils::win::{from_wide, to_wide, OwnedHandle};
use serde::Serialize;
use windows::core::PCWSTR;
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::IO::DeviceIoControl;

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum DriveKind {
    Hdd,
    SataSsd,
    NvmeSsd,
    Ssd,
    External,
    UsbFlash,
    Removable,
    Network,
    Virtual,
    Optical,
    Unknown,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Drive {
    /// `C:`
    pub letter: String,
    /// `C:\`
    pub root: String,
    pub label: String,
    pub kind: DriveKind,
    pub drive_type: String,
    pub file_system: Option<String>,
    pub total: u64,
    pub free: u64,
    pub used: u64,
    pub usage_pct: f64,
    pub ready: bool,
    pub read_only: bool,
    pub serial: Option<u32>,
    pub bus_type: Option<String>,
    pub disk_numbers: Vec<u32>,
    pub model: Option<String>,
    pub seek_penalty: Option<bool>,
    pub trim_enabled: Option<bool>,
    pub is_system: bool,
    /// Removable and network drives are never scanned without explicit user consent.
    pub requires_consent: bool,
    pub status: String,
}

const IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS: u32 = 0x0056_0000;
const IOCTL_STORAGE_QUERY_PROPERTY: u32 = 0x002D_1400;

#[repr(C)]
struct PropertyQuery {
    property_id: i32,
    query_type: i32,
    additional: [u8; 4],
}

pub(crate) fn open_device(path: &str) -> Option<OwnedHandle> {
    let w = to_wide(path);
    let h = unsafe { CreateFileW(PCWSTR(w.as_ptr()), 0, FILE_SHARE_READ | FILE_SHARE_WRITE, None, OPEN_EXISTING, FILE_FLAGS_AND_ATTRIBUTES(0), None) }.ok()?;
    Some(OwnedHandle(h))
}

/// Runs `IOCTL_STORAGE_QUERY_PROPERTY` (standard query) and returns the raw descriptor.
pub(crate) fn query_property(h: &OwnedHandle, property_id: i32, out_size: usize) -> Option<Vec<u8>> {
    let q = PropertyQuery { property_id, query_type: 0, additional: [0; 4] };
    let mut out = vec![0u8; out_size];
    let mut ret = 0u32;
    unsafe {
        DeviceIoControl(
            h.raw(),
            IOCTL_STORAGE_QUERY_PROPERTY,
            Some(&q as *const _ as *const core::ffi::c_void),
            std::mem::size_of::<PropertyQuery>() as u32,
            Some(out.as_mut_ptr() as *mut core::ffi::c_void),
            out.len() as u32,
            Some(&mut ret),
            None,
        )
        .ok()?;
    }
    out.truncate(ret as usize);
    Some(out)
}

fn u32_at(b: &[u8], off: usize) -> Option<u32> {
    b.get(off..off + 4).map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

fn cstr_at(b: &[u8], off: u32) -> Option<String> {
    if off == 0 || off as usize >= b.len() {
        return None;
    }
    let s = &b[off as usize..];
    let end = s.iter().position(|&c| c == 0).unwrap_or(s.len());
    let v = String::from_utf8_lossy(&s[..end]).trim().to_string();
    (!v.is_empty()).then_some(v)
}

pub fn bus_name(bus: u32) -> &'static str {
    match bus {
        1 => "SCSI",
        2 => "ATAPI",
        3 => "ATA",
        4 => "IEEE 1394",
        5 => "SSA",
        6 => "Fibre Channel",
        7 => "USB",
        8 => "RAID",
        9 => "iSCSI",
        10 => "SAS",
        11 => "SATA",
        12 => "SD",
        13 => "MMC",
        14 => "Virtual",
        15 => "File-backed virtual",
        16 => "Storage Spaces",
        17 => "NVMe",
        18 => "SCM",
        19 => "UFS",
        _ => "Unknown",
    }
}

/// Facts about one physical disk read with IOCTLs (no admin needed).
#[derive(Debug, Clone, Default)]
pub struct DiskFacts {
    pub bus: Option<u32>,
    pub removable_media: Option<bool>,
    pub vendor: Option<String>,
    pub product: Option<String>,
    pub revision: Option<String>,
    pub seek_penalty: Option<bool>,
    pub trim: Option<bool>,
}

pub fn disk_facts(disk: u32) -> DiskFacts {
    let mut f = DiskFacts::default();
    let Some(h) = open_device(&format!(r"\\.\PhysicalDrive{disk}")) else { return f };
    // STORAGE_DEVICE_DESCRIPTOR: Version,Size,DeviceType,Modifier,RemovableMedia,CmdQueueing,
    // VendorIdOffset@12, ProductIdOffset@16, ProductRevisionOffset@20, SerialOffset@24, BusType@28
    if let Some(b) = query_property(&h, 0, 1024) {
        f.removable_media = b.get(10).map(|v| *v != 0);
        f.vendor = u32_at(&b, 12).and_then(|o| cstr_at(&b, o));
        f.product = u32_at(&b, 16).and_then(|o| cstr_at(&b, o));
        f.revision = u32_at(&b, 20).and_then(|o| cstr_at(&b, o));
        f.bus = u32_at(&b, 28);
    }
    // DEVICE_SEEK_PENALTY_DESCRIPTOR: Version, Size, IncursSeekPenalty(BOOLEAN)@8
    if let Some(b) = query_property(&h, 7, 12) {
        f.seek_penalty = b.get(8).map(|v| *v != 0);
    }
    // DEVICE_TRIM_DESCRIPTOR: Version, Size, TrimEnabled(BOOLEAN)@8
    if let Some(b) = query_property(&h, 8, 12) {
        f.trim = b.get(8).map(|v| *v != 0);
    }
    f
}

/// Physical disk numbers backing a volume (`C:`). Spanned volumes return several.
pub fn volume_disks(letter: &str) -> Vec<u32> {
    let Some(h) = open_device(&format!(r"\\.\{letter}")) else { return Vec::new() };
    // VOLUME_DISK_EXTENTS: NumberOfDiskExtents(u32), pad(4), then DISK_EXTENT[] of 24 bytes:
    // DiskNumber(u32), pad(4), StartingOffset(i64), ExtentLength(i64)
    let mut out = vec![0u8; 8 + 24 * 16];
    let mut ret = 0u32;
    let ok = unsafe {
        DeviceIoControl(h.raw(), IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS, None, 0, Some(out.as_mut_ptr() as *mut core::ffi::c_void), out.len() as u32, Some(&mut ret), None)
    };
    if ok.is_err() {
        return Vec::new();
    }
    let n = u32_at(&out, 0).unwrap_or(0).min(16) as usize;
    let mut disks: Vec<u32> = (0..n).filter_map(|i| u32_at(&out, 8 + i * 24)).collect();
    disks.sort_unstable();
    disks.dedup();
    disks
}

fn classify(drive_type: u32, facts: Option<&DiskFacts>) -> DriveKind {
    match drive_type {
        4 => return DriveKind::Network,
        5 => return DriveKind::Optical,
        6 => return DriveKind::Virtual,
        _ => {}
    }
    let Some(f) = facts else {
        return if drive_type == 2 { DriveKind::Removable } else { DriveKind::Unknown };
    };
    match f.bus {
        Some(14) | Some(15) => return DriveKind::Virtual,
        Some(7) => return if drive_type == 2 || f.removable_media == Some(true) { DriveKind::UsbFlash } else { DriveKind::External },
        Some(12) | Some(13) => return DriveKind::Removable,
        Some(4) => return DriveKind::External,
        _ => {}
    }
    if drive_type == 2 {
        return DriveKind::Removable;
    }
    match (f.bus, f.seek_penalty) {
        (Some(17), _) => DriveKind::NvmeSsd,
        (_, Some(true)) => DriveKind::Hdd,
        (Some(11) | Some(3), Some(false)) => DriveKind::SataSsd,
        (_, Some(false)) => DriveKind::Ssd,
        _ => DriveKind::Unknown,
    }
}

impl DriveKind {
    pub fn is_ssd(self) -> bool {
        matches!(self, DriveKind::SataSsd | DriveKind::NvmeSsd | DriveKind::Ssd)
    }
    /// Default parallelism of filesystem enumeration / hashing for this media.
    pub fn default_concurrency(self) -> usize {
        match self {
            DriveKind::NvmeSsd => 6,
            DriveKind::SataSsd | DriveKind::Ssd => 3,
            DriveKind::Virtual => 2,
            // HDDs, USB, SD cards, network shares: one sequential reader (no random-read storms).
            _ => 1,
        }
    }
}

pub fn list() -> Vec<Drive> {
    let mut buf = vec![0u16; 512];
    let n = unsafe { GetLogicalDriveStringsW(Some(&mut buf)) } as usize;
    let sys = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into()).to_uppercase();
    let mut out = Vec::new();
    let mut facts_cache: std::collections::HashMap<u32, DiskFacts> = std::collections::HashMap::new();
    for root in String::from_utf16_lossy(&buf[..n.min(buf.len())]).split('\0').filter(|s| !s.is_empty()) {
        let root = root.to_string();
        let letter = root.trim_end_matches('\\').to_uppercase();
        let wroot = to_wide(&root);
        let dt = unsafe { GetDriveTypeW(PCWSTR(wroot.as_ptr())) };
        if dt <= 1 {
            continue;
        }
        let mut label = vec![0u16; 261];
        let mut fsname = vec![0u16; 261];
        let mut serial = 0u32;
        let mut flags = 0u32;
        let info_ok = unsafe { GetVolumeInformationW(PCWSTR(wroot.as_ptr()), Some(&mut label), Some(&mut serial), None, Some(&mut flags), Some(&mut fsname)) }.is_ok();
        let (mut total, mut free) = (0u64, 0u64);
        let space_ok = unsafe { GetDiskFreeSpaceExW(PCWSTR(wroot.as_ptr()), None, Some(&mut total), Some(&mut free)) }.is_ok();
        let ready = info_ok && space_ok;
        let disks = if matches!(dt, 2 | 3) && ready { volume_disks(&letter) } else { Vec::new() };
        for d in &disks {
            facts_cache.entry(*d).or_insert_with(|| disk_facts(*d));
        }
        let facts = disks.first().and_then(|d| facts_cache.get(d));
        let kind = classify(dt, facts);
        let used = total.saturating_sub(free);
        let drive_type = match dt {
            2 => "removable",
            3 => "fixed",
            4 => "network",
            5 => "optical",
            6 => "ramdisk",
            _ => "unknown",
        };
        let model = facts.and_then(|f| match (&f.vendor, &f.product) {
            (Some(v), Some(p)) if !p.starts_with(v.as_str()) => Some(format!("{v} {p}")),
            (_, Some(p)) => Some(p.clone()),
            (Some(v), None) => Some(v.clone()),
            _ => None,
        });
        out.push(Drive {
            root: root.clone(),
            label: if info_ok { from_wide(&label) } else { String::new() },
            kind,
            drive_type: drive_type.into(),
            file_system: info_ok.then(|| from_wide(&fsname)).filter(|s| !s.is_empty()),
            total,
            free,
            used,
            usage_pct: if total > 0 { used as f64 * 100.0 / total as f64 } else { 0.0 },
            ready,
            // FILE_READ_ONLY_VOLUME = 0x00080000
            read_only: info_ok && flags & 0x0008_0000 != 0,
            serial: info_ok.then_some(serial),
            bus_type: facts.and_then(|f| f.bus).map(|b| bus_name(b).to_string()),
            disk_numbers: disks,
            model,
            seek_penalty: facts.and_then(|f| f.seek_penalty),
            trim_enabled: facts.and_then(|f| f.trim),
            is_system: letter == sys,
            requires_consent: matches!(kind, DriveKind::Network | DriveKind::Removable | DriveKind::UsbFlash | DriveKind::External | DriveKind::Optical),
            status: if !ready {
                "not_ready".into()
            } else if info_ok && flags & 0x0008_0000 != 0 {
                "read_only".into()
            } else {
                "online".into()
            },
            letter,
        });
    }
    out
}

/// Media kind of the drive holding `path` (for concurrency decisions).
pub fn kind_for_path(path: &str, drives: &[Drive]) -> DriveKind {
    let p = path.to_uppercase();
    if p.starts_with(r"\\") {
        return DriveKind::Network;
    }
    drives.iter().find(|d| p.starts_with(&d.letter)).map(|d| d.kind).unwrap_or(DriveKind::Unknown)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_real_system_drive() {
        let drives = list();
        let sys = drives.iter().find(|d| d.is_system).expect("system drive must be detected");
        assert!(sys.ready && sys.total > 0 && sys.free <= sys.total);
        assert!(sys.file_system.is_some());
        assert!(!sys.requires_consent, "internal system drive is scanned without extra consent");
        eprintln!("{:#?}", drives);
    }

    #[test]
    fn classification_rules() {
        let nvme = DiskFacts { bus: Some(17), seek_penalty: Some(false), ..Default::default() };
        assert_eq!(classify(3, Some(&nvme)), DriveKind::NvmeSsd);
        let hdd = DiskFacts { bus: Some(11), seek_penalty: Some(true), ..Default::default() };
        assert_eq!(classify(3, Some(&hdd)), DriveKind::Hdd);
        let sata = DiskFacts { bus: Some(11), seek_penalty: Some(false), ..Default::default() };
        assert_eq!(classify(3, Some(&sata)), DriveKind::SataSsd);
        let usb = DiskFacts { bus: Some(7), removable_media: Some(true), ..Default::default() };
        assert_eq!(classify(2, Some(&usb)), DriveKind::UsbFlash);
        let usb_hdd = DiskFacts { bus: Some(7), removable_media: Some(false), ..Default::default() };
        assert_eq!(classify(3, Some(&usb_hdd)), DriveKind::External);
        let vhd = DiskFacts { bus: Some(15), ..Default::default() };
        assert_eq!(classify(3, Some(&vhd)), DriveKind::Virtual);
        assert_eq!(classify(4, None), DriveKind::Network);
        assert_eq!(DriveKind::Hdd.default_concurrency(), 1);
        assert!(DriveKind::NvmeSsd.default_concurrency() > DriveKind::SataSsd.default_concurrency());
    }
}
