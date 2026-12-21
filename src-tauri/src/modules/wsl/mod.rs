// WSL distributions: inventory, space accounting, export and compaction.
//
// 为什么要有这个模块：WSL2 发行版住在单个 ext4.vhdx 里，这个文件只会长不会缩。
// 在发行版里删掉 40 GB，Windows 侧看到的仍然是 65 GB，直到 vhdx 被压回去。回到
// 小体积有两条路：`wsl --manage <d> --set-sparse true`（WSL 3.x，转稀疏后自动回收）
// 和 `diskpart compact vdisk`（需管理员、需先停掉 WSL）。清单负责告诉用户该走哪条。
//
// 只读部分（枚举、量体积）不需要提权；两条写路径都不在背后偷偷提权，缺权限就直说。

use serde::Serialize;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use windows::core::PCWSTR;
use windows::Win32::Foundation::WIN32_ERROR;
use windows::Win32::Storage::FileSystem::{
    GetCompressedFileSizeW, GetFileAttributesW, FILE_ATTRIBUTE_SPARSE_FILE,
};
use windows::Win32::System::Registry::{
    RegCloseKey, RegEnumKeyExW, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_CURRENT_USER,
    KEY_ENUMERATE_SUB_KEYS, KEY_READ, REG_DWORD, REG_SZ, REG_VALUE_TYPE,
};

/// CREATE_NO_WINDOW：wsl.exe / diskpart 不许弹控制台窗口。
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

const LXSS: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Lxss";

/// 一个发行版。
#[derive(Debug, Clone, Serialize)]
pub struct WslDistro {
    pub name: String,
    /// 注册表里的 Version：1 = WSL1，2 = WSL2。
    pub version: u32,
    /// `wsl -l -v` 报的状态（Running / Stopped / Installing…）；取不到时为空。
    pub state: String,
    pub is_default: bool,
    /// 发行版数据目录（已去掉 `\\?\` 前缀）。
    pub base_path: String,
    pub vhdx_path: Option<String>,
    /// 文件逻辑大小。
    pub size_bytes: i64,
    /// 磁盘上实际占用的字节（稀疏文件按实际分配算）。
    pub disk_bytes: i64,
    /// 文件带稀疏属性（已转过稀疏，压缩收益小）。
    pub sparse: bool,
    /// 发行版内部 ext4 已用字节。只有运行中的发行版能读到，停着的不唤醒，给 None。
    pub used_bytes: Option<i64>,
    /// 压缩后真能还给 Windows 的量 = 实际占盘 - 内部已用。读不到内部用量时给 None。
    pub reclaimable_bytes: Option<i64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct WslSnapshot {
    /// wsl.exe 能不能跑（没装 WSL 时为 false）。
    pub available: bool,
    pub elevated: bool,
    /// `wsl --version` 解析出的版本号，取不到为空。
    pub wsl_version: String,
    pub distros: Vec<WslDistro>,
    /// 取不到清单时给界面看的原因。
    pub note: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct WslExport {
    pub path: String,
    pub bytes: i64,
    pub seconds: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct WslCompact {
    pub before_bytes: i64,
    pub after_bytes: i64,
    pub freed_bytes: i64,
    /// diskpart 的原始输出（尾部若干行），失败时给用户看。
    pub log: String,
}

/// 同一时刻只跑一条写操作（导出、压缩、稀疏切换都会长时间占住 vhdx）。
static BUSY: AtomicBool = AtomicBool::new(false);
/// 最近一次 wsl 调用失败的原始输出，供界面排查。
static LAST_ERROR: Mutex<String> = Mutex::new(String::new());

struct BusyGuard;

impl BusyGuard {
    fn acquire() -> Result<Self, String> {
        if BUSY.swap(true, Ordering::AcqRel) {
            return Err("另一个 WSL 操作正在进行，等它结束再试".into());
        }
        Ok(Self)
    }
}

impl Drop for BusyGuard {
    fn drop(&mut self) {
        BUSY.store(false, Ordering::Release);
    }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

// ---------------------------------------------------------------- 注册表

struct RegKey(HKEY);

impl Drop for RegKey {
    fn drop(&mut self) {
        unsafe {
            let _ = RegCloseKey(self.0);
        }
    }
}

fn open_key(path: &str) -> Option<RegKey> {
    let sub = wide(path);
    let mut key = HKEY::default();
    let rc = unsafe {
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(sub.as_ptr()),
            None,
            KEY_READ | KEY_ENUMERATE_SUB_KEYS,
            &mut key,
        )
    };
    (rc == WIN32_ERROR(0)).then_some(RegKey(key))
}

/// 空值名（`""`）读默认值。
fn query_raw(key: HKEY, name: &str) -> Option<(REG_VALUE_TYPE, Vec<u8>)> {
    let name_w = wide(name);
    let mut ty = REG_VALUE_TYPE::default();
    let mut size: u32 = 0;
    let rc = unsafe {
        RegQueryValueExW(
            key,
            PCWSTR(name_w.as_ptr()),
            None,
            Some(&mut ty),
            None,
            Some(&mut size),
        )
    };
    if rc != WIN32_ERROR(0) || size == 0 {
        return None;
    }
    let mut buf = vec![0u8; size as usize];
    let rc = unsafe {
        RegQueryValueExW(
            key,
            PCWSTR(name_w.as_ptr()),
            None,
            Some(&mut ty),
            Some(buf.as_mut_ptr()),
            Some(&mut size),
        )
    };
    (rc == WIN32_ERROR(0)).then(|| {
        buf.truncate(size as usize);
        (ty, buf)
    })
}

fn query_string(key: HKEY, name: &str) -> Option<String> {
    let (ty, raw) = query_raw(key, name)?;
    if ty != REG_SZ && ty != windows::Win32::System::Registry::REG_EXPAND_SZ {
        return None;
    }
    let units: Vec<u16> = raw
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .take_while(|u| *u != 0)
        .collect();
    Some(String::from_utf16_lossy(&units))
}

fn query_dword(key: HKEY, name: &str) -> Option<u32> {
    let (ty, raw) = query_raw(key, name)?;
    if ty != REG_DWORD || raw.len() < 4 {
        return None;
    }
    Some(u32::from_le_bytes([raw[0], raw[1], raw[2], raw[3]]))
}

fn enum_subkeys(key: HKEY) -> Vec<String> {
    let mut names = Vec::new();
    let mut index = 0u32;
    loop {
        let mut buf = [0u16; 256];
        let mut len = buf.len() as u32;
        let rc = unsafe {
            RegEnumKeyExW(
                key,
                index,
                Some(windows::core::PWSTR(buf.as_mut_ptr())),
                &mut len,
                None,
                None,
                None,
                None,
            )
        };
        if rc != WIN32_ERROR(0) {
            break;
        }
        names.push(String::from_utf16_lossy(&buf[..len as usize]));
        index += 1;
    }
    names
}

// ---------------------------------------------------------------- 文件体积

fn on_disk_bytes(path: &Path) -> i64 {
    use std::os::windows::ffi::OsStrExt;
    let w: Vec<u16> = path.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
    let mut high: u32 = 0;
    let low = unsafe { GetCompressedFileSizeW(PCWSTR(w.as_ptr()), Some(&mut high)) };
    if low == u32::MAX && high == 0 {
        // 读不到就退回逻辑大小，好在界面上仍是「没有可回收空间」而不是负数。
        return std::fs::metadata(path).map(|m| m.len() as i64).unwrap_or(0);
    }
    (((high as u64) << 32) | low as u64) as i64
}

fn is_sparse(path: &Path) -> bool {
    use std::os::windows::ffi::OsStrExt;
    let w: Vec<u16> = path.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
    let attr = unsafe { GetFileAttributesW(PCWSTR(w.as_ptr())) };
    attr & FILE_ATTRIBUTE_SPARSE_FILE.0 != 0
}

// ---------------------------------------------------------------- wsl.exe

/// wsl.exe 重定向输出时是 UTF-16LE；个别老版本是 ANSI。按 NUL 密度判断。
fn decode_console(bytes: &[u8]) -> String {
    if bytes.len() >= 2 {
        let odd_zero = bytes
            .iter()
            .skip(1)
            .step_by(2)
            .take(64)
            .filter(|b| **b == 0)
            .count();
        let sampled = (bytes.len() / 2).min(64).max(1);
        if odd_zero * 2 > sampled {
            let units: Vec<u16> = bytes
                .chunks_exact(2)
                .map(|c| u16::from_le_bytes([c[0], c[1]]))
                .collect();
            return String::from_utf16_lossy(&units)
                .trim_start_matches('\u{feff}')
                .to_string();
        }
    }
    String::from_utf8_lossy(bytes).to_string()
}

fn run_wsl(args: &[&str]) -> Result<String, String> {
    let out = Command::new("wsl.exe")
        .args(args)
        .stdin(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|err| format!("无法启动 wsl.exe：{err}"))?;
    let stdout = decode_console(&out.stdout);
    if !out.status.success() {
        let stderr = decode_console(&out.stderr);
        let text = if stderr.trim().is_empty() { stdout } else { stderr };
        let text = text.trim().to_string();
        if let Ok(mut slot) = LAST_ERROR.lock() {
            *slot = text.clone();
        }
        return Err(if text.is_empty() {
            format!("wsl.exe 退出码 {}", out.status.code().unwrap_or(-1))
        } else {
            text
        });
    }
    Ok(stdout)
}

/// 在**已在运行**的发行版里读 ext4 真实用量（`df -B1 --output=used,size /`）。
/// 停着的发行版不唤醒：`wsl -d` 会把它拉起来，那是副作用，不是只读。
fn used_inside(name: &str) -> Option<i64> {
    let text = run_wsl(&[
        "-d",
        name,
        "--exec",
        "df",
        "-B1",
        "--output=used,size",
        "/",
    ])
    .ok()?;
    parse_df_used(&text)
}

/// `df --output=used,size /` 的正文形如：
/// `    1234567890 65408073728`（首行是 `Used Size`）。取最后一行的第一个数字。
fn parse_df_used(text: &str) -> Option<i64> {
    let line = text
        .lines()
        .rev()
        .map(str::trim)
        .find(|l| !l.is_empty() && !l.starts_with("Used"))?;
    line.split_whitespace().next()?.parse::<i64>().ok()
}

/// `wsl -l -v` 的每行：`* 名称   状态   版本`。名称里理论上可以带空格，
/// 所以从右侧取两列，剩下的整体当名称。
fn parse_distro_list(text: &str) -> Vec<(String, String, bool)> {
    let mut rows = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let is_default = trimmed.starts_with('*');
        let body = trimmed.trim_start_matches('*').trim();
        let tokens: Vec<&str> = body.split_whitespace().collect();
        if tokens.len() < 3 {
            continue;
        }
        let version = tokens[tokens.len() - 1];
        if version.parse::<u32>().is_err() {
            // 表头 "NAME STATE VERSION" 落到这里。
            continue;
        }
        let state = tokens[tokens.len() - 2].to_string();
        let name = tokens[..tokens.len() - 2].join(" ");
        rows.push((name, state, is_default));
    }
    rows
}

fn first_version_token(text: &str) -> String {
    for token in text.split_whitespace() {
        let cleaned = token.trim_matches(|c: char| !c.is_ascii_digit() && c != '.');
        if cleaned.contains('.') && cleaned.chars().all(|c| c.is_ascii_digit() || c == '.') {
            let digits = cleaned.split('.').filter(|p| !p.is_empty()).count();
            if digits >= 2 {
                return cleaned.to_string();
            }
        }
    }
    String::new()
}

fn strip_verbatim(path: &str) -> String {
    path.trim_start_matches(r"\\?\").trim_end_matches('\\').to_string()
}

fn distro_from_registry(guid: &str) -> Option<(String, u32, String)> {
    let key = open_key(&format!("{LXSS}\\{guid}"))?;
    let name = query_string(key.0, "DistributionName")?;
    let version = query_dword(key.0, "Version").unwrap_or(2);
    let base = query_string(key.0, "BasePath").unwrap_or_default();
    Some((name, version, base))
}

/// 全量快照：注册表给身份与路径，`wsl -l -v` 给真实运行状态。
pub fn list(skip_wsl_cli: bool) -> WslSnapshot {
    let elevated = crate::modules::namespace_icons::is_elevated();

    let mut state_by_name: Vec<(String, String, bool)> = Vec::new();
    let mut wsl_version = String::new();
    let mut available = true;
    let mut note = String::new();

    if !skip_wsl_cli {
        match run_wsl(&["-l", "-v"]) {
            Ok(text) => state_by_name = parse_distro_list(&text),
            Err(err) => {
                available = false;
                note = err;
            }
        }
        if let Ok(text) = run_wsl(&["--version"]) {
            wsl_version = first_version_token(&text);
        }
    }

    let mut distros = Vec::new();
    if let Some(root) = open_key(LXSS) {
        for guid in enum_subkeys(root.0) {
            let Some((name, version, base)) = distro_from_registry(&guid) else {
                continue;
            };
            let base_path = strip_verbatim(&base);
            let candidate = PathBuf::from(&base_path).join("ext4.vhdx");
            let (vhdx_path, size_bytes, disk_bytes, sparse) = if candidate.exists() {
                let size = std::fs::metadata(&candidate)
                    .map(|m| m.len() as i64)
                    .unwrap_or(0);
                (
                    Some(candidate.display().to_string()),
                    size,
                    on_disk_bytes(&candidate),
                    is_sparse(&candidate),
                )
            } else {
                (None, 0, 0, false)
            };

            let matched = state_by_name
                .iter()
                .find(|(n, _, _)| n.eq_ignore_ascii_case(&name));
            let (state, is_default) = match matched {
                Some((_, state, default)) => (state.clone(), *default),
                None => (String::new(), false),
            };

            // 只有已经在跑的发行版才顺手读一次内部用量；停着的不叫醒它。
            let used_bytes = if state.eq_ignore_ascii_case("Running") {
                used_inside(&name)
            } else {
                None
            };

            distros.push(WslDistro {
                name,
                version,
                state,
                is_default,
                base_path,
                vhdx_path,
                size_bytes,
                disk_bytes,
                sparse,
                used_bytes,
                reclaimable_bytes: used_bytes.map(|used| (disk_bytes - used).max(0)),
            });
        }
    }

    distros.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));

    WslSnapshot {
        available,
        elevated,
        wsl_version,
        distros,
        note,
    }
}

fn find_distro(name: &str) -> Result<WslDistro, String> {
    list(true)
        .distros
        .into_iter()
        .find(|d| d.name.eq_ignore_ascii_case(name))
        .ok_or_else(|| format!("没有名为 {name} 的发行版"))
}

/// `wsl --export <distro> <file>`：整盘导成 tar，耗时按体积走。
pub fn export(name: &str, target: &str) -> Result<WslExport, String> {
    let _busy = BusyGuard::acquire()?;
    let distro = find_distro(name)?;
    if distro.version == 1 {
        // WSL1 也是 `wsl --export`，但导出的是文件系统目录树，能照用。
    }
    let started = std::time::Instant::now();
    run_wsl(&["--export", &distro.name, target])?;
    let bytes = std::fs::metadata(target)
        .map(|m| m.len() as i64)
        .unwrap_or_else(|_| 0);
    if bytes == 0 {
        return Err(format!("导出结束但 {target} 不存在或为空"));
    }
    Ok(WslExport {
        path: target.to_string(),
        bytes,
        seconds: started.elapsed().as_secs(),
    })
}

fn diskpart_compact(vhdx: &Path) -> Result<String, String> {
    let script_path = std::env::temp_dir().join(format!("dockio-compact-{}.txt", std::process::id()));
    let script = format!(
        "select vdisk file=\"{}\"\r\nattach vdisk readonly\r\ncompact vdisk\r\ndetach vdisk\r\nexit\r\n",
        vhdx.display()
    );
    std::fs::write(&script_path, script).map_err(|err| format!("写 diskpart 脚本失败：{err}"))?;

    let out = Command::new("diskpart.exe")
        .arg("/s")
        .arg(&script_path)
        .stdin(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|err| format!("无法启动 diskpart：{err}"))?;

    let mut text = decode_console(&out.stdout);
    text.push_str(&decode_console(&out.stderr));
    let _ = std::fs::remove_file(&script_path);

    let tail: String = text
        .lines()
        .filter(|l| !l.trim().is_empty())
        .rev()
        .take(12)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect::<Vec<_>>()
        .join("\n");

    if !out.status.success() {
        return Err(if tail.is_empty() {
            format!("diskpart 退出码 {}", out.status.code().unwrap_or(-1))
        } else {
            tail
        });
    }
    // diskpart 的失败常常是退出码 0 + 正文报错，不能只看退出码。
    let lower = text.to_lowercase();
    if lower.contains("error") || lower.contains("错误") || lower.contains("failed") {
        return Err(tail);
    }
    Ok(tail)
}

/// 停掉 WSL 再压 vhdx。必须管理员；这里不偷偷提权，缺权限直接回 NEED_ADMIN。
pub fn compact(name: &str) -> Result<WslCompact, String> {
    let _busy = BusyGuard::acquire()?;
    if !crate::modules::namespace_icons::is_elevated() {
        return Err("NEED_ADMIN".into());
    }
    let distro = find_distro(name)?;
    let Some(vhdx) = distro.vhdx_path.clone() else {
        return Err(format!("{} 没有 ext4.vhdx，可能不是 WSL2 发行版", distro.name));
    };
    let before = distro.disk_bytes;

    // 压缩要求 vhdx 没被占用；`wsl --shutdown` 是全局动作，界面必须提前告知。
    let _ = run_wsl(&["--shutdown"]);
    std::thread::sleep(std::time::Duration::from_secs(3));

    let log = diskpart_compact(Path::new(&vhdx))?;
    let after = on_disk_bytes(Path::new(&vhdx));

    Ok(WslCompact {
        before_bytes: before,
        after_bytes: after,
        freed_bytes: (before - after).max(0),
        log,
    })
}

/// 转稀疏 / 转回固定：`wsl --manage <d> --set-sparse <bool>`（WSL 2.0+）。
pub fn set_sparse(name: &str, sparse: bool) -> Result<WslDistro, String> {
    let _busy = BusyGuard::acquire()?;
    let distro = find_distro(name)?;
    if distro.version != 2 {
        return Err("只有 WSL2 发行版支持稀疏模式".into());
    }
    let flag = if sparse { "true" } else { "false" };
    run_wsl(&["--manage", &distro.name, "--set-sparse", flag])?;
    find_distro(&distro.name)
}

/// 最近一次失败的原始输出，界面「详情」用。
pub fn last_error() -> String {
    LAST_ERROR
        .lock()
        .map(|slot| slot.clone())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_distro_table() {
        let text = "  NAME              STATE           VERSION\r\n* ostium-build      Stopped         2\r\n  docker-desktop    Running         2\r\n";
        let rows = parse_distro_list(text);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].0, "ostium-build");
        assert_eq!(rows[0].1, "Stopped");
        assert!(rows[0].2, "星号开头那一行是默认发行版");
        assert_eq!(rows[1].0, "docker-desktop");
        assert!(!rows[1].2);
    }

    #[test]
    fn keeps_spaces_in_distro_name() {
        let rows = parse_distro_list("  Ubuntu 22.04      Running         2\n");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].0, "Ubuntu 22.04");
        assert_eq!(rows[0].1, "Running");
    }

    #[test]
    fn finds_wsl_version_token() {
        assert_eq!(
            first_version_token("WSL 版本: 3.0.5.0\n内核版本: 6.18.58.1-1"),
            "3.0.5.0"
        );
        assert_eq!(first_version_token("no digits here"), "");
    }

    #[test]
    fn decodes_utf16_and_ansi_console_text() {
        let utf16: Vec<u8> = "NAME STATE VERSION"
            .encode_utf16()
            .flat_map(|u| u.to_le_bytes())
            .collect();
        assert_eq!(decode_console(&utf16), "NAME STATE VERSION");
        assert_eq!(decode_console(b"plain ascii"), "plain ascii");
    }

    #[test]
    fn strips_verbatim_prefix() {
        assert_eq!(strip_verbatim(r"\\?\C:\Users\me\AppData\Local\State\"), r"C:\Users\me\AppData\Local\State");
        assert_eq!(strip_verbatim(r"E:\WSL\ostium-build"), r"E:\WSL\ostium-build");
    }

    /// 真机取证：读本机注册表 + 调 wsl.exe，界面上第一屏看到的就是这份数据。
    /// `cargo test --offline wsl::tests::real_machine -- --ignored --nocapture`
    #[test]
    #[ignore = "需要真机注册表与 wsl.exe"]
    fn real_machine_inventory() {
        let snap = list(false);
        println!(
            "available={} elevated={} wsl={:?} note={:?}",
            snap.available, snap.elevated, snap.wsl_version, snap.note
        );
        for d in &snap.distros {
            println!(
                "{:>20} v{} state={:>10} logical={} disk={} used={:?} reclaim={:?} sparse={} vhdx={:?}",
                d.name,
                d.version,
                d.state,
                d.size_bytes,
                d.disk_bytes,
                d.used_bytes,
                d.reclaimable_bytes,
                d.sparse,
                d.vhdx_path
            );
        }
        assert!(!snap.distros.is_empty(), "本机装了 WSL，清单不该是空的");
        assert!(snap.distros.iter().any(|d| d.size_bytes > 0));
    }

    #[test]
    fn parses_df_used_bytes() {
        assert_eq!(parse_df_used("Used  Size\n  21474836480 65408073728\n"), Some(21474836480));
        assert_eq!(parse_df_used("Used Size\n"), None);
        assert_eq!(parse_df_used(""), None);
    }
}