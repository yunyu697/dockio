// Registry DACL hardening for machine-wide (HKLM) namespace entries.
//
// When a blocked third-party icon cannot be removed outright, we add a deny
// ACE for the built-in Users group on the subkey so standard users and
// installed software cannot rewrite its values or recreate subkeys. Elevated
// administrators keep full control, so the protection stays reversible.
//
// The implementation goes through GetSecurityInfo / SetSecurityInfo, which hand
// back a security descriptor and accept a DACL pointer directly; we never
// reconstruct a self-relative SD by hand.

use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::{HANDLE, HLOCAL};
use windows::Win32::Security::Authorization::{
    DENY_ACCESS, EXPLICIT_ACCESS_W, GetSecurityInfo, SE_REGISTRY_KEY,
    SetEntriesInAclW, SetSecurityInfo, TRUSTEE_IS_SID, TRUSTEE_IS_WELL_KNOWN_GROUP,
    TRUSTEE_W,
};
use windows::Win32::Security::{
    ACL, CreateWellKnownSid, DACL_SECURITY_INFORMATION, PSID, WinBuiltinUsersSid,
};
use windows::Win32::System::Registry::{
    RegCloseKey, RegOpenKeyExW, HKEY, KEY_CREATE_LINK, KEY_CREATE_SUB_KEY, KEY_READ,
    KEY_SET_VALUE, REG_SAM_FLAGS,
};

/// Standard right to read/write a security descriptor.
const WRITE_CONTROL: u32 = 0x0002_0000;

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0u16]).collect()
}

/// Look up the well-known BUILTIN\Users SID into a freshly allocated buffer.
fn users_sid() -> Result<Vec<u8>, String> {
    let mut cb: u32 = 0;
    unsafe {
        // First call asks for the SID size; insufficient buffer is expected.
        let _ = CreateWellKnownSid(WinBuiltinUsersSid, None, None, &mut cb);
    }
    if cb == 0 {
        return Err("无法解析 Users SID 大小".into());
    }
    let mut buf = vec![0u8; cb as usize];
    unsafe {
        CreateWellKnownSid(
            WinBuiltinUsersSid,
            None,
            Some(PSID(buf.as_mut_ptr() as *mut _)),
            &mut cb,
        )
        .map_err(|e| e.message())?;
    }
    Ok(buf)
}

/// Open one CLSID subkey under a hive/parent path with DACL write access.
unsafe fn open_subkey(hkey: HKEY, parent: &str, clsid: &str) -> Result<HKEY, String> {
    let sub = format!("{}\\{clsid}", parent);
    let wide = to_wide(&sub);
    let mut out = HKEY::default();
    let access = REG_SAM_FLAGS(WRITE_CONTROL | KEY_READ.0);
    RegOpenKeyExW(hkey, PCWSTR::from_raw(wide.as_ptr()), None, access, &mut out)
        .ok()
        .map_err(|e| e.message())?;
    Ok(out)
}

/// Add a deny-write ACE for BUILTIN\Users to the subkey's DACL.
pub fn protect(hkey: HKEY, parent: &str, clsid: &str) -> Result<(), String> {
    let sid_buf = users_sid()?;
    unsafe {
        let key = open_subkey(hkey, parent, clsid)?;

        // Fetch the existing DACL; the returned SD owns `old_dacl` and is freed
        // through its own handle below.
        let mut old_dacl: *mut ACL = core::ptr::null_mut();
        let mut sd = windows::Win32::Security::PSECURITY_DESCRIPTOR::default();
        GetSecurityInfo(
            HANDLE(key.0),
            SE_REGISTRY_KEY,
            DACL_SECURITY_INFORMATION,
            None,
            None,
            Some(&mut old_dacl),
            None,
            Some(&mut sd),
        )
        .ok()
        .map_err(|e| e.message())?;

        let deny_perms = (KEY_SET_VALUE | KEY_CREATE_SUB_KEY | KEY_CREATE_LINK).0;
        let trustee = TRUSTEE_W {
            TrusteeForm: TRUSTEE_IS_SID,
            TrusteeType: TRUSTEE_IS_WELL_KNOWN_GROUP,
            ptstrName: PWSTR(sid_buf.as_ptr() as *mut u16),
            ..Default::default()
        };
        let entry = EXPLICIT_ACCESS_W {
            grfAccessPermissions: deny_perms,
            grfAccessMode: DENY_ACCESS,
            grfInheritance: windows::Win32::Security::ACE_FLAGS(0),
            Trustee: trustee,
        };

        let mut new_dacl: *mut ACL = core::ptr::null_mut();
        SetEntriesInAclW(Some(&[entry]), Some(old_dacl), &mut new_dacl)
            .ok()
            .map_err(|e| e.message())?;

        SetSecurityInfo(
            HANDLE(key.0),
            SE_REGISTRY_KEY,
            DACL_SECURITY_INFORMATION,
            None,
            None,
            Some(new_dacl),
            None,
        )
        .ok()
        .map_err(|e| e.message())?;

        let _ = windows::Win32::Foundation::LocalFree(Some(HLOCAL(
            new_dacl as *mut _,
        )));
        if !sd.is_invalid() {
            let _ = windows::Win32::Foundation::LocalFree(Some(HLOCAL(sd.0)));
        }
        let _ = RegCloseKey(key);
    }
    Ok(())
}
