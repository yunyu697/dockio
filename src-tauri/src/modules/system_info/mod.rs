// Static system information for the Tools → System overview view.
//
// Read-only snapshot: OS name/version/build, CPU model and logical core count,
// machine architecture, total physical memory and system-disk capacity. Most
// values come from the registry and process environment; memory and disk use
// the same Win32 calls as the live metrics module. Each field degrades
// independently: a failed lookup falls back to an empty string / zero rather
// than aborting the whole snapshot.

use serde::Serialize;
use windows::core::PCWSTR;
use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
use windows::Win32::System::Registry::{
    RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_LOCAL_MACHINE, KEY_READ,
    REG_VALUE_TYPE,
};
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};

/// Static system snapshot returned to the frontend.
#[derive(Debug, Clone, Serialize)]
pub struct SystemInfo {
    /// Machine name.
    pub computer_name: String,
    /// Windows product name (e.g. "Windows 11 Pro").
    pub os_name: String,
    /// Display version / feature release (e.g. "23H2").
    pub os_version: String,
    /// Full build number (e.g. "22631.xxxx").
    pub os_build: String,
    /// Processor architecture: x64 | ARM64 | x86.
    pub architecture: String,
    /// CPU marketing name from the processor registry key.
    pub cpu_name: String,
    /// Logical processor count.
    pub cpu_cores: u32,
    /// Total physical memory bytes.
    pub memory_total_bytes: u64,
    /// System disk total bytes.
    pub disk_total_bytes: u64,
    /// System disk free bytes.
    pub disk_free_bytes: u64,
}

fn env_var(name: &str) -> String {
    std::env::var(name).unwrap_or_default()
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0u16]).collect()
}

/// Read a REG_SZ / REG_EXPAND_SZ registry value as a String.
fn reg_string(hkey: HKEY, subkey: &str, value: &str) -> Option<String> {
    unsafe {
        let mut key = HKEY::default();
        let open = RegOpenKeyExW(
            hkey,
            PCWSTR::from_raw(wide(subkey).as_ptr()),
            None,
            KEY_READ,
            &mut key,
        );
        if open.is_err() {
            return None;
        }

        let mut ty = REG_VALUE_TYPE::default();
        let mut len: u32 = 0;
        let name = wide(value);
        let r = RegQueryValueExW(
            key,
            PCWSTR::from_raw(name.as_ptr()),
            None,
            Some(&mut ty),
            None,
            Some(&mut len),
        );
        if r.is_err() || len == 0 {
            let _ = RegCloseKey(key);
            return None;
        }

        let mut buf = vec![0u8; len as usize];
        let r = RegQueryValueExW(
            key,
            PCWSTR::from_raw(name.as_ptr()),
            None,
            Some(&mut ty),
            Some(buf.as_mut_ptr()),
            Some(&mut len),
        );
        let _ = RegCloseKey(key);
        if r.is_err() {
            return None;
        }

        let wide: Vec<u16> = buf
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        let end = wide.iter().position(|&c| c == 0).unwrap_or(wide.len());
        Some(String::from_utf16_lossy(&wide[..end]))
    }
}

/// Read a REG_DWORD registry value as u32.
fn reg_u32(hkey: HKEY, subkey: &str, value: &str) -> Option<u32> {
    unsafe {
        let mut key = HKEY::default();
        let open = RegOpenKeyExW(
            hkey,
            PCWSTR::from_raw(wide(subkey).as_ptr()),
            None,
            KEY_READ,
            &mut key,
        );
        if open.is_err() {
            return None;
        }

        let mut ty = REG_VALUE_TYPE::default();
        let mut out: u32 = 0;
        let mut len = size_of::<u32>() as u32;
        let name = wide(value);
        let r = RegQueryValueExW(
            key,
            PCWSTR::from_raw(name.as_ptr()),
            None,
            Some(&mut ty),
            Some(&mut out as *mut u32 as *mut u8),
            Some(&mut len),
        );
        let _ = RegCloseKey(key);
        if r.is_err() {
            return None;
        }
        Some(out)
    }
}

fn architecture() -> String {
    match env_var("PROCESSOR_ARCHITECTURE").as_str() {
        "AMD64" => "x64".into(),
        "ARM64" => "ARM64".into(),
        "x86" => "x86".into(),
        other => other.into(),
    }
}

fn memory_total() -> u64 {
    let mut stat = MEMORYSTATUSEX::default();
    stat.dwLength = size_of::<MEMORYSTATUSEX>() as u32;
    unsafe { GlobalMemoryStatusEx(&mut stat) }.map_or(0, |_| stat.ullTotalPhys)
}

fn system_disk() -> (u64, u64) {
    let root = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into());
    let root = format!("{root}\\");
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
    }
    .map_or((0, 0), |_| (total, free))
}

/// Collect the static system snapshot.
pub fn query() -> SystemInfo {
    const OS_KEY: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion";
    const CPU_KEY: &str = r"HARDWARE\DESCRIPTION\System\CentralProcessor\0";

    let current_build = reg_string(HKEY_LOCAL_MACHINE, OS_KEY, "CurrentBuild").unwrap_or_default();
    let ubr = reg_u32(HKEY_LOCAL_MACHINE, OS_KEY, "UBR");
    let os_build = match ubr {
        Some(ubr) if !current_build.is_empty() => format!("{current_build}.{ubr}"),
        _ => current_build,
    };

    let cpu_cores = env_var("NUMBER_OF_PROCESSORS")
        .parse::<u32>()
        .unwrap_or(0);

    let (disk_total, disk_free) = system_disk();

    SystemInfo {
        computer_name: env_var("COMPUTERNAME"),
        os_name: reg_string(HKEY_LOCAL_MACHINE, OS_KEY, "ProductName").unwrap_or_default(),
        os_version: reg_string(HKEY_LOCAL_MACHINE, OS_KEY, "DisplayVersion").unwrap_or_default(),
        os_build,
        architecture: architecture(),
        cpu_name: reg_string(HKEY_LOCAL_MACHINE, CPU_KEY, "ProcessorNameString").unwrap_or_default(),
        cpu_cores,
        memory_total_bytes: memory_total(),
        disk_total_bytes: disk_total,
        disk_free_bytes: disk_free,
    }
}
