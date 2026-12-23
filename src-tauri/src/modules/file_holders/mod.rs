// 谁把这一项占着不让删。
//
// 台账上写一句「被占用」只能算说明，不能算交代：用户要的是「谁占着」。查找占用
// 者走 Windows 的 Restart Manager（`rstrtmgr.dll`）——它正是系统在弹「这个文件
// 正在使用，需要关闭程序」时用的那套登记，不需要管理员权限，也不必自己枚举全机
// 句柄表。
//
// 只回答「有谁」，不负责结束：结束一个进程要过 `core::kill` 的白名单与名字复核，
// 那套判断必须只有一份。

use serde::Serialize;
use windows::core::PCWSTR;
use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::System::RestartManager::{
    RmEndSession, RmGetList, RmRegisterResources, RmStartSession, RM_PROCESS_INFO,
    CCH_RM_SESSION_KEY,
};

/// 一个占着目标的进程。
#[derive(Debug, Clone, Default, Serialize)]
pub struct Holder {
    pub pid: u32,
    /// 进程名（`chrome.exe`）；取不到时退回 Restart Manager 登记的 AppName。
    pub name: String,
    /// 能不能就地结束：系统关键进程、Dockio 自己都不行。
    pub may_end: bool,
}

struct Session(u32);

impl Drop for Session {
    fn drop(&mut self) {
        unsafe {
            let _ = RmEndSession(self.0);
        }
    }
}

fn open_session() -> Option<Session> {
    let mut handle = 0u32;
    // Restart Manager 要求调用方给一段至少 CCH_RM_SESSION_KEY + 1 的缓冲装会话键。
    let mut key = [0u16; CCH_RM_SESSION_KEY as usize + 1];
    let rc = unsafe { RmStartSession(&mut handle, None, windows::core::PWSTR(key.as_mut_ptr())) };
    (rc == ERROR_SUCCESS).then_some(Session(handle))
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

/// 列出占着 `path` 的进程，按 PID 去重。
///
/// 空列表有两种含义，调用方必须自己区分：没人占着（那删不掉就是权限或路径问题），
/// 或者 Restart Manager 自己没能起会话（那是什么都查不到，不是没有）。
pub fn holders_of(path: &str) -> Vec<Holder> {
    let Some(session) = open_session() else {
        return Vec::new();
    };
    let target = wide(path);
    let files = [PCWSTR(target.as_ptr())];
    let rc = unsafe { RmRegisterResources(session.0, Some(&files), None, None) };
    if rc != ERROR_SUCCESS {
        return Vec::new();
    }

    let mut needed = 0u32;
    let mut count = 0u32;
    let mut reasons = 0u32;
    // 第一次只问「要多大」：缓冲区不够时返回 ERROR_MORE_DATA，这是这条 API 的常规用法。
    let rc = unsafe { RmGetList(session.0, &mut needed, &mut count, None, &mut reasons) };
    if needed == 0 {
        return Vec::new();
    }
    let _ = rc;
    let mut infos = vec![RM_PROCESS_INFO::default(); needed as usize];
    count = needed;
    let rc = unsafe {
        RmGetList(
            session.0,
            &mut needed,
            &mut count,
            Some(infos.as_mut_ptr()),
            &mut reasons,
        )
    };
    if rc != ERROR_SUCCESS {
        return Vec::new();
    }
    infos.truncate((count as usize).min(infos.len()));

    let names = crate::core::kill::process_names();
    let mut seen: Vec<u32> = Vec::new();
    let mut out: Vec<Holder> = Vec::new();
    for info in infos {
        let pid = info.Process.dwProcessId;
        if pid == 0 || seen.contains(&pid) {
            continue;
        }
        seen.push(pid);
        let app = read_wide(&info.strAppName);
        let name = names.get(&pid).cloned().filter(|n| !n.is_empty()).unwrap_or(app);
        out.push(Holder {
            pid,
            may_end: crate::core::kill::is_terminable(pid, &name),
            name,
        });
    }
    // 能被结束的排前面：那是用户真能按下去的那一行。
    out.sort_by(|a, b| b.may_end.cmp(&a.may_end).then(a.name.cmp(&b.name)));
    out
}

fn read_wide(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wide_strings_end_with_a_nul() {
        let buf = wide("C:\\Temp");
        assert_eq!(buf.last().copied(), Some(0));
        assert_eq!(read_wide(&buf), "C:\\Temp");
    }

    #[test]
    fn missing_paths_report_no_holders() {
        // 不存在的路径没有任何进程会占着；这条同时守着「查不到 ≠ 报错」的口径。
        assert!(holders_of("Q:\\dockio-no-such-target\\x.tmp").is_empty());
    }

    #[test]
    fn an_open_file_names_its_holder() {
        // 真去占一个文件再问：这条守着「查占用者」这条路本身是通的，
        // 打不开会话却返回空列表，界面上就会把「被占用」说成「没人占着」。
        let dir = std::env::temp_dir().join("dockio-holder-probe");
        std::fs::create_dir_all(&dir).expect("建临时目录");
        let path = dir.join("held.txt");
        std::fs::write(&path, b"held").expect("写临时文件");
        let held = std::fs::File::open(&path).expect("占住文件");
        let holders = holders_of(&path.to_string_lossy());
        let me = std::process::id();
        drop(held);
        let _ = std::fs::remove_dir_all(&dir);
        assert!(
            holders.iter().any(|h| h.pid == me),
            "自己占着的文件应当出现在占用者里，实际拿到 {holders:?}"
        );
    }
}
