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
///
/// 这个回执必须能回答三件事，否则用户看到的就是「假按钮」：启动的命令到底是
/// 什么、进程还在不在、失败时为什么失败（退出码 + 卸载器自己打印的输出）。
#[derive(Debug, Clone, Serialize)]
pub struct ProgramUninstall {
    /// The command line actually launched, after MSI normalisation.
    pub command: String,
    /// True when it goes through msiexec.
    pub msi: bool,
    /// 解析出来的可执行文件（已展开 `%VAR%`、已做 PATH 查找）。
    pub exe: String,
    /// 子进程 pid（拉起后立刻就有）。
    pub pid: Option<u32>,
    /// 观察窗口内就已退出。GUI 卸载器正常情况会在跑，立刻退出基本等于失败。
    pub exited: bool,
    /// 已退出时的退出码。
    pub exit_code: Option<i32>,
    /// 卸载器自己的输出（尾部若干行，可能是 OEM 乱码，但足以看出「找不到路径」）。
    pub output_tail: String,
    /// MSI 卸载且 Dockio 本身未提权：系统会弹 UAC，或干脆静默失败。
    pub needs_admin: bool,
    /// Dockio 当前是否以管理员身份运行。
    pub elevated: bool,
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
    let expanded = expand_env(&command);
    let (first_token, args) = split_command(&expanded);

    // 先把「要拉起的程序」解析出来并确认它存在。原来直接 `cmd /C <整条命令>`：
    // 路径失效时 cmd 只是自己退出 9009，spawn 却永远成功，于是界面报「已启动」，
    // 用户看到的就是一个点了没反应的假按钮。
    let exe_path = resolve_exe(&first_token).ok_or_else(|| {
        format!(
            "找不到卸载程序：{first_token}\n这条卸载命令已经失效（文件被删掉或登记写错了），所以点多少遍都不会有反应。\n可以用「残留」把该程序留下的目录与注册表清掉。\n原始命令：{command}"
        )
    })?;
    let exe = exe_path.display().to_string();
    let exe_lower = exe.to_lowercase();
    let msi = exe_lower.contains("msiexec");
    let elevated = is_elevated();
    let needs_admin = msi && !elevated;

    let log = std::env::temp_dir().join("dockio-uninstall.log");
    let _ = std::fs::remove_file(&log);
    let sink = std::fs::File::create(&log)
        .map_err(|err| format!("创建卸载输出日志失败（{err}）"))?;
    let sink_err = sink.try_clone().map_err(|err| format!("创建卸载输出日志失败（{err}）"))?;

    let mut cmd;
    if exe_lower.ends_with(".cmd") || exe_lower.ends_with(".bat") {
        // .cmd/.bat 只能由 cmd 解释。这里必须把「程序」与「参数」分开交给
        // Command：整条命令串里本来就带引号，再作为单个 arg 传进去会被转义成
        // `\"…\"`，cmd 不认这种转义，直接报「不是内部或外部命令」。
        cmd = Command::new("cmd.exe");
        cmd.arg("/C").arg(&exe);
        for arg in &args {
            cmd.arg(arg);
        }
    } else if exe_lower.ends_with("\\cmd.exe") {
        // 厂商把整条命令写成了 `cmd /c ...`：交给 `start ""` 重新起顶层进程，
        // 否则 cmd 会把隐藏的启动信息传给 GUI 子进程，卸载窗口根本不出现。
        // 这一段要用 raw_arg 原样递给 cmd，不能让 Rust 再加工引号。
        let rest = strip_cmd_prefix(&args);
        cmd = Command::new("cmd.exe");
        cmd.arg("/C").raw_arg(format!("start \"\" {rest}"));
    } else {
        // 直接拉起卸载器：不经过 cmd，GUI 用默认显示方式启动。
        cmd = Command::new(&exe);
        for arg in &args {
            cmd.arg(arg);
        }
    }

    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::from(sink))
        .stderr(Stdio::from(sink_err))
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|err| format!("无法启动卸载程序（{exe}）：{err}"))?;
    let pid = child.id();

    // 给卸载器 1.2 秒：GUI 卸载器会活着并开窗口；立刻退出的基本都失败了。
    let mut exited = false;
    let mut exit_code = None;
    for _ in 0..12 {
        std::thread::sleep(std::time::Duration::from_millis(100));
        match child.try_wait() {
            Ok(Some(status)) => {
                exited = true;
                exit_code = status.code();
                break;
            }
            Ok(None) => {}
            Err(_) => break,
        }
    }
    let output_tail = read_tail(&log, 600);

    if exited {
        let code = exit_code.unwrap_or(-1);
        if code != 0 {
            let hint = explain_exit(code);
            let output = if output_tail.trim().is_empty() {
                "（卸载程序没有输出任何内容）".to_string()
            } else {
                format!("它自己的输出（按系统代码页显示，可能是乱码）：\n{output_tail}")
            };
            return Err(format!(
                "卸载程序启动后立刻退出：退出码 {code}{hint}。\n{output}\n命令：{command}"
            ));
        }
    }

    Ok(ProgramUninstall {
        command,
        msi,
        exe,
        pid: Some(pid),
        exited,
        exit_code,
        output_tail,
        needs_admin,
        elevated,
    })
}

/// 展开命令里的 `%VAR%`（`cmd` 会做这件事，我们自己拉起时得自己做）。
fn expand_env(input: &str) -> String {
    let chars: Vec<char> = input.chars().collect();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '%' {
            if let Some(offset) = chars[i + 1..].iter().position(|&c| c == '%') {
                let name: String = chars[i + 1..i + 1 + offset].iter().collect();
                if !name.is_empty() {
                    if let Ok(value) = std::env::var(&name) {
                        out.push_str(&value);
                        i = i + offset + 2;
                        continue;
                    }
                }
            }
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

/// 把一条 Windows 命令行拆成「程序 + 参数」。只认两种形态：带引号的首段、
/// 或无引号且首 token 带可执行后缀；其余按首 token 当程序名处理。
fn split_command(input: &str) -> (String, Vec<String>) {
    let trimmed = input.trim();
    if let Some(rest) = trimmed.strip_prefix('"') {
        if let Some(end) = rest.find('"') {
            let exe = rest[..end].to_string();
            let args = rest[end + 1..]
                .split_whitespace()
                .map(|a| a.trim_matches('"').to_string())
                .collect();
            return (exe, args);
        }
    }
    let mut parts = trimmed.split_whitespace();
    let first = parts.next().unwrap_or_default().to_string();
    let args = parts.map(|a| a.trim_matches('"').to_string()).collect();
    (first, args)
}

/// `cmd /c <命令>` 里取出真正要跑的那一段。
fn strip_cmd_prefix(args: &[String]) -> String {
    let mut out: Vec<&str> = Vec::new();
    let mut skipping = true;
    for arg in args {
        if skipping && (arg.eq_ignore_ascii_case("/c") || arg.eq_ignore_ascii_case("/k")) {
            skipping = false;
            continue;
        }
        out.push(arg);
    }
    if out.is_empty() {
        return args.join(" ");
    }
    out.join(" ")
}

/// 找可执行文件：绝对路径直接用；裸名按 PATH 与系统目录找。
fn resolve_exe(raw: &str) -> Option<std::path::PathBuf> {
    if raw.trim().is_empty() {
        return None;
    }
    let path = std::path::Path::new(raw);
    if path.is_absolute() {
        return path.exists().then(|| path.to_path_buf());
    }
    if (raw.contains('\\') || raw.contains('/')) && path.exists() {
        return Some(path.to_path_buf());
    }
    let name = if raw.to_lowercase().ends_with(".exe") {
        raw.to_string()
    } else {
        format!("{raw}.exe")
    };
    for dir in exe_search_dirs() {
        let candidate = dir.join(&name);
        if candidate.exists() {
            return Some(candidate);
        }
    }
    None
}

fn exe_search_dirs() -> Vec<std::path::PathBuf> {
    let mut dirs: Vec<std::path::PathBuf> = Vec::new();
    if let Ok(path) = std::env::var("PATH") {
        for part in path.split(';') {
            if !part.trim().is_empty() {
                dirs.push(std::path::PathBuf::from(part));
            }
        }
    }
    for dir in [r"C:\Windows\System32", r"C:\Windows", r"C:\Windows\SysWOW64"] {
        dirs.push(std::path::PathBuf::from(dir));
    }
    dirs
}

/// 读日志尾部若干字符，只保留有内容的行。
fn read_tail(path: &std::path::Path, max: usize) -> String {
    let Ok(raw) = std::fs::read(path) else {
        return String::new();
    };
    let text = String::from_utf8_lossy(&raw);
    let lines: Vec<&str> = text
        .lines()
        .map(|line| line.trim())
        .filter(|line| !line.is_empty())
        .collect();
    let joined = lines.join("\n");
    if joined.chars().count() <= max {
        return joined;
    }
    joined.chars().skip(joined.chars().count() - max).collect()
}

fn is_elevated() -> bool {
    crate::modules::netdiag::repair::is_elevated()
}

/// 退出码翻成人话。命令提示符自己的错误输出是系统代码页，界面里常常是乱码，
/// 所以给用户看的结论不能只靠那段输出。
fn explain_exit(code: i32) -> &'static str {
    match code {
        9009 => "（Windows 找不到这条命令）",
        2 => "（找不到文件）",
        3 => "（找不到路径）",
        5 => "（拒绝访问，多半需要管理员）",
        1603 => "（MSI 安装程序报致命错误）",
        1619 => "（MSI 包打不开）",
        1625 => "（MSI 被策略拦下）",
        1633 => "（这个平台不支持该 MSI）",
        _ => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rewrites_msi_maintenance_switch_to_uninstall() {        assert_eq!(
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

    #[test]
    fn splits_quoted_and_bare_commands() {
        let (exe, args) = split_command(r#""C:\Program Files\App\uninst.exe" /S /norestart"#);
        assert_eq!(exe, r"C:\Program Files\App\uninst.exe");
        assert_eq!(args, vec!["/S", "/norestart"]);

        let (exe, args) = split_command("MsiExec.exe /x{AAAA}");
        assert_eq!(exe, "MsiExec.exe");
        assert_eq!(args, vec!["/x{AAAA}"]);

        let (exe, args) = split_command(r"C:\App\uninst.exe");
        assert!(args.is_empty());
        assert_eq!(exe, r"C:\App\uninst.exe");
    }

    #[test]
    fn expands_percent_variables() {
        std::env::set_var("DOCKIO_TEST_DIR", r"C:\DockioProbe");
        assert_eq!(
            expand_env(r"%DOCKIO_TEST_DIR%\uninst.exe /S"),
            r"C:\DockioProbe\uninst.exe /S"
        );
        // 不认识的变量原样留着，别把整条命令吃掉。
        assert_eq!(expand_env("%NOT_SET_HERE_A%tail"), "%NOT_SET_HERE_A%tail");
    }

    #[test]
    fn strips_cmd_prefix_before_starting_top_level() {
        let args = vec!["/c".to_string(), r#""C:\App\uninst.exe""#.to_string(), "/S".to_string()];
        assert_eq!(strip_cmd_prefix(&args), r#""C:\App\uninst.exe" /S"#);
    }

    /// 带引号的 `.cmd` 必须「程序 + 参数分开」交给 Command。
    ///
    /// 整条 `"C:\x\uninst.cmd"` 当一个 arg 传进去，Rust 会把引号转义成 `\"…\"`，
    /// cmd 不认这种转义，直接 9009 —— 这就是「卸载按钮是假按钮」的现场。
    #[test]
    fn quoted_cmd_script_runs_only_when_split() {
        let dir = std::env::temp_dir().join("dockio-uninst-split-test");
        std::fs::create_dir_all(&dir).unwrap();
        let marker = dir.join("marker.txt");
        let _ = std::fs::remove_file(&marker);
        let script = dir.join("probe.cmd");
        std::fs::write(
            &script,
            format!("@echo off\r\necho ok > \"{}\"\r\n", marker.display()),
        )
        .unwrap();
        let quoted = format!("\"{}\"", script.display());

        // 新写法：拆开传。
        let (exe, args) = split_command(&quoted);
        let good = Command::new("cmd.exe")
            .arg("/C")
            .arg(&exe)
            .args(&args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .status()
            .unwrap();
        assert!(good.success(), "拆开传应当跑通：{good:?}");
        assert!(marker.exists(), "脚本没有写出 marker");

        // 旧写法：整条带引号的串当一个 arg。
        let _ = std::fs::remove_file(&marker);
        let bad = Command::new("cmd.exe")
            .arg("/C")
            .arg(&quoted)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .status()
            .unwrap();
        assert!(!bad.success(), "旧写法本应失败（引号被转义），实际成功了：{bad:?}");
        assert!(!marker.exists(), "旧写法不该写出 marker");

        let _ = std::fs::remove_dir_all(&dir);
    }
}
