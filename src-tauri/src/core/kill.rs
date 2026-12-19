// Ending a process: one place decides whether it is allowed and does it.
//
// Two callers exist today — the port table (which reports the endpoints that
// went with the process) and the process list (which reports that the process
// is gone). Both must agree on who may be ended: a second copy of the protected
// list would drift, and the drift would show up as "the button was there but
// the backend refused".
//
// The name check before `TerminateProcess` is not decoration: between the list
// being read and the user confirming, the PID can be gone and reused by another
// image, and killing the newcomer by number alone would end the wrong program.

use std::collections::HashMap;

use windows::Win32::Foundation::CloseHandle;
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
    TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Threading::{
    OpenProcess, TerminateProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE,
};

/// Names we refuse to touch even when the handle would open. Killing any of
/// these takes down the session, the security subsystem, or (for `svchost.exe`)
/// an unknown set of services whose ports / handles the row cannot attribute —
/// the UI has no way to say which service it would stop, so it offers no button.
pub const PROTECTED: &[&str] = &[
    "system",
    "registry",
    "idle",
    "memory compression",
    "secure system",
    "smss.exe",
    "csrss.exe",
    "wininit.exe",
    "winlogon.exe",
    "services.exe",
    "lsass.exe",
    "svchost.exe",
];

fn read_wide(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

/// One Toolhelp snapshot turned into PID -> image name.
pub fn process_names() -> HashMap<u32, String> {
    let mut map = HashMap::new();
    let snapshot = match unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) } {
        Ok(h) => h,
        Err(_) => return map,
    };

    let mut entry = PROCESSENTRY32W::default();
    entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;

    unsafe {
        let mut next = Process32FirstW(snapshot, &mut entry);
        while next.is_ok() {
            map.insert(entry.th32ProcessID, read_wide(&entry.szExeFile));
            next = Process32NextW(snapshot, &mut entry);
        }
        let _ = CloseHandle(snapshot);
    }

    map
}

/// Whether one PID may be ended, judged only by its own properties.
pub fn is_terminable(pid: u32, name: &str) -> bool {
    pid != 0
        && pid != std::process::id()
        && !name.is_empty()
        && !PROTECTED.contains(&name.to_lowercase().as_str())
}

fn win32_code(e: &windows::core::Error) -> u32 {
    (e.code().0 as u32) & 0xFFFF
}

/// Resolve `pid` and refuse unless it still is `expected_process`.
///
/// Returns the name the process carries right now, which the caller echoes back
/// to the user so the receipt names the same program the row did.
pub fn guard(pid: u32, expected_process: &str) -> Result<String, String> {
    if pid == 0 {
        return Err("PID 0 没有对应的进程（系统空闲进程），没有可结束的对象".into());
    }
    if pid == std::process::id() {
        return Err("不能结束 Dockio 自己：这是正在运行这个窗口的进程".into());
    }

    let names = process_names();
    let current = names.get(&pid).cloned().unwrap_or_default();
    if current.is_empty() {
        return Err(format!("PID {pid} 已经退出"));
    }
    let wanted = expected_process.trim().to_lowercase();
    if !wanted.is_empty() && current.to_lowercase() != wanted {
        return Err(format!(
            "PID {pid} 现在属于 {current}，不是 {wanted}（PID 已被别的进程复用，请刷新后再看）"
        ));
    }
    if PROTECTED.contains(&current.to_lowercase().as_str()) {
        return Err(format!(
            "{current} 属于系统关键进程或服务宿主，不提供结束入口"
        ));
    }

    Ok(current)
}

/// Ask the kernel to end `pid`. Does not wait; the caller decides what to read
/// back and how long to give the teardown.
pub fn terminate(pid: u32, display_name: &str) -> Result<(), String> {
    unsafe {
        let handle = match OpenProcess(
            PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION,
            false,
            pid,
        ) {
            Ok(h) => h,
            Err(e) => {
                let why = match win32_code(&e) {
                    5 => format!(
                        "权限不足：{display_name}（PID {pid}）属于系统或另一个账号，需要以管理员身份运行 Dockio"
                    ),
                    87 => format!("{display_name}（PID {pid}）已经退出"),
                    _ => format!("打不开 PID {pid}：{}", e.message()),
                };
                return Err(why);
            }
        };

        let killed = TerminateProcess(handle, 1);
        let _ = CloseHandle(handle);
        if let Err(e) = killed {
            return Err(format!(
                "结束 {display_name}（PID {pid}）失败：{}",
                e.message()
            ));
        }
    }
    Ok(())
}

/// Poll until `pid` is absent from the snapshot, or the budget runs out.
///
/// Returns the time actually spent waiting. Ending a process is asynchronous:
/// `TerminateProcess` returning success only means the request was accepted, so
/// a caller that re-reads immediately would report "still there" for a kill
/// that did work.
pub fn wait_until_gone(pid: u32, budget_ms: u64, step_ms: u64) -> (bool, u64) {
    let mut waited = 0u64;
    loop {
        if !process_names().contains_key(&pid) {
            return (true, waited);
        }
        if waited >= budget_ms {
            return (false, waited);
        }
        std::thread::sleep(std::time::Duration::from_millis(step_ms));
        waited += step_ms;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn protected_list_is_lowercase() {
        for name in PROTECTED {
            assert_eq!(*name, name.to_lowercase(), "{name} must be stored lowercase");
        }
    }

    #[test]
    fn system_hosts_are_not_terminable() {
        assert!(!is_terminable(4332, "svchost.exe"));
        assert!(!is_terminable(4, "System"));
        assert!(!is_terminable(std::process::id(), "dockio.exe"));
        assert!(!is_terminable(0, ""));
        assert!(is_terminable(6620, "chrome.exe"));
    }

    #[test]
    fn guard_refuses_pid_zero_and_self() {
        assert!(guard(0, "").is_err());
        assert!(guard(std::process::id(), "dockio.exe").is_err());
    }

    #[test]
    fn guard_refuses_reused_pid_names() {
        // The current process exists, but it is not `chrome.exe`.
        let err = guard(std::process::id(), "chrome.exe").unwrap_err();
        assert!(err.contains("复用") || err.contains("自己"), "{err}");
    }
}
