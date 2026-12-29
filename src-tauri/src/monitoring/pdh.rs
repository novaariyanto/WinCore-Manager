//! Performance Data Helper counters for physical disk throughput and activity.

use crate::error::{AppError, AppResult};
use windows::core::w;
use windows::Win32::System::Performance::*;

pub struct DiskCounters {
    query: PDH_HQUERY,
    read: PDH_HCOUNTER,
    write: PDH_HCOUNTER,
    idle: PDH_HCOUNTER,
    /// Per-volume (LogicalDisk) counters, used by the Storage Optimizer drive cards.
    vol_read: Option<PDH_HCOUNTER>,
    vol_write: Option<PDH_HCOUNTER>,
    primed: bool,
}

/// Read/write throughput of one volume (e.g. `C:`).
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VolumeIo {
    pub volume: String,
    pub read_bps: f64,
    pub write_bps: f64,
}

// SAFETY: PDH handles are used only from the monitoring thread that owns this struct.
unsafe impl Send for DiskCounters {}

#[derive(Debug, Clone, Copy)]
pub struct DiskSample {
    pub read_bps: f64,
    pub write_bps: f64,
    pub active_pct: f64,
}

fn check(status: u32, what: &str) -> AppResult<()> {
    if status == 0 {
        Ok(())
    } else {
        Err(AppError::Win32 { code: status, message: format!("PDH {what}") })
    }
}

impl DiskCounters {
    pub fn new() -> AppResult<Self> {
        unsafe {
            let mut q = PDH_HQUERY::default();
            check(PdhOpenQueryW(None, 0, &mut q), "open")?;
            let mut s = DiskCounters {
                query: q,
                read: PDH_HCOUNTER::default(),
                write: PDH_HCOUNTER::default(),
                idle: PDH_HCOUNTER::default(),
                vol_read: None,
                vol_write: None,
                primed: false,
            };
            check(PdhAddEnglishCounterW(q, w!("\\PhysicalDisk(_Total)\\Disk Read Bytes/sec"), 0, &mut s.read), "read")?;
            check(PdhAddEnglishCounterW(q, w!("\\PhysicalDisk(_Total)\\Disk Write Bytes/sec"), 0, &mut s.write), "write")?;
            check(PdhAddEnglishCounterW(q, w!("\\PhysicalDisk(_Total)\\% Idle Time"), 0, &mut s.idle), "idle")?;
            // Optional: per-volume counters. Missing LogicalDisk counters do not disable the rest.
            let (mut vr, mut vw) = (PDH_HCOUNTER::default(), PDH_HCOUNTER::default());
            if PdhAddEnglishCounterW(q, w!("\\LogicalDisk(*)\\Disk Read Bytes/sec"), 0, &mut vr) == 0
                && PdhAddEnglishCounterW(q, w!("\\LogicalDisk(*)\\Disk Write Bytes/sec"), 0, &mut vw) == 0
            {
                s.vol_read = Some(vr);
                s.vol_write = Some(vw);
            }
            check(PdhCollectQueryData(q), "collect")?;
            Ok(s)
        }
    }

    fn value(c: PDH_HCOUNTER) -> Option<f64> {
        unsafe {
            let mut v = PDH_FMT_COUNTERVALUE::default();
            if PdhGetFormattedCounterValue(c, PDH_FMT(PDH_FMT_DOUBLE.0 | 0x8000), None, &mut v) == 0 && (v.CStatus == 0 || v.CStatus == 1) {
                Some(v.Anonymous.doubleValue)
            } else {
                None
            }
        }
    }

    pub fn collect(&mut self) -> AppResult<DiskSample> {
        unsafe { check(PdhCollectQueryData(self.query), "collect")? };
        if !self.primed {
            self.primed = true;
        }
        let idle = Self::value(self.idle).unwrap_or(100.0).clamp(0.0, 100.0);
        Ok(DiskSample {
            read_bps: Self::value(self.read).unwrap_or(0.0).max(0.0),
            write_bps: Self::value(self.write).unwrap_or(0.0).max(0.0),
            active_pct: (100.0 - idle).clamp(0.0, 100.0),
        })
    }
}

impl DiskCounters {
    fn array(c: PDH_HCOUNTER) -> Vec<(String, f64)> {
        let mut out = Vec::new();
        unsafe {
            let (mut size, mut count) = (0u32, 0u32);
            let fmt = PDH_FMT(PDH_FMT_DOUBLE.0 | 0x8000);
            let r = PdhGetFormattedCounterArrayW(c, fmt, &mut size, &mut count, None);
            if r != PDH_MORE_DATA || size == 0 {
                return out;
            }
            let mut buf = vec![0u8; size as usize];
            let items = buf.as_mut_ptr() as *mut PDH_FMT_COUNTERVALUE_ITEM_W;
            if PdhGetFormattedCounterArrayW(c, fmt, &mut size, &mut count, Some(items)) != 0 {
                return out;
            }
            for i in 0..count as usize {
                let it = &*items.add(i);
                let name = it.szName.to_string().unwrap_or_default();
                if name.len() == 2 && name.ends_with(':') && (it.FmtValue.CStatus == 0 || it.FmtValue.CStatus == 1) {
                    out.push((name, it.FmtValue.Anonymous.doubleValue.max(0.0)));
                }
            }
        }
        out
    }

    /// Per-volume throughput from the last `collect()`. Empty if unavailable.
    pub fn volumes(&self) -> Vec<VolumeIo> {
        let (Some(r), Some(w)) = (self.vol_read, self.vol_write) else { return Vec::new() };
        let writes: std::collections::HashMap<String, f64> = Self::array(w).into_iter().collect();
        Self::array(r)
            .into_iter()
            .map(|(v, rb)| VolumeIo { write_bps: writes.get(&v).copied().unwrap_or(0.0), volume: v, read_bps: rb })
            .collect()
    }
}

impl Drop for DiskCounters {
    fn drop(&mut self) {
        unsafe {
            PdhCloseQuery(self.query);
        }
    }
}
