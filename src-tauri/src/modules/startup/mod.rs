// Startup (autostart) items: entries registered to run at logon.
//
// Sources cover the classic Run registry keys and the per-user / shared
// Startup folders. Per-user (HKCU) entries are removable without elevation;
// machine-wide (HKLM) entries require an elevated process. This module lists
// and removes entries; disabling without removal (StartupApproved) is a
// later iteration.

use serde::Serialize;
use std::path::{Path, PathBuf};
use windows::core::{GUID, Interface, PCWSTR};
use windows::Win32::Foundation::WIN32_ERROR;
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, IPersistFile, CLSCTX_ALL,
    COINIT_MULTITHREADED, STGM_READ,
};
use windows::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegEnumValueW, RegOpenKeyExW,
    RegQueryValueExW, RegSetValueExW, HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE,
    KEY_CREATE_SUB_KEY, KEY_READ, KEY_SET_VALUE, REG_BINARY, REG_OPEN_CREATE_OPTIONS,
    REG_SAM_FLAGS, REG_VALUE_TYPE,
};
use windows::Win32::UI::Shell::{IsUserAnAdmin, IShellLinkW};

/// CLSID_ShellLink (verified against ShlGuid.idl / Shell32).
const CLSID_SHELL_LINK: GUID = GUID::from_values(
    0x00021401,
    0x0000,
    0x0000,
    [0xC0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46],
);

/// RAII COM apartment initializer for the calling thread. Pairs
/// `CoInitializeEx` with `CoUninitialize` so the blocking thread can safely
/// call the ShellLink COM API.
struct ComGuard;

impl ComGuard {
    fn init() -> Result<Self, String> {
        let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        hr.ok().map_err(|e| e.message())?;
        Ok(Self)
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        unsafe { CoUninitialize() };
    }
}

/// One autostart entry surfaced to the UI.
#[derive(Debug, Clone, Serialize)]
pub struct StartupItem {
    /// Stable identifier: `<source>:<name>`.
    pub id: String,
    /// Registry value name, or shortcut file stem for folder entries.
    pub name: String,
    /// Command line (Run keys) or shortcut file name (folders).
    pub command: String,
    /// hkcu_run | hklm_run | hklm_wow_run | hkcu_startup | hklm_startup
    pub source: String,
    /// hkcu | hklm
    pub scope: String,
    /// Whether the current process can remove this entry.
    pub deletable: bool,
    /// Whether the entry is disabled via StartupApproved (startup retained but
    /// not launched at logon).
    pub disabled: bool,
}

const RUN_PATH: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const WOW_RUN_PATH: &str = r"Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Run";
const APPROVED_ROOT: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved";

/// Describes one autostart source.
struct SourceDef {
    id: &'static str,
    scope: &'static str,
    /// Registry hive for Run keys; None for folder sources.
    hive: Option<HKEY>,
    /// Registry subkey for Run keys.
    subkey: &'static str,
    /// Startup folder path (env-expanded at query time) for folder sources.
    folder_env: Option<&'static str>,
    /// StartupApproved subkey: "Run" or "StartupFolder".
    approved: &'static str,
}

const SOURCES: &[SourceDef] = &[
    SourceDef {
        id: "hkcu_run",
        scope: "hkcu",
        hive: Some(HKEY_CURRENT_USER),
        subkey: RUN_PATH,
        folder_env: None,
        approved: "Run",
    },
    SourceDef {
        id: "hklm_run",
        scope: "hklm",
        hive: Some(HKEY_LOCAL_MACHINE),
        subkey: RUN_PATH,
        folder_env: None,
        approved: "Run",
    },
    SourceDef {
        id: "hklm_wow_run",
        scope: "hklm",
        hive: Some(HKEY_LOCAL_MACHINE),
        subkey: WOW_RUN_PATH,
        folder_env: None,
        approved: "Run",
    },
    SourceDef {
        id: "hkcu_startup",
        scope: "hkcu",
        hive: None,
        subkey: "",
        folder_env: Some("APPDATA"),
        approved: "StartupFolder",
    },
    SourceDef {
        id: "hklm_startup",
        scope: "hklm",
        hive: None,
        subkey: "",
        folder_env: Some("ProgramData"),
        approved: "StartupFolder",
    },
];

fn startup_folder(env: &str) -> Option<PathBuf> {
    let base = std::env::var(env).ok()?;
    let rel = "Microsoft\\Windows\\Start Menu\\Programs\\Startup";
    Some(PathBuf::from(base).join(rel))
}

fn check(err: WIN32_ERROR) -> Result<(), String> {
    err.ok().map_err(|e| e.message())
}

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0u16]).collect()
}

fn is_elevated() -> bool {
    unsafe { IsUserAnAdmin().as_bool() }
}

/// Truncate a wide buffer at the first NUL and decode it lossily.
fn decode_wide(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

/// Resolve a `.lnk` shortcut to `"<target> <arguments>"` via ShellLink COM.
/// Falls back to the file name when the shortcut cannot be read.
fn resolve_lnk(path: &Path) -> String {
    let fallback = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or_default()
        .to_string();

    unsafe {
        let link: IShellLinkW = match CoCreateInstance(&CLSID_SHELL_LINK, None, CLSCTX_ALL) {
            Ok(l) => l,
            Err(_) => return fallback,
        };
        let persist: IPersistFile = match link.cast() {
            Ok(p) => p,
            Err(_) => return fallback,
        };

        let wide_path = to_wide(&path.to_string_lossy());
        if persist
            .Load(PCWSTR::from_raw(wide_path.as_ptr()), STGM_READ)
            .is_err()
        {
            return fallback;
        }

        let mut target = [0u16; 260];
        let mut args = [0u16; 1024];
        let target = match link.GetPath(&mut target, std::ptr::null_mut(), 0) {
            Ok(_) => decode_wide(&target),
            Err(_) => String::new(),
        };
        let args = match link.GetArguments(&mut args) {
            Ok(_) => decode_wide(&args),
            Err(_) => String::new(),
        };

        if target.is_empty() {
            fallback
        } else if args.is_empty() {
            target
        } else {
            format!("{target} {args}")
        }
    }
}

/// Read a Run value's command line as a string. Expands nothing; REG_EXPAND_SZ
/// entries are returned verbatim.
unsafe fn read_run_value(key: HKEY, name: &str) -> Option<String> {
    let wide_name = to_wide(name);
    let mut ty = REG_VALUE_TYPE::default();
    let mut len: u32 = 0;
    let r = RegQueryValueExW(
        key,
        PCWSTR::from_raw(wide_name.as_ptr()),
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
        PCWSTR::from_raw(wide_name.as_ptr()),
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
    Some(String::from_utf16_lossy(&wide).trim_matches('\0').to_string())
}

fn approved_hive(def: &SourceDef) -> HKEY {
    if def.scope == "hkcu" {
        HKEY_CURRENT_USER
    } else {
        HKEY_LOCAL_MACHINE
    }
}

fn approved_path(def: &SourceDef) -> String {
    format!(r"{APPROVED_ROOT}\{}", def.approved)
}

/// Read the StartupApproved first byte: `0x03` means disabled; anything else
/// (absent entry, 0x01/0x02/0x04) is treated as enabled.
unsafe fn read_approved_disabled(def: &SourceDef, value_name: &str) -> bool {
    let wide_base = to_wide(&approved_path(def));
    let mut key = HKEY::default();
    if RegOpenKeyExW(
        approved_hive(def),
        PCWSTR::from_raw(wide_base.as_ptr()),
        None,
        KEY_READ,
        &mut key,
    )
    .is_err()
    {
        return false;
    }

    let wide_name = to_wide(value_name);
    let mut ty = REG_VALUE_TYPE::default();
    let mut len: u32 = 0;
    let r = RegQueryValueExW(
        key,
        PCWSTR::from_raw(wide_name.as_ptr()),
        None,
        Some(&mut ty),
        None,
        Some(&mut len),
    );
    if r.is_err() || len == 0 {
        let _ = RegCloseKey(key);
        return false;
    }
    let mut buf = vec![0u8; len as usize];
    let r2 = RegQueryValueExW(
        key,
        PCWSTR::from_raw(wide_name.as_ptr()),
        None,
        Some(&mut ty),
        Some(buf.as_mut_ptr()),
        Some(&mut len),
    );
    let _ = RegCloseKey(key);
    if r2.is_err() || buf.is_empty() {
        false
    } else {
        buf[0] == 0x03
    }
}

/// Write the StartupApproved state without touching the original Run entry or
/// shortcut. The 12-byte blob's first byte is `0x02` enabled / `0x03` disabled;
/// the remaining bytes are zero, matching the registry's own enabled entries.
unsafe fn write_approved(def: &SourceDef, value_name: &str, enabled: bool) -> Result<(), String> {
    let wide_base = to_wide(&approved_path(def));
    let access = REG_SAM_FLAGS(KEY_SET_VALUE.0 | KEY_CREATE_SUB_KEY.0);
    let mut key = HKEY::default();
    check(RegCreateKeyExW(
        approved_hive(def),
        PCWSTR::from_raw(wide_base.as_ptr()),
        None,
        PCWSTR::null(),
        REG_OPEN_CREATE_OPTIONS(0),
        access,
        None,
        &mut key,
        None,
    ))?;

    let state: u8 = if enabled { 0x02 } else { 0x03 };
    let blob = [state, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    let wide_name = to_wide(value_name);
    check(RegSetValueExW(
        key,
        PCWSTR::from_raw(wide_name.as_ptr()),
        None,
        REG_BINARY,
        Some(&blob),
    ))?;
    let _ = RegCloseKey(key);
    Ok(())
}

/// Enumerate one Run registry key into the result list.
unsafe fn enum_run_key(def: &SourceDef, out: &mut Vec<StartupItem>) {
    let Some(hkey) = def.hive else { return };
    let wide_sub = to_wide(def.subkey);
    let mut key = HKEY::default();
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

    let elevated = is_elevated();
    let deletable = def.scope == "hkcu" || elevated;

    let mut index = 0u32;
    loop {
        let mut name_buf = [0u16; 256];
        let mut name_len: u32 = 255;
        let mut data_len: u32 = 8192;
        let mut data_buf = vec![0u8; 8192];

        let r = RegEnumValueW(
            key,
            index,
            Some(windows::core::PWSTR(name_buf.as_mut_ptr())),
            &mut name_len,
            None,
            None,
            Some(data_buf.as_mut_ptr()),
            Some(&mut data_len),
        );
        if r.is_err() {
            break;
        }
        let name = String::from_utf16_lossy(&name_buf[..name_len as usize]);
        let command = read_run_value(key, &name).unwrap_or_default();
        let disabled = read_approved_disabled(def, &name);
        out.push(StartupItem {
            id: format!("{}:{}", def.id, name),
            name,
            command,
            source: def.id.to_string(),
            scope: def.scope.to_string(),
            deletable,
            disabled,
        });
        index += 1;
    }
    let _ = RegCloseKey(key);
}

/// Enumerate one Startup folder's shortcut files.
fn enum_startup_folder(def: &SourceDef, out: &mut Vec<StartupItem>) {
    let Some(env) = def.folder_env else { return };
    let Some(dir) = startup_folder(env) else { return };
    let Ok(read) = std::fs::read_dir(dir) else { return };

    let elevated = is_elevated();
    let deletable = def.scope == "hkcu" || elevated;

    for item in read.flatten() {
        let path = item.path();
        let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
            continue;
        };
        if !ext.eq_ignore_ascii_case("lnk") {
            continue;
        }
        let name = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or_default()
            .to_string();
        let file_name = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or_default()
            .to_string();
        let command = resolve_lnk(&path);
        let disabled = unsafe { read_approved_disabled(def, &file_name) };
        out.push(StartupItem {
            id: format!("{}:{}", def.id, name),
            name,
            command,
            source: def.id.to_string(),
            scope: def.scope.to_string(),
            deletable,
            disabled,
        });
    }
}

/// List all autostart entries across every source.
pub fn query() -> Result<Vec<StartupItem>, String> {
    let _guard = ComGuard::init()?;
    let mut out = Vec::new();
    for def in SOURCES {
        if def.hive.is_some() {
            unsafe { enum_run_key(def, &mut out) };
        } else {
            enum_startup_folder(def, &mut out);
        }
    }
    Ok(out)
}

/// What a write actually left behind, read back from the machine instead of
/// assumed from a successful API call. The bar re-points at this row, so the
/// next click acts on the state Windows is really in.
#[derive(Debug, Clone, Serialize)]
pub struct StartupOutcome {
    /// `<source>:<name>` of the row that was written.
    pub id: String,
    pub name: String,
    /// Whether a fresh enumeration still lists the entry (remove only).
    pub removed: bool,
    /// StartupApproved state read back after the write (enable/disable only).
    pub disabled: bool,
    /// Whether the machine's state matches the request.
    pub applied: bool,
}

/// Why a write did not happen or did not land. `code` is what the UI translates;
/// `detail` is Windows' own words and may be empty.
#[derive(Debug, Clone, Serialize)]
pub struct StartupFailure {
    pub code: String,
    pub detail: String,
}

impl StartupFailure {
    fn new(code: &str, detail: impl Into<String>) -> Self {
        Self {
            code: code.to_string(),
            detail: detail.into(),
        }
    }
}

/// A panicked worker thread arrives as `String`; keep it visible as a plain
/// failure rather than swallowing it.
impl From<String> for StartupFailure {
    fn from(detail: String) -> Self {
        Self::new("failed", detail)
    }
}

fn win32_code(e: &windows::core::Error) -> u32 {
    (e.code().0 as u32) & 0xFFFF
}

/// Map a Win32 refusal to the code the UI owns a sentence for.
fn code_for(e: &windows::core::Error) -> &'static str {
    match win32_code(e) {
        5 => "denied",
        2 | 3 => "not_found",
        _ => "failed",
    }
}

/// The `:` split doubles as the id contract: `<source>:<name>`. A name may
/// itself contain `:` (e.g. a Run value of `C:\path`), so only the first one
/// separates.
fn split_id(id: &str) -> Result<(&SourceDef, &str), StartupFailure> {
    let Some((source, name)) = id.split_once(':') else {
        return Err(StartupFailure::new("invalid_id", id));
    };
    if name.is_empty() {
        return Err(StartupFailure::new("invalid_id", id));
    }
    SOURCES
        .iter()
        .find(|s| s.id == source)
        .map(|def| (def, name))
        .ok_or_else(|| StartupFailure::new("invalid_id", source))
}

/// Remove one autostart entry by its id. Machine-wide entries require elevation.
/// Success is only reported after a fresh enumeration no longer lists the entry.
pub fn remove(id: &str) -> Result<StartupOutcome, StartupFailure> {
    let (def, name) = split_id(id)?;
    let owner_of = |id: String| -> StartupOutcome {
        StartupOutcome {
            id: id.clone(),
            name: name.to_string(),
            removed: false,
            disabled: false,
            applied: false,
        }
    };

    if def.scope == "hklm" && !is_elevated() {
        return Err(StartupFailure::new(
            "denied",
            "removing a machine-wide entry needs an elevated session",
        ));
    }

    match def.hive {
        Some(hkey) => unsafe {
            let wide_sub = to_wide(def.subkey);
            let wide_name = to_wide(name);
            let mut key = HKEY::default();
            if let Err(e) = RegOpenKeyExW(
                hkey,
                PCWSTR::from_raw(wide_sub.as_ptr()),
                None,
                KEY_SET_VALUE,
                &mut key,
            )
            .ok()
            {
                return Err(StartupFailure::new(code_for(&e), e.message()));
            }
            let del = RegDeleteValueW(key, PCWSTR::from_raw(wide_name.as_ptr()));
            let _ = RegCloseKey(key);
            if let Err(e) = del.ok() {
                return Err(StartupFailure::new(code_for(&e), e.message()));
            }
        },
        None => {
            let Some(env) = def.folder_env else {
                return Err(StartupFailure::new("invalid_id", def.id));
            };
            let Some(dir) = startup_folder(env) else {
                return Err(StartupFailure::new("not_found", env));
            };
            // Match the shortcut by stem; restore the .lnk extension.
            let target = std::fs::read_dir(dir)
                .map_err(|e| StartupFailure::new("not_found", e.to_string()))?
                .flatten()
                .map(|e| e.path())
                .find(|p| {
                    p.file_stem()
                        .and_then(|s| s.to_str())
                        .map(|s| s.eq_ignore_ascii_case(name))
                        .unwrap_or(false)
                });
            let Some(target) = target else {
                return Err(StartupFailure::new("not_found", name));
            };
            if let Err(e) = std::fs::remove_file(&target) {
                let code = match e.kind() {
                    std::io::ErrorKind::PermissionDenied => "denied",
                    std::io::ErrorKind::NotFound => "not_found",
                    _ => "failed",
                };
                return Err(StartupFailure::new(code, e.to_string()));
            }
        }
    }

    // Read back: the entry must be gone from a fresh enumeration.
    let still_there = query()
        .unwrap_or_default()
        .iter()
        .any(|item| item.id == id);
    let mut out = owner_of(id.to_string());
    out.removed = !still_there;
    out.applied = !still_there;
    if still_there {
        return Err(StartupFailure::new(
            "still_present",
            "the entry is still listed after the write",
        ));
    }
    Ok(out)
}

/// Enable or disable an entry via StartupApproved, retaining the original Run
/// value or shortcut. Machine-wide entries require elevation. The returned
/// state is read back from StartupApproved, not echoed from the request.
pub fn set_enabled(id: &str, enabled: bool) -> Result<StartupOutcome, StartupFailure> {
    let (def, name) = split_id(id)?;

    if def.scope == "hklm" && !is_elevated() {
        return Err(StartupFailure::new(
            "denied",
            "changing a machine-wide entry needs an elevated session",
        ));
    }

    // Run keys: the Approved value name matches the registry value name.
    // Folder entries: it matches the full shortcut file name (with .lnk).
    let value_name: String = match def.hive {
        Some(_) => name.to_string(),
        None => {
            let Some(env) = def.folder_env else {
                return Err(StartupFailure::new("invalid_id", def.id));
            };
            let Some(dir) = startup_folder(env) else {
                return Err(StartupFailure::new("not_found", env));
            };
            let found = std::fs::read_dir(dir)
                .map_err(|e| StartupFailure::new("not_found", e.to_string()))?
                .flatten()
                .map(|e| e.path())
                .find(|p| {
                    p.file_stem()
                        .and_then(|s| s.to_str())
                        .map(|s| s.eq_ignore_ascii_case(name))
                        .unwrap_or(false)
                })
                .and_then(|p| p.file_name().and_then(|s| s.to_str()).map(|s| s.to_string()));
            found.ok_or_else(|| StartupFailure::new("not_found", name))?
        }
    };

    unsafe {
        write_approved(def, &value_name, enabled)
            .map_err(|e| StartupFailure::new("failed", e))?;
        // Read back rather than trusting the write.
        let disabled = read_approved_disabled(def, &value_name);
        Ok(StartupOutcome {
            id: id.to_string(),
            name: name.to_string(),
            removed: false,
            disabled,
            applied: disabled == !enabled,
        })
    }
}
