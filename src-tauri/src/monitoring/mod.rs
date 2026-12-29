//! System monitoring: CPU, memory, commit, disk, network, GPU, battery, temperature.
//!
//! Real-time samples live in a bounded ring buffer; per-minute aggregates are written to
//! SQLite (`performance_history`) and pruned according to the retention policy.

pub mod pdh;

use crate::database::Db;
use crate::error::AppResult;
use rusqlite::params;
use serde::Serialize;
use std::collections::VecDeque;
use std::time::Instant;
use sysinfo::{Components, Gpus, Networks, System};

/// sysinfo's GPU collector holds a PDH query handle, which is not `Send` by type. PDH query
/// handles are not thread-affine; the collector is only ever touched behind the Monitor mutex.
struct SendGpus(Gpus);
// SAFETY: access is serialized by the `Mutex<Monitor>` in AppState; PDH handles may be used
// from any thread as long as calls are not concurrent.
unsafe impl Send for SendGpus {}

use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows::Win32::System::ProcessStatus::{GetPerformanceInfo, PERFORMANCE_INFORMATION};

pub const RING_CAPACITY: usize = 3600;

#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Battery {
    pub present: bool,
    pub percent: Option<u8>,
    pub charging: bool,
    pub ac_online: Option<bool>,
    pub seconds_left: Option<u32>,
    pub saver_on: bool,
}

#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct GpuSample {
    pub name: String,
    pub usage: Option<f32>,
    pub memory_used: Option<u64>,
    pub memory_total: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Metrics {
    pub ts: i64,
    pub cpu: f32,
    pub cpu_cores: Vec<f32>,
    pub cpu_freq_mhz: Option<u64>,
    pub cpu_temp_c: Option<f32>,
    pub ram_total: u64,
    pub ram_used: u64,
    pub ram_available: u64,
    pub commit_used: u64,
    pub commit_limit: u64,
    pub disk_read_bps: Option<f64>,
    pub disk_write_bps: Option<f64>,
    pub disk_active_pct: Option<f64>,
    pub net_rx_bps: Option<f64>,
    pub net_tx_bps: Option<f64>,
    pub gpu: Vec<GpuSample>,
    pub gpu_usage: Option<f32>,
    pub battery: Battery,
    pub uptime_secs: u64,
    pub process_count: usize,
}

/// Compact sample kept in the ring buffer and returned for charts.
#[derive(Debug, Clone, Copy, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Point {
    pub ts: i64,
    pub cpu: f32,
    pub ram_used: u64,
    pub ram_total: u64,
    pub commit_used: u64,
    pub disk_read: f64,
    pub disk_write: f64,
    pub disk_active: f64,
    pub net_rx: f64,
    pub net_tx: f64,
    pub gpu: f32,
    pub process_count: u32,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Availability {
    pub cpu_temp: Option<String>,
    pub gpu: Option<String>,
    pub gpu_temp: String,
    pub disk_counters: Option<String>,
    pub battery: Option<String>,
    pub process_network: String,
}

pub struct Monitor {
    networks: Networks,
    components: Option<Components>,
    gpus: Option<SendGpus>,
    pdh: Option<pdh::DiskCounters>,
    last_net: Option<Instant>,
    pub ring: VecDeque<Point>,
    minute_acc: Vec<Point>,
    minute_start: i64,
    pub latest: Metrics,
    /// Per-volume read/write throughput (shared with the Storage Optimizer).
    pub volume_io: Vec<pdh::VolumeIo>,
    pub volume_io_wanted: bool,
    pub gpu_enabled: bool,
    pub net_enabled: bool,
    temp_checked_at: Option<Instant>,
}

impl Monitor {
    pub fn new(gpu_enabled: bool, net_enabled: bool) -> Self {
        // Temperature sensors are read through WMI by sysinfo; probe once and keep only if present.
        let components = Components::new_with_refreshed_list().ok().filter(|c| c.iter().any(|x| x.temperature().is_some()));
        Monitor {
            networks: Networks::new_with_refreshed_list().unwrap_or_else(|_| Networks::new().expect("networks")),
            components,
            gpus: if gpu_enabled { Gpus::new_with_refreshed_list().ok().map(SendGpus) } else { None },
            pdh: pdh::DiskCounters::new().ok(),
            last_net: Some(Instant::now()),
            ring: VecDeque::with_capacity(RING_CAPACITY),
            minute_acc: Vec::with_capacity(64),
            minute_start: 0,
            latest: Metrics::default(),
            volume_io: Vec::new(),
            volume_io_wanted: false,
            gpu_enabled,
            net_enabled,
            temp_checked_at: None,
        }
    }

    pub fn availability(&self) -> Availability {
        Availability {
            cpu_temp: self
                .components
                .is_none()
                .then(|| "No temperature sensor is exposed to Windows (ACPI thermal zone / WMI). Many systems only expose it to vendor tools.".into()),
            gpu: if !self.gpu_enabled {
                Some("GPU monitoring is disabled in Settings".into())
            } else if self.gpus.as_ref().map(|g| g.0.is_empty()).unwrap_or(true) {
                Some("No GPU performance counters available (requires a WDDM 2.x driver)".into())
            } else {
                None
            },
            gpu_temp: "GPU temperature is not exposed through a documented Windows API; vendor SDKs are required".into(),
            disk_counters: self.pdh.is_none().then(|| "PhysicalDisk performance counters are unavailable (disabled or corrupted perf counters)".into()),
            battery: (!self.latest.battery.present).then(|| "No battery detected".into()),
            process_network: "Per-process network usage requires ETW kernel tracing (administrator); not collected".into(),
        }
    }

    pub fn sample(&mut self, sys: &mut System, process_count: usize) {
        sys.refresh_cpu_usage();
        sys.refresh_memory();
        let now_ms = crate::utils::time::now_ms();
        let cores: Vec<f32> = sys.cpus().iter().map(|c| c.usage()).collect();
        let freq = sys.cpus().iter().map(|c| c.frequency()).max().filter(|f| *f > 0);

        let mut perf = PERFORMANCE_INFORMATION { cb: std::mem::size_of::<PERFORMANCE_INFORMATION>() as u32, ..Default::default() };
        let (commit_used, commit_limit) = unsafe {
            if GetPerformanceInfo(&mut perf, perf.cb).is_ok() {
                ((perf.CommitTotal * perf.PageSize) as u64, (perf.CommitLimit * perf.PageSize) as u64)
            } else {
                (0, 0)
            }
        };

        let (rx, tx) = if self.net_enabled {
            let elapsed = self.last_net.map(|t| t.elapsed().as_secs_f64()).unwrap_or(1.0).max(0.05);
            self.networks.refresh(true);
            self.last_net = Some(Instant::now());
            let (r, t) = self
                .networks
                .iter()
                .filter(|(name, _)| {
                    let n = name.to_string_lossy().to_lowercase();
                    !n.contains("loopback") && !n.contains("isatap") && !n.contains("teredo")
                })
                .fold((0u64, 0u64), |(r, t), (_, d)| (r + d.received(), t + d.transmitted()));
            (Some(r as f64 / elapsed), Some(t as f64 / elapsed))
        } else {
            (None, None)
        };

        let disk = self.pdh.as_mut().and_then(|p| p.collect().ok());
        // Per-volume figures only while the Storage Optimizer page needs them (cheap otherwise).
        if self.volume_io_wanted {
            self.volume_io = self.pdh.as_ref().map(|p| p.volumes()).unwrap_or_default();
        }

        let mut gpu_samples = Vec::new();
        if self.gpu_enabled {
            if let Some(SendGpus(g)) = self.gpus.as_mut() {
                g.refresh(true);
                for x in g.iter() {
                    gpu_samples.push(GpuSample {
                        name: x.model().unwrap_or("GPU").to_string(),
                        usage: x.usage(),
                        memory_used: x.used_memory(),
                        memory_total: x.total_memory(),
                    });
                }
            }
        }
        let gpu_usage = gpu_samples.iter().filter_map(|g| g.usage).fold(None, |acc: Option<f32>, u| Some(acc.map_or(u, |a| a.max(u))));

        // Temperature via WMI is comparatively expensive: refresh at most every 5 s.
        let mut cpu_temp = self.latest.cpu_temp_c;
        if let Some(c) = self.components.as_mut() {
            if self.temp_checked_at.map(|t| t.elapsed().as_secs() >= 5).unwrap_or(true) {
                c.refresh(false);
                cpu_temp =
                    c.iter().filter_map(|x| x.temperature()).filter(|t| *t > 0.0 && *t < 150.0).fold(None, |a: Option<f32>, t| Some(a.map_or(t, |a| a.max(t))));
                self.temp_checked_at = Some(Instant::now());
            }
        }

        let battery = battery();
        let m = Metrics {
            ts: now_ms,
            cpu: sys.global_cpu_usage(),
            cpu_cores: cores,
            cpu_freq_mhz: freq,
            cpu_temp_c: cpu_temp,
            ram_total: sys.total_memory(),
            ram_used: sys.total_memory().saturating_sub(sys.available_memory()),
            ram_available: sys.available_memory(),
            commit_used,
            commit_limit,
            disk_read_bps: disk.map(|d| d.read_bps),
            disk_write_bps: disk.map(|d| d.write_bps),
            disk_active_pct: disk.map(|d| d.active_pct),
            net_rx_bps: rx,
            net_tx_bps: tx,
            gpu: gpu_samples,
            gpu_usage,
            battery,
            uptime_secs: System::uptime().unwrap_or(0),
            process_count,
        };
        let p = Point {
            ts: now_ms,
            cpu: m.cpu,
            ram_used: m.ram_used,
            ram_total: m.ram_total,
            commit_used: m.commit_used,
            disk_read: m.disk_read_bps.unwrap_or(0.0),
            disk_write: m.disk_write_bps.unwrap_or(0.0),
            disk_active: m.disk_active_pct.unwrap_or(0.0),
            net_rx: m.net_rx_bps.unwrap_or(0.0),
            net_tx: m.net_tx_bps.unwrap_or(0.0),
            gpu: m.gpu_usage.unwrap_or(0.0),
            process_count: process_count as u32,
        };
        if self.ring.len() >= RING_CAPACITY {
            self.ring.pop_front();
        }
        self.ring.push_back(p);
        self.minute_acc.push(p);
        if self.minute_start == 0 {
            self.minute_start = now_ms / 60_000 * 60_000;
        }
        self.latest = m;
    }

    /// Flushes the per-minute aggregate to SQLite when a minute boundary is crossed.
    pub fn flush_minute(&mut self, db: &Db, force: bool) -> AppResult<()> {
        let now = crate::utils::time::now_ms();
        let bucket = now / 60_000 * 60_000;
        if self.minute_acc.is_empty() || (!force && bucket == self.minute_start) {
            return Ok(());
        }
        let n = self.minute_acc.len() as f64;
        let avg = |f: &dyn Fn(&Point) -> f64| self.minute_acc.iter().map(f).sum::<f64>() / n;
        let row = (
            self.minute_start,
            avg(&|p| p.cpu as f64),
            avg(&|p| p.ram_used as f64) as i64,
            self.minute_acc.last().map(|p| p.ram_total).unwrap_or(0) as i64,
            avg(&|p| p.commit_used as f64) as i64,
            avg(&|p| p.disk_read),
            avg(&|p| p.disk_write),
            avg(&|p| p.net_rx),
            avg(&|p| p.net_tx),
            avg(&|p| p.gpu as f64),
            avg(&|p| p.process_count as f64) as i64,
        );
        db.with(|c| {
            c.prepare_cached(
                "INSERT OR REPLACE INTO performance_history(ts,resolution,cpu,ram_used,ram_total,commit_used,disk_read,disk_write,net_rx,net_tx,gpu,process_count)
                 VALUES(?1,60,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)",
            )?
            .execute(params![row.0, row.1, row.2, row.3, row.4, row.5, row.6, row.7, row.8, row.9, row.10])?;
            Ok(())
        })?;
        self.minute_acc.clear();
        self.minute_start = bucket;
        Ok(())
    }

    /// Points for the requested window. <= 1h comes from the ring buffer (downsampled to at
    /// most `max_points`); longer ranges come from SQLite aggregates.
    pub fn history(&self, db: &Db, range_secs: u64, max_points: usize) -> AppResult<Vec<Point>> {
        let max_points = max_points.clamp(10, 2000);
        let cutoff = crate::utils::time::now_ms() - (range_secs as i64) * 1000;
        if range_secs <= 3600 {
            let pts: Vec<Point> = self.ring.iter().filter(|p| p.ts >= cutoff).copied().collect();
            return Ok(downsample(&pts, max_points));
        }
        let pts = db.with(|c| {
            let mut st = c.prepare_cached(
                "SELECT ts,cpu,ram_used,ram_total,commit_used,disk_read,disk_write,net_rx,net_tx,gpu,process_count
                 FROM performance_history WHERE resolution=60 AND ts>=?1 ORDER BY ts",
            )?;
            let rows = st
                .query_map([cutoff], |r| {
                    Ok(Point {
                        ts: r.get(0)?,
                        cpu: r.get::<_, f64>(1)? as f32,
                        ram_used: r.get::<_, i64>(2)? as u64,
                        ram_total: r.get::<_, i64>(3)? as u64,
                        commit_used: r.get::<_, Option<i64>>(4)?.unwrap_or(0) as u64,
                        disk_read: r.get::<_, Option<f64>>(5)?.unwrap_or(0.0),
                        disk_write: r.get::<_, Option<f64>>(6)?.unwrap_or(0.0),
                        disk_active: 0.0,
                        net_rx: r.get::<_, Option<f64>>(7)?.unwrap_or(0.0),
                        net_tx: r.get::<_, Option<f64>>(8)?.unwrap_or(0.0),
                        gpu: r.get::<_, Option<f64>>(9)?.unwrap_or(0.0) as f32,
                        process_count: r.get::<_, Option<i64>>(10)?.unwrap_or(0) as u32,
                    })
                })?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })?;
        Ok(downsample(&pts, max_points))
    }
}

pub fn downsample(pts: &[Point], max: usize) -> Vec<Point> {
    if pts.len() <= max || max == 0 {
        return pts.to_vec();
    }
    let chunk = pts.len().div_ceil(max);
    pts.chunks(chunk)
        .map(|c| {
            let n = c.len() as f64;
            let mut p = *c.last().unwrap();
            p.cpu = (c.iter().map(|x| x.cpu as f64).sum::<f64>() / n) as f32;
            p.ram_used = (c.iter().map(|x| x.ram_used as f64).sum::<f64>() / n) as u64;
            p.disk_read = c.iter().map(|x| x.disk_read).sum::<f64>() / n;
            p.disk_write = c.iter().map(|x| x.disk_write).sum::<f64>() / n;
            p.disk_active = c.iter().map(|x| x.disk_active).sum::<f64>() / n;
            p.net_rx = c.iter().map(|x| x.net_rx).sum::<f64>() / n;
            p.net_tx = c.iter().map(|x| x.net_tx).sum::<f64>() / n;
            p.gpu = (c.iter().map(|x| x.gpu as f64).sum::<f64>() / n) as f32;
            p
        })
        .collect()
}

pub fn apply_retention(db: &Db, hours: u32) -> AppResult<usize> {
    let cutoff = crate::utils::time::now_ms() - hours as i64 * 3_600_000;
    db.with(|c| Ok(c.execute("DELETE FROM performance_history WHERE ts < ?1", [cutoff])?))
}

pub fn clear_history(db: &Db) -> AppResult<usize> {
    db.with(|c| Ok(c.execute("DELETE FROM performance_history", [])?))
}

pub fn battery() -> Battery {
    let mut s = SYSTEM_POWER_STATUS::default();
    if unsafe { GetSystemPowerStatus(&mut s) }.is_err() {
        return Battery::default();
    }
    // BatteryFlag 128 = no system battery, 255 = unknown
    let present = s.BatteryFlag != 128 && s.BatteryFlag != 255;
    Battery {
        present,
        percent: (present && s.BatteryLifePercent <= 100).then_some(s.BatteryLifePercent),
        charging: present && (s.BatteryFlag & 8) != 0,
        ac_online: match s.ACLineStatus {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        },
        seconds_left: (present && s.BatteryLifeTime != u32::MAX).then_some(s.BatteryLifeTime),
        saver_on: s.SystemStatusFlag == 1,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn samples_real_metrics() {
        let mut sys = System::new().unwrap();
        let mut m = Monitor::new(true, true);
        m.sample(&mut sys, 100);
        std::thread::sleep(std::time::Duration::from_millis(500));
        m.sample(&mut sys, 100);
        let l = &m.latest;
        assert!(l.ram_total > 0 && l.ram_used > 0 && l.ram_used <= l.ram_total);
        assert!(l.commit_used > 0 && l.commit_limit >= l.commit_used);
        assert!((0.0..=100.0).contains(&l.cpu));
        assert!(!l.cpu_cores.is_empty());
        assert!(l.uptime_secs > 0);
        assert_eq!(m.ring.len(), 2);
    }

    #[test]
    fn minute_flush_and_history() {
        let db = Db::open_in_memory().unwrap();
        let mut sys = System::new().unwrap();
        let mut m = Monitor::new(false, false);
        m.sample(&mut sys, 10);
        m.flush_minute(&db, true).unwrap();
        let h = m.history(&db, 86_400, 100).unwrap();
        assert_eq!(h.len(), 1);
        assert_eq!(apply_retention(&db, 1).unwrap(), 0);
    }

    #[test]
    fn downsample_bounds() {
        let pts: Vec<Point> = (0..1000).map(|i| Point { ts: i, cpu: 50.0, ..Default::default() }).collect();
        let d = downsample(&pts, 100);
        assert!(d.len() <= 100);
        assert!((d[0].cpu - 50.0).abs() < 0.001);
    }
}
