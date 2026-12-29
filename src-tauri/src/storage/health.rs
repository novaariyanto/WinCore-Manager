//! Disk health from documented Windows interfaces:
//!
//! * Windows Storage Management API (WMI `root\Microsoft\Windows\Storage`):
//!   `MSFT_PhysicalDisk` (model, media/bus type, firmware, HealthStatus) — standard user;
//!   `MSFT_StorageReliabilityCounter` (temperature, wear, power-on hours, errors) — admin.
//! * NVMe SMART / Health Information log page (02h) via
//!   `IOCTL_STORAGE_QUERY_PROPERTY(StorageDeviceProtocolSpecificProperty)`.
//! * Device temperature via `StorageDeviceTemperatureProperty`.
//! * ATA SMART attributes via `SMART_RCV_DRIVE_DATA` (admin, SATA on standard drivers).
//!
//! No health percentage is invented: the only "life" figure shown is the NVMe
//! *Percentage Used* reported by the drive itself. ATA raw values are shown as raw; only a
//! few attributes whose raw value is a plain count across vendors (5, 197, 198) are
//! interpreted, and they only raise warnings.

use super::drives::{self, open_device, query_property};
use crate::database::Db;
use crate::error::AppResult;
use crate::utils::win::OwnedHandle;
use serde::Serialize;
use windows::core::{BSTR, PCWSTR};
use windows::Win32::System::Com::{CoCreateInstance, CoSetProxyBlanket, CLSCTX_INPROC_SERVER, EOAC_NONE, RPC_C_AUTHN_LEVEL_CALL, RPC_C_IMP_LEVEL_IMPERSONATE};
use windows::Win32::System::Variant::{VariantClear, VariantToStringAlloc, VariantToUInt64, VARIANT};
use windows::Win32::System::Wmi::{IWbemClassObject, IWbemLocator, WbemLocator, WBEM_FLAG_FORWARD_ONLY, WBEM_FLAG_RETURN_IMMEDIATELY, WBEM_INFINITE};
use windows::Win32::System::IO::DeviceIoControl;

#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct NvmeHealth {
    pub critical_warning: u8,
    pub critical_warning_flags: Vec<String>,
    pub temperature_c: Option<f64>,
    pub available_spare: u8,
    pub available_spare_threshold: u8,
    pub percentage_used: u8,
    pub data_read_bytes: u128,
    pub data_written_bytes: u128,
    pub power_cycles: u128,
    pub power_on_hours: u128,
    pub unsafe_shutdowns: u128,
    pub media_errors: u128,
    pub error_log_entries: u128,
    pub warning_temp_minutes: u32,
    pub critical_temp_minutes: u32,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SmartAttr {
    pub id: u8,
    pub name: String,
    pub current: u8,
    pub worst: u8,
    pub raw_hex: String,
    /// Only for attributes whose raw value is a plain count on all common drives.
    pub raw_count: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct DiskHealth {
    pub disk_number: u32,
    pub model: Option<String>,
    pub manufacturer: Option<String>,
    pub media_type: Option<String>,
    pub bus_type: Option<String>,
    pub firmware: Option<String>,
    pub size: Option<u64>,
    pub volumes: Vec<String>,
    /// healthy | warning | critical | unknown | unsupported
    pub status: String,
    pub status_reasons: Vec<String>,
    pub windows_health: Option<String>,
    pub temperature_c: Option<f64>,
    pub temperature_max_c: Option<f64>,
    pub temperature_warning_c: Option<f64>,
    pub temperature_critical_c: Option<f64>,
    pub power_on_hours: Option<u64>,
    pub power_cycles: Option<u64>,
    pub start_stop_cycles: Option<u64>,
    pub wear_pct: Option<u64>,
    pub read_errors_total: Option<u64>,
    pub read_errors_uncorrected: Option<u64>,
    pub write_errors_total: Option<u64>,
    pub write_errors_uncorrected: Option<u64>,
    pub reallocated_sectors: Option<u64>,
    pub pending_sectors: Option<u64>,
    pub uncorrectable_sectors: Option<u64>,
    pub nvme: Option<NvmeHealth>,
    pub smart: Vec<SmartAttr>,
    pub sources: Vec<String>,
    pub notes: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct HealthReport {
    pub disks: Vec<DiskHealth>,
    pub checked_at: i64,
    pub elevated: bool,
    pub notes: Vec<String>,
}

// ---------------------------------------------------------------------------------------
// WMI
// ---------------------------------------------------------------------------------------

type Row = std::collections::HashMap<String, Val>;

#[derive(Debug, Clone)]
pub enum Val {
    S(String),
    N(u64),
}

impl Val {
    fn n(&self) -> Option<u64> {
        match self {
            Val::N(n) => Some(*n),
            Val::S(s) => s.trim().parse().ok(),
        }
    }
    fn s(&self) -> String {
        match self {
            Val::S(s) => s.clone(),
            Val::N(n) => n.to_string(),
        }
    }
}

unsafe fn prop(o: &IWbemClassObject, name: &str) -> Option<Val> {
    let w = crate::utils::win::to_wide(name);
    let mut v = VARIANT::default();
    o.Get(PCWSTR(w.as_ptr()), 0, &mut v, None, None).ok()?;
    let out = if let Ok(n) = VariantToUInt64(&v) {
        Some(Val::N(n))
    } else if let Ok(p) = VariantToStringAlloc(&v) {
        let s = p.to_string().unwrap_or_default();
        windows::Win32::System::Com::CoTaskMemFree(Some(p.0 as *const core::ffi::c_void));
        Some(Val::S(s))
    } else {
        None
    };
    let _ = VariantClear(&mut v);
    out
}

/// Runs a WQL query. The calling thread must have COM initialized (MTA).
pub fn wmi_query(namespace: &str, wql: &str, props: &[&str]) -> AppResult<Vec<Row>> {
    unsafe {
        let loc: IWbemLocator = CoCreateInstance(&WbemLocator, None, CLSCTX_INPROC_SERVER)?;
        let svc = loc.ConnectServer(&BSTR::from(namespace), &BSTR::new(), &BSTR::new(), &BSTR::new(), 0, &BSTR::new(), None)?;
        CoSetProxyBlanket(&svc, 10, 0, PCWSTR::null(), RPC_C_AUTHN_LEVEL_CALL, RPC_C_IMP_LEVEL_IMPERSONATE, None, EOAC_NONE)?;
        let en = svc.ExecQuery(&BSTR::from("WQL"), &BSTR::from(wql), WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY, None)?;
        let mut out = Vec::new();
        loop {
            let mut objs: [Option<IWbemClassObject>; 1] = [None];
            let mut n = 0u32;
            let hr = en.Next(WBEM_INFINITE, &mut objs, &mut n);
            if hr.is_err() {
                return Err(windows::core::Error::from(hr).into());
            }
            if n == 0 {
                break;
            }
            let Some(o) = objs[0].take() else { break };
            let mut row = Row::new();
            for p in props {
                if let Some(v) = prop(&o, p) {
                    row.insert(p.to_string(), v);
                }
            }
            out.push(row);
            if out.len() > 256 {
                break;
            }
        }
        Ok(out)
    }
}

const NS_STORAGE: &str = r"ROOT\Microsoft\Windows\Storage";

fn media_name(m: u64) -> &'static str {
    match m {
        3 => "HDD",
        4 => "SSD",
        5 => "SCM",
        _ => "Unspecified",
    }
}

// ---------------------------------------------------------------------------------------
// IOCTL readers
// ---------------------------------------------------------------------------------------

fn le_u128(b: &[u8], off: usize) -> u128 {
    let mut a = [0u8; 16];
    if let Some(s) = b.get(off..off + 16) {
        a.copy_from_slice(s);
    }
    u128::from_le_bytes(a)
}

/// NVMe SMART / Health log (log page 02h). Returns None if the driver refuses.
pub fn nvme_health(disk: u32) -> Option<NvmeHealth> {
    let try_open = |access: u32| -> Option<OwnedHandle> {
        use windows::Win32::Storage::FileSystem::*;
        let w = crate::utils::win::to_wide(&format!(r"\\.\PhysicalDrive{disk}"));
        let h = unsafe { CreateFileW(PCWSTR(w.as_ptr()), access, FILE_SHARE_READ | FILE_SHARE_WRITE, None, OPEN_EXISTING, FILE_FLAGS_AND_ATTRIBUTES(0), None) }.ok()?;
        Some(OwnedHandle(h))
    };
    // query: PropertyId(4) QueryType(4) + STORAGE_PROTOCOL_SPECIFIC_DATA (10 x u32) + 512 data
    let mut buf = vec![0u8; 8 + 40 + 512];
    let w32 = |b: &mut [u8], off: usize, v: u32| b[off..off + 4].copy_from_slice(&v.to_le_bytes());
    w32(&mut buf, 0, 50); // StorageDeviceProtocolSpecificProperty
    w32(&mut buf, 4, 0); // PropertyStandardQuery
    w32(&mut buf, 8, 3); // ProtocolTypeNvme
    w32(&mut buf, 12, 2); // NVMeDataTypeLogPage
    w32(&mut buf, 16, 2); // log id 02h: SMART / Health Information
    w32(&mut buf, 20, 0);
    w32(&mut buf, 24, 40); // ProtocolDataOffset (from the start of the protocol data struct)
    w32(&mut buf, 28, 512); // ProtocolDataLength
    for access in [0u32, 0x8000_0000 | 0x4000_0000] {
        let Some(h) = try_open(access) else { continue };
        let mut ret = 0u32;
        let ok = unsafe {
            DeviceIoControl(
                h.raw(),
                0x002D_1400,
                Some(buf.as_ptr() as *const core::ffi::c_void),
                buf.len() as u32,
                Some(buf.as_mut_ptr() as *mut core::ffi::c_void),
                buf.len() as u32,
                Some(&mut ret),
                None,
            )
        };
        if ok.is_err() || (ret as usize) < 8 + 40 + 200 {
            continue;
        }
        // Output: STORAGE_PROTOCOL_DATA_DESCRIPTOR { Version, Size, ProtocolSpecificData }
        let off = u32::from_le_bytes([buf[24], buf[25], buf[26], buf[27]]) as usize;
        let d = &buf[8 + off..];
        let cw = d[0];
        let mut flags = Vec::new();
        for (bit, name) in [(0, "available spare below threshold"), (1, "temperature outside limits"), (2, "NVM subsystem reliability degraded"), (3, "media placed in read-only mode"), (4, "volatile memory backup failed")] {
            if cw & (1 << bit) != 0 {
                flags.push(name.to_string());
            }
        }
        let kelvin = u16::from_le_bytes([d[1], d[2]]) as f64;
        return Some(NvmeHealth {
            critical_warning: cw,
            critical_warning_flags: flags,
            temperature_c: (kelvin > 200.0).then(|| kelvin - 273.15),
            available_spare: d[3],
            available_spare_threshold: d[4],
            percentage_used: d[5],
            // Data units are thousands of 512-byte units.
            data_read_bytes: le_u128(d, 32) * 512_000,
            data_written_bytes: le_u128(d, 48) * 512_000,
            power_cycles: le_u128(d, 112),
            power_on_hours: le_u128(d, 128),
            unsafe_shutdowns: le_u128(d, 144),
            media_errors: le_u128(d, 160),
            error_log_entries: le_u128(d, 176),
            warning_temp_minutes: u32::from_le_bytes([d[192], d[193], d[194], d[195]]),
            critical_temp_minutes: u32::from_le_bytes([d[196], d[197], d[198], d[199]]),
        });
    }
    None
}

/// (current, warning threshold, critical threshold) in °C.
pub fn device_temperature(disk: u32) -> Option<(f64, Option<f64>, Option<f64>)> {
    let h = open_device(&format!(r"\\.\PhysicalDrive{disk}"))?;
    let b = query_property(&h, 52, 256)?;
    if b.len() < 28 {
        return None;
    }
    let i16_at = |o: usize| i16::from_le_bytes([b[o], b[o + 1]]);
    let count = u16::from_le_bytes([b[12], b[13]]);
    if count == 0 {
        return None;
    }
    let t = i16_at(26) as f64;
    let crit = i16_at(8);
    let warn = i16_at(10);
    (t > -40.0 && t < 150.0).then_some((t, (warn > 0).then_some(warn as f64), (crit > 0).then_some(crit as f64)))
}

fn smart_name(id: u8) -> &'static str {
    match id {
        1 => "Raw Read Error Rate",
        3 => "Spin-Up Time",
        4 => "Start/Stop Count",
        5 => "Reallocated Sectors Count",
        7 => "Seek Error Rate",
        9 => "Power-On Hours",
        10 => "Spin Retry Count",
        12 => "Power Cycle Count",
        177 => "Wear Leveling Count",
        187 => "Reported Uncorrectable Errors",
        188 => "Command Timeout",
        190 | 194 => "Temperature",
        196 => "Reallocation Event Count",
        197 => "Current Pending Sector Count",
        198 => "Offline Uncorrectable Sectors",
        199 => "UDMA CRC Error Count",
        231 => "SSD Life Left",
        233 => "Media Wearout Indicator",
        241 => "Total LBAs Written",
        242 => "Total LBAs Read",
        _ => "Vendor specific",
    }
}

/// ATA SMART attribute table (SATA, administrator, standard AHCI drivers).
pub fn ata_smart(disk: u32) -> Option<Vec<SmartAttr>> {
    use windows::Win32::Storage::FileSystem::*;
    let w = crate::utils::win::to_wide(&format!(r"\\.\PhysicalDrive{disk}"));
    let h = unsafe { CreateFileW(PCWSTR(w.as_ptr()), 0x8000_0000 | 0x4000_0000, FILE_SHARE_READ | FILE_SHARE_WRITE, None, OPEN_EXISTING, FILE_FLAGS_AND_ATTRIBUTES(0), None) }.ok()?;
    let h = OwnedHandle(h);
    // SENDCMDINPARAMS (pack 1): cBufferSize u32, IDEREGS[8], bDriveNumber, bReserved[3], dwReserved[4], bBuffer[1]
    let mut inp = vec![0u8; 33];
    inp[0..4].copy_from_slice(&512u32.to_le_bytes());
    inp[4] = 0xD0; // SMART READ DATA
    inp[5] = 1;
    inp[6] = 1;
    inp[7] = 0x4F;
    inp[8] = 0xC2;
    inp[9] = 0xA0;
    inp[10] = 0xB0; // SMART command
    let mut out = vec![0u8; 4 + 12 + 512];
    let mut ret = 0u32;
    unsafe {
        DeviceIoControl(h.raw(), 0x0007_C088, Some(inp.as_ptr() as *const core::ffi::c_void), inp.len() as u32, Some(out.as_mut_ptr() as *mut core::ffi::c_void), out.len() as u32, Some(&mut ret), None)
            .ok()?;
    }
    let data = &out[16..];
    let mut attrs = Vec::new();
    for i in 0..30 {
        let a = &data[2 + i * 12..2 + i * 12 + 12];
        let id = a[0];
        if id == 0 {
            continue;
        }
        let raw = &a[5..11];
        let raw_u = raw.iter().rev().fold(0u64, |acc, b| (acc << 8) | *b as u64);
        attrs.push(SmartAttr {
            id,
            name: smart_name(id).into(),
            current: a[3],
            worst: a[4],
            raw_hex: raw.iter().rev().map(|b| format!("{b:02X}")).collect(),
            raw_count: matches!(id, 5 | 197 | 198 | 12 | 4).then_some(raw_u & 0xFFFF_FFFF),
        });
    }
    (!attrs.is_empty()).then_some(attrs)
}

// ---------------------------------------------------------------------------------------
// Report
// ---------------------------------------------------------------------------------------

pub fn check(temp_warning_c: f64) -> HealthReport {
    let elevated = crate::utils::win::is_elevated();
    let vols = drives::list();
    let mut disks: std::collections::BTreeMap<u32, DiskHealth> = std::collections::BTreeMap::new();
    for v in &vols {
        for d in &v.disk_numbers {
            let e = disks.entry(*d).or_insert_with(|| DiskHealth { disk_number: *d, ..Default::default() });
            e.volumes.push(v.letter.clone());
        }
    }
    let mut report_notes = Vec::new();
    let pd = wmi_query(
        NS_STORAGE,
        "SELECT DeviceId, FriendlyName, Manufacturer, Model, MediaType, BusType, FirmwareVersion, Size, HealthStatus FROM MSFT_PhysicalDisk",
        &["DeviceId", "FriendlyName", "Manufacturer", "Model", "MediaType", "BusType", "FirmwareVersion", "Size", "HealthStatus"],
    );
    match &pd {
        Ok(rows) => {
            for r in rows {
                let Some(id) = r.get("DeviceId").and_then(|v| v.n()) else { continue };
                let e = disks.entry(id as u32).or_insert_with(|| DiskHealth { disk_number: id as u32, ..Default::default() });
                e.model = r.get("FriendlyName").or(r.get("Model")).map(|v| v.s()).filter(|s| !s.is_empty());
                e.manufacturer = r.get("Manufacturer").map(|v| v.s()).filter(|s| !s.trim().is_empty());
                e.media_type = r.get("MediaType").and_then(|v| v.n()).map(|m| media_name(m).into());
                e.bus_type = r.get("BusType").and_then(|v| v.n()).map(|b| drives::bus_name(b as u32).into());
                e.firmware = r.get("FirmwareVersion").map(|v| v.s()).filter(|s| !s.trim().is_empty());
                e.size = r.get("Size").and_then(|v| v.n());
                e.windows_health = r.get("HealthStatus").and_then(|v| v.n()).map(|h| match h {
                    0 => "healthy".into(),
                    1 => "warning".into(),
                    2 => "unhealthy".into(),
                    _ => "unknown".into(),
                });
                e.sources.push("Windows Storage API (MSFT_PhysicalDisk)".into());
            }
        }
        Err(err) => report_notes.push(format!("Windows Storage Management API unavailable: {err}")),
    }
    let rel = wmi_query(
        NS_STORAGE,
        "SELECT DeviceId, Temperature, TemperatureMax, Wear, PowerOnHours, StartStopCycleCount, ReadErrorsTotal, ReadErrorsUncorrected, WriteErrorsTotal, WriteErrorsUncorrected FROM MSFT_StorageReliabilityCounter",
        &["DeviceId", "Temperature", "TemperatureMax", "Wear", "PowerOnHours", "StartStopCycleCount", "ReadErrorsTotal", "ReadErrorsUncorrected", "WriteErrorsTotal", "WriteErrorsUncorrected"],
    );
    match &rel {
        Ok(rows) if !rows.is_empty() => {
            for r in rows {
                let Some(id) = r.get("DeviceId").and_then(|v| v.n()) else { continue };
                let Some(e) = disks.get_mut(&(id as u32)) else { continue };
                let g = |k: &str| r.get(k).and_then(|v| v.n());
                e.temperature_c = g("Temperature").filter(|t| *t > 0 && *t < 150).map(|t| t as f64);
                e.temperature_max_c = g("TemperatureMax").filter(|t| *t > 0 && *t < 150).map(|t| t as f64);
                e.wear_pct = g("Wear");
                e.power_on_hours = g("PowerOnHours");
                e.start_stop_cycles = g("StartStopCycleCount");
                e.read_errors_total = g("ReadErrorsTotal");
                e.read_errors_uncorrected = g("ReadErrorsUncorrected");
                e.write_errors_total = g("WriteErrorsTotal");
                e.write_errors_uncorrected = g("WriteErrorsUncorrected");
                e.sources.push("Storage reliability counters".into());
            }
        }
        _ => report_notes.push(if elevated {
            "Storage reliability counters are not provided by these drives / drivers.".into()
        } else {
            "Reliability counters (wear, errors, power-on hours) require administrator rights.".into()
        }),
    }
    for (num, e) in disks.iter_mut() {
        let bus = e.bus_type.clone().or_else(|| drives::disk_facts(*num).bus.map(|b| drives::bus_name(b).to_string()));
        e.bus_type = bus.clone();
        if e.model.is_none() {
            let f = drives::disk_facts(*num);
            e.model = f.product.clone();
        }
        if let Some((t, w, c)) = device_temperature(*num) {
            e.temperature_c = e.temperature_c.or(Some(t));
            e.temperature_warning_c = w;
            e.temperature_critical_c = c;
            e.sources.push("Device temperature property".into());
        }
        if bus.as_deref() == Some("NVMe") {
            match nvme_health(*num) {
                Some(n) => {
                    e.temperature_c = e.temperature_c.or(n.temperature_c);
                    e.power_on_hours = e.power_on_hours.or(Some(n.power_on_hours.min(u64::MAX as u128) as u64));
                    e.power_cycles = Some(n.power_cycles.min(u64::MAX as u128) as u64);
                    e.sources.push("NVMe SMART / Health log".into());
                    e.nvme = Some(n);
                }
                None => e.notes.push("NVMe health log not available through this driver.".into()),
            }
        } else if matches!(bus.as_deref(), Some("SATA") | Some("ATA")) {
            if elevated {
                match ata_smart(*num) {
                    Some(a) => {
                        let raw = |id: u8| a.iter().find(|x| x.id == id).and_then(|x| x.raw_count);
                        e.reallocated_sectors = raw(5);
                        e.pending_sectors = raw(197);
                        e.uncorrectable_sectors = raw(198);
                        e.power_cycles = e.power_cycles.or(raw(12));
                        e.smart = a;
                        e.sources.push("ATA SMART attributes".into());
                    }
                    None => e.notes.push("ATA SMART data not available (driver or controller does not pass it through).".into()),
                }
            } else {
                e.notes.push("ATA SMART attributes require administrator rights.".into());
            }
        } else if matches!(bus.as_deref(), Some("USB")) {
            e.notes.push("USB enclosures usually do not pass SMART data through.".into());
        }
        evaluate(e, temp_warning_c);
    }
    HealthReport { disks: disks.into_values().collect(), checked_at: crate::utils::time::now_ms(), elevated, notes: report_notes }
}

/// Status rules. Only conditions defined by the standard or reported by Windows are used.
pub fn evaluate(e: &mut DiskHealth, temp_warning_c: f64) {
    let mut crit = Vec::new();
    let mut warn = Vec::new();
    if e.windows_health.as_deref() == Some("unhealthy") {
        crit.push("Windows reports the disk as unhealthy".to_string());
    }
    if e.windows_health.as_deref() == Some("warning") {
        warn.push("Windows reports a health warning".to_string());
    }
    if let Some(n) = &e.nvme {
        if n.critical_warning & 0b0000_1101 != 0 {
            crit.push(format!("NVMe critical warning: {}", n.critical_warning_flags.join(", ")));
        } else if n.critical_warning != 0 {
            warn.push(format!("NVMe warning: {}", n.critical_warning_flags.join(", ")));
        }
        if n.percentage_used >= 100 {
            crit.push(format!("drive reports {}% of rated endurance used", n.percentage_used));
        } else if n.percentage_used >= 90 {
            warn.push(format!("drive reports {}% of rated endurance used", n.percentage_used));
        }
        if n.available_spare_threshold > 0 && n.available_spare <= n.available_spare_threshold.saturating_add(10) {
            warn.push(format!("available spare {}% (threshold {}%)", n.available_spare, n.available_spare_threshold));
        }
        if n.media_errors > 0 {
            warn.push(format!("{} media / data integrity errors", n.media_errors));
        }
    }
    if let Some(n) = e.reallocated_sectors.filter(|n| *n > 0) {
        warn.push(format!("{n} reallocated sectors"));
    }
    if let Some(n) = e.pending_sectors.filter(|n| *n > 0) {
        warn.push(format!("{n} sectors pending reallocation"));
    }
    if let Some(n) = e.uncorrectable_sectors.filter(|n| *n > 0) {
        warn.push(format!("{n} offline uncorrectable sectors"));
    }
    if let Some(n) = e.read_errors_uncorrected.filter(|n| *n > 0) {
        warn.push(format!("{n} uncorrected read errors"));
    }
    if let Some(n) = e.write_errors_uncorrected.filter(|n| *n > 0) {
        warn.push(format!("{n} uncorrected write errors"));
    }
    if let Some(t) = e.temperature_c {
        let limit = e.temperature_critical_c.unwrap_or(f64::MAX);
        if t >= limit {
            crit.push(format!("temperature {t:.0} °C at or above the drive's critical limit"));
        } else if t >= temp_warning_c || e.temperature_warning_c.map(|w| t >= w).unwrap_or(false) {
            warn.push(format!("temperature {t:.0} °C"));
        }
    }
    let has_indicator = e.windows_health.as_deref().map(|h| h != "unknown").unwrap_or(false) || e.nvme.is_some() || !e.smart.is_empty() || e.wear_pct.is_some();
    e.status = if !crit.is_empty() {
        "critical"
    } else if !warn.is_empty() {
        "warning"
    } else if has_indicator {
        "healthy"
    } else if e.sources.is_empty() {
        "unsupported"
    } else {
        "unknown"
    }
    .into();
    e.status_reasons = crit.into_iter().chain(warn).collect();
}

pub fn save(db: &Db, r: &HealthReport) -> AppResult<()> {
    db.tx(|tx| {
        let mut st = tx.prepare_cached(
            "INSERT INTO storage_health_history(ts,disk_id,model,status,temperature_c,percentage_used,power_on_hours,data_written,data_read,media_errors) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)",
        )?;
        for d in &r.disks {
            st.execute(rusqlite::params![
                r.checked_at,
                format!("disk{}", d.disk_number),
                d.model,
                d.status,
                d.temperature_c,
                d.nvme.as_ref().map(|n| n.percentage_used as f64).or(d.wear_pct.map(|w| w as f64)),
                d.power_on_hours.map(|v| v as i64),
                d.nvme.as_ref().map(|n| (n.data_written_bytes / 1_000_000) as i64),
                d.nvme.as_ref().map(|n| (n.data_read_bytes / 1_000_000) as i64),
                d.nvme.as_ref().map(|n| n.media_errors.min(i64::MAX as u128) as i64)
            ])?;
        }
        Ok(())
    })
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HealthPoint {
    pub ts: i64,
    pub disk_id: String,
    pub status: String,
    pub temperature_c: Option<f64>,
    pub percentage_used: Option<f64>,
}

pub fn history(db: &Db, days: u32) -> AppResult<Vec<HealthPoint>> {
    let cutoff = crate::utils::time::now_ms() - days as i64 * 86_400_000;
    db.with(|c| {
        let mut st = c.prepare_cached("SELECT ts,disk_id,status,temperature_c,percentage_used FROM storage_health_history WHERE ts>=?1 ORDER BY ts")?;
        let r = st
            .query_map([cutoff], |r| Ok(HealthPoint { ts: r.get(0)?, disk_id: r.get(1)?, status: r.get(2)?, temperature_c: r.get(3)?, percentage_used: r.get(4)? }))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(r)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_rules() {
        let mut d = DiskHealth::default();
        evaluate(&mut d, 60.0);
        assert_eq!(d.status, "unsupported", "no data -> unsupported, never 'healthy'");
        d.sources.push("x".into());
        evaluate(&mut d, 60.0);
        assert_eq!(d.status, "unknown");
        d.windows_health = Some("healthy".into());
        evaluate(&mut d, 60.0);
        assert_eq!(d.status, "healthy");
        d.temperature_c = Some(65.0);
        evaluate(&mut d, 60.0);
        assert_eq!(d.status, "warning");
        d.nvme = Some(NvmeHealth { critical_warning: 0b100, critical_warning_flags: vec!["NVM subsystem reliability degraded".into()], ..Default::default() });
        evaluate(&mut d, 60.0);
        assert_eq!(d.status, "critical");
    }

    #[test]
    fn real_machine_health_report() {
        let _com = crate::utils::win::ComGuard::new();
        let r = check(60.0);
        eprintln!("{:#?}", r);
        assert!(!r.disks.is_empty(), "at least the system disk is listed");
        for d in &r.disks {
            assert!(["healthy", "warning", "critical", "unknown", "unsupported"].contains(&d.status.as_str()));
        }
    }
}
