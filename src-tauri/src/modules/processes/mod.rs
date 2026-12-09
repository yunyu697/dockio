// Running process enumeration (read-only).
//
// Uses a Toolhelp32 snapshot to list every process, then best-effort opens each
// handle with query-limited access to read its working-set size. A process that
// cannot be opened (protected / elevated / access denied) still appears with a
// zero memory figure instead of being dropped. This module does not terminate
// processes; that destructive action is intentionally out of scope here.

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
                name,
                parent_pid: entry.th32ParentProcessID,
                threads: entry.cntThreads,
                memory_bytes,
            });
            next = Process32NextW(snapshot, &mut entry);
        }
        let _ = CloseHandle(snapshot);
    }

    out.sort_by(|a, b| b.memory_bytes.cmp(&a.memory_bytes));
    Ok(out)
}
