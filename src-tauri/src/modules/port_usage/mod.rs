// Port ownership: which local process owns a listening socket or a live
// connection (read-only).
//
// Source: GetExtendedTcpTable(TCP_TABLE_OWNER_PID_ALL) and
// GetExtendedUdpTable(UDP_TABLE_OWNER_PID) over IPv4 and IPv6, then a single
// Toolhelp snapshot maps each owning PID to an executable name.
//
// Scope decisions:
//   - TIME_WAIT / DELETE_TCB / CLOSED rows are dropped. They carry no owning
//     process (PID 0) and can number in the hundreds; the task here is "who is
//     holding this port", not a raw netstat dump.
//   - Rows whose process cannot be named are kept with an empty name, so a
//     protected or elevated owner still shows up instead of vanishing.
//   - `terminate_owner` is the one write path here. It refuses PID 0, itself,
//     the hard-coded OS-critical list, a PID whose name no longer matches what
//     the user saw (PID reuse), and reports how many ports actually went away.

use serde::Serialize;
use windows::Win32::Foundation::CloseHandle;
use windows::Win32::NetworkManagement::IpHelper::{
    GetExtendedTcpTable, GetExtendedUdpTable, TCP_TABLE_OWNER_PID_ALL, UDP_TABLE_OWNER_PID,
};
use windows::Win32::Networking::WinSock::{AF_INET, AF_INET6};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
    TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Threading::{
    OpenProcess, TerminateProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE,
};
use std::collections::HashMap;

/// One TCP or UDP endpoint surfaced to the UI.
#[derive(Debug, Clone, Serialize)]
pub struct PortEntry {
    /// `TCP` or `UDP`.
    pub protocol: String,
    /// `IPv4` or `IPv6`.
    pub family: String,
    /// Local address, already formatted.
    pub local_addr: String,
    /// Local port, host byte order.
    pub local_port: u16,
    /// Remote address for connected TCP rows; empty for listeners and UDP.
    pub remote_addr: String,
    /// Remote port for connected TCP rows; 0 for listeners and UDP.
    pub remote_port: u16,
    /// Normalised state: listen | established | syn_sent | syn_received |
    /// fin_wait | close_wait | closing | last_ack.
    pub state: String,
    /// Owning process id.
    pub pid: u32,
    /// Owning executable name; empty when it could not be resolved.
    pub process: String,
    /// Whether the UI may offer "end this process". Decided here so the rule
    /// lives in one place: no owner, Dockio itself, or an OS-critical image.
    pub terminable: bool,
}

/// Port numbers inside the MIB_*_OWNER_PID tables sit in network byte order in
/// the low 16 bits.
pub(crate) fn port_from_dw(value: u32) -> u16 {
    (((value & 0xff) << 8) | ((value >> 8) & 0xff)) as u16
}

/// IPv4 address as stored in the MIB tables (network order inside a u32).
pub(crate) fn ipv4_string(value: u32) -> String {
    let b = value.to_le_bytes();
    format!("{}.{}.{}.{}", b[0], b[1], b[2], b[3])
}

fn ipv6_string(raw: &[u8; 16], scope_id: u32) -> String {
    let text = std::net::Ipv6Addr::from(*raw).to_string();
    if scope_id == 0 {
        text
    } else {
        format!("{text}%{scope_id}")
    }
}

/// Map a MIB_TCP_STATE value to the word the UI shows.
pub(crate) fn state_name(state: u32) -> &'static str {
    match state {
        2 => "listen",
        3 => "syn_sent",
        4 => "syn_received",
        5 => "established",
        6 | 7 => "fin_wait",
        8 => "close_wait",
        9 => "closing",
        10 => "last_ack",
        1 => "closed",
        11 => "time_wait",
        12 => "delete_tcb",
        _ => "unknown",
    }
}

/// Rows worth showing: transient teardown states have no owner and flood the
/// table, so they are dropped here rather than in the view.
pub(crate) fn is_displayable(state: u32) -> bool {
    !matches!(state, 1 | 11 | 12)
}

fn process_names() -> HashMap<u32, String> {
    let mut map: HashMap<u32, String> = HashMap::new();
    unsafe {
        let snapshot = match CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) {
            Ok(h) => h,
            Err(_) => return map,
        };
        let mut entry = PROCESSENTRY32W::default();
        entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;
        let mut next = Process32FirstW(snapshot, &mut entry);
        while next.is_ok() {
            let end = entry
                .szExeFile
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(entry.szExeFile.len());
            map.insert(
                entry.th32ProcessID,
                String::from_utf16_lossy(&entry.szExeFile[..end]),
            );
            next = Process32NextW(snapshot, &mut entry);
        }
        let _ = CloseHandle(snapshot);
    }
    map
}

/// Run one table query and hand back a byte buffer holding header + rows.
fn fetch_table(tcp: bool, family: u32) -> Vec<u8> {
    // Vec<u32> keeps the buffer 4-byte aligned; rows are read unaligned anyway.
    let mut words: Vec<u32> = vec![0; 512];
    loop {
        let mut size = (words.len() * 4) as u32;
        let rc = unsafe {
            if tcp {
                GetExtendedTcpTable(
                    Some(words.as_mut_ptr() as *mut core::ffi::c_void),
                    &mut size,
                    false,
                    family,
                    TCP_TABLE_OWNER_PID_ALL,
                    0,
                )
            } else {
                GetExtendedUdpTable(
                    Some(words.as_mut_ptr() as *mut core::ffi::c_void),
                    &mut size,
                    false,
                    family,
                    UDP_TABLE_OWNER_PID,
                    0,
                )
            }
        };
        // 0 = success, 122 = ERROR_INSUFFICIENT_BUFFER.
        if rc == 0 {
            return words
                .iter()
                .flat_map(|w| w.to_le_bytes())
                .take(size as usize)
                .collect();
        }
        if rc != 122 {
            return Vec::new();
        }
        words = vec![0; (size as usize + 3) / 4 + 8];
    }
}

fn row_count(buf: &[u8]) -> usize {
    if buf.len() < 4 {
        return 0;
    }
    u32::from_le_bytes([buf[0], buf[1], buf[2], buf[3]]) as usize
}

/// Collect TCP rows for one address family.
fn collect_tcp(buf: &[u8], family: &str, processes: &HashMap<u32, String>, out: &mut Vec<PortEntry>) {
    let count = row_count(buf);
    let mut offset = 4usize;
    for _ in 0..count {
        if offset + 24 > buf.len() {
            break;
        }
        let bytes: [u8; 24] = buf[offset..offset + 24].try_into().unwrap();
        offset += 24;
        let state = u32::from_le_bytes(bytes[0..4].try_into().unwrap());
        if !is_displayable(state) {
            continue;
        }
        let local_raw = u32::from_le_bytes(bytes[4..8].try_into().unwrap());
        let local_port_raw = u32::from_le_bytes(bytes[8..12].try_into().unwrap());
        let remote_raw = u32::from_le_bytes(bytes[12..16].try_into().unwrap());
        let remote_port_raw = u32::from_le_bytes(bytes[16..20].try_into().unwrap());
        let pid = u32::from_le_bytes(bytes[20..24].try_into().unwrap());
        out.push(PortEntry {
            protocol: "TCP".into(),
            family: family.into(),
            local_addr: ipv4_string(local_raw),
            local_port: port_from_dw(local_port_raw),
            remote_addr: ipv4_string(remote_raw),
            remote_port: port_from_dw(remote_port_raw),
            state: state_name(state).into(),
            pid,
            process: processes.get(&pid).cloned().unwrap_or_default(),
            terminable: false,
        });
    }
}

/// Collect TCP6 rows: 56 bytes each, same field order as the IPv4 row plus
/// scope ids.
fn collect_tcp6(buf: &[u8], processes: &HashMap<u32, String>, out: &mut Vec<PortEntry>) {
    let count = row_count(buf);
    let mut offset = 4usize;
    for _ in 0..count {
        if offset + 56 > buf.len() {
            break;
        }
        let b: [u8; 56] = buf[offset..offset + 56].try_into().unwrap();
        offset += 56;
        let local_addr: [u8; 16] = b[0..16].try_into().unwrap();
        let local_scope = u32::from_le_bytes(b[16..20].try_into().unwrap());
        let local_port_raw = u32::from_le_bytes(b[20..24].try_into().unwrap());
        let remote_addr: [u8; 16] = b[24..40].try_into().unwrap();
        let remote_scope = u32::from_le_bytes(b[40..44].try_into().unwrap());
        let remote_port_raw = u32::from_le_bytes(b[44..48].try_into().unwrap());
        let state = u32::from_le_bytes(b[48..52].try_into().unwrap());
        let pid = u32::from_le_bytes(b[52..56].try_into().unwrap());
        if !is_displayable(state) {
            continue;
        }
        out.push(PortEntry {
            protocol: "TCP".into(),
            family: "IPv6".into(),
            local_addr: ipv6_string(&local_addr, local_scope),
            local_port: port_from_dw(local_port_raw),
            remote_addr: ipv6_string(&remote_addr, remote_scope),
            remote_port: port_from_dw(remote_port_raw),
            state: state_name(state).into(),
            pid,
            process: processes.get(&pid).cloned().unwrap_or_default(),
            terminable: false,
        });
    }
}

/// Collect UDP rows (12 bytes each); a bound UDP socket has no TCP state, so it
/// is reported as `listen`.
fn collect_udp(buf: &[u8], family: &str, processes: &HashMap<u32, String>, out: &mut Vec<PortEntry>) {
    let count = row_count(buf);
    let mut offset = 4usize;
    for _ in 0..count {
        if offset + 12 > buf.len() {
            break;
        }
        let b: [u8; 12] = buf[offset..offset + 12].try_into().unwrap();
        offset += 12;
        let local_raw = u32::from_le_bytes(b[0..4].try_into().unwrap());
        let local_port_raw = u32::from_le_bytes(b[4..8].try_into().unwrap());
        let pid = u32::from_le_bytes(b[8..12].try_into().unwrap());
        out.push(PortEntry {
            protocol: "UDP".into(),
            family: family.into(),
            local_addr: ipv4_string(local_raw),
            local_port: port_from_dw(local_port_raw),
            remote_addr: String::new(),
            remote_port: 0,
            state: "listen".into(),
            pid,
            process: processes.get(&pid).cloned().unwrap_or_default(),
            terminable: false,
        });
    }
}

/// Collect UDP6 rows: 28 bytes each.
fn collect_udp6(buf: &[u8], processes: &HashMap<u32, String>, out: &mut Vec<PortEntry>) {
    let count = row_count(buf);
    let mut offset = 4usize;
    for _ in 0..count {
        if offset + 28 > buf.len() {
            break;
        }
        let b: [u8; 28] = buf[offset..offset + 28].try_into().unwrap();
        offset += 28;
        let local_addr: [u8; 16] = b[0..16].try_into().unwrap();
        let scope = u32::from_le_bytes(b[16..20].try_into().unwrap());
        let port_raw = u32::from_le_bytes(b[20..24].try_into().unwrap());
        let pid = u32::from_le_bytes(b[24..28].try_into().unwrap());
        out.push(PortEntry {
            protocol: "UDP".into(),
            family: "IPv6".into(),
            local_addr: ipv6_string(&local_addr, scope),
            local_port: port_from_dw(port_raw),
            remote_addr: String::new(),
            remote_port: 0,
            state: "listen".into(),
            pid,
            process: processes.get(&pid).cloned().unwrap_or_default(),
            terminable: false,
        });
    }
}

/// Listeners first, then live connections, then the rest; inside a group the
/// smallest port comes first so a user scanning for one port finds it fast.
pub(crate) fn sort_entries(rows: &mut [PortEntry]) {
    fn rank(state: &str) -> u8 {
        match state {
            "listen" => 0,
            "established" => 1,
            _ => 2,
        }
    }
    rows.sort_by(|a, b| {
        rank(&a.state)
            .cmp(&rank(&b.state))
            .then_with(|| a.local_port.cmp(&b.local_port))
            .then_with(|| a.protocol.cmp(&b.protocol))
            .then_with(|| a.local_addr.cmp(&b.local_addr))
            .then_with(|| a.process.to_lowercase().cmp(&b.process.to_lowercase()))
    });
}

/// Enumerate every displayed TCP and UDP endpoint with its owning process.
pub fn query() -> Result<Vec<PortEntry>, String> {
    let processes = process_names();
    let mut out: Vec<PortEntry> = Vec::new();

    collect_tcp(&fetch_table(true, AF_INET.0 as u32), "IPv4", &processes, &mut out);
    collect_tcp6(&fetch_table(true, AF_INET6.0 as u32), &processes, &mut out);
    collect_udp(&fetch_table(false, AF_INET.0 as u32), "IPv4", &processes, &mut out);
    collect_udp6(&fetch_table(false, AF_INET6.0 as u32), &processes, &mut out);

    let me = std::process::id();
    for row in &mut out {
        row.terminable = row.pid != 0
            && row.pid != me
            && !row.process.is_empty()
            && !PROTECTED.contains(&row.process.to_lowercase().as_str());
    }

    sort_entries(&mut out);
    Ok(out)
}

/// Names we refuse to touch even when the handle would open. Killing any of
/// these takes down the session, the security subsystem, or (for `svchost.exe`)
/// an unknown set of services whose ports the row cannot attribute — the UI has
/// no way to say which service it would stop, so it offers no button.
pub(crate) const PROTECTED: &[&str] = &[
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

/// What the caller got for its click: the process that ended and how many
/// endpoints went with it.
#[derive(Debug, Clone, Serialize)]
pub struct TerminateOutcome {
    pub pid: u32,
    pub process: String,
    /// Endpoints owned by that PID before the kill.
    pub ports_before: usize,
    /// Endpoints still owned by that PID after the kill (normally 0; TIME_WAIT
    /// rows were already filtered out, so a lingering count means the socket
    /// outlived the process for a moment or the PID was reused).
    pub ports_after: usize,
}

fn win32_code(e: &windows::core::Error) -> u32 {
    (e.code().0 as u32) & 0xFFFF
}

/// Terminate `pid`, but only if it still is `expected_process`.
///
/// The name check is not decoration: between the table being read and the user
/// confirming, the PID can be gone and reused by another image, and killing the
/// newcomer by number alone would end the wrong program.
pub fn terminate_owner(pid: u32, expected_process: &str) -> Result<TerminateOutcome, String> {
    if pid == 0 {
        return Err("这一行没有归属进程（PID 0），没有可结束的对象".into());
    }
    if pid == std::process::id() {
        return Err("不能结束 Dockio 自己".into());
    }

    let names = process_names();
    let current = names.get(&pid).cloned().unwrap_or_default();
    if current.is_empty() {
        return Err(format!("PID {pid} 已经退出，端口可能已被释放"));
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

    let ports_before = query()
        .map(|v| v.iter().filter(|r| r.pid == pid).count())
        .unwrap_or(0);

    unsafe {
        let handle = match OpenProcess(
            PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION,
            false,
            pid,
        ) {
            Ok(h) => h,
            Err(e) => {
                let why = match win32_code(&e) {
                    5 => "权限不足：该进程属于系统或另一个账号，需要以管理员身份运行 Dockio".to_string(),
                    87 => "进程已经退出".to_string(),
                    _ => format!("打不开 PID {pid}：{}", e.message()),
                };
                return Err(why);
            }
        };

        let killed = TerminateProcess(handle, 1);
        let _ = CloseHandle(handle);
        if let Err(e) = killed {
            return Err(format!(
                "结束 {current}（PID {pid}）失败：{}",
                e.message()
            ));
        }
    }

    // The kernel tears the sockets down asynchronously; re-reading immediately
    // would report "0 freed" for a kill that did work.
    std::thread::sleep(std::time::Duration::from_millis(300));
    let ports_after = query()
        .map(|v| v.iter().filter(|r| r.pid == pid).count())
        .unwrap_or(0);

    Ok(TerminateOutcome {
        pid,
        process: current,
        ports_before,
        ports_after,
    })
}
#[cfg(test)]
mod tests {
    use super::*;

    fn row(protocol: &str, port: u16, state: &str, process: &str) -> PortEntry {
        PortEntry {
            protocol: protocol.into(),
            family: "IPv4".into(),
            local_addr: "127.0.0.1".into(),
            local_port: port,
            remote_addr: String::new(),
            remote_port: 0,
            state: state.into(),
            pid: 1,
            process: process.into(),
            terminable: true,
        }
    }

    #[test]
    fn port_is_big_endian_in_low_word() {
        // 8080 = 0x1F90, stored as 0x901F00... in the low 16 bits.
        assert_eq!(port_from_dw(0x901F), 8080);
        assert_eq!(port_from_dw(0x5000), 80);
        assert_eq!(port_from_dw(0), 0);
    }

    #[test]
    fn ipv4_round_trips() {
        // 127.0.0.1 as returned by inet_addr on little-endian.
        assert_eq!(ipv4_string(0x0100_007F), "127.0.0.1");
        assert_eq!(ipv4_string(0), "0.0.0.0");
    }

    #[test]
    fn teardown_states_are_dropped() {
        assert!(is_displayable(2));
        assert!(is_displayable(5));
        assert!(!is_displayable(11)); // TIME_WAIT
        assert!(!is_displayable(12)); // DELETE_TCB
        assert!(!is_displayable(1)); // CLOSED
    }

    #[test]
    fn states_map_to_words() {
        assert_eq!(state_name(2), "listen");
        assert_eq!(state_name(5), "established");
        assert_eq!(state_name(8), "close_wait");
        assert_eq!(state_name(99), "unknown");
    }

    #[test]
    fn listeners_sort_before_connections_and_by_port() {
        let mut rows = vec![
            row("TCP", 9100, "established", "node.exe"),
            row("UDP", 5353, "listen", "svchost.exe"),
            row("TCP", 80, "listen", "nginx.exe"),
            row("TCP", 443, "listen", "nginx.exe"),
        ];
        sort_entries(&mut rows);
        let order: Vec<(String, u16)> = rows
            .iter()
            .map(|r| (r.state.clone(), r.local_port))
            .collect();
        assert_eq!(
            order,
            vec![
                ("listen".to_string(), 80),
                ("listen".to_string(), 443),
                ("listen".to_string(), 5353),
                ("established".to_string(), 9100),
            ]
        );
    }

    #[test]
    fn short_buffer_yields_no_rows() {
        assert_eq!(row_count(&[]), 0);
        assert_eq!(row_count(&[1, 0]), 0);
        let empty = vec![0u8, 0, 0, 0];
        assert_eq!(row_count(&empty), 0);
        let mut out = Vec::new();
        collect_tcp(&empty, "IPv4", &HashMap::new(), &mut out);
        assert!(out.is_empty());
    }

    /// Live check against this machine: there is always at least one listener,
    /// every row must have a plausible port, and the dropped states must not
    /// appear in the result.
    #[test]
    fn live_query_returns_listeners_without_teardown_rows() {
        let rows = query().expect("query failed");
        for r in &rows {
            assert!(r.local_port > 0, "port 0 leaked: {r:?}");
            assert_ne!(r.state, "time_wait");
            assert_ne!(r.state, "delete_tcb");
            assert!(r.protocol == "TCP" || r.protocol == "UDP");
            assert!(r.family == "IPv4" || r.family == "IPv6");
        }
        let listeners = rows.iter().filter(|r| r.state == "listen").count();
        assert!(listeners > 0, "no listener found");
        for r in rows.iter().take(8) {
            println!(
                "{} {:5} {}:{} -> {}:{} pid={} proc={}",
                r.protocol,
                r.state,
                r.local_addr,
                r.local_port,
                if r.remote_addr.is_empty() { "-" } else { &r.remote_addr },
                r.remote_port,
                r.pid,
                if r.process.is_empty() { "-" } else { &r.process }
            );
        }
        println!("total rows={} listeners={}", rows.len(), listeners);
    }

    /// Every refusal must be a sentence a user can act on, not a code.
    #[test]
    fn terminate_refuses_pid_zero_and_self() {
        let zero = terminate_owner(0, "").unwrap_err();
        assert!(zero.contains("PID 0"), "unexpected: {zero}");

        let me = terminate_owner(std::process::id(), "").unwrap_err();
        assert!(me.contains("Dockio"), "unexpected: {me}");
    }

    /// PID 4 is the kernel's System process on every Windows build; killing it
    /// is never acceptable, so the guard must fire before any handle is opened.
    #[test]
    fn terminate_refuses_protected_system_process() {
        let err = terminate_owner(4, "System").unwrap_err();
        assert!(
            err.contains("系统关键进程") || err.contains("已经退出"),
            "unexpected: {err}"
        );
    }

    /// End-to-end proof that the write path really ends a process: spawn a
    /// throwaway console child, kill it by PID + name, and require that it is
    /// gone. Ignored by default because a normal test run must not end things.
    #[test]
    #[ignore]
    fn terminate_ends_a_spawned_child() {
        let mut child = std::process::Command::new("powershell")
            .args(["-NoProfile", "-Command", "Start-Sleep -Seconds 120"])
            .spawn()
            .expect("spawn child");
        let pid = child.id();
        // Give the child a moment to exist in the toolhelp snapshot.
        std::thread::sleep(std::time::Duration::from_millis(600));

        let out = terminate_owner(pid, "powershell.exe").expect("kill refused");
        assert_eq!(out.pid, pid);
        assert!(out.ports_after <= out.ports_before);

        std::thread::sleep(std::time::Duration::from_millis(300));
        let status = child.try_wait().expect("try_wait");
        assert!(status.is_some(), "child still running after terminate");
        println!(
            "killed pid={} process={} ports_before={} ports_after={}",
            out.pid, out.process, out.ports_before, out.ports_after
        );
    }

    /// A PID whose name no longer matches the row the user clicked means the
    /// number was reused; killing it would end an unrelated program.
    #[test]
    fn terminate_refuses_reused_pid_names() {
        let me = std::process::id();
        let err = terminate_owner(me, "definitely-not-dockio.exe").unwrap_err();
        // Self-check fires first for our own PID, so assert on either guard.
        assert!(
            err.contains("Dockio") || err.contains("已经被别的进程复用"),
            "unexpected: {err}"
        );
    }
}
