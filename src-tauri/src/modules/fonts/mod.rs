// Installed font enumeration (read-only).
//
// Reads the registered font entries from the machine-wide and per-user Fonts
// registry keys. The value name is the font's display family name; the value
// data is the associated font file (possibly a path with environment
// references, shown verbatim). Only string-typed values are surfaced. This
// module never installs, removes or modifies a font.

use serde::Serialize;
use windows::core::{PCWSTR, PWSTR};
use windows::Win32::System::Registry::{
    RegCloseKey, RegEnumValueW, RegOpenKeyExW, HKEY, HKEY_CURRENT_USER,
    HKEY_LOCAL_MACHINE, KEY_READ, REG_EXPAND_SZ, REG_SZ,
};

/// One registered font surfaced to the UI.
#[derive(Debug, Clone, Serialize)]
pub struct FontEntry {
    /// Font display family name (registry value name).
    pub name: String,
    /// Associated font file or path; empty when unreadable.
    pub file: String,
    /// `system` | `user`.
    pub scope: String,
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0u16]).collect()
}

unsafe fn enum_key(hkey: HKEY, subkey: &str, scope: &str, out: &mut Vec<FontEntry>) {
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
        let mut name_buf = [0u16; 512];
        let mut name_len: u32 = 511;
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
        let file = String::from_utf16_lossy(&wide[..end]);

        if !name.is_empty() {
            out.push(FontEntry {
                name,
                file,
                scope: scope.to_string(),
            });
        }
        index += 1;
    }

    let _ = RegCloseKey(key);
}

/// List registered system and user fonts.
pub fn query() -> Result<Vec<FontEntry>, String> {
    const FONTS_SUBKEY: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\Fonts";
    let mut out: Vec<FontEntry> = Vec::new();
    unsafe {
        enum_key(HKEY_LOCAL_MACHINE, FONTS_SUBKEY, "system", &mut out);
        enum_key(HKEY_CURRENT_USER, FONTS_SUBKEY, "user", &mut out);
    }
    out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    Ok(out)
}
