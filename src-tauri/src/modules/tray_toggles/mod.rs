// System tray (notification area) icon visibility. Windows persists each
// icon's show/hide choice per-user under:
//   HKCU\Control Panel\NotifyIconSettings\<hash-id>
// Each subkey holds the owning executable path, tooltip/publisher text and an
// optional `IsPromoted` DWORD: 1 = shown in the corner, 0 = tucked into the
// overflow flyout. An absent `IsPromoted` is treated as not promoted.
//
// This module only reads those entries and toggles the per-user visibility
// flag. It does not delete orphaned entries, launch apps or touch HKLM.

use serde::Serialize;
use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::WIN32_ERROR;
use windows::Win32::System::Registry::{
    RegCloseKey, RegEnumKeyExW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW, HKEY,
    HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE, REG_DWORD, REG_SZ, REG_VALUE_TYPE,
};

/// One notification-area icon surfaced to the UI.
#[derive(Debug, Clone, Serialize)]
pub struct TrayItem {
    /// Registry subkey name (stable per-icon id).
    pub id: String,
    /// Human-readable label derived from tooltip / publisher / executable.
    pub name: String,
    /// Owning executable path (may carry a `{CLSID}\` prefix for packaged apps).
    pub executable: String,
    /// Whether the icon is promoted (shown in the corner) rather than hidden
    /// in the overflow flyout.
    pub promoted: bool,
    /// Packaged / MSIX-style entry, whose path lives under WindowsApps.
    pub packaged: bool,
}

const BASE: &str = r"Control Panel\NotifyIconSettings";

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0u16]).collect()
}

fn check(err: WIN32_ERROR) -> Result<(), String> {
    err.ok().map_err(|e| e.message())
}

unsafe fn read_dword(key: HKEY, name: &str) -> Option<u32> {
    let wide = to_wide(name);
    let mut ty = REG_VALUE_TYPE::default();
    let mut len: u32 = 0;
    let r = RegQueryValueExW(
        key,
        PCWSTR::from_raw(wide.as_ptr()),
        None,
        Some(&mut ty),
        None,
        Some(&mut len),
    );
    if r.is_err() || len == 0 {
        return None;
    }
    let mut buf = vec![0u8; len as usize];
    let r = RegQueryValueExW(
        key,
        PCWSTR::from_raw(wide.as_ptr()),
        None,
        Some(&mut ty),
        Some(buf.as_mut_ptr()),
        Some(&mut len),
    );
    if r.is_err() {
        return None;
    }
    if ty == REG_DWORD && len >= 4 {
        Some(u32::from_le_bytes([buf[0], buf[1], buf[2], buf[3]]))
    } else {
        None
    }
}

unsafe fn read_string(key: HKEY, name: &str) -> Option<String> {
    let wide = to_wide(name);
    let mut ty = REG_VALUE_TYPE::default();
    let mut len: u32 = 0;
    let r = RegQueryValueExW(
        key,
        PCWSTR::from_raw(wide.as_ptr()),
        None,
        Some(&mut ty),
        None,
        Some(&mut len),
    );
    if r.is_err() || len == 0 {
        return None;
    }
    let mut buf = vec![0u8; len as usize];
    let r = RegQueryValueExW(
        key,
        PCWSTR::from_raw(wide.as_ptr()),
        None,
        Some(&mut ty),
        Some(buf.as_mut_ptr()),
        Some(&mut len),
    );
    if r.is_err() {
        return None;
    }
    if ty != REG_SZ {
        return None;
    }
    let u16_len = (len as usize) / 2;
    let raw: Vec<u16> = buf[..u16_len * 2]
        .chunks_exact(2)
        .map(|b| u16::from_le_bytes([b[0], b[1]]))
        .collect();
    Some(String::from_utf16_lossy(&raw).trim_end_matches('\0').to_string())
}

fn display_name(id: &str, tooltip: &str, publisher: &str, exec: &str) -> String {
    if !tooltip.is_empty() {
        return tooltip.to_string();
    }
    if !publisher.is_empty() {
        return publisher.to_string();
    }
    let file = exec.rsplit('\\').next().unwrap_or("");
    if !file.is_empty() {
        return file.trim_end_matches(".exe").to_string();
    }
    id.to_string()
}

/// Enumerate all recorded notification-area icons with their current state.
pub fn query() -> Result<Vec<TrayItem>, String> {
    unsafe {
        let base = to_wide(BASE);
        let mut root = HKEY::default();
        check(RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR::from_raw(base.as_ptr()),
            None,
            KEY_READ,
            &mut root,
        ))?;

        let mut out = Vec::new();
        let mut index: u32 = 0;
        loop {
            let mut name_buf = vec![0u16; 256];
            let mut name_len: u32 = name_buf.len() as u32;
            let r = RegEnumKeyExW(
                root,
                index,
                Some(PWSTR::from_raw(name_buf.as_mut_ptr())),
                &mut name_len,
                None,
                None,
                None,
                None,
            );
            if r.is_err() {
                break;
            }
            let id = String::from_utf16_lossy(&name_buf[..name_len as usize]);

            let wide_id = to_wide(&id);
            let mut sub = HKEY::default();
            if RegOpenKeyExW(
                root,
                PCWSTR::from_raw(wide_id.as_ptr()),
                None,
                KEY_READ,
                &mut sub,
            )
            .is_ok()
            {
                let exec = read_string(sub, "ExecutablePath").unwrap_or_default();
                let tooltip = read_string(sub, "InitialTooltip").unwrap_or_default();
                let publisher = read_string(sub, "Publisher").unwrap_or_default();
                let promoted = read_dword(sub, "IsPromoted").unwrap_or(0) != 0;
                let _ = RegCloseKey(sub);

                let packaged =
                    exec.contains("WindowsApps") || exec.starts_with('{');
                let name = display_name(&id, &tooltip, &publisher, &exec);
                out.push(TrayItem {
                    id,
                    name,
                    executable: exec,
                    promoted,
                    packaged,
                });
            }
            index += 1;
        }
        let _ = RegCloseKey(root);

        out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
        Ok(out)
    }
}

/// Toggle one icon's corner visibility. Per-user HKCU write; no elevation.
pub fn set_promoted(id: &str, promoted: bool) -> Result<(), String> {
    let sub = format!("{BASE}\\{id}");
    unsafe {
        let wide_sub = to_wide(&sub);
        let wide_val = to_wide("IsPromoted");
        let mut key = HKEY::default();
        check(RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR::from_raw(wide_sub.as_ptr()),
            None,
            KEY_SET_VALUE,
            &mut key,
        ))?;
        let data = (promoted as u32).to_le_bytes();
        check(RegSetValueExW(
            key,
            PCWSTR::from_raw(wide_val.as_ptr()),
            None,
            REG_DWORD,
            Some(&data),
        ))?;
        let _ = RegCloseKey(key);
    }
    Ok(())
}
