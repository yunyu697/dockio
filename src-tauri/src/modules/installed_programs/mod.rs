// Installed programs: enumeration of entries registered under the registry
// Uninstall keys (HKLM 64-bit, HKLM WOW6432Node, HKCU), plus launching the
// program's own uninstaller. The uninstaller is the vendor's: we hand it the
// command line it registered and let it run interactively — we never delete an
// application's files ourselves. System components and OS hotfixes / updates
// are filtered out.

use serde::Serialize;
use std::os::windows::process::CommandExt;
use std::process::{Command, Stdio};
use windows::core::{PWSTR, PCWSTR};
use windows::Win32::System::Registry::{
    RegCloseKey, RegDeleteTreeW, RegEnumKeyExW, RegOpenKeyExW, RegQueryValueExW, HKEY,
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
    /// EstimatedSize from the registry, already converted to bytes (0 when absent).
    pub size_bytes: i64,
    /// The command line the vendor registered for uninstalling (may be empty).
    pub uninstall_string: String,
    /// A silent variant when the vendor registered one.
    pub quiet_uninstall_string: String,
}

/// What the UI needs to show after asking for an uninstall.
#[derive(Debug, Clone, Serialize)]
pub struct ProgramUninstall {
    /// The command line actually launched, after MSI normalisation.
    pub command: String,
    /// True when it goes through msiexec.
    pub msi: bool,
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
        install_location: reg_string(key, "InstallLocation")
            .unwrap_or_default()
            .trim()
            .trim_matches('"')
            .to_string(),
        scope: scope.to_string(),
        size_bytes: reg_u32(key, "EstimatedSize").unwrap_or(0) as i64 * 1024,
        uninstall_string: reg_string(key, "UninstallString").unwrap_or_default(),
        quiet_uninstall_string: reg_string(key, "QuietUninstallString").unwrap_or_default(),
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

/// Look one program up by the id the UI was given.
pub fn find(id: &str) -> Option<InstalledProgram> {
    query().into_iter().find(|p| p.id == id)
}

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Registry leftovers: an Uninstall key still carrying this program's display
/// name after the program itself is gone.
#[derive(Debug, Clone, Serialize)]
pub struct RegLeftover {
    /// `HKLM\SOFTWARE\...\Uninstall\<key>` 形式，供界面展示与删除复用。
    pub path: String,
    pub display_name: String,
}

const UNINSTALL_ROOTS: &[(&str, &str)] = &[
    ("HKLM", r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall"),
    ("HKLM", r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall"),
    ("HKCU", r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall"),
];

/// Walk the three Uninstall roots and report keys whose DisplayName still equals
/// `program_name` but whose id is not the program's own registration.
pub fn registry_leftovers(program_name: &str, own_id: &str) -> Vec<RegLeftover> {
    let mut out = Vec::new();
    for (hive, subkey) in UNINSTALL_ROOTS {
        let root_key = match *hive {
            "HKCU" => HKEY_CURRENT_USER,
            _ => HKEY_LOCAL_MACHINE,
        };
        unsafe {
            let mut root = HKEY::default();
            if RegOpenKeyExW(
                root_key,
                PCWSTR::from_raw(wide(subkey).as_ptr()),
                None,
                KEY_READ,
                &mut root,
            )
            .is_err()
            {
                continue;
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
                let mut child = HKEY::default();
                let child_path = format!(r"{subkey}\{key_name}");
                if RegOpenKeyExW(
                    root_key,
                    PCWSTR::from_raw(wide(&child_path).as_ptr()),
                    None,
                    KEY_READ,
                    &mut child,
                )
                .is_ok()
                {
                    let display = reg_string(child, "DisplayName").unwrap_or_default();
                    let own = format!(
                        "{}:{key_name}",
                        if *hive == "HKCU" { "hkcu" } else { "hklm" }
                    );
                    if !display.trim().is_empty()
                        && display.trim().eq_ignore_ascii_case(program_name.trim())
                        && own != own_id
                    {
                        out.push(RegLeftover {
                            path: format!("{hive}\\{subkey}\\{key_name}"),
                            display_name: display,
                        });
                    }
                    let _ = RegCloseKey(child);
                }
                idx += 1;
            }
            let _ = RegCloseKey(root);
        }
    }
    out
}

/// Rewrite an uninstall key path (`HKLM\SOFTWARE\...\Uninstall\<key>`) into
/// (hive, subkey) and delete the whole key tree. Verifies the DisplayName first
/// so a stale id can never nuke a different product's registration.
pub fn delete_uninstall_key(path: &str, expect_name: &str) -> Result<(), String> {
    let (hive_name, subkey) = path
        .split_once('\\')
        .ok_or_else(|| format!("注册表路径不完整：{path}"))?;
    let hkey = match hive_name.to_ascii_uppercase().as_str() {
        "HKLM" => HKEY_LOCAL_MACHINE,
        "HKCU" => HKEY_CURRENT_USER,
        other => return Err(format!("不支持的根键：{other}")),
    };
    unsafe {
        let mut key = HKEY::default();
        if RegOpenKeyExW(
            hkey,
            PCWSTR::from_raw(wide(subkey).as_ptr()),
            None,
            KEY_READ,
            &mut key,
        )
        .is_err()
        {
            return Err(format!("这个键已经不存在了：{path}"));
        }
        let display = reg_string(key, "DisplayName").unwrap_or_default();
        let _ = RegCloseKey(key);
        if !display.trim().eq_ignore_ascii_case(expect_name.trim()) {
            return Err(format!(
                "键里的 DisplayName 是「{display}」，不是「{expect_name}」，已中止"
            ));
        }
        crate::modules::installed_programs::delete_tree(hkey, subkey)
    }
}

pub(crate) fn delete_tree(hkey: HKEY, subkey: &str) -> Result<(), String> {
    unsafe {
        // windows-rs 0.61 里 RegDeleteTreeW 直接返 WIN32_ERROR，用 .ok() 转 Result。
        RegDeleteTreeW(hkey, PCWSTR::from_raw(wide(subkey).as_ptr()))
            .ok()
            .map_err(|err| format!("删除注册表键失败：{err}"))
    }
}

/// `MsiExec.exe /I{GUID}` is what many MSI registrations write, but `/I` opens
/// the **maintenance** dialog (修改/修复/删除), not the uninstall flow. `/X` goes
/// straight to uninstall. Rewrite it before launching.
fn to_uninstall_switch(command: &str) -> String {
    let lower = command.to_lowercase();
    if !lower.contains("msiexec") {
        return command.to_string();
    }
    let mut out = String::with_capacity(command.len());
    let bytes: Vec<char> = command.chars().collect();
    let mut i = 0;
    while i < bytes.len() {
        let c = bytes[i];
        let two = if i + 1 < bytes.len() {
            bytes[i + 1].to_ascii_lowercase()
        } else {
            ' '
        };
        // `/I` or `/i` followed by `{` (or whitespace then `{`) is the maintenance form.
        if c == '/' && two == 'i' {
            let mut j = i + 2;
            while j < bytes.len() && bytes[j] == ' ' {
                j += 1;
            }
            if j < bytes.len() && bytes[j] == '{' {
                out.push_str("/x");
                i += 2;
                continue;
            }
        }
        out.push(c);
        i += 1;
    }
    out
}

/// Ask the program's own uninstaller to run.
///
/// This deliberately does **not** wait: uninstallers are interactive GUI apps,
/// and holding a blocking call for them would freeze the page. The command is
/// returned so the UI can show exactly what was launched.
pub fn uninstall(id: &str) -> Result<ProgramUninstall, String> {
    let program = find(id).ok_or_else(|| "这个程序已经不在列表里了，刷新看看".to_string())?;
    let raw = if !program.uninstall_string.trim().is_empty() {
        program.uninstall_string.trim().to_string()
    } else if !program.quiet_uninstall_string.trim().is_empty() {
        program.quiet_uninstall_string.trim().to_string()
    } else {
        return Err(format!(
            "{} 没有登记卸载命令，可能已经被删掉了；可以只检查残留",
            program.name
        ));
    };

    let command = to_uninstall_switch(&raw);
    let msi = command.to_lowercase().contains("msiexec");

    // `cmd /C` so that quoted paths and arguments survive as the vendor wrote them.
    Command::new("cmd.exe")
        .arg("/C")
        .arg(&command)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|err| format!("无法启动卸载程序：{err}"))?;

    Ok(ProgramUninstall { command, msi })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rewrites_msi_maintenance_switch_to_uninstall() {
        assert_eq!(
            to_uninstall_switch(r"MsiExec.exe /I{0C6D2C6D-1234-5678-9ABC-DEF012345678}"),
            r"MsiExec.exe /x{0C6D2C6D-1234-5678-9ABC-DEF012345678}"
        );
        assert_eq!(
            to_uninstall_switch(r"msiexec /i {AAAA}"),
            r"msiexec /x {AAAA}"
        );
        // `/x` 已经是卸载，不能被改写；`/i` 后面不是 GUID 也不动。
        assert_eq!(
            to_uninstall_switch(r"MsiExec.exe /X{AAAA}"),
            r"MsiExec.exe /X{AAAA}"
        );
        assert_eq!(to_uninstall_switch("msiexec /i notaguid"), "msiexec /i notaguid");
        // 非 MSI 命令原样保留。
        assert_eq!(
            to_uninstall_switch(r"C:\App\uninst.exe /S"),
            r"C:\App\uninst.exe /S"
        );
    }
}
