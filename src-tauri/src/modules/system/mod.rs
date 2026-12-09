// F-04: Live system metrics — CPU usage, physical memory, system disk.
// Read-only snapshots taken on demand. CPU usage is a sampled delta: the first
// poll after launch only seeds the baseline and reports -1; subsequent polls
// compute the busy fraction between two GetSystemTimes readings.
//
// Each subsystem degrades independently: if one call fails, its fields fall
// back to sentinel values instead of failing the whole snapshot, so a single
// blocked Win32 call cannot blank every dashboard card.

use serde::Serialize;
use std::sync::Mutex;
use windows::core::PCWSTR;
use windows::Win32::Foundation::FILETIME;
use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows::Win32::System::Threading::GetSystemTimes;

/// Live system snapshot returned to the frontend.
#[derive(Debug, Clone, Serialize)]
pub struct SystemMetrics {
    /// CPU busy fraction 0..=100; -1 on the first poll before a baseline exists.
    pub cpu_percent: f32,
    /// Physical memory total bytes.
    pub mem_total_bytes: u64,
    /// Physical memory currently available bytes.
    pub mem_available_bytes: u64,
    /// System disk total bytes.
    pub disk_total_bytes: u64,
    /// System disk free bytes.
    pub disk_free_bytes: u64,
    /// Drive root the disk figures belong to, e.g. `C:`. The UI must label the
    /// card with this instead of implying whole-machine capacity.
    pub disk_root: String,
}

fn filetime_to_u64(t: &FILETIME) -> u64 {
    ((t.dwHighDateTime as u64) << 32) | (t.dwLowDateTime as u64)
}

/// Last-seen GetSystemTimes ticks: (idle, total = kernel + user).
static LAST_CPU: Mutex<Option<(u64, u64)>> = Mutex::new(None);

fn cpu_percent() -> Result<f32, String> {
    let mut idle = FILETIME::default();
    let mut kernel = FILETIME::default();
    let mut user = FILETIME::default();
    unsafe {
        GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user))
            .map_err(|e| e.message())?;
    }

    let idle_t = filetime_to_u64(&idle);
    let total_t = filetime_to_u64(&kernel) + filetime_to_u64(&user);

    let mut last = LAST_CPU
        .lock()
        .map_err(|_| "cpu baseline lock poisoned".to_string())?;

    // Kernel time already counts idle time, so busy fraction = 1 - idle/total.
    let ratio = match *last {
        Some((pidle, ptotal)) => {
            let idle_delta = idle_t.saturating_sub(pidle);
            let total_delta = total_t.saturating_sub(ptotal);
            if total_delta > 0 {
                Some((1.0 - idle_delta as f32 / total_delta as f32) * 100.0)
            } else {
                None
            }
        }
        None => None,
    };
    *last = Some((idle_t, total_t));

    Ok(ratio.unwrap_or(-1.0).clamp(0.0, 100.0))
}

fn memory() -> Result<(u64, u64), String> {
    let mut stat = MEMORYSTATUSEX::default();
    stat.dwLength = size_of::<MEMORYSTATUSEX>() as u32;
    unsafe {
        GlobalMemoryStatusEx(&mut stat).map_err(|e| e.message())?;
    }
    Ok((stat.ullTotalPhys, stat.ullAvailPhys))
}

fn system_disk() -> Result<(u64, u64, String), String> {
    let drive = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into());
    let root = format!("{drive}\\");
    let root_w: Vec<u16> = root.encode_utf16().chain(std::iter::once(0)).collect();

    let mut total: u64 = 0;
    let mut free: u64 = 0;
    unsafe {
        GetDiskFreeSpaceExW(
            PCWSTR::from_raw(root_w.as_ptr()),
            None,
            Some(&mut total),
            Some(&mut free),
        )
        .map_err(|e| e.message())?;
    }
    Ok((total, free, drive))
}

/// Collect a snapshot. Failed subsystems fall back to sentinel values rather
/// than aborting the whole result.
pub fn query() -> SystemMetrics {
    let cpu_percent = cpu_percent().unwrap_or(-1.0);
    let (mem_total, mem_available) = memory().map_or((0, 0), |v| v);
    // Keep the drive label even when the size query fails, so the card can say
    // which volume it failed to read rather than showing a bare percentage.
    let (disk_total, disk_free, disk_root) = system_disk()
        .unwrap_or_else(|_| (0, 0, std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into())));

    SystemMetrics {
        cpu_percent,
        mem_total_bytes: mem_total,
        mem_available_bytes: mem_available,
        disk_total_bytes: disk_total,
        disk_free_bytes: disk_free,
        disk_root,
    }
}
