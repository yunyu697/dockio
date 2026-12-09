// Explorer context menu entries: read-only enumeration of custom shell
// commands registered under Classes\{mount}\shell for both HKLM and HKCU.
// Entries shown here are the classic verb commands (the `shell` subkeys);
// shellex ContextMenuHandlers (CLSID-based) are not enumerated. No entry is
// enabled, disabled or removed from this module.

use serde::Serialize;
use windows::core::{PCWSTR, PWSTR};
use windows::Win32::System::Registry::{
    RegCloseKey, RegEnumKeyExW, RegOpenKeyExW, RegQueryValueExW, HKEY,
    HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, REG_VALUE_TYPE,
};

/// One registered context menu verb.
#[derive(Debug, Clone, Serialize)]
pub struct ContextMenuEntry {
    /// Stable identifier: `<scope>:<mount>:<key>`.
    pub id: String,
    /// Display label (MUIVerb, falling back to the default value, then key).
    pub name: String,
    /// Command line under the `command` subkey (may be empty).
    pub command: String,
    /// Mount point key: allFiles | directory | background | folder | drive.
    pub mount: String,
    /// hkcu | hklm.
    pub scope: String,
}

/// Registry mount point under `SOFTWARE\Classes`.
struct Mount {
    key: &'static str,
    rel: &'static str,
}

const MOUNTS: &[Mount] = &[
    Mount { key: "allFiles", rel: "*" },
    Mount { key: "directory", rel: "Directory" },
    Mount { key: "background", rel: r"Directory\Background" },
    Mount { key: "folder", rel: "Folder" },
    Mount { key: "drive", rel: "Drive" },
];

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0u16]).collect()
}

fn decode(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

/// Read a string value; an empty `value` reads the (Default) value.
fn reg_string(key: HKEY, value: &str) -> Option<String> {
    unsafe {
        let name = wide(value);
        let name_ptr = if value.is_empty() {
            PCWSTR::null()
        } else {
            PCWSTR::from_raw(name.as_ptr())
        };

        let mut ty = REG_VALUE_TYPE::default();
        let mut len: u32 = 0;
        let r = RegQueryValueExW(
            key,
            name_ptr,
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
            name_ptr,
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

fn enum_root(hkey: HKEY, scope: &str, mount: &Mount, out: &mut Vec<ContextMenuEntry>) {
    unsafe {
        let shell_rel = format!(r"SOFTWARE\Classes\{}\shell", mount.rel);
        let mut root = HKEY::default();
        if RegOpenKeyExW(
            hkey,
            PCWSTR::from_raw(wide(&shell_rel).as_ptr()),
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

            let child_rel = format!(r"{shell_rel}\{key_name}");
            let mut child = HKEY::default();
            if RegOpenKeyExW(
                hkey,
                PCWSTR::from_raw(wide(&child_rel).as_ptr()),
                None,
                KEY_READ,
                &mut child,
            )
            .is_ok()
            {
                // Command line from the `command` subkey default value.
                let mut command = String::new();
                let mut cmd = HKEY::default();
                let cmd_rel = format!(r"{child_rel}\command");
                if RegOpenKeyExW(
                    hkey,
                    PCWSTR::from_raw(wide(&cmd_rel).as_ptr()),
                    None,
                    KEY_READ,
                    &mut cmd,
                )
                .is_ok()
                {
                    command = reg_string(cmd, "").unwrap_or_default();
                    let _ = RegCloseKey(cmd);
                }

                let muiverb = reg_string(child, "MUIVerb").unwrap_or_default();
                let default = reg_string(child, "").unwrap_or_default();
                let name = if !muiverb.trim().is_empty() {
                    muiverb
                } else if !default.trim().is_empty() {
                    default
                } else {
                    key_name.clone()
                };

                out.push(ContextMenuEntry {
                    id: format!("{scope}:{}:{key_name}", mount.key),
                    name,
                    command,
                    mount: mount.key.to_string(),
                    scope: scope.to_string(),
                });
                let _ = RegCloseKey(child);
            }
            idx += 1;
        }
        let _ = RegCloseKey(root);
    }
}

/// List all registered context menu verbs, sorted by mount then name.
pub fn query() -> Vec<ContextMenuEntry> {
    let mut out: Vec<ContextMenuEntry> = Vec::new();
    for mount in MOUNTS {
        enum_root(HKEY_LOCAL_MACHINE, "hklm", mount, &mut out);
        enum_root(HKEY_CURRENT_USER, "hkcu", mount, &mut out);
    }
    out.sort_by(|a, b| {
        a.mount
            .cmp(&b.mount)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    out
}
