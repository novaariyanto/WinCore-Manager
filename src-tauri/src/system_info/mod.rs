//! Static system information. Uses the registry (CurrentVersion, BIOS), DXGI, IP Helper,
//! TPM Base Services and sysinfo. No WMI polling. Missing values are reported as None and the
//! UI renders them as "Unavailable".

use crate::utils::registry::{read_string, read_u32, Hive};
use serde::Serialize;
use sysinfo::{Disks, System};
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIFactory1};
use windows::Win32::NetworkManagement::IpHelper::{GetAdaptersAddresses, GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_MULTICAST, IP_ADAPTER_ADDRESSES_LH};
use windows::Win32::Networking::WinSock::{AF_INET, AF_INET6, AF_UNSPEC, SOCKADDR_IN, SOCKADDR_IN6};

#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct GpuInfo {
    pub name: String,
    pub dedicated_memory: u64,
    pub shared_memory: u64,
    pub vendor_id: u32,
}

#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct StorageInfo {
    pub name: String,
    pub mount_point: String,
    pub file_system: String,
    pub kind: String,
    pub total: u64,
    pub available: u64,
    pub removable: bool,
}

#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct NetAdapter {
    pub name: String,
    pub description: String,
    pub mac: Option<String>,
    pub ipv4: Vec<String>,
    pub ipv6: Vec<String>,
    pub up: bool,
    pub speed_mbps: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct SystemInfo {
    pub computer_name: Option<String>,
    pub windows_edition: Option<String>,
    pub windows_version: Option<String>,
    pub windows_build: Option<String>,
    pub architecture: String,
    pub processor: Option<String>,
    pub physical_cores: Option<usize>,
    pub logical_processors: usize,
    pub total_ram: u64,
    pub available_ram: u64,
    pub motherboard: Option<String>,
    pub system_model: Option<String>,
    pub bios_vendor: Option<String>,
    pub bios_version: Option<String>,
    pub bios_date: Option<String>,
    pub firmware_type: Option<String>,
    pub gpus: Vec<GpuInfo>,
    pub storage: Vec<StorageInfo>,
    pub network: Vec<NetAdapter>,
    pub battery_present: bool,
    pub battery_percent: Option<u8>,
    pub secure_boot: Option<bool>,
    pub tpm: Option<String>,
    pub is_admin: bool,
    pub boot_time: Option<u64>,
}

const CV: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion";
const BIOS: &str = r"HARDWARE\DESCRIPTION\System\BIOS";

pub fn collect() -> SystemInfo {
    let mut sys = System::new().ok();
    if let Some(s) = sys.as_mut() {
        s.refresh_memory();
        s.refresh_cpu_list(sysinfo::CpuRefreshKind::nothing());
    }
    let build = read_string(Hive::LocalMachine, CV, "CurrentBuildNumber");
    let ubr = read_u32(Hive::LocalMachine, CV, "UBR");
    let build_num: u32 = build.as_deref().and_then(|b| b.parse().ok()).unwrap_or(0);
    // ProductName still says "Windows 10" on Windows 11; correct it by build number.
    let edition = read_string(Hive::LocalMachine, CV, "ProductName").map(|p| if build_num >= 22000 { p.replace("Windows 10", "Windows 11") } else { p });
    let bm = |n| read_string(Hive::LocalMachine, BIOS, n);
    let motherboard = match (bm("BaseBoardManufacturer"), bm("BaseBoardProduct")) {
        (Some(a), Some(b)) => Some(format!("{a} {b}")),
        (a, b) => a.or(b),
    };
    let system_model = match (bm("SystemManufacturer"), bm("SystemProductName")) {
        (Some(a), Some(b)) => Some(format!("{a} {b}")),
        (a, b) => a.or(b),
    };
    let firmware = read_u32(Hive::LocalMachine, r"SYSTEM\CurrentControlSet\Control", "PEFirmwareType").map(|t| match t {
        1 => "BIOS (Legacy)".to_string(),
        2 => "UEFI".to_string(),
        _ => "Unknown".to_string(),
    });
    let secure_boot = read_u32(Hive::LocalMachine, r"SYSTEM\CurrentControlSet\Control\SecureBoot\State", "UEFISecureBootEnabled").map(|v| v == 1);
    let bat = crate::monitoring::battery();

    SystemInfo {
        computer_name: System::host_name().ok(),
        windows_edition: edition,
        windows_version: read_string(Hive::LocalMachine, CV, "DisplayVersion").or_else(|| read_string(Hive::LocalMachine, CV, "ReleaseId")),
        windows_build: build.map(|b| match ubr {
            Some(u) => format!("{b}.{u}"),
            None => b,
        }),
        architecture: System::cpu_arch(),
        processor: sys.as_ref().and_then(|s| s.cpus().first().map(|c| c.brand().trim().to_string())).filter(|s| !s.is_empty()),
        physical_cores: System::physical_core_count().ok(),
        logical_processors: sys.as_ref().map(|s| s.cpus().len()).unwrap_or(0),
        total_ram: sys.as_ref().map(|s| s.total_memory()).unwrap_or(0),
        available_ram: sys.as_ref().map(|s| s.available_memory()).unwrap_or(0),
        motherboard,
        system_model,
        bios_vendor: bm("BIOSVendor"),
        bios_version: bm("BIOSVersion"),
        bios_date: bm("BIOSReleaseDate"),
        firmware_type: firmware,
        gpus: gpus(),
        storage: storage(),
        network: adapters(),
        battery_present: bat.present,
        battery_percent: bat.percent,
        secure_boot,
        tpm: tpm(),
        is_admin: crate::utils::win::is_elevated(),
        boot_time: System::boot_time().ok(),
    }
}

fn gpus() -> Vec<GpuInfo> {
    let mut out = Vec::new();
    unsafe {
        let Ok(f) = CreateDXGIFactory1::<IDXGIFactory1>() else { return out };
        let mut i = 0;
        while let Ok(a) = f.EnumAdapters1(i) {
            i += 1;
            let Ok(d) = a.GetDesc1() else { continue };
            // Skip the software "Microsoft Basic Render Driver" (DXGI_ADAPTER_FLAG_SOFTWARE = 2).
            if d.Flags & 2 != 0 {
                continue;
            }
            out.push(GpuInfo {
                name: crate::utils::win::from_wide(&d.Description),
                dedicated_memory: d.DedicatedVideoMemory as u64,
                shared_memory: d.SharedSystemMemory as u64,
                vendor_id: d.VendorId,
            });
        }
    }
    out
}

fn storage() -> Vec<StorageInfo> {
    let Ok(disks) = Disks::new_with_refreshed_list() else { return Vec::new() };
    disks
        .iter()
        .map(|d| StorageInfo {
            name: d.name().to_string_lossy().to_string(),
            mount_point: d.mount_point().to_string_lossy().to_string(),
            file_system: d.file_system().to_string_lossy().to_string(),
            kind: format!("{:?}", d.kind()),
            total: d.total_space(),
            available: d.available_space(),
            removable: d.is_removable(),
        })
        .collect()
}

fn adapters() -> Vec<NetAdapter> {
    let mut out = Vec::new();
    unsafe {
        let mut size: u32 = 16 * 1024;
        let mut buf: Vec<u8>;
        loop {
            buf = vec![0u8; size as usize];
            let r = GetAdaptersAddresses(
                AF_UNSPEC.0 as u32,
                GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST,
                None,
                Some(buf.as_mut_ptr() as *mut IP_ADAPTER_ADDRESSES_LH),
                &mut size,
            );
            if r == 111 {
                continue; // ERROR_BUFFER_OVERFLOW
            }
            if r != 0 {
                return out;
            }
            break;
        }
        let mut p = buf.as_ptr() as *const IP_ADAPTER_ADDRESSES_LH;
        while !p.is_null() {
            let a = &*p;
            // IF_TYPE_SOFTWARE_LOOPBACK = 24
            if a.IfType != 24 {
                let mut ipv4 = Vec::new();
                let mut ipv6 = Vec::new();
                let mut u = a.FirstUnicastAddress;
                while !u.is_null() {
                    let sa = (*u).Address.lpSockaddr;
                    if !sa.is_null() {
                        if (*sa).sa_family == AF_INET {
                            let s = &*(sa as *const SOCKADDR_IN);
                            let b = s.sin_addr.S_un.S_un_b;
                            ipv4.push(format!("{}.{}.{}.{}", b.s_b1, b.s_b2, b.s_b3, b.s_b4));
                        } else if (*sa).sa_family == AF_INET6 {
                            let s = &*(sa as *const SOCKADDR_IN6);
                            let ip = std::net::Ipv6Addr::from(s.sin6_addr.u.Byte);
                            ipv6.push(ip.to_string());
                        }
                    }
                    u = (*u).Next;
                }
                let mac = (a.PhysicalAddressLength > 0)
                    .then(|| a.PhysicalAddress[..a.PhysicalAddressLength as usize].iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join("-"));
                out.push(NetAdapter {
                    name: crate::utils::win::pwstr_to_string(a.FriendlyName),
                    description: crate::utils::win::pwstr_to_string(a.Description),
                    mac,
                    ipv4,
                    ipv6,
                    up: a.OperStatus.0 == 1,
                    speed_mbps: (a.TransmitLinkSpeed != u64::MAX && a.TransmitLinkSpeed > 0).then_some(a.TransmitLinkSpeed / 1_000_000),
                });
            }
            p = a.Next;
        }
    }
    out
}

fn tpm() -> Option<String> {
    use windows::Win32::System::TpmBaseServices::{Tbsi_GetDeviceInfo, TPM_DEVICE_INFO};
    unsafe {
        let mut info = TPM_DEVICE_INFO::default();
        let r = Tbsi_GetDeviceInfo(std::mem::size_of::<TPM_DEVICE_INFO>() as u32, &mut info as *mut _ as *mut _);
        if r != 0 {
            return Some("Not detected".into());
        }
        Some(match info.tpmVersion {
            1 => "TPM 1.2".into(),
            2 => "TPM 2.0".into(),
            v => format!("TPM (version {v})"),
        })
    }
}

/// Plain-text export.
pub fn to_text(s: &SystemInfo) -> String {
    fn o<T: std::fmt::Display>(v: &Option<T>) -> String {
        v.as_ref().map(|x| x.to_string()).unwrap_or_else(|| "Unavailable".into())
    }
    let gb = |b: u64| format!("{:.1} GB", b as f64 / 1_073_741_824.0);
    let mut t = String::new();
    t.push_str("WinCore Manager - System Information\n");
    t.push_str(&format!("Generated: {}\n\n", crate::utils::time::now_rfc3339()));
    t.push_str(&format!("Computer name : {}\n", o(&s.computer_name)));
    t.push_str(&format!("Edition       : {}\n", o(&s.windows_edition)));
    t.push_str(&format!("Version       : {}\n", o(&s.windows_version)));
    t.push_str(&format!("Build         : {}\n", o(&s.windows_build)));
    t.push_str(&format!("Architecture  : {}\n", s.architecture));
    t.push_str(&format!("Processor     : {}\n", o(&s.processor)));
    t.push_str(&format!("Cores/Threads : {} / {}\n", o(&s.physical_cores), s.logical_processors));
    t.push_str(&format!("RAM           : {} total, {} available\n", gb(s.total_ram), gb(s.available_ram)));
    t.push_str(&format!("System model  : {}\n", o(&s.system_model)));
    t.push_str(&format!("Motherboard   : {}\n", o(&s.motherboard)));
    t.push_str(&format!("BIOS          : {} {} ({})\n", o(&s.bios_vendor), o(&s.bios_version), o(&s.bios_date)));
    t.push_str(&format!("Firmware      : {}\n", o(&s.firmware_type)));
    t.push_str(&format!("Secure Boot   : {}\n", s.secure_boot.map(|b| if b { "On" } else { "Off" }).unwrap_or("Unavailable")));
    t.push_str(&format!("TPM           : {}\n", o(&s.tpm)));
    t.push_str(&format!("Battery       : {}\n", if s.battery_present { format!("{}%", o(&s.battery_percent)) } else { "Not present".into() }));
    t.push_str("\nGPUs:\n");
    for g in &s.gpus {
        t.push_str(&format!("  - {} ({} dedicated)\n", g.name, gb(g.dedicated_memory)));
    }
    t.push_str("\nStorage:\n");
    for d in &s.storage {
        t.push_str(&format!("  - {} {} [{}] {} free of {}\n", d.mount_point, d.name, d.file_system, gb(d.available), gb(d.total)));
    }
    t.push_str("\nNetwork adapters:\n");
    for n in &s.network {
        t.push_str(&format!("  - {} ({}) {} IPv4: {}\n", n.name, n.description, if n.up { "up" } else { "down" }, n.ipv4.join(", ")));
    }
    t
}

#[cfg(test)]
mod tests {
    #[test]
    fn collects_real_info() {
        let s = super::collect();
        assert!(s.windows_build.is_some());
        assert!(s.logical_processors > 0);
        assert!(s.total_ram > 0);
        assert!(!super::to_text(&s).is_empty());
    }
}
