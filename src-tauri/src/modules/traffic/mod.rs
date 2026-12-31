// Traffic monitor capture core (CK5).
//
// Npcap is loaded at runtime from its installed DLL instead of link-time
// against wpcap.lib: the app must still start on machines without Npcap and
// surface a clear "driver not ready" state. All live capture state lives in
// this module; the Tauri layer only exposes start/pause/stop/snapshot.
//
// Scope of this file: device discovery + mapping to Dockio adapters, BPF,
// optional PCAP dump, packet parsing (Ethernet / NULL / raw IPv4/IPv6),
// flow aggregation, per-second rates and 60-second history, and process
// attribution through the existing port ownership snapshot.

use std::collections::{HashMap, VecDeque};
use std::ffi::{c_char, c_int, c_uint, c_void, CStr, CString};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use libloading::Library;
use serde::Serialize;

use crate::modules::network_adapters;
use crate::modules::port_usage::{self, PortEntry};

const MAX_FLOWS: usize = 4096;
const MAX_HISTORY: usize = 60;
const MAX_CONNECTIONS_OUT: usize = 300;
const TOP_N: usize = 30;

// ---------------------------------------------------------------------------
// Npcap FFI (runtime-loaded)
// ---------------------------------------------------------------------------

#[repr(C)]
struct PcapIf {
    next: *mut PcapIf,
    name: *mut c_char,
    description: *mut c_char,
    addresses: *mut c_void,
    flags: c_uint,
}

#[repr(C)]
struct PcapPkthdr {
    ts_sec: i32,
    ts_usec: i32,
    caplen: u32,
    len: u32,
}

#[repr(C)]
#[derive(Default)]
struct PcapStat {
    ps_recv: u32,
    ps_drop: u32,
    ps_ifdrop: u32,
}

#[repr(C)]
struct BpfProgram {
    bf_len: c_uint,
    bf_insns: *mut c_void,
}

type FnFindAllDevs = unsafe extern "system" fn(*mut *mut PcapIf, *mut c_char) -> c_int;
type FnFreeAllDevs = unsafe extern "system" fn(*mut PcapIf);
type FnOpenLive =
    unsafe extern "system" fn(*const c_char, c_int, c_int, c_int, *mut c_char) -> *mut c_void;
type FnClose = unsafe extern "system" fn(*mut c_void);
type FnNextEx =
    unsafe extern "system" fn(*mut c_void, *mut *mut PcapPkthdr, *mut *const u8) -> c_int;
type FnCompile = unsafe extern "system" fn(
    *mut c_void,
    *mut BpfProgram,
    *const c_char,
    c_int,
    c_uint,
) -> c_int;
type FnSetFilter = unsafe extern "system" fn(*mut c_void, *mut BpfProgram) -> c_int;
type FnFreeCode = unsafe extern "system" fn(*mut BpfProgram);
type FnDatalink = unsafe extern "system" fn(*mut c_void) -> c_int;
type FnDumpOpen = unsafe extern "system" fn(*mut c_void, *const c_char) -> *mut c_void;
type FnDump = unsafe extern "system" fn(*mut u8, *mut PcapPkthdr, *const u8);
type FnDumpClose = unsafe extern "system" fn(*mut c_void);
type FnGetErr = unsafe extern "system" fn(*mut c_void) -> *const c_char;
type FnLibVersion = unsafe extern "system" fn() -> *const c_char;
type FnStats = unsafe extern "system" fn(*mut c_void, *mut PcapStat) -> c_int;

struct Wpcap {
    _lib: Library,
    findalldevs: FnFindAllDevs,
    freealldevs: FnFreeAllDevs,
    open_live: FnOpenLive,
    close: FnClose,
    next_ex: FnNextEx,
    compile: FnCompile,
    setfilter: FnSetFilter,
    freecode: FnFreeCode,
    datalink: FnDatalink,
    dump_open: FnDumpOpen,
    dump: FnDump,
    dump_close: FnDumpClose,
    geterr: FnGetErr,
    lib_version: FnLibVersion,
    stats: FnStats,
}

unsafe fn sym<T: Copy>(lib: &Library, name: &[u8]) -> Result<T, String> {
    let s = lib
        .get::<T>(name)
        .map_err(|e| format!("wpcap 缺少符号 {}：{e}", String::from_utf8_lossy(name)))?;
    Ok(*s)
}

fn npcap_candidates() -> Vec<String> {
    vec![
        r"C:\Windows\System32\Npcap\wpcap.dll".to_string(),
        r"C:\Windows\SysWOW64\Npcap\wpcap.dll".to_string(),
        "wpcap.dll".to_string(),
    ]
}

fn load_npcap() -> Result<(Wpcap, String), String> {
    let mut last_err = String::new();
    for path in npcap_candidates() {
        if path.contains('\\') && !Path::new(&path).exists() {
            continue;
        }
        let lib = match unsafe { Library::new(&path) } {
            Ok(l) => l,
            Err(e) => {
                last_err = format!("{path}：{e}");
                continue;
            }
        };
        let loaded = (|| -> Result<Wpcap, String> {
            unsafe {
                Ok(Wpcap {
                    findalldevs: sym(&lib, b"pcap_findalldevs\0")?,
                    freealldevs: sym(&lib, b"pcap_freealldevs\0")?,
                    open_live: sym(&lib, b"pcap_open_live\0")?,
                    close: sym(&lib, b"pcap_close\0")?,
                    next_ex: sym(&lib, b"pcap_next_ex\0")?,
                    compile: sym(&lib, b"pcap_compile\0")?,
                    setfilter: sym(&lib, b"pcap_setfilter\0")?,
                    freecode: sym(&lib, b"pcap_freecode\0")?,
                    datalink: sym(&lib, b"pcap_datalink\0")?,
                    dump_open: sym(&lib, b"pcap_dump_open\0")?,
                    dump: sym(&lib, b"pcap_dump\0")?,
                    dump_close: sym(&lib, b"pcap_dump_close\0")?,
                    geterr: sym(&lib, b"pcap_geterr\0")?,
                    lib_version: sym(&lib, b"pcap_lib_version\0")?,
                    stats: sym(&lib, b"pcap_stats\0")?,
                    _lib: lib,
                })
            }
        })();
        match loaded {
            Ok(w) => return Ok((w, path)),
            Err(e) => last_err = e,
        }
    }
    Err(if last_err.is_empty() {
        "未找到 Npcap 的 wpcap.dll".to_string()
    } else {
        last_err
    })
}

unsafe fn cstr_opt(p: *const c_char) -> String {
    if p.is_null() {
        String::new()
    } else {
        CStr::from_ptr(p).to_string_lossy().into_owned()
    }
}

/// Copy text out of a fixed C error buffer.
fn errbuf_string(buf: &[c_char]) -> String {
    let ptr = buf.as_ptr();
    unsafe { cstr_opt(ptr) }
}

struct SendPtr(*mut c_void);
unsafe impl Send for SendPtr {}

// ---------------------------------------------------------------------------
// Public data model
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TrafficAdapter {
    /// Npcap device name, e.g. `\Device\NPF_{GUID}`.
    pub device: String,
    /// NetCfg GUID when the device maps to a Windows connection.
    pub guid: String,
    pub name: String,
    pub description: String,
    pub mac: String,
    pub addresses: Vec<String>,
    pub is_loopback: bool,
    pub is_up: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TrafficStatus {
    pub npcap_ready: bool,
    pub version: String,
    pub dll_path: String,
    pub error: String,
    pub adapters: Vec<TrafficAdapter>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RatePoint {
    /// Milliseconds since capture start (1 sample per second).
    pub t_ms: u64,
    pub in_bps: u64,
    pub out_bps: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionRow {
    pub id: String,
    pub direction: String,
    pub local_ip: String,
    pub local_port: u16,
    pub remote_ip: String,
    pub remote_port: u16,
    pub protocol: String,
    pub service: String,
    pub program: String,
    pub program_path: String,
    pub pid: u32,
    pub bytes_in: u64,
    pub bytes_out: u64,
    pub packets: u64,
    pub rate_bps: u64,
    pub first_seen_ms: u64,
    pub last_seen_ms: u64,
    pub messages: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RankRow {
    pub name: String,
    pub rate_bps: u64,
    pub total_bytes: u64,
    pub packets: u64,
    pub connections: u32,
    pub share: f64,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TrafficSnapshot {
    pub running: bool,
    pub paused: bool,
    pub error: String,
    pub device: String,
    pub adapter_name: String,
    pub adapter_desc: String,
    pub local_addresses: Vec<String>,
    pub link_type: String,
    pub bpf: String,
    pub pcap_path: String,
    pub started_at_ms: u64,
    pub elapsed_ms: u64,
    pub total_bytes: u64,
    pub inbound_bytes: u64,
    pub outbound_bytes: u64,
    pub total_packets: u64,
    pub inbound_packets: u64,
    pub outbound_packets: u64,
    pub dropped_packets: u64,
    pub current_in_bps: u64,
    pub current_out_bps: u64,
    pub history: Vec<RatePoint>,
    pub connections: Vec<ConnectionRow>,
    pub top_hosts: Vec<RankRow>,
    pub top_services: Vec<RankRow>,
    pub top_programs: Vec<RankRow>,
    pub program_supported: bool,
}

// ---------------------------------------------------------------------------
// Packet parsing
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
struct ParsedPacket {
    src_ip: String,
    dst_ip: String,
    src_port: u16,
    dst_port: u16,
    proto: &'static str,
    tcp_flags: u8,
}

fn be16(b: &[u8], off: usize) -> Option<u16> {
    Some(u16::from_be_bytes([*b.get(off)?, *b.get(off + 1)?]))
}

fn ipv4(data: &[u8], off: usize) -> Option<ParsedPacket> {
    let first = *data.get(off)?;
    if first >> 4 != 4 {
        return None;
    }
    let ihl = ((first & 0x0f) as usize) * 4;
    if ihl < 20 || data.len() < off + ihl {
        return None;
    }
    let proto_num = *data.get(off + 9)?;
    let src = format!(
        "{}.{}.{}.{}",
        data[off + 12],
        data[off + 13],
        data[off + 14],
        data[off + 15]
    );
    let dst = format!(
        "{}.{}.{}.{}",
        data[off + 16],
        data[off + 17],
        data[off + 18],
        data[off + 19]
    );
    l4(&data[off + ihl..], proto_num, src, dst)
}

fn ipv6(data: &[u8], off: usize) -> Option<ParsedPacket> {
    if data.len() < off + 40 || (data[off] >> 4) != 6 {
        return None;
    }
    let mut next = *data.get(off + 6)?;
    let mut cursor = off + 40;
    // Walk the common extension headers (hop-by-hop, routing, destination).
    for _ in 0..4 {
        match next {
            0 | 43 | 60 => {
                let ext = data.get(cursor..cursor + 2)?;
                let len = (ext[1] as usize + 1) * 8;
                next = ext[0];
                cursor = cursor.checked_add(len)?;
                if cursor > data.len() {
                    return None;
                }
            }
            _ => break,
        }
    }
    let mut src_b = [0u8; 16];
    let mut dst_b = [0u8; 16];
    src_b.copy_from_slice(data.get(off + 8..off + 24)?);
    dst_b.copy_from_slice(data.get(off + 24..off + 40)?);
    let src = std::net::Ipv6Addr::from(src_b).to_string();
    let dst = std::net::Ipv6Addr::from(dst_b).to_string();
    l4(data.get(cursor..)?, next, src, dst)
}

fn l4(seg: &[u8], proto_num: u8, src_ip: String, dst_ip: String) -> Option<ParsedPacket> {
    match proto_num {
        6 => {
            let sp = be16(seg, 0)?;
            let dp = be16(seg, 2)?;
            let flags = *seg.get(13)?;
            Some(ParsedPacket {
                src_ip,
                dst_ip,
                src_port: sp,
                dst_port: dp,
                proto: "TCP",
                tcp_flags: flags,
            })
        }
        17 => {
            let sp = be16(seg, 0)?;
            let dp = be16(seg, 2)?;
            Some(ParsedPacket {
                src_ip,
                dst_ip,
                src_port: sp,
                dst_port: dp,
                proto: "UDP",
                tcp_flags: 0,
            })
        }
        1 => Some(ParsedPacket {
            src_ip,
            dst_ip,
            src_port: 0,
            dst_port: 0,
            proto: "ICMP",
            tcp_flags: 0,
        }),
        58 => Some(ParsedPacket {
            src_ip,
            dst_ip,
            src_port: 0,
            dst_port: 0,
            proto: "ICMPv6",
            tcp_flags: 0,
        }),
        other => Some(ParsedPacket {
            src_ip,
            dst_ip,
            src_port: 0,
            dst_port: 0,
            proto: match other {
                47 => "GRE",
                50 => "ESP",
                51 => "AH",
                _ => "IP",
            },
            tcp_flags: 0,
        }),
    }
}

fn parse_ethernet(data: &[u8]) -> Option<ParsedPacket> {
    if data.len() < 14 {
        return None;
    }
    let mut ethertype = be16(data, 12)?;
    let mut off = 14usize;
    if matches!(ethertype, 0x8100 | 0x88a8) {
        ethertype = be16(data, 16)?;
        off = 18;
    }
    match ethertype {
        0x0800 => ipv4(data, off),
        0x86dd => ipv6(data, off),
        _ => None,
    }
}

fn parse_dlt(data: &[u8], dlt: i32) -> Option<ParsedPacket> {
    match dlt {
        1 => parse_ethernet(data),
        0 => {
            // BSD loopback: 4-byte host-order address family.
            if data.len() < 4 {
                return None;
            }
            let fam = u32::from_ne_bytes([data[0], data[1], data[2], data[3]]);
            match fam {
                2 => ipv4(data, 4),
                23 | 24 | 28 | 30 => ipv6(data, 4),
                _ => None,
            }
        }
        12 | 101 => match data.first()? >> 4 {
            4 => ipv4(data, 0),
            6 => ipv6(data, 0),
            _ => None,
        },
        // Linux cooked capture: 16-byte header then Ethernet payload.
        113 => {
            if data.len() < 16 {
                return None;
            }
            let ethertype = be16(data, 14)?;
            match ethertype {
                0x0800 => ipv4(data, 16),
                0x86dd => ipv6(data, 16),
                _ => None,
            }
        }
        _ => None,
    }
}

fn link_type_name(dlt: i32) -> String {
    match dlt {
        1 => "Ethernet".to_string(),
        0 => "Loopback".to_string(),
        12 | 101 => "Raw IP".to_string(),
        113 => "Linux SLL".to_string(),
        n => format!("DLT_{n}"),
    }
}

fn service_for(proto: &str, port: u16) -> &'static str {
    match proto {
        "TCP" => match port {
            443 => "HTTPS",
            80 => "HTTP",
            22 => "SSH",
            23 => "Telnet",
            25 | 587 => "SMTP",
            465 => "SMTPS",
            110 => "POP3",
            995 => "POP3S",
            143 => "IMAP",
            993 => "IMAPS",
            389 => "LDAP",
            636 => "LDAPS",
            88 => "Kerberos",
            445 => "SMB",
            139 => "NetBIOS",
            3389 => "RDP",
            3306 => "MySQL",
            5432 => "PostgreSQL",
            6379 => "Redis",
            27017 => "MongoDB",
            1194 => "OpenVPN",
            _ => "",
        },
        "UDP" => match port {
            443 => "QUIC",
            53 => "DNS",
            5353 => "mDNS",
            67 | 68 => "DHCP",
            123 => "NTP",
            1194 => "OpenVPN",
            51820 => "WireGuard",
            _ => "",
        },
        "ICMP" | "ICMPv6" => "",
        _ => "",
    }
}

fn tcp_message(flags: u8) -> Option<&'static str> {
    const FIN: u8 = 0x01;
    const SYN: u8 = 0x02;
    const RST: u8 = 0x04;
    const PSH: u8 = 0x08;
    const ACK: u8 = 0x10;
    if flags & SYN != 0 && flags & ACK != 0 {
        Some("TCP SYN-ACK")
    } else if flags & SYN != 0 {
        Some("TCP SYN")
    } else if flags & RST != 0 {
        Some("TCP RST")
    } else if flags & FIN != 0 {
        Some("TCP FIN")
    } else if flags & PSH != 0 {
        Some("TCP PSH")
    } else if flags & ACK != 0 {
        Some("TCP ACK")
    } else {
        None
    }
}

// ---------------------------------------------------------------------------
// Flow aggregation
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
struct PortOwner {
    process: String,
    pid: u32,
}

#[derive(Debug, Clone)]
struct Flow {
    local_ip: String,
    local_port: u16,
    remote_ip: String,
    remote_port: u16,
    protocol: String,
    service: String,
    bytes_in: u64,
    bytes_out: u64,
    packets: u64,
    sec_in: u64,
    sec_out: u64,
    rate_bps: u64,
    first_seen_ms: u64,
    last_seen_ms: u64,
    messages: Vec<String>,
}

impl Flow {
    fn key(&self) -> String {
        format!(
            "{}|{}|{}|{}|{}",
            self.protocol, self.local_ip, self.local_port, self.remote_ip, self.remote_port
        )
    }
}

struct Meta {
    device: String,
    adapter_name: String,
    adapter_desc: String,
    local_ips: Vec<String>,
    link_type: String,
    bpf: String,
    pcap_path: String,
    started_at_ms: u64,
    started: Instant,
    is_loopback: bool,
}

fn norm_ip(s: &str) -> String {
    s.parse::<std::net::IpAddr>()
        .map(|ip| ip.to_string())
        .unwrap_or_else(|_| s.to_string())
}

struct CaptureData {
    meta: Meta,
    running: bool,
    paused: bool,
    error: String,
    total_bytes: u64,
    inbound_bytes: u64,
    outbound_bytes: u64,
    total_packets: u64,
    inbound_packets: u64,
    outbound_packets: u64,
    dropped_packets: u64,
    sec_in: u64,
    sec_out: u64,
    rate_in_bps: u64,
    rate_out_bps: u64,
    last_tick: Instant,
    history: VecDeque<RatePoint>,
    flows: HashMap<String, Flow>,
    port_map: HashMap<String, PortOwner>,
    last_port_refresh: Instant,
}

impl CaptureData {
    fn new(meta: Meta) -> Self {
        let now = Instant::now();
        Self {
            meta,
            running: true,
            paused: false,
            error: String::new(),
            total_bytes: 0,
            inbound_bytes: 0,
            outbound_bytes: 0,
            total_packets: 0,
            inbound_packets: 0,
            outbound_packets: 0,
            dropped_packets: 0,
            sec_in: 0,
            sec_out: 0,
            rate_in_bps: 0,
            rate_out_bps: 0,
            last_tick: now,
            history: VecDeque::with_capacity(MAX_HISTORY),
            flows: HashMap::new(),
            port_map: HashMap::new(),
            last_port_refresh: now,
        }
    }

    /// Merge newly observed owners instead of replacing the map: a refresh
    /// taken right after a short connection closed must not erase the process
    /// attribution already learned for its flow.
    fn merge_port_map(&mut self, map: HashMap<String, PortOwner>) {
        self.port_map.extend(map);
    }

    fn tick(&mut self, now: Instant) {
        let elapsed = now.duration_since(self.last_tick).as_secs_f64().max(0.001);
        let in_bps = ((self.sec_in as f64) * 8.0 / elapsed) as u64;
        let out_bps = ((self.sec_out as f64) * 8.0 / elapsed) as u64;
        self.rate_in_bps = in_bps;
        self.rate_out_bps = out_bps;
        let t_ms = self.meta.started.elapsed().as_millis() as u64;
        self.history.push_back(RatePoint {
            t_ms,
            in_bps,
            out_bps,
        });
        while self.history.len() > MAX_HISTORY {
            self.history.pop_front();
        }
        for flow in self.flows.values_mut() {
            flow.rate_bps =
                ((flow.sec_in.saturating_add(flow.sec_out) as f64) * 8.0 / elapsed) as u64;
            flow.sec_in = 0;
            flow.sec_out = 0;
        }
        self.sec_in = 0;
        self.sec_out = 0;
        self.last_tick = now;
    }

    /// Returns `true` when this packet created a new flow.
    fn ingest(&mut self, data: &[u8], wire_len: u32, ts_ms: u64, dlt: i32) -> bool {
        let wire = wire_len as u64;
        self.total_bytes = self.total_bytes.saturating_add(wire);
        self.total_packets = self.total_packets.saturating_add(1);
        let Some(pkt) = parse_dlt(data, dlt) else {
            return false;
        };
        let src_local = self.meta.is_loopback
            || self.meta.local_ips.iter().any(|ip| ip == &pkt.src_ip);
        let loopback = self.meta.is_loopback;
        // On loopback both endpoints live on this machine. Fold both packet
        // directions into one flow keyed by the lower (listener) port so the
        // connection list does not show each local socket pair twice.
        let (local_ip, local_port, remote_ip, remote_port, outbound) = if loopback {
            if pkt.src_port <= pkt.dst_port {
                (
                    pkt.src_ip.clone(),
                    pkt.src_port,
                    pkt.dst_ip.clone(),
                    pkt.dst_port,
                    true,
                )
            } else {
                (
                    pkt.dst_ip.clone(),
                    pkt.dst_port,
                    pkt.src_ip.clone(),
                    pkt.src_port,
                    false,
                )
            }
        } else if src_local {
            (
                pkt.src_ip.clone(),
                pkt.src_port,
                pkt.dst_ip.clone(),
                pkt.dst_port,
                true,
            )
        } else {
            (
                pkt.dst_ip.clone(),
                pkt.dst_port,
                pkt.src_ip.clone(),
                pkt.src_port,
                false,
            )
        };
        if outbound {
            self.outbound_bytes = self.outbound_bytes.saturating_add(wire);
            self.outbound_packets = self.outbound_packets.saturating_add(1);
            self.sec_out = self.sec_out.saturating_add(wire);
        } else {
            self.inbound_bytes = self.inbound_bytes.saturating_add(wire);
            self.inbound_packets = self.inbound_packets.saturating_add(1);
            self.sec_in = self.sec_in.saturating_add(wire);
        }

        let key = format!(
            "{}|{}|{}|{}|{}",
            pkt.proto, local_ip, local_port, remote_ip, remote_port
        );
        let is_new = !self.flows.contains_key(&key);
        if is_new && self.flows.len() >= MAX_FLOWS {
            if let Some(oldest) = self
                .flows
                .iter()
                .min_by_key(|(_, f)| f.last_seen_ms)
                .map(|(k, _)| k.clone())
            {
                self.flows.remove(&oldest);
            }
        }
        let service = service_for(pkt.proto, remote_port).to_string();
        let entry = self.flows.entry(key).or_insert_with(|| Flow {
            local_ip,
            local_port,
            remote_ip,
            remote_port,
            protocol: pkt.proto.to_string(),
            service,
            bytes_in: 0,
            bytes_out: 0,
            packets: 0,
            sec_in: 0,
            sec_out: 0,
            rate_bps: 0,
            first_seen_ms: ts_ms,
            last_seen_ms: ts_ms,
            messages: Vec::new(),
        });
        entry.packets = entry.packets.saturating_add(1);
        entry.last_seen_ms = ts_ms;
        if outbound {
            entry.bytes_out = entry.bytes_out.saturating_add(wire);
            entry.sec_out = entry.sec_out.saturating_add(wire);
        } else {
            entry.bytes_in = entry.bytes_in.saturating_add(wire);
            entry.sec_in = entry.sec_in.saturating_add(wire);
        }
        if pkt.proto == "TCP" {
            if let Some(msg) = tcp_message(pkt.tcp_flags) {
                if !entry.messages.iter().any(|m| m == msg) && entry.messages.len() < 8 {
                    entry.messages.push(msg.to_string());
                }
            }
        }
        is_new
    }

    fn owner_for(&self, flow: &Flow) -> Option<PortOwner> {
        let exact = format!(
            "{}:{}:{}:{}",
            flow.protocol, flow.local_port, flow.remote_ip, flow.remote_port
        );
        if let Some(o) = self.port_map.get(&exact) {
            return Some(o.clone());
        }
        self.port_map
            .get(&format!("{}:{}", flow.protocol, flow.local_port))
            .cloned()
    }

    fn snapshot(&self) -> TrafficSnapshot {
        let now = Instant::now();
        let elapsed_ms = now.duration_since(self.meta.started).as_millis() as u64;
        let mut connections: Vec<ConnectionRow> = self
            .flows
            .values()
            .map(|f| {
                let owner = self.owner_for(f);
                let program = match &owner {
                    Some(o) if !o.process.is_empty() => o.process.clone(),
                    _ if f.local_port == 0 && f.remote_port == 0 => "-".to_string(),
                    _ => "?".to_string(),
                };
                let service = if f.service.is_empty() {
                    "-".to_string()
                } else {
                    f.service.clone()
                };
                ConnectionRow {
                    id: f.key(),
                    direction: if f.bytes_out >= f.bytes_in { "out" } else { "in" }.to_string(),
                    local_ip: f.local_ip.clone(),
                    local_port: f.local_port,
                    remote_ip: f.remote_ip.clone(),
                    remote_port: f.remote_port,
                    protocol: f.protocol.clone(),
                    service,
                    program,
                    program_path: String::new(),
                    pid: owner.as_ref().map(|o| o.pid).unwrap_or(0),
                    bytes_in: f.bytes_in,
                    bytes_out: f.bytes_out,
                    packets: f.packets,
                    rate_bps: f.rate_bps,
                    first_seen_ms: f.first_seen_ms,
                    last_seen_ms: f.last_seen_ms,
                    messages: f.messages.clone(),
                }
            })
            .collect();
        connections.sort_by(|a, b| {
            b.rate_bps
                .cmp(&a.rate_bps)
                .then((b.bytes_in + b.bytes_out).cmp(&(a.bytes_in + a.bytes_out)))
        });
        connections.truncate(MAX_CONNECTIONS_OUT);
        let total_rate: u64 = self.rate_in_bps + self.rate_out_bps;

        let top_hosts = rank_rows(
            connections
                .iter()
                .map(|c| (c.remote_ip.clone(), c.rate_bps, c.bytes_in + c.bytes_out, c.packets)),
            total_rate,
        );
        let top_services = rank_rows(
            connections
                .iter()
                .filter(|c| c.service != "-")
                .map(|c| (c.service.clone(), c.rate_bps, c.bytes_in + c.bytes_out, c.packets)),
            total_rate,
        );
        let top_programs = rank_rows(
            connections
                .iter()
                .filter(|c| c.program != "-")
                .map(|c| (c.program.clone(), c.rate_bps, c.bytes_in + c.bytes_out, c.packets)),
            total_rate,
        );

        TrafficSnapshot {
            running: self.running,
            paused: self.paused,
            error: self.error.clone(),
            device: self.meta.device.clone(),
            adapter_name: self.meta.adapter_name.clone(),
            adapter_desc: self.meta.adapter_desc.clone(),
            local_addresses: self.meta.local_ips.clone(),
            link_type: self.meta.link_type.clone(),
            bpf: self.meta.bpf.clone(),
            pcap_path: self.meta.pcap_path.clone(),
            started_at_ms: self.meta.started_at_ms,
            elapsed_ms,
            total_bytes: self.total_bytes,
            inbound_bytes: self.inbound_bytes,
            outbound_bytes: self.outbound_bytes,
            total_packets: self.total_packets,
            inbound_packets: self.inbound_packets,
            outbound_packets: self.outbound_packets,
            dropped_packets: self.dropped_packets,
            current_in_bps: self.rate_in_bps,
            current_out_bps: self.rate_out_bps,
            history: self.history.iter().cloned().collect(),
            connections,
            top_hosts,
            top_services,
            top_programs,
            program_supported: true,
        }
    }
}

fn rank_rows<I: Iterator<Item = (String, u64, u64, u64)>>(items: I, total_rate: u64) -> Vec<RankRow> {
    let mut map: HashMap<String, (u64, u64, u64, u32)> = HashMap::new();
    for (name, rate, bytes, packets) in items {
        let e = map.entry(name).or_insert((0, 0, 0, 0));
        e.0 = e.0.saturating_add(rate);
        e.1 = e.1.saturating_add(bytes);
        e.2 = e.2.saturating_add(packets);
        e.3 = e.3.saturating_add(1);
    }
    let mut rows: Vec<RankRow> = map
        .into_iter()
        .map(|(name, (rate, bytes, packets, connections))| RankRow {
            name,
            rate_bps: rate,
            total_bytes: bytes,
            packets,
            connections,
            share: if total_rate == 0 {
                0.0
            } else {
                (rate as f64) * 100.0 / (total_rate as f64)
            },
        })
        .collect();
    rows.sort_by(|a, b| {
        b.rate_bps
            .cmp(&a.rate_bps)
            .then(b.total_bytes.cmp(&a.total_bytes))
    });
    rows.truncate(TOP_N);
    rows
}

fn build_port_map(rows: &[PortEntry]) -> HashMap<String, PortOwner> {
    let mut map = HashMap::new();
    // First pass: exact local+remote matches win for active connections.
    for row in rows {
        if row.local_port == 0 || row.remote_addr.is_empty() || row.remote_port == 0 {
            continue;
        }
        map.insert(
            format!(
                "{}:{}:{}:{}",
                row.protocol.to_uppercase(),
                row.local_port,
                norm_ip(&row.remote_addr),
                row.remote_port
            ),
            PortOwner {
                process: row.process.clone(),
                pid: row.pid,
            },
        );
    }
    // Second pass: port-only fallback comes from listeners / listener-like rows.
    for row in rows {
        if row.local_port == 0 || (!row.remote_addr.is_empty() && row.remote_port != 0) {
            continue;
        }
        map.entry(format!("{}:{}", row.protocol.to_uppercase(), row.local_port))
            .or_insert(PortOwner {
                process: row.process.clone(),
                pid: row.pid,
            });
    }
    map
}

// ---------------------------------------------------------------------------
// Session manager + Tauri commands
// ---------------------------------------------------------------------------

struct ActiveSession {
    stop: Arc<AtomicBool>,
    paused: Arc<AtomicBool>,
    join: Option<JoinHandle<()>>,
    data: Arc<Mutex<CaptureData>>,
}

struct TrafficManager {
    active: Mutex<Option<ActiveSession>>,
    last: Mutex<Option<TrafficSnapshot>>,
}

fn manager() -> &'static TrafficManager {
    static M: OnceLock<TrafficManager> = OnceLock::new();
    M.get_or_init(|| TrafficManager {
        active: Mutex::new(None),
        last: Mutex::new(None),
    })
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn npcap_error(w: &Wpcap, pcap: *mut c_void) -> String {
    let s = unsafe { cstr_opt((w.geterr)(pcap)) };
    if s.is_empty() {
        "未知错误".to_string()
    } else {
        s
    }
}

fn guid_from_device(device: &str) -> String {
    if let Some(pos) = device.rfind("NPF_") {
        let tail = &device[pos + 4..];
        if tail.starts_with('{') && tail.ends_with('}') {
            return tail.to_ascii_uppercase();
        }
    }
    String::new()
}

fn enumerate_adapters(w: &Wpcap) -> Result<Vec<TrafficAdapter>, String> {
    let mut alldevs: *mut PcapIf = std::ptr::null_mut();
    let mut errbuf = [0 as c_char; 256];
    let rc = unsafe { (w.findalldevs)(&mut alldevs, errbuf.as_mut_ptr()) };
    if rc != 0 {
        let msg = errbuf_string(&errbuf);
        return Err(if msg.is_empty() {
            "pcap_findalldevs 失败".to_string()
        } else {
            msg
        });
    }
    let system = network_adapters::query().unwrap_or_default();
    let mut by_guid: HashMap<String, network_adapters::AdapterInfo> = HashMap::new();
    for a in system {
        by_guid.insert(a.guid.to_ascii_uppercase(), a);
    }
    let mut out = Vec::new();
    let mut cur = alldevs;
    while !cur.is_null() {
        let dev = unsafe { &*cur };
        let device = unsafe { cstr_opt(dev.name) };
        let pcap_desc = unsafe { cstr_opt(dev.description) };
        let is_loopback = device.to_ascii_lowercase().contains("loopback");
        if !device.is_empty() {
            if is_loopback {
                out.push(TrafficAdapter {
                    device,
                    guid: String::new(),
                    name: "回环".to_string(),
                    description: if pcap_desc.is_empty() {
                        "Npcap Loopback".to_string()
                    } else {
                        pcap_desc
                    },
                    mac: String::new(),
                    addresses: vec!["127.0.0.1".to_string(), "::1".to_string()],
                    is_loopback: true,
                    is_up: true,
                });
            } else {
                let guid = guid_from_device(&device);
                let matched = by_guid.get(&guid);
                let name = matched
                    .map(|a| a.name.clone())
                    .unwrap_or_else(|| pcap_desc.clone());
                let description = matched
                    .map(|a| a.description.clone())
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| pcap_desc.clone());
                out.push(TrafficAdapter {
                    device,
                    guid,
                    name: if name.is_empty() {
                        "未命名网卡".to_string()
                    } else {
                        name
                    },
                    description,
                    mac: matched.map(|a| a.mac.clone()).unwrap_or_default(),
                    addresses: matched.map(|a| a.addresses.clone()).unwrap_or_default(),
                    is_loopback: false,
                    is_up: matched.map(|a| a.status == "up").unwrap_or(false),
                });
            }
        }
        cur = dev.next;
    }
    if !alldevs.is_null() {
        unsafe { (w.freealldevs)(alldevs) };
    }
    // Connected adapters first, loopback last; keep discovery order inside groups.
    out.sort_by_key(|a| (!a.is_up, a.is_loopback));
    Ok(out)
}

fn load_status() -> TrafficStatus {
    match load_npcap() {
        Ok((w, path)) => {
            let version = unsafe { cstr_opt((w.lib_version)()) };
            match enumerate_adapters(&w) {
                Ok(adapters) => TrafficStatus {
                    npcap_ready: true,
                    version,
                    dll_path: path,
                    error: String::new(),
                    adapters,
                },
                Err(e) => TrafficStatus {
                    npcap_ready: true,
                    version,
                    dll_path: path,
                    error: e,
                    adapters: Vec::new(),
                },
            }
        }
        Err(e) => TrafficStatus {
            npcap_ready: false,
            version: String::new(),
            dll_path: String::new(),
            error: e,
            adapters: Vec::new(),
        },
    }
}

#[tauri::command]
pub fn traffic_status() -> Result<TrafficStatus, String> {
    Ok(load_status())
}

/// `pcap_dir` + `pcap_file` are optional; both must be present to dump.
#[tauri::command]
pub fn traffic_start(
    device: String,
    bpf: Option<String>,
    pcap_dir: Option<String>,
    pcap_file: Option<String>,
) -> Result<TrafficSnapshot, String> {
    let mgr = manager();
    if lock(&mgr.active).is_some() {
        return Err("已有抓包会话在运行，请先停止".to_string());
    }
    let (w, _path) = load_npcap().map_err(|e| format!("抓包驱动未就绪：{e}"))?;
    let w = Arc::new(w);
    let adapters = enumerate_adapters(&w)?;
    let adapter = adapters
        .into_iter()
        .find(|a| a.device == device)
        .ok_or_else(|| "选择的网卡不存在或已被移除".to_string())?;

    let c_device = CString::new(device.as_str()).map_err(|_| "网卡名称非法".to_string())?;
    let mut errbuf = [0 as c_char; 256];
    let pcap = unsafe { (w.open_live)(c_device.as_ptr(), 65535, 0, 100, errbuf.as_mut_ptr()) };
    if pcap.is_null() {
        let msg = errbuf_string(&errbuf);
        return Err(format!("打开网卡失败：{msg}"));
    }
    let datalink = unsafe { (w.datalink)(pcap) };

    let bpf_text = bpf.unwrap_or_default().trim().to_string();
    if !bpf_text.is_empty() {
        let c_bpf = CString::new(bpf_text.as_str()).map_err(|_| "BPF 表达式含非法字符".to_string())?;
        let mut prog = BpfProgram {
            bf_len: 0,
            bf_insns: std::ptr::null_mut(),
        };
        let compiled = unsafe { (w.compile)(pcap, &mut prog, c_bpf.as_ptr(), 1, 0xffffffff) };
        if compiled != 0 {
            let msg = npcap_error(&w, pcap);
            unsafe { (w.close)(pcap) };
            return Err(format!("BPF 表达式无效：{msg}"));
        }
        let applied = unsafe { (w.setfilter)(pcap, &mut prog) };
        unsafe { (w.freecode)(&mut prog) };
        if applied != 0 {
            let msg = npcap_error(&w, pcap);
            unsafe { (w.close)(pcap) };
            return Err(format!("应用 BPF 过滤失败：{msg}"));
        }
    }

    let mut dump_ptr: Option<SendPtr> = None;
    let mut pcap_path = String::new();
    match (pcap_dir.as_deref().map(str::trim), pcap_file.as_deref().map(str::trim)) {
        (Some(dir), Some(file)) if !dir.is_empty() && !file.is_empty() => {
            if file.contains('/') || file.contains('\\') || file.contains("..") {
                unsafe { (w.close)(pcap) };
                return Err("PCAP 文件名不能包含路径分隔符".to_string());
            }
            std::fs::create_dir_all(dir).map_err(|e| {
                unsafe { (w.close)(pcap) };
                format!("无法创建导出目录：{e}")
            })?;
            let full = Path::new(dir).join(file);
            let display = full.to_string_lossy().into_owned();
            let c_path = CString::new(display.as_str()).map_err(|_| "导出路径非法".to_string())?;
            let d = unsafe { (w.dump_open)(pcap, c_path.as_ptr()) };
            if d.is_null() {
                let msg = npcap_error(&w, pcap);
                unsafe { (w.close)(pcap) };
                return Err(format!("导出 PCAP 失败：{msg}"));
            }
            dump_ptr = Some(SendPtr(d));
            pcap_path = display;
        }
        (Some(""), Some(_)) | (Some(_), Some("")) => {
            // One half filled is ignored; the UI treats both as required.
        }
        _ => {}
    }

    let meta = Meta {
        device: adapter.device.clone(),
        adapter_name: adapter.name.clone(),
        adapter_desc: adapter.description.clone(),
        local_ips: adapter.addresses.iter().map(|a| norm_ip(a)).collect(),
        link_type: link_type_name(datalink),
        bpf: bpf_text,
        pcap_path,
        started_at_ms: now_ms(),
        started: Instant::now(),
        is_loopback: adapter.is_loopback,
    };
    let mut data = CaptureData::new(meta);
    if let Ok(rows) = port_usage::query() {
        data.merge_port_map(build_port_map(&rows));
    }
    let data = Arc::new(Mutex::new(data));
    let stop = Arc::new(AtomicBool::new(false));
    let paused = Arc::new(AtomicBool::new(false));

    let th_w = Arc::clone(&w);
    let th_data = Arc::clone(&data);
    let th_stop = Arc::clone(&stop);
    let th_paused = Arc::clone(&paused);
    let pcap_raw = pcap;
    let pcap_send = SendPtr(pcap);
    let join = thread::Builder::new()
        .name("dockio-traffic".to_string())
        .spawn(move || capture_loop(th_w, pcap_send, dump_ptr, datalink, th_data, th_stop, th_paused))
        .map_err(|e| {
            unsafe { (w.close)(pcap_raw) };
            format!("启动抓包线程失败：{e}")
        })?;

    let snap = lock(&data).snapshot();
    let mut active = lock(&mgr.active);
    *active = Some(ActiveSession {
        stop,
        paused,
        join: Some(join),
        data,
    });
    *lock(&mgr.last) = None;
    Ok(snap)
}

fn capture_loop(
    w: Arc<Wpcap>,
    pcap: SendPtr,
    dumper: Option<SendPtr>,
    datalink: i32,
    data: Arc<Mutex<CaptureData>>,
    stop: Arc<AtomicBool>,
    paused: Arc<AtomicBool>,
) {
    loop {
        if stop.load(Ordering::SeqCst) {
            break;
        }
        if paused.load(Ordering::SeqCst) {
            thread::sleep(Duration::from_millis(40));
            lock(&data).last_tick = Instant::now();
            continue;
        }
        let mut hdr: *mut PcapPkthdr = std::ptr::null_mut();
        let mut pkt: *const u8 = std::ptr::null();
        let rc = unsafe { (w.next_ex)(pcap.0, &mut hdr, &mut pkt) };
        if rc == 1 && !hdr.is_null() && !pkt.is_null() {
            let h = unsafe { &*hdr };
            if let Some(d) = &dumper {
                unsafe { (w.dump)(d.0 as *mut u8, hdr, pkt) };
            }
            let len = (h.caplen as usize).min(65535);
            let slice = unsafe { std::slice::from_raw_parts(pkt, len) };
            let now = Instant::now();
            let mut guard = lock(&data);
            let new_flow = guard.ingest(slice, h.len, now_ms(), datalink);
            let urgent_refresh = new_flow
                && (guard.total_packets <= 4
                    || now.duration_since(guard.last_port_refresh) >= Duration::from_millis(200));
            if urgent_refresh
                || now.duration_since(guard.last_port_refresh) >= Duration::from_millis(1500)
            {
                if let Ok(rows) = port_usage::query() {
                    guard.merge_port_map(build_port_map(&rows));
                    guard.last_port_refresh = now;
                }
            }
            if now.duration_since(guard.last_tick) >= Duration::from_millis(1000) {
                guard.tick(now);
                let mut stat = PcapStat::default();
                if unsafe { (w.stats)(pcap.0, &mut stat) } == 0 {
                    guard.dropped_packets = stat.ps_drop as u64;
                }
            }
        } else if rc == 0 {
            let now = Instant::now();
            let mut guard = lock(&data);
            if now.duration_since(guard.last_tick) >= Duration::from_millis(1000) {
                guard.tick(now);
                let mut stat = PcapStat::default();
                if unsafe { (w.stats)(pcap.0, &mut stat) } == 0 {
                    guard.dropped_packets = stat.ps_drop as u64;
                }
            }
        } else if rc == -1 {
            let msg = npcap_error(&w, pcap.0);
            let mut guard = lock(&data);
            guard.error = format!("抓包读取失败：{msg}");
            guard.running = false;
            break;
        } else {
            break;
        }
    }
    if let Some(d) = dumper {
        unsafe { (w.dump_close)(d.0) };
    }
    unsafe { (w.close)(pcap.0) };
    lock(&data).running = false;
}

#[tauri::command]
pub fn traffic_pause(paused: bool) -> Result<TrafficSnapshot, String> {
    let mgr = manager();
    let active = lock(&mgr.active);
    let Some(session) = active.as_ref() else {
        return Err("当前没有正在运行的抓包会话".to_string());
    };
    session.paused.store(paused, Ordering::SeqCst);
    let mut snap = lock(&session.data).snapshot();
    snap.paused = paused;
    Ok(snap)
}

#[tauri::command]
pub fn traffic_stop() -> Result<TrafficSnapshot, String> {
    let mgr = manager();
    let session = lock(&mgr.active).take();
    if let Some(mut s) = session {
        s.stop.store(true, Ordering::SeqCst);
        if let Some(j) = s.join.take() {
            let _ = j.join();
        }
        let snap = lock(&s.data).snapshot();
        *lock(&mgr.last) = Some(snap.clone());
        Ok(snap)
    } else {
        Ok(lock(&mgr.last).clone().unwrap_or_default())
    }
}

#[tauri::command]
pub fn traffic_snapshot() -> Result<TrafficSnapshot, String> {
    let mgr = manager();
    let active = lock(&mgr.active);
    if let Some(s) = active.as_ref() {
        return Ok(lock(&s.data).snapshot());
    }
    Ok(lock(&mgr.last).clone().unwrap_or_default())
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn eth_ipv4_tcp(src: [u8; 4], dst: [u8; 4], sp: u16, dp: u16, flags: u8, payload: usize) -> Vec<u8> {
        let mut p = vec![0u8; 14 + 20 + 20 + payload];
        p[12] = 0x08;
        p[13] = 0x00;
        let ip = 14;
        p[ip] = 0x45;
        p[ip + 9] = 6;
        p[ip + 12..ip + 16].copy_from_slice(&src);
        p[ip + 16..ip + 20].copy_from_slice(&dst);
        let tcp = ip + 20;
        p[tcp..tcp + 2].copy_from_slice(&sp.to_be_bytes());
        p[tcp + 2..tcp + 4].copy_from_slice(&dp.to_be_bytes());
        p[tcp + 12] = 0x50;
        p[tcp + 13] = flags;
        p
    }

    fn meta(local: &str, loopback: bool) -> Meta {
        Meta {
            device: "test".to_string(),
            adapter_name: "test".to_string(),
            adapter_desc: "test".to_string(),
            local_ips: vec![local.to_string()],
            link_type: "Ethernet".to_string(),
            bpf: String::new(),
            pcap_path: String::new(),
            started_at_ms: 1,
            started: Instant::now(),
            is_loopback: loopback,
        }
    }

    #[test]
    fn parses_ipv4_tcp_and_udp() {
        let tcp = eth_ipv4_tcp([192, 168, 1, 2], [142, 250, 72, 14], 52344, 443, 0x02, 0);
        let p = parse_dlt(&tcp, 1).expect("tcp parse");
        assert_eq!(p.proto, "TCP");
        assert_eq!((p.src_port, p.dst_port), (52344, 443));
        assert_eq!(p.tcp_flags, 0x02);
        assert_eq!(p.dst_ip, "142.250.72.14");

        let mut udp = eth_ipv4_tcp([192, 168, 1, 2], [223, 5, 5, 5], 51914, 53, 0, 0);
        udp[14 + 9] = 17;
        let u = parse_dlt(&udp, 1).expect("udp parse");
        assert_eq!(u.proto, "UDP");
        assert_eq!((u.src_port, u.dst_port), (51914, 53));
    }

    #[test]
    fn parses_icmp_without_ports_and_ignores_short_packets() {
        let mut icmp = eth_ipv4_tcp([192, 168, 1, 2], [1, 1, 1, 1], 0, 0, 0, 0);
        icmp[14 + 9] = 1;
        let p = parse_dlt(&icmp, 1).expect("icmp parse");
        assert_eq!(p.proto, "ICMP");
        assert_eq!((p.src_port, p.dst_port), (0, 0));
        assert!(parse_dlt(&icmp[..10], 1).is_none());
    }

    #[test]
    fn service_names_cover_baseline_ports() {
        assert_eq!(service_for("TCP", 443), "HTTPS");
        assert_eq!(service_for("UDP", 443), "QUIC");
        assert_eq!(service_for("UDP", 53), "DNS");
        assert_eq!(service_for("TCP", 22), "SSH");
        assert_eq!(service_for("ICMP", 0), "");
        assert_eq!(service_for("TCP", 65000), "");
    }

    #[test]
    fn aggregates_both_directions_into_one_flow() {
        let mut d = CaptureData::new(meta("192.168.1.2", false));
        let syn = eth_ipv4_tcp([192, 168, 1, 2], [142, 250, 72, 14], 52344, 443, 0x02, 0);
        let synack = eth_ipv4_tcp([142, 250, 72, 14], [192, 168, 1, 2], 443, 52344, 0x12, 0);
        d.ingest(&syn, syn.len() as u32, 10, 1);
        d.ingest(&synack, synack.len() as u32, 20, 1);
        assert_eq!(d.flows.len(), 1);
        let f = d.flows.values().next().unwrap();
        assert_eq!(f.local_port, 52344);
        assert_eq!(f.remote_port, 443);
        assert_eq!(f.service, "HTTPS");
        assert_eq!(f.bytes_out, syn.len() as u64);
        assert_eq!(f.bytes_in, synack.len() as u64);
        assert_eq!(f.messages, vec!["TCP SYN", "TCP SYN-ACK"]);
        assert_eq!(d.outbound_packets, 1);
        assert_eq!(d.inbound_packets, 1);
    }

    #[test]
    fn resolves_program_through_port_owner_map() {
        let mut d = CaptureData::new(meta("192.168.1.2", false));
        d.merge_port_map(HashMap::from([(
            "TCP:52344".to_string(),
            PortOwner { process: "chrome.exe".to_string(), pid: 4242 },
        )]));
        let pkt = eth_ipv4_tcp([192, 168, 1, 2], [142, 250, 72, 14], 52344, 443, 0x10, 8);
        d.ingest(&pkt, pkt.len() as u32, 10, 1);
        let snap = d.snapshot();
        assert_eq!(snap.connections.len(), 1);
        assert_eq!(snap.connections[0].program, "chrome.exe");
        assert_eq!(snap.connections[0].pid, 4242);
        assert_eq!(snap.top_programs[0].name, "chrome.exe");
        assert_eq!(snap.top_services[0].name, "HTTPS");
    }

    #[test]
    fn unknown_portless_packet_is_dash_not_question() {
        let mut d = CaptureData::new(meta("192.168.1.2", false));
        let mut icmp = eth_ipv4_tcp([192, 168, 1, 2], [1, 1, 1, 1], 0, 0, 0, 0);
        icmp[14 + 9] = 1;
        d.ingest(&icmp, icmp.len() as u32, 10, 1);
        let snap = d.snapshot();
        assert_eq!(snap.connections[0].program, "-");
        assert_eq!(snap.connections[0].service, "-");
    }

    #[test]
    fn tick_emits_history_and_resets_second_counters() {
        let mut d = CaptureData::new(meta("192.168.1.2", false));
        let pkt = eth_ipv4_tcp([192, 168, 1, 2], [142, 250, 72, 14], 52344, 443, 0x10, 100);
        d.ingest(&pkt, pkt.len() as u32, 10, 1);
        d.tick(Instant::now() + Duration::from_secs(1));
        assert_eq!(d.history.len(), 1);
        assert!(d.rate_out_bps > 0);
        assert_eq!(d.sec_out, 0);
        assert_eq!(d.rate_in_bps, 0);
    }

    #[test]
    fn port_map_prefers_exact_remote_match_then_local_port() {
        let rows = vec![
            PortEntry {
                protocol: "TCP".into(), family: "IPv4".into(), local_addr: "192.168.1.2".into(),
                local_port: 52344, remote_addr: "142.250.72.14".into(), remote_port: 443,
                state: "established".into(), pid: 11, process: "chrome.exe".into(),
                terminable: true, risky: false, risky_kind: String::new(), owner_gone: false,
                gone_for_ms: 0, gone_owner_name: String::new(),
            },
            PortEntry {
                protocol: "TCP".into(), family: "IPv4".into(), local_addr: "0.0.0.0".into(),
                local_port: 52344, remote_addr: String::new(), remote_port: 0,
                state: "listen".into(), pid: 99, process: "other.exe".into(),
                terminable: true, risky: false, risky_kind: String::new(), owner_gone: false,
                gone_for_ms: 0, gone_owner_name: String::new(),
            },
        ];
        let map = build_port_map(&rows);
        assert_eq!(map.get("TCP:52344:142.250.72.14:443").unwrap().process, "chrome.exe");
        assert_eq!(map.get("TCP:52344").unwrap().process, "other.exe");
    }

    #[test]
    fn status_reports_npcap_state_without_panicking() {
        let s = load_status();
        if s.npcap_ready {
            assert!(!s.version.is_empty(), "ready Npcap must report a version");
            assert!(!s.adapters.is_empty(), "ready Npcap must list at least loopback");
            assert!(s.adapters.iter().any(|a| a.is_loopback), "loopback device should be present");
        } else {
            assert!(!s.error.is_empty());
        }
    }

    /// Live smoke test: needs a real Npcap install. Run explicitly with
    /// `cargo test modules::traffic::tests::live_capture_smoke -- --ignored --nocapture`.
    #[test]
    #[ignore = "needs Npcap + live loopback"]
    fn live_capture_smoke() {
        let status = load_status();
        assert!(status.npcap_ready, "Npcap must be ready: {}", status.error);
        println!("npcap version: {}", status.version);
        for a in &status.adapters {
            println!(
                "adapter: name={:?} desc={:?} loopback={} up={} addrs={:?} device={}",
                a.name, a.description, a.is_loopback, a.is_up, a.addresses, a.device
            );
        }
        let loop_dev = status
            .adapters
            .iter()
            .find(|a| a.is_loopback)
            .expect("loopback adapter")
            .device
            .clone();
        let tmp_dir = r"E:\cargo-target\dockio\tmp\traffic-ck5";
        let pcap_name = "live-smoke.pcap";
        let listener = std::net::TcpListener::bind("127.0.0.1:45871").expect("bind");
        let probe = port_usage::query();
        match &probe {
            Ok(rows) => {
                let hits: Vec<_> = rows.iter().filter(|r| r.local_port == 45871 || r.remote_port == 45871).collect();
                println!(
                    "port_usage rows={} hits={:?}",
                    rows.len(),
                    hits.iter().map(|r| (&r.protocol, r.local_port, r.remote_port, r.state.as_str(), r.pid, r.process.as_str())).collect::<Vec<_>>()
                );
            }
            Err(e) => println!("port_usage error: {e}"),
        }
        if let Ok(rows) = &probe {
            let m = build_port_map(rows);
            println!("port_map TCP:45871 = {:?}", m.get("TCP:45871").map(|o| (&o.process, o.pid)));
        }
        let snap0 = traffic_start(
            loop_dev.clone(),
            Some("tcp port 45871".to_string()),
            Some(tmp_dir.to_string()),
            Some(pcap_name.to_string()),
        )
        .expect("start capture");
        assert!(snap0.running);
        assert_eq!(snap0.bpf, "tcp port 45871");
        assert!(!snap0.link_type.is_empty());
        assert!(snap0.pcap_path.ends_with(pcap_name));

        // Generate a deterministic loopback TCP exchange on the filtered port.
        let handle = thread::spawn(move || {
            if let Ok((mut s, _)) = listener.accept() {
                use std::io::{Read, Write};
                let mut buf = [0u8; 16];
                let _ = s.read(&mut buf);
                let _ = s.write_all(b"pong-from-live-smoke");
            }
        });
        let mut client = std::net::TcpStream::connect("127.0.0.1:45871").expect("connect");
        use std::io::{Read, Write};
        let _ = client.write_all(b"ping-from-live-smoke");
        let mut reply = [0u8; 32];
        let _ = client.read(&mut reply);
        let _ = handle.join();
        drop(client);

        thread::sleep(Duration::from_millis(1300));
        let snap = traffic_snapshot().expect("snapshot");
        println!(
            "snapshot: packets={} in={} out={} rate_in={} rate_out={} history={} flows={} pcap={}",
            snap.total_packets,
            snap.inbound_packets,
            snap.outbound_packets,
            snap.current_in_bps,
            snap.current_out_bps,
            snap.history.len(),
            snap.connections.len(),
            snap.pcap_path
        );
        for h in &snap.history {
            println!("rate point: t_ms={} in={} out={}", h.t_ms, h.in_bps, h.out_bps);
        }
        for c in snap.connections.iter().take(5) {
            println!(
                "conn: {} {}:{} -> {}:{} service={} program={} pid={} b={}/{} pkts={} rate={} msgs={:?}",
                c.protocol,
                c.local_ip,
                c.local_port,
                c.remote_ip,
                c.remote_port,
                c.service,
                c.program,
                c.pid,
                c.bytes_in,
                c.bytes_out,
                c.packets,
                c.rate_bps,
                c.messages
            );
        }
        assert!(snap.total_packets >= 2, "expected captured packets on loopback");
        assert!(snap.total_bytes > 0);
        assert!(!snap.history.is_empty(), "expected rate history");
        assert!(
            snap.history.iter().any(|h| h.in_bps > 0 || h.out_bps > 0),
            "expected at least one non-zero rate sample"
        );
        assert!(!snap.connections.is_empty(), "expected at least one connection");
        assert_eq!(snap.connections.len(), 1, "loopback pair should fold into one flow");
        assert!(snap
            .connections
            .iter()
            .any(|c| c.local_port == 45871 && c.remote_port != 0));
        assert!(snap.connections[0].bytes_in > 0 && snap.connections[0].bytes_out > 0);
        assert!(snap.inbound_packets > 0 && snap.outbound_packets > 0);
        assert!(snap.program_supported);
        assert!(
            snap.connections[0].program.to_ascii_lowercase().starts_with("dockio"),
            "loopback listener should resolve to this test binary, got {:?}",
            snap.connections[0].program
        );
        assert!(snap.connections[0].pid > 0, "resolved process should carry a pid");

        let paused = traffic_pause(true).expect("pause");
        assert!(paused.paused);
        let resumed = traffic_pause(false).expect("resume");
        assert!(!resumed.paused);

        let stopped = traffic_stop().expect("stop");
        assert!(!stopped.running);
        assert_eq!(stopped.total_packets, snap.total_packets);
        let retained = traffic_snapshot().expect("retained snapshot");
        assert!(!retained.running);

        let pcap = std::fs::read(Path::new(tmp_dir).join(pcap_name)).expect("pcap written");
        println!("pcap bytes: {}", pcap.len());
        assert!(pcap.len() > 24, "pcap should contain global header + packets");
        assert_eq!(pcap.len() as u64 >= 24, true);
        // Global magic: little-endian 0xd4c3b2a1 (or nano 0x4d3cb2a1).
        let magic = u32::from_le_bytes([pcap[0], pcap[1], pcap[2], pcap[3]]);
        assert!(magic == 0xa1b2c3d4 || magic == 0xa1b23c4d, "pcap magic {magic:#x}");

        // Leave the pcap for an external independent check; it is removed by
        // the PowerShell cleanup step after verification, never by the app.
        println!("live capture smoke ok, pcap kept at {}\\{}", tmp_dir, pcap_name);
    }

    /// Live smoke on a physical adapter: ping the adapter's IPv4 gateway and
    /// require captured packets + a parsed connection flow.
    #[test]
    #[ignore = "needs Npcap + live network"]
    fn live_physical_capture_smoke() {
        let status = load_status();
        assert!(status.npcap_ready, "Npcap must be ready: {}", status.error);
        let sys = network_adapters::query().unwrap_or_default();
        let mut candidates = Vec::new();
        for a in &status.adapters {
            if a.is_loopback || !a.is_up || a.guid.is_empty() {
                continue;
            }
            let Some(sa) = sys.iter().find(|s| s.guid.eq_ignore_ascii_case(&a.guid)) else {
                continue;
            };
            let Some(gw) = sa.gateways.iter().find(|g| g.parse::<std::net::Ipv4Addr>().is_ok()) else {
                continue;
            };
            candidates.push((a.clone(), gw.clone()));
        }
        println!(
            "physical candidates: {:?}",
            candidates.iter().map(|(a, g)| (a.name.clone(), g.clone())).collect::<Vec<_>>()
        );
        let mut tried = Vec::new();
        for (adapter, gw) in &candidates {
            if traffic_snapshot().map(|s| s.running).unwrap_or(false) {
                let _ = traffic_stop();
            }
            if let Err(e) = traffic_start(adapter.device.clone(), None, None, None) {
                tried.push(format!("{}: start failed: {e}", adapter.name));
                continue;
            }
            thread::sleep(Duration::from_millis(150));
            let _ = std::process::Command::new("ping")
                .args(["-n", "4", "-w", "500", gw])
                .output();
            thread::sleep(Duration::from_millis(1100));
            let snap = traffic_snapshot().unwrap_or_default();
            let stopped = traffic_stop().unwrap_or_default();
            println!(
                "adapter {} gw {}: packets={} bytes={} flows={} history={} program_supported={}",
                adapter.name,
                gw,
                stopped.total_packets,
                stopped.total_bytes,
                stopped.connections.len(),
                stopped.history.len(),
                stopped.program_supported
            );
            for c in stopped.connections.iter().take(3) {
                println!(
                    "  flow: {} {}:{} -> {}:{} program={} pid={}",
                    c.protocol, c.local_ip, c.local_port, c.remote_ip, c.remote_port, c.program, c.pid
                );
            }
            if snap.total_packets > 0 {
                assert!(stopped.total_bytes > 0);
                assert!(!stopped.connections.is_empty(), "captured traffic should form flows");
                return;
            }
            tried.push(format!("{}: 0 packets", adapter.name));
        }
        panic!("no physical adapter captured traffic: {tried:?}");
    }
}
