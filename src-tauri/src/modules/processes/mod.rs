// Running process enumeration, plus the write path that ends one of them.
//
// Read side: a Toolhelp32 snapshot lists every process, then a best-effort
// handle with query-limited access reads its working-set size. A process that
// cannot be opened (protected / elevated / access denied) still appears with a
// zero memory figure instead of being dropped.
//
// Write side: `terminate_process` delegates the whole decision to
// `core::kill` — the same guard the port table uses — and adds the readback
// that belongs here: whether the PID is really gone, and how long that took.
// The receipt never claims success before the snapshot agrees.

use serde::Serialize;
use windows::Win32::Foundation::CloseHandle;
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
    TH32CS_SNAPPROCESS,
};
use windows::Win32::System::ProcessStatus::{
    K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS,
};
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
};

use crate::core::kill;
use crate::core::risky;

/// One running process surfaced to the UI.
#[derive(Debug, Clone, Serialize)]
pub struct ProcessInfo {
    /// Process identifier.
    pub pid: u32,
    /// Executable file name.
    pub name: String,
    /// Parent process identifier; 0 when unknown.
    pub parent_pid: u32,
    /// Number of threads.
    pub threads: u32,
    /// Working set size in bytes; 0 when it could not be read.
    pub memory_bytes: u64,
    /// Whether the UI may offer an end button for this row. Decided once, here,
    /// by `core::kill::is_terminable` — the frontend never keeps its own copy
    /// of the protected list.
    pub terminable: bool,
    /// 结束它可能弄丢没保存的东西（浏览器、编辑器、Office）。判据在
    /// `core::risky`，这一页只负责带出来——「结束」不等于「无损」。
    pub risky: bool,
    /// 哪一类：browser | editor | office | creative | media；空串表示不属于任何一类。
    pub risky_kind: String,
}

/// What the caller got for its click: which process ended and the proof.
#[derive(Debug, Clone, Serialize)]
pub struct ProcessTerminateOutcome {
    pub pid: u32,
    pub process: String,
    /// Whether the PID left the snapshot inside the wait budget.
    pub gone: bool,
    /// How long the wait actually took, in milliseconds.
    pub waited_ms: u64,
    /// 这个进程属于「可能还有没保存的东西」那一类：回执留一笔，事后能对上账。
    pub risky: bool,
    /// 哪一类：回执按它说清到底丢了什么。
    pub risky_kind: String,
}

fn read_wide(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

/// Best-effort working-set size for one pid; 0 on any failure.
fn working_set(pid: u32) -> u64 {
    unsafe {
        let handle = match OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
            Ok(h) => h,
            Err(_) => return 0,
        };
        let mut counters = PROCESS_MEMORY_COUNTERS::default();
        let ok = K32GetProcessMemoryInfo(
            handle,
            &mut counters,
            size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
        );
        let _ = CloseHandle(handle);
        if ok.as_bool() {
            counters.WorkingSetSize as u64
        } else {
            0
        }
    }
}

/// List all running processes, sorted by working-set size descending.
pub fn query() -> Result<Vec<ProcessInfo>, String> {
    let snapshot = unsafe {
        CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0).map_err(|e| e.message())?
    };

    let mut entry = PROCESSENTRY32W::default();
    entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;

    let mut out = Vec::new();

    unsafe {
        let mut next = Process32FirstW(snapshot, &mut entry);

        while next.is_ok() {
            let name = read_wide(&entry.szExeFile);
            let memory_bytes = working_set(entry.th32ProcessID);
            out.push(ProcessInfo {
                pid: entry.th32ProcessID,
                parent_pid: entry.th32ParentProcessID,
                threads: entry.cntThreads,
                memory_bytes,
                terminable: kill::is_terminable(entry.th32ProcessID, &name),
                risky: risky::is_risky_process(&name),
                risky_kind: risky::risky_key(&name),
                name,
            });
            next = Process32NextW(snapshot, &mut entry);
        }
        let _ = CloseHandle(snapshot);
    }

    out.sort_by(|a, b| b.memory_bytes.cmp(&a.memory_bytes));
    Ok(out)
}

/// End `pid`, but only if it still is `expected_process`.
///
/// Guard order and refusals are `core::kill`'s (PID 0 / itself / OS-critical /
/// PID reuse). What is added here is the receipt: the kill is only reported as
/// done once the snapshot no longer lists the PID.
pub fn terminate_process(pid: u32, expected_process: &str) -> Result<ProcessTerminateOutcome, String> {
    let current = kill::guard(pid, expected_process)?;
    kill::terminate(pid, &current)?;

    // 3s covers a process with a slow exit; a refusal to exit (or a handle we
    // cannot wait on) is reported as such instead of being papered over.
    let (gone, waited_ms) = kill::wait_until_gone(pid, 3000, 50);

    Ok(ProcessTerminateOutcome {
        pid,
        process: current.clone(),
        risky: risky::is_risky_process(&current),
        risky_kind: risky::risky_key(&current),
        gone,
        waited_ms,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refusals_come_from_the_shared_guard() {
        assert!(terminate_process(0, "").is_err());
        assert!(terminate_process(std::process::id(), "dockio.exe").is_err());
        // PID 4 is the System process on Windows; the guard refuses it by name.
        assert!(terminate_process(4, "System").is_err());
    }

    #[test]
    fn query_marks_system_rows_unterminable() {
        let rows = query().expect("process snapshot");
        assert!(!rows.is_empty());
        for row in rows.iter().filter(|r| r.name.eq_ignore_ascii_case("svchost.exe")) {
            assert!(!row.terminable, "svchost must never be offered an end button");
        }
        assert!(rows.iter().all(|r| r.pid != 0 || !r.terminable));
    }

    #[ignore]
    #[test]
    fn ends_a_spawned_child_and_reports_gone() {
        use std::process::Command;
        let mut child = Command::new("powershell")
            .args(["-NoProfile", "-Command", "Start-Sleep -Seconds 120"])
            .spawn()
            .expect("spawn child");
        let pid = child.id();
        std::thread::sleep(std::time::Duration::from_millis(600));

        let out = terminate_process(pid, "powershell.exe").expect("terminate");
        println!(
            "ended pid={} process={} gone={} waited={}ms",
            out.pid, out.process, out.gone, out.waited_ms
        );
        assert!(out.gone);
        assert!(child.try_wait().expect("wait").is_some());
    }
}
