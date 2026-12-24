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
//   - `terminate_owner` is the one write path here, and it delegates the whole
//     decision (PID 0 / itself / OS-critical list / PID reuse) to
//     `core::kill`, which the process list uses too. This module only adds the
//     readback that belongs to it: how many endpoints actually went away.

use serde::Serialize;
use windows::Win32::NetworkManagement::IpHelper::{
    GetExtendedTcpTable, GetExtendedUdpTable, TCP_TABLE_OWNER_PID_ALL, UDP_TABLE_OWNER_PID,
};
use windows::Win32::Networking::WinSock::{AF_INET, AF_INET6};
use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

use crate::core::kill;
use crate::core::risky;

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
    /// Ending it may throw away work the user has not saved (browser, editor,
    /// Office). The rule is `core::risky`, so every page says the same thing.
    pub risky: bool,
    /// 哪一类：browser | editor | office | creative | media；空串表示不属于任何一类。
    pub risky_kind: String,
    /// 持有者已经不在进程表里：这行的端口还有一个没交还给系统（TIME_WAIT 之外的
    /// 残留）。它没有可以结束的对象，界面要把它和「真的有程序占着」区分开。
    pub owner_gone: bool,
    /// 这一行以 `owner_gone` 的状态持续了多久（毫秒）。第一次看见就是 0，
    /// 之后每次查询累加；持有者还在时恒为 0。卡太久说明端口没被交还。
    pub gone_for_ms: u64,
    /// 留下这个端口的程序名——**它退出之前**最后一次看到的名字。进程表里已经
    /// 查不到它了，所以这个信息只能靠记忆；空串表示 Dockio 从没见过它活着。
    pub gone_owner_name: String,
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
            risky: false,
            risky_kind: String::new(),
            owner_gone: false,
            gone_for_ms: 0,
            gone_owner_name: String::new(),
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
            risky: false,
            risky_kind: String::new(),
            owner_gone: false,
            gone_for_ms: 0,
            gone_owner_name: String::new(),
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
            risky: false,
            risky_kind: String::new(),
            owner_gone: false,
            gone_for_ms: 0,
            gone_owner_name: String::new(),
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
            risky: false,
            risky_kind: String::new(),
            owner_gone: false,
            gone_for_ms: 0,
            gone_owner_name: String::new(),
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

/// 每个「持有者已结束的端点」第一次被看见的时刻。键是端点身份（协议 +
/// 地址 + 端口 + 已经消失的 PID），值第一次看见的时间。
///
/// 为什么要记：一次查询只能说明「现在没人」，说明不了「已经没人多久」。
/// 端口正常情况下几秒内就交还了，卡住几十秒才是异常——那需要一段跨查询的记忆，
/// 否则界面每次都从 0 开始，永远说不清「卡了多久」。
fn gone_since() -> &'static Mutex<HashMap<String, Instant>> {
    static GONE_SINCE: OnceLock<Mutex<HashMap<String, Instant>>> = OnceLock::new();
    GONE_SINCE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// PID -> 进程名，只在这次运行里记。用来回答「这个端口是谁留下的」：
/// 进程一退出，进程表里就查不到它了，但用户最想知道的恰恰是「谁没交还」。
/// 和 `GONE_SINCE` 用同一条清理规则：进程表里还在的、或者还在卡着的才留着。
fn seen_names() -> &'static Mutex<HashMap<u32, String>> {
    static SEEN_NAMES: OnceLock<Mutex<HashMap<u32, String>>> = OnceLock::new();
    SEEN_NAMES.get_or_init(|| Mutex::new(HashMap::new()))
}

fn name_of(pid: u32, names: &HashMap<u32, String>) -> String {
    names.get(&pid).cloned().unwrap_or_default()
}

/// 端点的身份：同一个端口换了持有者就是另一件事，不能继承上一条的计时。
fn endpoint_key(row: &PortEntry) -> String {
    format!(
        "{}|{}|{}|{}|{}",
        row.protocol, row.family, row.local_addr, row.local_port, row.pid
    )
}

fn gone_for_ms(first_seen: Instant, now: Instant) -> u64 {
    now.saturating_duration_since(first_seen).as_millis() as u64
}

/// 这个 PID 还在不在进程表里。抽成纯函数是为了能在没有真端口的地方验：
/// PID 0 是「没有归属进程」而不是「进程已经没了」，两种情况在界面上说的话不一样。
fn owner_gone(pid: u32, names: &HashMap<u32, String>) -> bool {
    pid != 0 && !names.contains_key(&pid)
}

/// Enumerate every displayed TCP and UDP endpoint with its owning process.
pub fn query() -> Result<Vec<PortEntry>, String> {
    let processes = kill::process_names();
    let mut out: Vec<PortEntry> = Vec::new();

    collect_tcp(&fetch_table(true, AF_INET.0 as u32), "IPv4", &processes, &mut out);
    collect_tcp6(&fetch_table(true, AF_INET6.0 as u32), &processes, &mut out);
    collect_udp(&fetch_table(false, AF_INET.0 as u32), "IPv4", &processes, &mut out);
    collect_udp6(&fetch_table(false, AF_INET6.0 as u32), &processes, &mut out);

    for row in &mut out {
        row.terminable = kill::is_terminable(row.pid, &row.process);
        row.risky = risky::is_risky_process(&row.process);
        row.risky_kind = risky::risky_key(&row.process);
        row.owner_gone = owner_gone(row.pid, &processes);
    }

    // 「卡了多久」要跨查询累计：先清掉已经消失的端点（端口交还了就该忘记它），
    // 再给还在的端点算时长。
    let live: HashSet<String> = out
        .iter()
        .filter(|r| r.owner_gone)
        .map(endpoint_key)
        .collect();
    let gone_pids: HashSet<u32> = out
        .iter()
        .filter(|r| r.owner_gone)
        .map(|r| r.pid)
        .collect();
    {
        // 先记住这次看到的活进程名，再从记忆里取出「谁留下的」，最后清掉
        // 既不在进程表里、也不在卡住清单里的旧名字（PID 复用也靠这条兜住）。
        let mut names = seen_names().lock().unwrap_or_else(|e| e.into_inner());
        for (pid, name) in &processes {
            names.insert(*pid, name.clone());
        }
        let keep: HashSet<u32> = processes.keys().copied().chain(gone_pids).collect();
        names.retain(|pid, _| keep.contains(pid));
        for row in out.iter_mut().filter(|r| r.owner_gone) {
            row.gone_owner_name = name_of(row.pid, &names);
        }
    }

    let now = Instant::now();
    {
        let mut seen = gone_since().lock().unwrap_or_else(|e| e.into_inner());
        seen.retain(|key, _| live.contains(key));
        for row in out.iter_mut().filter(|r| r.owner_gone) {
            let first = *seen.entry(endpoint_key(row)).or_insert(now);
            row.gone_for_ms = gone_for_ms(first, now);
        }
    }

    sort_entries(&mut out);
    Ok(out)
}

/// What the caller got for its click: the process that ended and how many
/// endpoints went with it.
#[derive(Debug, Clone, Serialize)]
pub struct TerminateOutcome {
    pub pid: u32,
    pub process: String,
    /// 这个进程属于「可能还有没保存的东西」那一类：回执里要留一笔，
    /// 事后对账才能看出「那次关掉的是浏览器」。
    pub risky: bool,
    /// 哪一类：回执按它说清到底丢了什么。
    pub risky_kind: String,
    /// Endpoints owned by that PID before the kill.
    pub ports_before: usize,
    /// Endpoints still owned by that PID after the kill (normally 0; TIME_WAIT
    /// rows were already filtered out, so a lingering count means the socket
    /// outlived the process for a moment or the PID was reused).
    pub ports_after: usize,
    /// 结局：`gone` 真退了 / `running` 请求发了没退。同一件事三个入口说法一致。
    pub state: String,
    /// 为了确认这件事等了多少毫秒。界面把它念出来，用户才知道「3 秒」不是凭空说的。
    pub waited_ms: u64,
    /// 端口在预算内是不是全部放掉了：`true` 表示 `ports_after` 是实测的 0，
    /// `false` 表示还剩 `ports_after` 个在释放（多半是 TIME_WAIT，不需要再点）。
    pub settled: bool,
    /// 从进程退掉到端口数归零用了多少毫秒；没归零时是实际等到的预算。
    pub release_waited_ms: u64,
}

/// 端口释放的观察预算：太短会把 TIME_WAIT 数成「没放掉」，太长又让按钮显得没反应。
const PORT_SETTLE_BUDGET_MS: u64 = 1500;
const PORT_SETTLE_STEP_MS: u64 = 150;

/// 从采样里找出「第一个归零的时刻」。抽成纯函数，没有真进程也验得了。
fn settle_time(samples: &[(u64, usize)]) -> Option<u64> {
    samples.iter().find(|(_, n)| *n == 0).map(|(ms, _)| *ms)
}

/// Terminate `pid`, but only if it still is `expected_process`.
///
/// Everything that decides *whether* to kill lives in `core::kill`; what is
/// specific to this page is the receipt: endpoints owned before, endpoints
/// still owned after. The kernel tears sockets down asynchronously, so the
/// second read happens only after the process is confirmed gone.
pub fn terminate_owner(pid: u32, expected_process: &str) -> Result<TerminateOutcome, String> {
    let ports_before = query()
        .map(|v| v.iter().filter(|r| r.pid == pid).count())
        .unwrap_or(0);

    // 3s is generous on purpose: a process with hundreds of sockets still
    // finishes teardown well inside it, and the wait is bounded either way.
    // 「请求发了但没退」不再是一句中文异常：那是结局之一，跟真退了并列回给界面。
    let report = kill::end_and_confirm(pid, expected_process, 3000, 50)?;

    // 进程表说它退了，端口却不一定立刻放：内核拆 socket 是异步的，固定睡 300 ms 数一次
    // 会把「还在释放」数成「没放掉」，用户看到少了几个端口就以为白点了。这里改成有界
    // 轮询，把「归零用了多久 / 还剩几个」都作为实测事实带回去。
    let owned = || {
        query()
            .map(|v| v.iter().filter(|r| r.pid == pid).count())
            .unwrap_or(0)
    };

    let mut samples: Vec<(u64, usize)> = Vec::new();
    let mut waited = 0u64;
    // 进程还在跑时端口当然还归它——那种情况下不必等，也不该说「在释放」，所以循环条件里
    // 带了 `state == Gone`。
    let mut ports_after = owned();
    samples.push((0, ports_after));
    while report.state == kill::EndState::Gone
        && ports_after > 0
        && waited < PORT_SETTLE_BUDGET_MS
    {
        std::thread::sleep(std::time::Duration::from_millis(PORT_SETTLE_STEP_MS));
        waited += PORT_SETTLE_STEP_MS;
        ports_after = owned();
        samples.push((waited, ports_after));
    }

    let settled_ms = settle_time(&samples);

    Ok(TerminateOutcome {
        pid,
        process: report.name.clone(),
        risky: risky::is_risky_process(&report.name),
        risky_kind: risky::risky_key(&report.name),
        ports_before,
        ports_after,
        state: report.state.key().to_string(),
        waited_ms: report.waited_ms,
        settled: settled_ms.is_some(),
        release_waited_ms: settled_ms.unwrap_or(waited),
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
            risky: risky::is_risky_process(process),
            risky_kind: risky::risky_key(process),
            owner_gone: false,
            gone_for_ms: 0,
            gone_owner_name: String::new(),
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

    #[test]
    fn name_of_keeps_the_last_name_a_pid_carried() {
        let mut names: HashMap<u32, String> = HashMap::new();
        names.insert(4321, "chrome.exe".to_string());
        // 进程退了，进程表里没有它，但记忆里还留着名字——这才是「谁留下的」。
        assert_eq!(name_of(4321, &names), "chrome.exe");
        assert_eq!(name_of(9999, &names), "");
    }

    #[test]
    fn gone_for_ms_counts_from_the_first_sighting() {
        let now = Instant::now();
        // 第一次看见：还没卡住。
        assert_eq!(gone_for_ms(now, now), 0);
        // 45 秒后再看：这段时间就是「卡了多久」。
        assert_eq!(gone_for_ms(now, now + std::time::Duration::from_secs(45)), 45_000);
    }

    #[test]
    fn endpoint_key_separates_port_and_pid() {
        let a = row("TCP", 8080, "listen", "node.exe");
        let b = row("TCP", 8081, "listen", "node.exe");
        let mut c = row("TCP", 8080, "listen", "node.exe");
        c.pid = 4321;
        assert_ne!(endpoint_key(&a), endpoint_key(&b));
        assert_ne!(endpoint_key(&a), endpoint_key(&c));
        assert_eq!(endpoint_key(&a), endpoint_key(&a.clone()));
    }

    #[test]
    fn owner_gone_separates_no_owner_from_a_dead_owner() {
        let mut names: HashMap<u32, String> = HashMap::new();
        names.insert(4321, "node.exe".to_string());
        // 端口表里 PID 0 表示「内核没告诉我们是谁」，不是「谁已经没了」。
        assert!(!owner_gone(0, &names));
        assert!(!owner_gone(4321, &names));
        // 进程表里查不到 = 那个进程已经结束，端口是它留下的。
        assert!(owner_gone(9999, &names));
    }

    #[test]
    fn settle_time_is_the_first_zero_sample() {
        // 一开始就没有端口：0 ms 就算放掉了，不该白等一个预算。
        assert_eq!(settle_time(&[(0, 0)]), Some(0));
        // 释放是异步的：中途还占着，第三个采样归零——报的是那一刻，不是预算。
        assert_eq!(settle_time(&[(0, 3), (150, 1), (300, 0), (450, 0)]), Some(300));
        // 等满预算都没归零：没有「放掉了」这个事实，界面要靠 ports_after 说还剩几个。
        assert_eq!(settle_time(&[(0, 2), (150, 2), (300, 1)]), None);
    }
}
