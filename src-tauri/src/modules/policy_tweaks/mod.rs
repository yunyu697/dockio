// Group-policy style tweaks: a curated set of everyday Windows settings that
// are normally buried in gpedit.msc or nested Settings pages. Each tweak maps
// to a documented registry policy value; turning it on writes the policy DWORD,
// turning it off deletes the value so the system falls back to its default.
//
// Per-user (HKCU) tweaks apply without elevation; machine-wide (HKLM) tweaks
// require an elevated process.

use serde::Serialize;
use windows::core::PCWSTR;
use windows::Win32::Foundation::WIN32_ERROR;
use windows::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW,
    RegSetValueExW, HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_CREATE_SUB_KEY,
    KEY_READ, KEY_SET_VALUE, REG_DWORD, REG_OPEN_CREATE_OPTIONS, REG_SAM_FLAGS,
    REG_VALUE_TYPE,
};
use windows::Win32::UI::Shell::IsUserAnAdmin;

/// One tweak surfaced to the UI.
#[derive(Debug, Clone, Serialize)]
pub struct PolicyTweak {
    pub id: String,
    /// `hkcu` | `hklm`
    pub scope: String,
    /// Optimization currently applied (policy value matches the on-state).
    pub enabled: bool,
    /// Machine-wide tweak the current process cannot write without elevation.
    pub locked: bool,
}

enum Hive {
    Hkcu,
    Hklm,
}

struct Def {
    id: &'static str,
    hive: Hive,
    subkey: &'static str,
    value: &'static str,
    /// DWORD written when the optimization is turned on.
    on_value: u32,
}

const DEFS: &[Def] = &[
    // --- Per-user: quiet recommendations, tips and tailored ads ---
    Def {
        id: "startMenuRecommendations",
        hive: Hive::Hkcu,
        subkey: r"SOFTWARE\Microsoft\Windows\CurrentVersion\ContentDeliveryManager",
        value: "SubscribedContent-338388Enabled",
        on_value: 0,
    },
    Def {
        id: "spotlightLock",
        hive: Hive::Hkcu,
        subkey: r"SOFTWARE\Policies\Microsoft\Windows\CloudContent",
        value: "DisableWindowsSpotlightFeatures",
        on_value: 1,
    },
    Def {
        id: "spotlightActionCenter",
        hive: Hive::Hkcu,
        subkey: r"SOFTWARE\Policies\Microsoft\Windows\CloudContent",
        value: "DisableWindowsSpotlightOnActionCenter",
        on_value: 1,
    },
    Def {
        id: "tailoredAds",
        hive: Hive::Hkcu,
        subkey: r"SOFTWARE\Policies\Microsoft\Windows\CloudContent",
        value: "DisableTailoredExperiencesWithDiagnosticData",
        on_value: 1,
    },
    // --- Machine-wide: search/Cortana, error reporting, telemetry ---
    Def {
        id: "cortana",
        hive: Hive::Hklm,
        subkey: r"SOFTWARE\Policies\Microsoft\Windows\Windows Search",
        value: "AllowCortana",
        on_value: 0,
    },
    Def {
        id: "webSearch",
        hive: Hive::Hklm,
        subkey: r"SOFTWARE\Policies\Microsoft\Windows\Windows Search",
        value: "DisableWebSearch",
        on_value: 1,
    },
    Def {
        id: "connectedWebSearch",
        hive: Hive::Hklm,
        subkey: r"SOFTWARE\Policies\Microsoft\Windows\Windows Search",
        value: "ConnectedSearchUseWeb",
        on_value: 0,
    },
    Def {
        id: "wer",
        hive: Hive::Hklm,
        subkey: r"SOFTWARE\Policies\Microsoft\Windows\Windows Error Reporting",
        value: "Disabled",
        on_value: 1,
    },
    Def {
        id: "telemetry",
        hive: Hive::Hklm,
        subkey: r"SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\DataCollection",
        value: "AllowTelemetry",
        on_value: 0,
    },
];

fn hive_key(hive: &Hive) -> HKEY {
    match hive {
        Hive::Hkcu => HKEY_CURRENT_USER,
        Hive::Hklm => HKEY_LOCAL_MACHINE,
    }
}

fn scope_of(hive: &Hive) -> &'static str {
    match hive {
        Hive::Hkcu => "hkcu",
        Hive::Hklm => "hklm",
    }
}

fn is_elevated() -> bool {
    unsafe { IsUserAnAdmin().as_bool() }
}

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0u16]).collect()
}

fn check(err: WIN32_ERROR) -> Result<(), String> {
    err.ok().map_err(|e| e.message())
}

/// Read a DWORD policy value. Returns None when the value is absent or not a
/// DWORD.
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

unsafe fn open_read(hive: &Hive, subkey: &str) -> Option<HKEY> {
    let wide = to_wide(subkey);
    let mut out = HKEY::default();
    let r = RegOpenKeyExW(
        hive_key(hive),
        PCWSTR::from_raw(wide.as_ptr()),
        None,
        KEY_READ,
        &mut out,
    );
    if r.is_err() {
        None
    } else {
        Some(out)
    }
}

fn find(id: &str) -> Option<&'static Def> {
    DEFS.iter().find(|d| d.id == id)
}

/// List all tweaks with their current applied state.
pub fn query() -> Result<Vec<PolicyTweak>, String> {
    let elevated = is_elevated();
    let mut out = Vec::with_capacity(DEFS.len());
    for def in DEFS {
        let locked = matches!(def.hive, Hive::Hklm) && !elevated;
        let enabled = unsafe {
            match open_read(&def.hive, def.subkey) {
                Some(key) => {
                    let v = read_dword(key, def.value);
                    let _ = RegCloseKey(key);
                    v.map(|v| v == def.on_value).unwrap_or(false)
                }
                None => false,
            }
        };
        out.push(PolicyTweak {
            id: def.id.to_string(),
            scope: scope_of(&def.hive).to_string(),
            enabled,
            locked,
        });
    }
    Ok(out)
}

/// Apply or clear one tweak. Turning off deletes the policy value so the
/// system reverts to its built-in default.
pub fn apply(id: &str, enabled: bool) -> Result<(), String> {
    let def = find(id).ok_or_else(|| format!("未知策略项: {id}"))?;
    if matches!(def.hive, Hive::Hklm) && !is_elevated() {
        return Err("修改本机系统策略需要管理员权限，请以管理员身份运行".into());
    }

    unsafe {
        let wide_sub = to_wide(def.subkey);
        let wide_val = to_wide(def.value);
        if enabled {
            let access = REG_SAM_FLAGS(KEY_SET_VALUE.0 | KEY_CREATE_SUB_KEY.0);
            let mut key = HKEY::default();
            check(RegCreateKeyExW(
                hive_key(&def.hive),
                PCWSTR::from_raw(wide_sub.as_ptr()),
                None,
                PCWSTR::null(),
                REG_OPEN_CREATE_OPTIONS(0),
                access,
                None,
                &mut key,
                None,
            ))?;
            let data = def.on_value.to_le_bytes();
            check(RegSetValueExW(
                key,
                PCWSTR::from_raw(wide_val.as_ptr()),
                None,
                REG_DWORD,
                Some(&data),
            ))?;
            let _ = RegCloseKey(key);
        } else {
            // Delete the value; an absent key already means reverted to default.
            let mut key = HKEY::default();
            let r = RegOpenKeyExW(
                hive_key(&def.hive),
                PCWSTR::from_raw(wide_sub.as_ptr()),
                None,
                KEY_SET_VALUE,
                &mut key,
            );
            if r.is_ok() {
                let _ = RegDeleteValueW(key, PCWSTR::from_raw(wide_val.as_ptr()));
                let _ = RegCloseKey(key);
            }
        }
    }
    Ok(())
}
