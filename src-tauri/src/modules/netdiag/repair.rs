//! 网络修复动作：一组写死白名单。前端只能传动作 id，命令本身由这里决定，
//! 参数以数组传给子进程——不拼命令行，也不接受任何来自界面的字符串。

use serde::Serialize;
use std::time::Instant;

/// 一个修复动作的定义。`program` + `args` 是唯一事实源：界面只拿到 id，
/// 拿不到命令行，也就不可能被诱导执行别的命令。
#[derive(Debug, Clone, Copy)]
pub struct RepairActionDef {
    pub id: &'static str,
    pub program: &'static str,
    pub args: &'static [&'static str],
    /// 需要管理员权限；未提权时直接判 `needs_admin`，不去撞 UAC。
    pub needs_admin: bool,
    /// 执行后需要重启才生效（Winsock 重置属于这一类，必须提前说清）。
    pub needs_reboot: bool,
    /// 会改动系统网络栈的动作，界面要二次确认。
    pub destructive: bool,
}

/// 白名单。顺序即界面顺序：先试代价最小的，再往上加。
///
/// 注意 `flush_dns` 也标了 `needs_admin`：实测（Windows 11，非提权）`ipconfig /flushdns`
/// 直接返回 `The requested operation requires elevation.` 且退出码 1，不是老资料里
/// 「清缓存不需要管理员」。所以四个动作全都需要提权，界面统一走「先提权再修复」。
pub const ACTIONS: [RepairActionDef; 4] = [
    RepairActionDef {
        id: "flush_dns",
        program: "ipconfig",
        args: &["/flushdns"],
        needs_admin: true,
        needs_reboot: false,
        destructive: false,
    },
    RepairActionDef {
        id: "register_dns",
        program: "ipconfig",
        args: &["/registerdns"],
        needs_admin: true,
        needs_reboot: false,
        destructive: false,
    },
    RepairActionDef {
        id: "renew_dhcp",
        program: "ipconfig",
        args: &["/renew"],
        needs_admin: true,
        needs_reboot: false,
        // 会先把网卡地址释放再重新申请，期间断网数秒。
        destructive: true,
    },
    RepairActionDef {
        id: "reset_winsock",
        program: "netsh",
        args: &["winsock", "reset"],
        needs_admin: true,
        needs_reboot: true,
        destructive: true,
    },
];

/// 输出最多留这么多字符：界面只显示一行摘要，完整日志对用户没有增量信息，
/// 但截断必须显式，不能让界面以为这就是全部。
pub const OUTPUT_LIMIT: usize = 1200;

#[derive(Debug, Clone, Serialize)]
pub struct RepairOutcome {
    pub id: String,
    /// `ok` / `failed` / `needs_admin`——稳定键，界面据此取本地化文案。
    pub status: String,
    pub exit_code: Option<i32>,
    pub output: String,
    pub needs_reboot: bool,
    /// 会不会打断现有连接。界面据此在结果里标「已断过网」，不用自己再猜一次。
    pub destructive: bool,
    pub elapsed_ms: u64,
}

impl RepairOutcome {
    fn of(id: &str, status: &str, exit_code: Option<i32>, output: String, elapsed_ms: u64) -> Self {
        let def = find(id);
        let needs_reboot = def.map(|d| d.needs_reboot).unwrap_or(false);
        let destructive = def.map(|d| d.destructive).unwrap_or(false);
        Self {
            id: id.to_string(),
            status: status.to_string(),
            exit_code,
            output,
            needs_reboot,
            destructive,
            elapsed_ms,
        }
    }
}

/// 按 id 取定义。未知 id 一律 `None`，调用方据此拒绝执行。
pub fn find(id: &str) -> Option<&'static RepairActionDef> {
    ACTIONS.iter().find(|d| d.id == id)
}

/// 截断到 `OUTPUT_LIMIT`，并在真的截断时补一句说明。
pub fn cap_output(text: &str) -> String {
    let trimmed = text.trim();
    if trimmed.chars().count() <= OUTPUT_LIMIT {
        return trimmed.to_string();
    }
    let head: String = trimmed.chars().take(OUTPUT_LIMIT).collect();
    format!("{head}…")
}

/// 解码控制台输出。中文 Windows 上 `ipconfig`/`netsh` 输出是 OEM 代码页（936），
/// 直接按 UTF-8 解会把每个汉字变成乱码，界面就成了一句看不懂的噪声。
pub fn decode_console(bytes: &[u8]) -> String {
    #[cfg(windows)]
    {
        use windows::Win32::Globalization::{MultiByteToWideChar, CP_OEMCP, MULTI_BYTE_TO_WIDE_CHAR_FLAGS};
        if !bytes.is_empty() {
            let len = unsafe {
                MultiByteToWideChar(
                    CP_OEMCP,
                    MULTI_BYTE_TO_WIDE_CHAR_FLAGS(0),
                    bytes,
                    None,
                )
            };
            if len > 0 {
                let mut wide = vec![0u16; len as usize];
                let written = unsafe {
                    MultiByteToWideChar(
                        CP_OEMCP,
                        MULTI_BYTE_TO_WIDE_CHAR_FLAGS(0),
                        bytes,
                        Some(&mut wide),
                    )
                };
                if written > 0 {
                    wide.truncate(written as usize);
                    return String::from_utf16_lossy(&wide);
                }
            }
        }
    }
    String::from_utf8_lossy(bytes).to_string()
}

/// 当前进程是否已提权。未提权时不去执行需要管理员的动作：直接撞 UAC 会弹一个
/// 与操作无关的系统对话框，用户不知道自己在批准什么。
pub fn is_elevated() -> bool {
    #[cfg(windows)]
    {
        use windows::Win32::Foundation::{CloseHandle, HANDLE};
        use windows::Win32::Security::{
            GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY,
        };
        use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

        unsafe {
            let mut token = HANDLE::default();
            if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).is_err() {
                return false;
            }
            let mut elevation = TOKEN_ELEVATION::default();
            let mut size = 0u32;
            let ok = GetTokenInformation(
                token,
                TokenElevation,
                Some(&mut elevation as *mut _ as *mut core::ffi::c_void),
                std::mem::size_of::<TOKEN_ELEVATION>() as u32,
                &mut size,
            )
            .is_ok();
            let _ = CloseHandle(token);
            ok && elevation.TokenIsElevated != 0
        }
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// 执行一个白名单动作。`elevated` 由调用方传入（一次命令只用判一次），
/// 需要管理员而当前未提权时返回 `needs_admin`，不抛错——这不是用户操作失误。
pub fn run(id: &str, elevated: bool) -> Result<RepairOutcome, String> {
    let def = find(id).ok_or_else(|| format!("unknown repair action: {id}"))?;
    let started = Instant::now();
    if def.needs_admin && !elevated {
        return Ok(RepairOutcome::of(
            def.id,
            "needs_admin",
            None,
            String::new(),
            started.elapsed().as_millis() as u64,
        ));
    }
    let output = std::process::Command::new(def.program)
        .args(def.args)
        .creation_flags_hide()
        .output()
        .map_err(|err| format!("{} 启动失败: {err}", def.program))?;
    let mut text = decode_console(&output.stdout);
    let err_text = decode_console(&output.stderr);
    if !err_text.trim().is_empty() {
        if !text.trim().is_empty() {
            text.push('\n');
        }
        text.push_str(&err_text);
    }
    let status = if output.status.success() { "ok" } else { "failed" };
    Ok(RepairOutcome::of(
        def.id,
        status,
        output.status.code(),
        cap_output(&text),
        started.elapsed().as_millis() as u64,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_action_is_refused() {
        assert!(find("rm -rf /").is_none());
        assert!(find("").is_none());
        assert!(run("calc", true).is_err(), "未知 id 必须被拒，不能落到 shell");
    }

    #[test]
    fn every_action_is_a_fixed_program_with_fixed_args() {
        for def in ACTIONS {
            assert!(def.program.ends_with("ipconfig") || def.program == "netsh");
            assert!(!def.args.is_empty());
            for arg in def.args {
                assert!(
                    !arg.contains(['&', '|', '>', '<', '"', '^', '%']),
                    "参数里不该出现 shell 元字符：{arg}"
                );
            }
        }
    }

    #[test]
    fn cost_order_starts_with_the_harmless_one() {
        assert_eq!(ACTIONS[0].id, "flush_dns");
        assert!(!ACTIONS[0].destructive, "清缓存不该被标成破坏性动作");
        // 但它在现代 Windows 上仍要提权：老资料说不需要，实测返回
        // "The requested operation requires elevation."（退出码 1）。
        assert!(ACTIONS[0].needs_admin, "实测必须提权，别按老资料放行");
    }

    #[test]
    fn non_admin_gets_needs_admin_instead_of_a_failure() {
        let outcome = run("flush_dns", false).expect("未提权不是错误");
        assert_eq!(outcome.status, "needs_admin");
        assert!(outcome.output.is_empty(), "没执行就不要伪造输出");
    }

    #[test]
    fn winsock_reset_declares_admin_and_reboot() {
        let def = find("reset_winsock").unwrap();
        assert!(def.needs_admin && def.needs_reboot && def.destructive);
    }

    #[test]
    fn needs_admin_is_reported_not_thrown() {
        let outcome = run("reset_winsock", false).expect("未提权不是错误");
        assert_eq!(outcome.status, "needs_admin");
        assert!(outcome.exit_code.is_none());
        assert!(outcome.needs_reboot, "界面要据 needs_reboot 提示重启");
    }

    #[test]
    fn output_is_capped_with_an_explicit_marker() {
        let long = "x".repeat(OUTPUT_LIMIT + 50);
        let capped = cap_output(&long);
        assert!(capped.ends_with('…'));
        assert_eq!(capped.chars().count(), OUTPUT_LIMIT + 1);
        assert_eq!(cap_output("  short  "), "short");
    }

    #[test]
    fn ascii_console_output_survives_decoding() {
        assert_eq!(decode_console(b"Successfully flushed the DNS Resolver Cache."),
            "Successfully flushed the DNS Resolver Cache.");
        assert_eq!(decode_console(b""), "");
    }

    #[test]
    fn flush_dns_really_runs_and_reports_exit_code() {
        // 提权时才真跑；不提权时必须干脆回 needs_admin，而不是跑一半再报错。
        let elevated = is_elevated();
        let outcome = run("flush_dns", elevated).expect("白名单动作应能执行");
        println!(
            "elevated={elevated} flush_dns status={} exit={:?}",
            outcome.status, outcome.exit_code
        );
        if elevated {
            assert_eq!(outcome.status, "ok");
            assert!(outcome.exit_code.is_some(), "必须带回退出码，否则无法证明执行过");
            assert!(!outcome.output.trim().is_empty(), "ipconfig 总会输出点什么");
        } else {
            assert_eq!(outcome.status, "needs_admin");
            assert!(outcome.exit_code.is_none(), "没执行就不该编造退出码");
        }
    }
}

/// Windows 下隐藏子进程控制台窗口。
trait HideWindow {
    fn creation_flags_hide(&mut self) -> &mut Self;
}

impl HideWindow for std::process::Command {
    fn creation_flags_hide(&mut self) -> &mut Self {
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            self.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        }
        self
    }
}
