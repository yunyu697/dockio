// "This PC" namespace guard: third-party software often registers a CLSID
// under the Explorer MyComputer NameSpace key so its icon appears in the
// This PC root view. This module enumerates HKCU / HKLM / WOW6432Node,
// resolves the owning application, and lets a persisted blocklist remove
// per-user entries on every poll. Machine-wide entries need elevation and
// are only reported.

mod acl;
mod shell;

use serde::Serialize;
use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};
use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::WIN32_ERROR;
use windows::Win32::System::Registry::{
    RegCloseKey, RegDeleteKeyExW, RegEnumKeyExW, RegOpenKeyExW, RegQueryValueExW,
    HKEY, HKEY_CLASSES_ROOT, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ,
    KEY_WRITE, REG_SAM_FLAGS, REG_VALUE_TYPE,
};
use windows::Win32::UI::Shell::IsUserAnAdmin;

const NS_PATH: &str =
    r"SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\MyComputer\NameSpace";
const WOW64_NS_PATH: &str =
    r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Explorer\MyComputer\NameSpace";

/// A CLSID entry shown under This PC.
#[derive(Debug, Clone, Serialize)]
pub struct NamespaceIcon {
    pub clsid: String,
    /// Display name read from the CLSID registration, or a built-in fallback.
    pub name: String,
    /// Owning application name inferred from the server EXE path. Empty when
    /// the server is a system DLL (shown as a system component by the UI).
    pub app: String,
    /// Stable i18n kind key for built-in shell folders; empty otherwise.
    pub kind: String,
    /// Base64 PNG data URL of the Shell icon; empty when extraction failed.
    pub icon: String,
    /// Built-in Windows shell item, not added by third-party software.
    pub is_system: bool,
    /// `hkcu` | `hklm` | `hklm_wow64`
    pub scope: String,
    /// Only HKCU entries can be removed without elevation.
    pub deletable: bool,
    /// Whether this CLSID is on the persisted blocklist.
    pub blocked: bool,
}

/// Result of one guard pass over the persisted blocklist.
#[derive(Debug, Clone, Serialize, Default)]
pub struct GuardResult {
    /// HKCU entries removed by the guard.
    pub removed: u32,
    /// Machine-wide entries that matched the blocklist but were skipped for lack
    /// of elevation.
    pub skipped_machine: u32,
}

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0u16]).collect()
}

fn check(err: WIN32_ERROR) -> Result<(), String> {
    err.ok().map_err(|e| e.message())
}

/// Whether the current process runs with administrator elevation.
pub fn is_elevated() -> bool {
    unsafe { IsUserAnAdmin().as_bool() }
}

/// Map a UI scope key to its registry hive and subkey path.
fn scope_target(scope: &str) -> Option<(HKEY, &'static str)> {
    match scope {
        "hkcu" => Some((HKEY_CURRENT_USER, NS_PATH)),
        "hklm" => Some((HKEY_LOCAL_MACHINE, NS_PATH)),
        "hklm_wow64" => Some((HKEY_LOCAL_MACHINE, WOW64_NS_PATH)),
        _ => None,
    }
}

unsafe fn open_key(hkey: HKEY, path: &str, access: REG_SAM_FLAGS) -> Result<HKEY, String> {
    let wide = to_wide(path);
    let mut out = HKEY::default();
    check(RegOpenKeyExW(
        hkey,
        PCWSTR::from_raw(wide.as_ptr()),
        None,
        access,
        &mut out,
    ))?;
    Ok(out)
}

unsafe fn enum_clsids(key: HKEY) -> Vec<String> {
    let mut out = Vec::new();
    let mut index = 0u32;
    loop {
        let mut buf = [0u16; 256];
        let mut len: u32 = 256;
        let r = RegEnumKeyExW(
            key,
            index,
            Some(PWSTR(buf.as_mut_ptr())),
            &mut len,
            None,
            None,
            None,
            None,
        );
        if r.is_err() {
            break;
        }
        out.push(String::from_utf16_lossy(&buf[..len as usize]));
        index += 1;
    }
    out
}

unsafe fn read_string(key: HKEY, value: PCWSTR) -> Option<String> {
    let mut ty = REG_VALUE_TYPE::default();
    let mut len: u32 = 0;
    let r = RegQueryValueExW(key, value, None, Some(&mut ty), None, Some(&mut len));
    if r.is_err() || len == 0 {
        return None;
    }
    let mut buf = vec![0u8; len as usize];
    let r = RegQueryValueExW(
        key,
        value,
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
    let s = String::from_utf16_lossy(&wide);
    let trimmed = s.trim_matches('\0').to_string();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed)
    }
}

/// Built-in shell folders with stable CLSIDs. Maps a lowercased CLSID to an
/// i18n kind key and an English fallback name.
fn builtin_entry(clsid: &str) -> Option<(&'static str, &'static str)> {
    match clsid.to_lowercase().as_str() {
        "20d04fe0-3aea-1069-a2d8-08002b30309d" => Some(("thisPc", "This PC")),
        "645ff040-5081-101b-9f08-00aa002f954e" => Some(("recycleBin", "Recycle Bin")),
        "f02c1a0d-be21-4350-88b0-7367fc96ef3c" => Some(("network", "Network")),
        "21ec2020-3aea-1069-a2dd-08002b30309d" => Some(("controlPanel", "Control Panel")),
        "31c0dd25-9439-4f12-bf41-7ff4eda34337" => Some(("objects3d", "3D Objects")),
        _ => None,
    }
}

/// Map a NameSpace subkey's default value (a `CLSID_ThisPC...RegFolder`
/// internal name) to an i18n kind key. This is how standard user library
/// folders are recognized without hard-coding per-version GUIDs.
fn kind_from_reg_folder(default: &str) -> &'static str {
    // Standard library keys carry an internal name such as
    // `CLSID_ThisPCLocalDownloadsRegFolder`. Third-party entries store a display
    // name here ("Thunder Downloads"), so a keyword hit alone must not mark them
    // as a Windows component.
    if !default.starts_with("CLSID_") {
        return "";
    }
    if default.contains("Downloads") {
        "downloads"
    } else if default.contains("Pictures") {
        "pictures"
    } else if default.contains("Music") {
        "music"
    } else if default.contains("Videos") {
        "videos"
    } else if default.contains("Documents") {
        "documents"
    } else if default.contains("Desktop") {
        "desktop"
    } else {
        ""
    }
}

/// Read the (Default) value of a subkey under the given parent key.
unsafe fn child_default(parent: HKEY, sub: &str) -> Option<String> {
    let sk = open_key(parent, sub, KEY_READ).ok()?;
    let value = read_string(sk, PCWSTR::null());
    let _ = RegCloseKey(sk);
    value
}

/// Whether a registry server path lives in the OS shell directories. Only that
/// location is evidence of a Windows component: a third-party product also ships
/// `.dll` shell extensions, so the file extension alone proves nothing.
fn is_system_path(path: &str) -> bool {
    let lower = path.to_lowercase();
    let expanded = lower.replace("%systemroot%", "\\windows");
    ["\\windows\\system32", "\\windows\\syswow64", "\\windows\\winsxs"]
        .iter()
        .any(|dir| expanded.contains(dir))
}

/// Immediate parent folder of a path, skipping the generic install roots so a
/// product folder (`Thunder Network`) rather than `Program Files` is surfaced.
fn parent_app_name(path: &str) -> Option<String> {
    let generic = [
        "program files",
        "program files (x86)",
        "windows",
        "system32",
        "syswow64",
        "common files",
        "appdata",
        "local",
        "roaming",
    ];
    let mut parts: Vec<&str> = path.split(['\\', '/']).filter(|p| !p.is_empty()).collect();
    parts.pop();
    while let Some(last) = parts.pop() {
        let name = last.trim();
        if name.is_empty() || name.ends_with(':') || generic.contains(&name.to_lowercase().as_str())
        {
            continue;
        }
        return Some(name.to_string());
    }
    None
}

/// Split a server path into (application stem, is_system_component).
/// A server binary under the OS shell directories is a Windows component; any
/// other server belongs to the application that installed it, so it must not be
/// promoted to a system entry just because it is a `.dll`.
fn app_from_path(path: &str) -> (Option<String>, bool) {
    // Registry values are often quoted and may carry arguments. Only strip
    // arguments when they are unambiguous (" -" / " /"), otherwise an install
    // path such as `C:\Program Files (x86)\...` would be cut at its first space.
    let trimmed = path.trim();
    let unquoted: &str = if let Some(rest) = trimmed.strip_prefix('"') {
        rest.split('"').next().unwrap_or(rest)
    } else {
        trimmed
    };
    let cut = [unquoted.find(" -"), unquoted.find(" /")]
        .into_iter()
        .flatten()
        .min();
    let exe_path = match cut {
        Some(idx) => &unquoted[..idx],
        None => unquoted,
    };
    let file = exe_path.split(['\\', '/']).last().unwrap_or(exe_path);
    let in_sysdir = is_system_path(exe_path);
    let ext = file.rsplit_once('.').map(|(_, e)| e.to_lowercase());
    match ext.as_deref() {
        Some("dll") | Some("ocx") | Some("cpl") => {
            if in_sysdir {
                (None, true)
            } else {
                (parent_app_name(exe_path), false)
            }
        }
        _ => {
            let stem = file.rsplit_once('.').map(|(s, _)| s).unwrap_or(file);
            let stem = stem.trim();
            if !stem.is_empty() {
                (Some(stem.to_string()), in_sysdir)
            } else if in_sysdir {
                (None, true)
            } else {
                (parent_app_name(exe_path), false)
            }
        }
    }
}

/// Resolve the owning application from the server DLL/EXE path.
/// Returns (application name, is_system_component).
unsafe fn clsid_server_app(clsid: &str) -> (Option<String>, bool) {
    let sub = format!("CLSID\\{}", clsid);
    let Ok(key) = open_key(HKEY_CLASSES_ROOT, &sub, KEY_READ) else {
        return (None, false);
    };
    let mut system = false;
    let mut app: Option<String> = None;
    for subkey in ["InprocServer32", "LocalServer32"] {
        if let Ok(sk) = open_key(key, subkey, KEY_READ) {
            let v = read_string(sk, PCWSTR::null());
            let _ = RegCloseKey(sk);
            if let Some(path) = v {
                let (stem, is_sys) = app_from_path(&path);
                system = system || is_sys;
                if app.is_none() {
                    app = stem;
                }
            }
        }
    }
    let _ = RegCloseKey(key);
    (app, system)
}

unsafe fn clsid_display_name(clsid: &str) -> Option<String> {
    let sub = format!("CLSID\\{}", clsid);
    let key = open_key(HKEY_CLASSES_ROOT, &sub, KEY_READ).ok()?;
    let localized = to_wide("LocalizedString");
    let name = read_string(key, PCWSTR::null())
        .or_else(|| read_string(key, PCWSTR::from_raw(localized.as_ptr())));
    let _ = RegCloseKey(key);
    name
}

fn is_blocked(blocklist: &[String], clsid: &str) -> bool {
    blocklist
        .iter()
        .any(|b| b.eq_ignore_ascii_case(clsid))
}

fn is_valid_clsid(clsid: &str) -> bool {
    clsid.len() >= 2
        && clsid.starts_with('{')
        && clsid.ends_with('}')
        && clsid[1..clsid.len() - 1]
            .chars()
            .all(|c| c.is_ascii_hexdigit() || c == '-')
}

/// Process-internal cache of Shell-resolved names/icons, keyed by lowercased
/// CLSID. Shell calls are comparatively expensive; the cache lives for the app
/// lifetime and clears on restart.
static SHELL_CACHE: LazyLock<Mutex<HashMap<String, shell::Resolved>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn cached_resolve(clsid: &str) -> shell::Resolved {
    let key = clsid.to_lowercase();
    if let Some(hit) = SHELL_CACHE.lock().unwrap().get(&key) {
        return hit.clone();
    }
    let resolved = shell::resolve(clsid);
    SHELL_CACHE.lock().unwrap().insert(key, resolved.clone());
    resolved
}

/// Enumerate all namespace CLSIDs registered under This PC, annotated with the
/// blocklist state.
pub fn query(blocklist: &[String]) -> Result<Vec<NamespaceIcon>, String> {
    let elevated = is_elevated();
    let scopes: [(HKEY, &str, &str, bool); 3] = [
        (HKEY_CURRENT_USER, NS_PATH, "hkcu", true),
        (HKEY_LOCAL_MACHINE, NS_PATH, "hklm", elevated),
        (HKEY_LOCAL_MACHINE, WOW64_NS_PATH, "hklm_wow64", elevated),
    ];
    let mut icons = Vec::new();
    for (hkey, path, scope, deletable) in scopes {
        let key = match unsafe { open_key(hkey, path, KEY_READ) } {
            Ok(k) => k,
            Err(_) => continue,
        };
        for clsid in unsafe { enum_clsids(key) } {
            // Skip non-CLSID container subkeys such as DelegateFolders,
            // KindMap, NetworkNeighborhood, NotificationArea, etc.
            if !is_valid_clsid(&clsid) {
                continue;
            }
            let reg_default = unsafe { child_default(key, &clsid) }.unwrap_or_default();
            let builtin = builtin_entry(&clsid);
            let registry_name = unsafe { clsid_display_name(&clsid) };
            let resolved = cached_resolve(&clsid);
            let shell_name = resolved.name;
            let shell_icon = resolved.icon;
            let (server_app, server_system) = unsafe { clsid_server_app(&clsid) };

            let mut kind = kind_from_reg_folder(&reg_default).to_string();
            if kind.is_empty() {
                kind = builtin.map(|(k, _)| k).unwrap_or("").to_string();
            }
            let is_system = classify_system(&kind, server_system);
            let name = shell_name
                .or_else(|| builtin.map(|(_, en)| en.to_string()))
                .or(registry_name)
                .unwrap_or_else(|| clsid.clone());
            let app = server_app.unwrap_or_default();
            icons.push(NamespaceIcon {
                blocked: is_blocked(blocklist, &clsid),
                clsid,
                name,
                app,
                kind,
                icon: shell_icon,
                is_system,
                scope: scope.to_string(),
                deletable,
            });
        }
        unsafe {
            let _ = RegCloseKey(key);
        }
    }
    Ok(icons)
}

/// Decide which group a namespace entry belongs to. Only two facts count as
/// proof of a Windows component: the CLSID is a built-in shell folder, or the
/// server binary is an OS shell binary under System32 / SysWOW64 / WinSxS.
/// Everything else was installed by an application and belongs to the
/// third-party group — a `.dll` extension is not evidence of anything.
fn classify_system(kind: &str, server_in_system_dir: bool) -> bool {
    !kind.is_empty() || server_in_system_dir
}

unsafe fn delete_key(hkey: HKEY, path: &str, clsid: &str) -> Result<(), String> {
    let sub = format!("{}\\{}", path, clsid);
    let wide = to_wide(&sub);
    check(RegDeleteKeyExW(
        hkey,
        PCWSTR::from_raw(wide.as_ptr()),
        KEY_WRITE.0,
        None,
    ))
}

/// Guard pass: remove blocklisted entries. Per-user (HKCU) entries are removed
/// directly; machine-wide (HKLM) entries are removed only when elevated, and
/// otherwise counted as skipped for lack of elevation.
pub fn apply_blocklist(blocklist: &[String]) -> Result<GuardResult, String> {
    let mut result = GuardResult::default();
    let elevated = is_elevated();

    let hkcu_key = match unsafe { open_key(HKEY_CURRENT_USER, NS_PATH, KEY_READ) } {
        Ok(k) => k,
        Err(_) => return Ok(result),
    };
    for clsid in unsafe { enum_clsids(hkcu_key) } {
        if is_blocked(blocklist, &clsid)
            && unsafe { delete_key(HKEY_CURRENT_USER, NS_PATH, &clsid) }.is_ok()
        {
            result.removed += 1;
        }
    }
    unsafe {
        let _ = RegCloseKey(hkcu_key);
    }

    for (hkey, path) in [(HKEY_LOCAL_MACHINE, NS_PATH), (HKEY_LOCAL_MACHINE, WOW64_NS_PATH)] {
        let key = match unsafe { open_key(hkey, path, KEY_READ) } {
            Ok(k) => k,
            Err(_) => continue,
        };
        for clsid in unsafe { enum_clsids(key) } {
            if !is_blocked(blocklist, &clsid) {
                continue;
            }
            if !elevated {
                result.skipped_machine += 1;
                continue;
            }
            match unsafe { delete_key(hkey, path, &clsid) } {
                Ok(_) => result.removed += 1,
                // The key could not be removed (occupied / protected): harden
                // its DACL so standard users cannot rewrite it, and report it.
                Err(_) => {
                    let _ = acl::protect(hkey, path, &clsid);
                    result.skipped_machine += 1;
                }
            }
        }
        unsafe {
            let _ = RegCloseKey(key);
        }
    }

    Ok(result)
}

/// Remove a namespace entry immediately, without changing the blocklist.
/// Machine-wide (HKLM) entries require administrator elevation.
pub fn delete(clsid: &str, scope: &str) -> Result<(), String> {
    if !is_valid_clsid(clsid) {
        return Err("CLSID 格式不正确".into());
    }
    let (hkey, path) = scope_target(scope)
        .ok_or_else(|| "未知的注册表作用域".to_string())?;
    if hkey == HKEY_LOCAL_MACHINE && !is_elevated() {
        return Err("删除本机系统项需要管理员权限，请以管理员身份运行".into());
    }
    unsafe { delete_key(hkey, path, clsid) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn system_dlls_are_components() {
        let (app, sys) = app_from_path(r"C:\WINDOWS\system32\shell32.dll");
        assert_eq!(app, None);
        assert!(sys);
    }

    #[test]
    fn third_party_dll_in_program_files_is_not_a_component() {
        // 迅雷 / Thunder registers its This PC tile from an in-proc DLL.
        let (app, sys) =
            app_from_path(r"C:\Program Files (x86)\Thunder Network\Thunder\XunLeiBHO.dll");
        assert!(!sys, "third-party DLL must not be classified as a system component");
        assert_eq!(app.as_deref(), Some("Thunder"));
    }

    #[test]
    fn third_party_exe_is_not_a_component() {
        let (app, sys) = app_from_path(r"C:\Program Files\Vendor\app\helper.exe");
        assert!(!sys);
        assert_eq!(app.as_deref(), Some("helper"));
    }

    #[test]
    fn systemroot_variable_counts_as_system_dir() {
        let (_, sys) = app_from_path(r"%SystemRoot%\system32\shell32.dll");
        assert!(sys);
    }

    #[test]
    fn display_name_in_namespace_key_is_not_a_system_marker() {
        // A third-party entry stores a human name here ("Thunder Downloads");
        // only the internal CLSID_* library names identify built-in folders.
        assert_eq!(kind_from_reg_folder("Thunder Downloads"), "");
        assert_eq!(
            kind_from_reg_folder("CLSID_ThisPCLocalDownloadsRegFolder"),
            "downloads"
        );
    }

    #[test]
    fn classification_splits_third_party_and_system() {
        assert!(!classify_system("", false));
        assert!(classify_system("downloads", false));
        assert!(classify_system("", true));
    }
}
