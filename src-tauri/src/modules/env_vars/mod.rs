// Environment variable overview (read-only).
//
// Reads the persistent string environment variables from the per-user
// `Environment` key and the machine-wide Session Manager `Environment` key.
// Only REG_SZ / REG_EXPAND_SZ values are surfaced; other registry types are
// skipped. REG_EXPAND_SZ values are shown verbatim (unexpanded) so the raw
// definition is visible. This module never writes, expands or removes a
// variable.

use serde::Serialize;
use windows::core::{PCWSTR, PWSTR};
use windows::Win32::System::Registry::{
    RegCloseKey, RegEnumValueW, RegOpenKeyExW, HKEY, HKEY_CURRENT_USER,
    HKEY_LOCAL_MACHINE, KEY_READ, REG_EXPAND_SZ, REG_SZ,
};

/// One persistent environment variable surfaced to the UI.
#[derive(Debug, Clone, Serialize)]
pub struct EnvVar {
    /// Variable name.
    pub name: String,
    /// Raw value (expandable references left unexpanded).
    pub value: String,
    /// `user` | `system`.
    pub scope: String,
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0u16]).collect()
}

unsafe fn enum_key(hkey: HKEY, subkey: &str, scope: &str, out: &mut Vec<EnvVar>) {
    let mut key = HKEY::default();
    let wide_sub = wide(subkey);
    if RegOpenKeyExW(
        hkey,
        PCWSTR::from_raw(wide_sub.as_ptr()),
        None,
        KEY_READ,
        &mut key,
    )
    .is_err()
    {
        return;
    }

    let mut index = 0u32;
    loop {
        let mut name_buf = [0u16; 256];
        let mut name_len: u32 = 255;
        let mut ty: u32 = 0;
        let mut data_len: u32 = 8192;
        let mut data_buf = vec![0u8; 8192];

        let r = RegEnumValueW(
            key,
            index,
            Some(PWSTR(name_buf.as_mut_ptr())),
            &mut name_len,
            None,
            Some(&mut ty),
            Some(data_buf.as_mut_ptr()),
            Some(&mut data_len),
        );
        if r.is_err() {
            break;
        }

        let name = String::from_utf16_lossy(&name_buf[..name_len as usize]);
        if ty != REG_SZ.0 && ty != REG_EXPAND_SZ.0 {
            index += 1;
            continue;
        }

        let chars = (data_len as usize) / 2;
        let wide: Vec<u16> = data_buf
            .chunks_exact(2)
            .take(chars)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        let end = wide.iter().position(|&c| c == 0).unwrap_or(wide.len());
        let value = String::from_utf16_lossy(&wide[..end]);

        if !name.is_empty() {
            out.push(EnvVar {
                name,
                value,
                scope: scope.to_string(),
            });
        }
        index += 1;
    }

    let _ = RegCloseKey(key);
}

/// List persistent user and system environment variables.
pub fn query() -> Result<Vec<EnvVar>, String> {
    let mut out: Vec<EnvVar> = Vec::new();
    unsafe {
        enum_key(HKEY_CURRENT_USER, "Environment", "user", &mut out);
        enum_key(
            HKEY_LOCAL_MACHINE,
            r"SYSTEM\CurrentControlSet\Control\Session Manager\Environment",
            "system",
            &mut out,
        );
    }
    out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    Ok(out)
}
