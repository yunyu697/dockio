// User profiles: read-only enumeration of registered user profile folders.
//
// Reads the HKLM `ProfileList` key: each subkey is a SID, with
// `ProfileImagePath` pointing at the profile directory. The SID is resolved
// to an account name on a best-effort basis (LookupAccountSidW); resolution
// failure falls back to the SID. Built-in system/service SIDs are flagged.
// No profile is deleted, renamed or modified here.

use serde::Serialize;
use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::{HLOCAL, LocalFree};
use windows::Win32::Security::{LookupAccountSidW, PSID, SID_NAME_USE};
use windows::Win32::Security::Authorization::ConvertStringSidToSidW;
use windows::Win32::System::Registry::{
    RegCloseKey, RegEnumKeyExW, RegOpenKeyExW, RegQueryValueExW, HKEY,
    HKEY_LOCAL_MACHINE, KEY_READ, REG_EXPAND_SZ, REG_SZ, REG_VALUE_TYPE,
};

/// One registered user profile surfaced to the UI.
#[derive(Debug, Clone, Serialize)]
pub struct UserProfile {
    /// Account name resolved from the SID; falls back to the SID.
    pub account: String,
    /// Security identifier string, e.g. `S-1-5-21-...-1001`.
    pub sid: String,
    /// Profile directory (expandable references left unexpanded).
    pub image_path: String,
    /// Built-in system / service account (SYSTEM, Local/Network Service, service SIDs).
    pub builtin: bool,
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0u16]).collect()
}

fn decode(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

fn is_builtin(sid: &str) -> bool {
    sid.starts_with("S-1-5-18")
        || sid.starts_with("S-1-5-19")
        || sid.starts_with("S-1-5-20")
        || sid.starts_with("S-1-5-80")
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
        if ty != REG_SZ && ty != REG_EXPAND_SZ {
            return None;
        }
        let wide: Vec<u16> = buf
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        Some(decode(&wide))
    }
}

/// Best-effort SID -> account name. Returns `None` when resolution fails.
pub(crate) fn lookup_account(sid_str: &str) -> Option<String> {
    unsafe {
        let wide_sid = wide(sid_str);
        let mut psid = PSID::default();
        ConvertStringSidToSidW(PCWSTR::from_raw(wide_sid.as_ptr()), &mut psid).ok()?;

        let resolved = (|| {
            let mut name_len: u32 = 0;
            let mut domain_len: u32 = 0;
            let mut use_ = SID_NAME_USE::default();
            // First pass: query required buffer sizes.
            let _ = LookupAccountSidW(
                None,
                psid,
                None,
                &mut name_len,
                None,
                &mut domain_len,
                &mut use_,
            );
            if name_len == 0 {
                return None;
            }
            let mut name_buf = vec![0u16; name_len as usize];
            let mut domain_buf = vec![0u16; domain_len as usize];
            LookupAccountSidW(
                None,
                psid,
                Some(PWSTR(name_buf.as_mut_ptr())),
                &mut name_len,
                Some(PWSTR(domain_buf.as_mut_ptr())),
                &mut domain_len,
                &mut use_,
            )
            .ok()?;
            Some(decode(&name_buf))
        })();

        LocalFree(Some(HLOCAL(psid.0)));
        resolved.filter(|s| !s.is_empty())
    }
}

/// List registered user profiles, built-in accounts first, then by account name.
pub fn query() -> Vec<UserProfile> {
    let mut out: Vec<UserProfile> = Vec::new();

    unsafe {
        let mut root = HKEY::default();
        let root_rel = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\ProfileList";
        if RegOpenKeyExW(
            HKEY_LOCAL_MACHINE,
            PCWSTR::from_raw(wide(root_rel).as_ptr()),
            None,
            KEY_READ,
            &mut root,
        )
        .is_err()
        {
            return out;
        }

        let mut index = 0u32;
        loop {
            let mut name_buf = [0u16; 256];
            let mut name_len: u32 = 255;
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
            let sid = decode(&name_buf);

            let mut sub = HKEY::default();
            let sub_rel = format!(r"{root_rel}\{sid}");
            if RegOpenKeyExW(
                HKEY_LOCAL_MACHINE,
                PCWSTR::from_raw(wide(&sub_rel).as_ptr()),
                None,
                KEY_READ,
                &mut sub,
            )
            .is_ok()
            {
                let image_path = reg_string(sub, "ProfileImagePath").unwrap_or_default();
                let account = lookup_account(&sid).unwrap_or_else(|| sid.clone());
                let builtin = is_builtin(&sid);
                out.push(UserProfile {
                    account,
                    sid,
                    image_path,
                    builtin,
                });
                let _ = RegCloseKey(sub);
            }
            index += 1;
        }
        let _ = RegCloseKey(root);
    }

    out.sort_by(|a, b| {
        a.builtin
            .cmp(&b.builtin)
            .then_with(|| a.account.to_lowercase().cmp(&b.account.to_lowercase()))
    });
    out
}
