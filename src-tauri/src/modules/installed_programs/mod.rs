// Installed programs: read-only enumeration of entries registered under the
// registry Uninstall keys (HKLM 64-bit, HKLM WOW6432Node, HKCU). Uninstall
// actions are intentionally not performed here; this module only lists what
// is installed. System components and OS hotfixes / updates are filtered out.

use serde::Serialize;
use windows::core::{PWSTR, PCWSTR};
use windows::Win32::System::Registry::{
    RegCloseKey, RegEnumKeyExW, RegOpenKeyExW, RegQueryValueExW, HKEY,
    HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, REG_VALUE_TYPE,
};

/// One registered installed program surfaced to the UI.
#[derive(Debug, Clone, Serialize)]
pub struct InstalledProgram {
    /// Stable identifier: `<scope>:<registry subkey>`.
    pub id: String,
    /// Display name.
    pub name: String,
    /// Display version (may be empty).
    pub version: String,
    /// Publisher / vendor (may be empty).
    pub publisher: String,
    /// Install date as recorded (YYYYMMDD, may be empty).
    pub install_date: String,
    /// Install location (may be empty).
    pub install_location: String,
    /// hkcu | hklm.
    pub scope: String,
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0u16]).collect()
}

fn decode(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

fn reg_string(key: HKEY, value: &str) -> Option<String> {
    unsafe {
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
        if r.is_err() {
            return None;
        }
        let wide: Vec<u16> = buf
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        Some(decode(&wide))
    }
}

fn reg_u32(key: HKEY, value: &str) -> Option<u32> {
    unsafe {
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
        if r.is_err() {
            return None;
        }
        Some(out)
    }
}

/// Whether the display name looks like an OS hotfix / KB update.
fn is_kb_name(name: &str) -> bool {
    let trimmed = name.trim();
    let digits = trimmed
        .strip_prefix("KB")
        .or_else(|| trimmed.strip_prefix("kb"))
        .map(|d| d.chars().all(|c| c.is_ascii_digit()))
        .unwrap_or(false);
    digits
}

fn read_program(key: HKEY, key_name: &str, scope: &str) -> Option<InstalledProgram> {
    let name = reg_string(key, "DisplayName")?;
    if name.trim().is_empty() {
        return None;
    }
    if reg_u32(key, "SystemComponent").unwrap_or(0) == 1 {
        return None;
    }
    let release_type = reg_string(key, "ReleaseType").unwrap_or_default();
    const UPDATE_TYPES: &[&str] = &[
        "Update",
        "Hotfix",
        "Security Update",
        "Hotfix Package",
        "Update Rollup",
        "Feature Pack",
    ];
    if UPDATE_TYPES.contains(&release_type.as_str()) {
        return None;
    }
    if is_kb_name(&name) {
        return None;
    }

    Some(InstalledProgram {
        id: format!("{scope}:{key_name}"),
        name,
        version: reg_string(key, "DisplayVersion").unwrap_or_default(),
        publisher: reg_string(key, "Publisher").unwrap_or_default(),
        install_date: reg_string(key, "InstallDate").unwrap_or_default(),
        install_location: reg_string(key, "InstallLocation").unwrap_or_default(),
        scope: scope.to_string(),
    })
}

fn enum_uninstall_root(hkey: HKEY, subkey: &str, scope: &str, out: &mut Vec<InstalledProgram>) {
    unsafe {
        let mut root = HKEY::default();
        if RegOpenKeyExW(
            hkey,
            PCWSTR::from_raw(wide(subkey).as_ptr()),
            None,
            KEY_READ,
            &mut root,
        )
        .is_err()
        {
            return;
        }

        let mut idx = 0u32;
        loop {
            let mut name_buf = [0u16; 256];
            let mut name_len: u32 = 255;
            let r = RegEnumKeyExW(
                root,
                idx,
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
            let key_name = decode(&name_buf);

            let child_path = format!("{subkey}\\{key_name}");
            let mut child = HKEY::default();
            if RegOpenKeyExW(
                hkey,
                PCWSTR::from_raw(wide(&child_path).as_ptr()),
                None,
                KEY_READ,
                &mut child,
            )
            .is_ok()
            {
                if let Some(prog) = read_program(child, &key_name, scope) {
                    out.push(prog);
                }
                let _ = RegCloseKey(child);
            }
            idx += 1;
        }
        let _ = RegCloseKey(root);
    }
}

/// List all installed programs, filtered and sorted by name.
pub fn query() -> Vec<InstalledProgram> {
    const HKLM_UNINSTALL: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall";
    const HKLM_WOW_UNINSTALL: &str =
        r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall";
    const HKCU_UNINSTALL: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall";

    let mut out: Vec<InstalledProgram> = Vec::new();
    enum_uninstall_root(HKEY_LOCAL_MACHINE, HKLM_UNINSTALL, "hklm", &mut out);
    enum_uninstall_root(HKEY_LOCAL_MACHINE, HKLM_WOW_UNINSTALL, "hklm", &mut out);
    enum_uninstall_root(HKEY_CURRENT_USER, HKCU_UNINSTALL, "hkcu", &mut out);

    // De-duplicate by name + version + publisher (64/32-bit roots can repeat).
    out.sort_by(|a, b| {
        a.name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then_with(|| a.version.cmp(&b.version))
    });
    out.dedup_by(|a, b| {
        a.name.eq_ignore_ascii_case(&b.name)
            && a.version == b.version
            && a.publisher == b.publisher
    });
    out
}
