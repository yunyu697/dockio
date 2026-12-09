// Logical drive / volume enumeration (read-only).
//
// Walks the logical-drive bitmap returned by GetLogicalDrives, then for each
// root reads its drive type, volume label, file system and capacity via the
// standard Win32 volume calls. Volumes without media (empty optical drive,
// unmounted removable disk) still appear with zero capacity and whatever
// type the API reports. This module never formats, mounts, changes a label or
// touches free space.

use serde::Serialize;
use windows::core::PCWSTR;
use windows::Win32::Storage::FileSystem::{
    GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives, GetVolumeInformationW,
};

/// One logical volume surfaced to the UI.
#[derive(Debug, Clone, Serialize)]
pub struct VolumeInfo {
    /// Root path, e.g. `C:\`.
    pub root: String,
    /// User-assigned volume label; empty when absent or unreadable.
    pub label: String,
    /// File system, e.g. NTFS, FAT32, exFAT; empty when unreadable.
    pub filesystem: String,
    /// `fixed` | `removable` | `remote` | `cdrom` | `ramdisk` | `unknown`.
    pub drive_type: String,
    /// Total capacity in bytes; 0 when unavailable.
    pub total_bytes: u64,
    /// Free space in bytes; 0 when unavailable.
    pub free_bytes: u64,
}

// Drive type codes returned by GetDriveTypeW (undecorated by the crate).
const DRIVE_REMOVABLE: u32 = 2;
const DRIVE_FIXED: u32 = 3;
const DRIVE_REMOTE: u32 = 4;
const DRIVE_CDROM: u32 = 5;
const DRIVE_RAMDISK: u32 = 6;

fn drive_type_label(code: u32) -> &'static str {
    match code {
        DRIVE_REMOVABLE => "removable",
        DRIVE_FIXED => "fixed",
        DRIVE_REMOTE => "remote",
        DRIVE_CDROM => "cdrom",
        DRIVE_RAMDISK => "ramdisk",
        _ => "unknown",
    }
}

unsafe fn read_wide_buffer(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

/// Enumerate every logical drive with its capacity and file system.
pub fn query() -> Result<Vec<VolumeInfo>, String> {
    unsafe {
        let mask = GetLogicalDrives();
        if mask == 0 {
            return Err("GetLogicalDrives reported no drives".into());
        }

        let mut out: Vec<VolumeInfo> = Vec::new();

        for bit in 0..26u32 {
            if (mask & (1 << bit)) == 0 {
                continue;
            }
            let letter = (b'A' + bit as u8) as char;
            let root = format!("{letter}:\\");
            let root_w: Vec<u16> = root.encode_utf16().chain([0u16]).collect();
            let root_pcw = PCWSTR::from_raw(root_w.as_ptr());

            let drive_type = drive_type_label(GetDriveTypeW(root_pcw));

            let mut label_buf = [0u16; 32];
            let mut fs_buf = [0u16; 32];
            let (label, filesystem) = GetVolumeInformationW(
                root_pcw,
                Some(&mut label_buf),
                None,
                None,
                None,
                Some(&mut fs_buf),
            )
            .map_or((String::new(), String::new()), |_| {
                (read_wide_buffer(&label_buf), read_wide_buffer(&fs_buf))
            });

            let mut total: u64 = 0;
            let mut free: u64 = 0;
            let _ = GetDiskFreeSpaceExW(root_pcw, None, Some(&mut total), Some(&mut free));

            out.push(VolumeInfo {
                root,
                label,
                filesystem,
                drive_type: drive_type.to_string(),
                total_bytes: total,
                free_bytes: free,
            });
        }

        Ok(out)
    }
}
