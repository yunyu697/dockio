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

use std::collections::{HashMap, HashSet, VecDeque};
use std::ffi::{c_char, c_int, c_uint, c_void, CStr, CString};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use libloading::Library;
use serde::Serialize;
use tauri::AppHandle;
use tauri_plugin_notification::NotificationExt;
use windows::core::PWSTR;
use windows::Win32::Foundation::CloseHandle;
use windows::Win32::NetworkManagement::IpHelper::{
    IcmpCloseHandle, IcmpCreateFile, IcmpSendEcho, ICMP_ECHO_REPLY, IP_SUCCESS,
};
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};

use crate::modules::network_adapters;
use crate::modules::port_usage::{self, PortEntry};

use geo::{GeoDbStatus, GeoInfo, GeoStore};
use notify::{DistributionRow, NotifyEvent, NotifyFlow, NotifyInput, NotifyState};
use settings::{Favorites, GeneralSettings, NotifySettings, TrafficSettingsFile};

mod geo;
mod notify;
mod settings;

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
type FnOpenOffline =
    unsafe extern "system" fn(*const c_char, *mut c_char) -> *mut c_void;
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
    open_offline: FnOpenOffline,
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
                    open_offline: sym(&lib, b"pcap_open_offline\0")?,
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
    /// Per-second packet rates recorded alongside the bit rates so the
    /// overview can plot the packets representation without guessing.
    #[serde(default)]
    pub in_pps: u64,
    #[serde(default)]
    pub out_pps: u64,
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
    pub rate_pps: u64,
    pub avg_bps: u64,
    pub first_seen_ms: u64,
    pub last_seen_ms: u64,
    pub messages: Vec<String>,
    pub country_code: String,
    pub country_name: String,
    pub asn: u32,
    pub asn_org: String,
    pub blacklisted: bool,
}

/// Single-connection payload for the detail screen: the row plus its
/// 60-second per-connection trend and peak values.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionDetail {
    #[serde(flatten)]
    pub connection: ConnectionRow,
    pub history: Vec<RatePoint>,
    pub peak_in_bps: u64,
    pub peak_out_bps: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PingResult {
    pub host: String,
    pub ip: String,
    pub rtt_ms: u32,
    pub timeout_ms: u32,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReportResult {
    pub path: String,
    pub format: String,
    pub bytes: u64,
    pub rows: usize,
}

/// Settings modal payload: persisted paths, notification rules, favorites and
/// live status (and parse errors) of the local files.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TrafficSettingsView {
    pub country_mmdb: String,
    pub asn_mmdb: String,
    pub blacklist_path: String,
    pub notify: NotifySettings,
    pub favorites: Favorites,
    /// True while a capture / offline analysis is in progress: general
    /// settings cannot be edited until it stops.
    pub read_only: bool,
    pub country_status: GeoDbStatus,
    pub asn_status: GeoDbStatus,
    pub blacklist_status: GeoDbStatus,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RankSort {
    Rate,
    PacketRate,
    Total,
    Packets,
}

impl RankSort {
    fn parse(raw: Option<&str>) -> Self {
        match raw.unwrap_or("rate").trim().to_ascii_lowercase().as_str() {
            "packetrate" | "packet_rate" | "pps" => RankSort::PacketRate,
            "total" | "bytes" | "totalbytes" => RankSort::Total,
            "packets" | "packet" => RankSort::Packets,
            _ => RankSort::Rate,
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            RankSort::Rate => "rate",
            RankSort::PacketRate => "packetRate",
            RankSort::Total => "total",
            RankSort::Packets => "packets",
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RankRow {
    pub name: String,
    pub rate_bps: u64,
    pub rate_pps: u64,
    pub total_bytes: u64,
    pub packets: u64,
    pub connections: u32,
    pub rate_share: f64,
    pub packet_rate_share: f64,
    pub byte_share: f64,
    pub packet_share: f64,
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
    pub rank_by: String,
    pub program_supported: bool,
    /// "device" for live capture, "file" for offline PCAP analysis.
    pub source: String,
    pub file_path: String,
    pub file_size: u64,
}

// ---------------------------------------------------------------------------
// Packet parsing
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
struct ParsedPacket<'a> {
    src_ip: String,
    dst_ip: String,
    src_port: u16,
    dst_port: u16,
    proto: &'static str,
    tcp_flags: u8,
    payload: &'a [u8],
}

fn be16(b: &[u8], off: usize) -> Option<u16> {
    Some(u16::from_be_bytes([*b.get(off)?, *b.get(off + 1)?]))
}

fn ipv4<'a>(data: &'a [u8], off: usize) -> Option<ParsedPacket<'a>> {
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

fn ipv6<'a>(data: &'a [u8], off: usize) -> Option<ParsedPacket<'a>> {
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

fn l4<'a>(seg: &'a [u8], proto_num: u8, src_ip: String, dst_ip: String) -> Option<ParsedPacket<'a>> {
    match proto_num {
        6 => {
            let sp = be16(seg, 0)?;
            let dp = be16(seg, 2)?;
            let flags = *seg.get(13)?;
            let hdr_len = ((*seg.get(12)? >> 4) as usize) * 4;
            let payload = if hdr_len >= 20 {
                seg.get(hdr_len..).unwrap_or(&[])
            } else {
                &[]
            };
            Some(ParsedPacket {
                src_ip,
                dst_ip,
                src_port: sp,
                dst_port: dp,
                proto: "TCP",
                tcp_flags: flags,
                payload,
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
                payload: seg.get(8..).unwrap_or(&[]),
            })
        }
        1 => Some(ParsedPacket {
            src_ip,
            dst_ip,
            src_port: 0,
            dst_port: 0,
            proto: "ICMP",
            tcp_flags: 0,
            payload: &[],
        }),
        58 => Some(ParsedPacket {
            src_ip,
            dst_ip,
            src_port: 0,
            dst_port: 0,
            proto: "ICMPv6",
            tcp_flags: 0,
            payload: &[],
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
            payload: &[],
        }),
    }
}

fn parse_ethernet(data: &[u8]) -> Option<ParsedPacket<'_>> {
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

fn parse_dlt(data: &[u8], dlt: i32) -> Option<ParsedPacket<'_>> {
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

fn be32(b: &[u8], off: usize) -> Option<u32> {
    Some(u32::from_be_bytes([
        *b.get(off)?,
        *b.get(off + 1)?,
        *b.get(off + 2)?,
        *b.get(off + 3)?,
    ]))
}

/// Application-layer message labels that can be read directly from the
/// first bytes of the payload (no guesswork beyond the well-known port).
fn http_message(payload: &[u8]) -> Option<&'static str> {
    const METHODS: [(&[u8], &str); 9] = [
        (b"GET ", "HTTP GET"),
        (b"POST ", "HTTP POST"),
        (b"HEAD ", "HTTP HEAD"),
        (b"PUT ", "HTTP PUT"),
        (b"DELETE ", "HTTP DELETE"),
        (b"OPTIONS ", "HTTP OPTIONS"),
        (b"PATCH ", "HTTP PATCH"),
        (b"CONNECT ", "HTTP CONNECT"),
        (b"TRACE ", "HTTP TRACE"),
    ];
    for (prefix, label) in METHODS {
        if payload.starts_with(prefix) {
            return Some(label);
        }
    }
    if payload.starts_with(b"HTTP/") {
        return Some("HTTP Response");
    }
    None
}

fn dns_message(payload: &[u8]) -> Option<&'static str> {
    if payload.len() < 12 {
        return None;
    }
    let flags = be16(payload, 2)?;
    Some(if flags & 0x8000 != 0 {
        "DNS Response"
    } else {
        "DNS Query"
    })
}

fn tls_message(payload: &[u8]) -> Option<&'static str> {
    if payload.len() < 6 {
        return None;
    }
    match payload[0] {
        0x16 => match payload[5] {
            1 => Some("TLS ClientHello"),
            2 => Some("TLS ServerHello"),
            11 => Some("TLS Certificate"),
            14 => Some("TLS ServerHelloDone"),
            _ => None,
        },
        0x15 => Some("TLS Alert"),
        _ => None,
    }
}

fn quic_message(payload: &[u8]) -> Option<&'static str> {
    let first = *payload.first()?;
    if first & 0x80 != 0 {
        // Long header: fixed bit must be set and a 4-byte version follows.
        if first & 0x40 == 0 || payload.len() < 5 {
            return None;
        }
        let version = be32(payload, 1)?;
        let kind = (first >> 4) & 0x03;
        match version {
            0x0000_0001 => Some(match kind {
                0 => "QUIC Initial",
                1 => "QUIC 0-RTT",
                2 => "QUIC Handshake",
                _ => "QUIC Retry",
            }),
            0x6b33_43cf => Some(match kind {
                0 => "QUIC Retry",
                1 => "QUIC Initial",
                2 => "QUIC 0-RTT",
                _ => "QUIC Handshake",
            }),
            _ => None,
        }
    } else if first & 0x40 != 0 && payload.len() >= 5 {
        Some("QUIC 1-RTT")
    } else {
        None
    }
}

fn protocol_messages(pkt: &ParsedPacket, local_port: u16, remote_port: u16) -> Vec<&'static str> {
    let mut out = Vec::new();
    match pkt.proto {
        "TCP" => {
            if let Some(m) = tcp_message(pkt.tcp_flags) {
                out.push(m);
            }
            let web_port = [80u16, 8080, 8000, 3128];
            let tls_port = [443u16, 8443, 993, 995, 465];
            if web_port.contains(&local_port) || web_port.contains(&remote_port) {
                if let Some(m) = http_message(pkt.payload) {
                    out.push(m);
                }
            }
            if tls_port.contains(&local_port) || tls_port.contains(&remote_port) {
                if let Some(m) = tls_message(pkt.payload) {
                    out.push(m);
                }
            }
        }
        "UDP" => {
            if [53u16, 5353, 5355].contains(&local_port) || [53u16, 5353, 5355].contains(&remote_port) {
                if let Some(m) = dns_message(pkt.payload) {
                    out.push(m);
                }
            }
            if [443u16, 4433, 8443].contains(&local_port) || [443u16, 4433, 8443].contains(&remote_port) {
                if let Some(m) = quic_message(pkt.payload) {
                    out.push(m);
                }
            }
        }
        _ => {}
    }
    out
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
    sec_packets: u64,
    sec_in_packets: u64,
    sec_out_packets: u64,
    rate_bps: u64,
    rate_pps: u64,
    first_seen_ms: u64,
    last_seen_ms: u64,
    messages: Vec<String>,
    history: VecDeque<RatePoint>,
    geo: GeoInfo,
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
    source: String,
    file_path: String,
    file_size: u64,
    program_supported: bool,
}

/// Counters accumulated since the previous tick / offline bucket.
#[derive(Debug, Clone, Copy, Default)]
struct TickSample {
    elapsed_ms: u64,
    in_bytes: u64,
    out_bytes: u64,
    packets: u64,
    in_packets: u64,
    out_packets: u64,
}

fn norm_ip(s: &str) -> String {
    s.parse::<std::net::IpAddr>()
        .map(|ip| ip.to_string())
        .unwrap_or_else(|_| s.to_string())
}

/// Full image path for a PID. Returns an empty string when the process has
/// exited or cannot be opened; callers surface that as "no path" and never
/// invent one.
fn query_process_path(pid: u32) -> String {
    if pid == 0 {
        return String::new();
    }
    unsafe {
        let Ok(handle) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return String::new();
        };
        let mut buf = vec![0u16; 32768];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut len,
        );
        let _ = CloseHandle(handle);
        if ok.is_ok() && len > 0 {
            String::from_utf16_lossy(&buf[..len as usize])
        } else {
            String::new()
        }
    }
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
    sec_packets: u64,
    sec_in_packets: u64,
    sec_out_packets: u64,
    rate_in_bps: u64,
    rate_out_bps: u64,
    last_tick: Instant,
    history: VecDeque<RatePoint>,
    flows: HashMap<String, Flow>,
    port_map: HashMap<String, PortOwner>,
    process_paths: HashMap<u32, String>,
    last_port_refresh: Instant,
    geo: GeoStore,
}

impl CaptureData {
    #[cfg(test)]
    fn new(meta: Meta) -> Self {
        Self::with_geo(meta, GeoStore::default())
    }

    fn with_geo(meta: Meta, geo: GeoStore) -> Self {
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
            sec_packets: 0,
            sec_in_packets: 0,
            sec_out_packets: 0,
            rate_in_bps: 0,
            rate_out_bps: 0,
            last_tick: now,
            history: VecDeque::with_capacity(MAX_HISTORY),
            flows: HashMap::new(),
            port_map: HashMap::new(),
            process_paths: HashMap::new(),
            last_port_refresh: now,
            geo,
        }
    }

    /// Merge newly observed owners instead of replacing the map: a refresh
    /// taken right after a short connection closed must not erase the process
    /// attribution already learned for its flow.
    fn merge_port_map(&mut self, map: HashMap<String, PortOwner>) {
        self.port_map.extend(map);
        self.ensure_process_paths();
    }

    fn ensure_process_paths(&mut self) {
        let mut missing: HashSet<u32> = HashSet::new();
        for flow in self.flows.values() {
            if let Some(owner) = self.owner_for(flow) {
                if owner.pid != 0 && !self.process_paths.contains_key(&owner.pid) {
                    missing.insert(owner.pid);
                }
            }
        }
        for pid in missing {
            let path = query_process_path(pid);
            self.process_paths.insert(pid, path);
        }
    }

    fn tick(&mut self, now: Instant) -> TickSample {
        let elapsed = now.duration_since(self.last_tick).as_secs_f64().max(0.001);
        let in_bps = ((self.sec_in as f64) * 8.0 / elapsed) as u64;
        let out_bps = ((self.sec_out as f64) * 8.0 / elapsed) as u64;
        let in_pps = (self.sec_in_packets as f64 / elapsed) as u64;
        let out_pps = (self.sec_out_packets as f64 / elapsed) as u64;
        self.rate_in_bps = in_bps;
        self.rate_out_bps = out_bps;
        let t_ms = self.meta.started.elapsed().as_millis() as u64;
        self.history.push_back(RatePoint {
            t_ms,
            in_bps,
            out_bps,
            in_pps,
            out_pps,
        });
        while self.history.len() > MAX_HISTORY {
            self.history.pop_front();
        }
        for flow in self.flows.values_mut() {
            let flow_in = ((flow.sec_in as f64) * 8.0 / elapsed) as u64;
            let flow_out = ((flow.sec_out as f64) * 8.0 / elapsed) as u64;
            let flow_in_pps = (flow.sec_in_packets as f64 / elapsed) as u64;
            let flow_out_pps = (flow.sec_out_packets as f64 / elapsed) as u64;
            flow.rate_bps = flow_in.saturating_add(flow_out);
            flow.rate_pps = ((flow.sec_packets as f64) / elapsed) as u64;
            flow.history.push_back(RatePoint {
                t_ms,
                in_bps: flow_in,
                out_bps: flow_out,
                in_pps: flow_in_pps,
                out_pps: flow_out_pps,
            });
            while flow.history.len() > MAX_HISTORY {
                flow.history.pop_front();
            }
            flow.sec_in = 0;
            flow.sec_out = 0;
            flow.sec_packets = 0;
            flow.sec_in_packets = 0;
            flow.sec_out_packets = 0;
        }
        let sample = TickSample {
            elapsed_ms: (elapsed * 1000.0).max(1.0) as u64,
            in_bytes: self.sec_in,
            out_bytes: self.sec_out,
            packets: self.sec_packets,
            in_packets: self.sec_in_packets,
            out_packets: self.sec_out_packets,
        };
        self.sec_in = 0;
        self.sec_out = 0;
        self.sec_packets = 0;
        self.sec_in_packets = 0;
        self.sec_out_packets = 0;
        self.last_tick = now;
        sample
    }

    /// Offline bucket flush: takes the counters accumulated since the last
    /// flush without touching the live history or per-flow rates.
    fn flush_offline_bucket(&mut self, elapsed_ms: u64) -> TickSample {
        let sample = TickSample {
            elapsed_ms: elapsed_ms.max(1),
            in_bytes: self.sec_in,
            out_bytes: self.sec_out,
            packets: self.sec_packets,
            in_packets: self.sec_in_packets,
            out_packets: self.sec_out_packets,
        };
        self.sec_in = 0;
        self.sec_out = 0;
        self.sec_packets = 0;
        self.sec_in_packets = 0;
        self.sec_out_packets = 0;
        sample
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
        let offline = self.meta.source == "file";
        // On loopback both endpoints live on this machine. Fold both packet
        // directions into one flow keyed by the lower (listener) port so the
        // connection list does not show each local socket pair twice.
        // Offline PCAP files carry no local-interface metadata: fold both
        // directions by treating the higher-port side as the client (local)
        // and the lower-port side as the server (remote), so host / country /
        // ASN / blacklist lookups target the server endpoint.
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
        } else if offline {
            let src_is_client =
                (pkt.src_port, pkt.src_ip.as_str()) >= (pkt.dst_port, pkt.dst_ip.as_str());
            if src_is_client {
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
            self.sec_out_packets = self.sec_out_packets.saturating_add(1);
        } else {
            self.inbound_bytes = self.inbound_bytes.saturating_add(wire);
            self.inbound_packets = self.inbound_packets.saturating_add(1);
            self.sec_in = self.sec_in.saturating_add(wire);
            self.sec_in_packets = self.sec_in_packets.saturating_add(1);
        }
        self.sec_packets = self.sec_packets.saturating_add(1);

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
        let geo = if is_new {
            self.geo.lookup(&remote_ip)
        } else {
            GeoInfo::default()
        };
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
            sec_packets: 0,
            sec_in_packets: 0,
            sec_out_packets: 0,
            rate_bps: 0,
            rate_pps: 0,
            first_seen_ms: ts_ms,
            last_seen_ms: ts_ms,
            messages: Vec::new(),
            history: VecDeque::with_capacity(MAX_HISTORY),
            geo,
        });
        let new_messages = protocol_messages(&pkt, local_port, remote_port);
        entry.packets = entry.packets.saturating_add(1);
        entry.sec_packets = entry.sec_packets.saturating_add(1);
        entry.last_seen_ms = ts_ms;
        if outbound {
            entry.bytes_out = entry.bytes_out.saturating_add(wire);
            entry.sec_out = entry.sec_out.saturating_add(wire);
            entry.sec_out_packets = entry.sec_out_packets.saturating_add(1);
        } else {
            entry.bytes_in = entry.bytes_in.saturating_add(wire);
            entry.sec_in = entry.sec_in.saturating_add(wire);
            entry.sec_in_packets = entry.sec_in_packets.saturating_add(1);
        }
        for msg in new_messages {
            if !entry.messages.iter().any(|m| m == msg) && entry.messages.len() < 12 {
                entry.messages.push(msg.to_string());
            }
        }
        if is_new {
            self.ensure_process_paths();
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

    fn row_for(&self, f: &Flow) -> ConnectionRow {
        let owner = if self.meta.program_supported {
            self.owner_for(f)
        } else {
            None
        };
        let program = if !self.meta.program_supported {
            "-".to_string()
        } else {
            match &owner {
                Some(o) if !o.process.is_empty() => o.process.clone(),
                _ if f.local_port == 0 && f.remote_port == 0 => "-".to_string(),
                _ => "?".to_string(),
            }
        };
        let service = if f.service.is_empty() {
            "-".to_string()
        } else {
            f.service.clone()
        };
        let program_path = if self.meta.program_supported {
            owner
                .as_ref()
                .and_then(|o| self.process_paths.get(&o.pid))
                .cloned()
                .unwrap_or_default()
        } else {
            String::new()
        };
        let total = f.bytes_in.saturating_add(f.bytes_out);
        let duration_ms = f.last_seen_ms.saturating_sub(f.first_seen_ms).max(1);
        let avg_bps = if total == 0 {
            0
        } else {
            ((total as f64) * 8000.0 / (duration_ms as f64)) as u64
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
            program_path,
            pid: owner.as_ref().map(|o| o.pid).unwrap_or(0),
            bytes_in: f.bytes_in,
            bytes_out: f.bytes_out,
            packets: f.packets,
            rate_bps: f.rate_bps,
            rate_pps: f.rate_pps,
            avg_bps,
            first_seen_ms: f.first_seen_ms,
            last_seen_ms: f.last_seen_ms,
            messages: f.messages.clone(),
            country_code: f.geo.country_code.clone(),
            country_name: f.geo.country_name.clone(),
            asn: f.geo.asn,
            asn_org: f.geo.asn_org.clone(),
            blacklisted: f.geo.blacklisted,
        }
    }

    fn snapshot(&self, rank: RankSort) -> TrafficSnapshot {
        let now = Instant::now();
        let elapsed_ms = now.duration_since(self.meta.started).as_millis() as u64;
        let mut all_connections: Vec<ConnectionRow> =
            self.flows.values().map(|f| self.row_for(f)).collect();
        all_connections.sort_by(|a, b| {
            b.rate_bps
                .cmp(&a.rate_bps)
                .then((b.bytes_in + b.bytes_out).cmp(&(a.bytes_in + a.bytes_out)))
        });

        let top_hosts = rank_rows(
            all_connections.iter().map(|c| {
                (
                    c.remote_ip.clone(),
                    c.rate_bps,
                    c.rate_pps,
                    c.bytes_in + c.bytes_out,
                    c.packets,
                )
            }),
            rank,
        );
        let top_services = rank_rows(
            all_connections
                .iter()
                .filter(|c| c.service != "-")
                .map(|c| {
                    (
                        c.service.clone(),
                        c.rate_bps,
                        c.rate_pps,
                        c.bytes_in + c.bytes_out,
                        c.packets,
                    )
                }),
            rank,
        );
        let top_programs = rank_rows(
            all_connections
                .iter()
                .filter(|c| c.program != "-")
                .map(|c| {
                    (
                        c.program.clone(),
                        c.rate_bps,
                        c.rate_pps,
                        c.bytes_in + c.bytes_out,
                        c.packets,
                    )
                }),
            rank,
        );

        let mut connections = all_connections;
        connections.truncate(MAX_CONNECTIONS_OUT);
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
            rank_by: rank.as_str().to_string(),
            program_supported: self.meta.program_supported,
            source: self.meta.source.clone(),
            file_path: self.meta.file_path.clone(),
            file_size: self.meta.file_size,
        }
    }

    fn connection_detail(&self, id: &str) -> Option<ConnectionDetail> {
        let flow = self.flows.get(id)?;
        let connection = self.row_for(flow);
        let peak_in_bps = flow.history.iter().map(|p| p.in_bps).max().unwrap_or(0);
        let peak_out_bps = flow.history.iter().map(|p| p.out_bps).max().unwrap_or(0);
        Some(ConnectionDetail {
            connection,
            history: flow.history.iter().cloned().collect(),
            peak_in_bps,
            peak_out_bps,
        })
    }

    /// Facts handed to the notification engine for one tick: the rate
    /// counters since the previous sample, every flow seen so far and the
    /// host/service byte distribution at this moment.
    fn notify_input(&self, sample: TickSample, timestamp_ms: u64) -> NotifyInput {
        let mut flows: Vec<NotifyFlow> = Vec::new();
        for f in self.flows.values() {
            let bytes = f.bytes_in.saturating_add(f.bytes_out);
            if bytes == 0 {
                continue;
            }
            let program = if self.meta.program_supported {
                match self.owner_for(f) {
                    Some(o) if !o.process.is_empty() => o.process.clone(),
                    _ if f.local_port == 0 && f.remote_port == 0 => "-".to_string(),
                    _ => "?".to_string(),
                }
            } else {
                "-".to_string()
            };
            let service = if f.service.is_empty() {
                "-".to_string()
            } else {
                f.service.clone()
            };
            flows.push(NotifyFlow {
                id: f.key(),
                host: f.remote_ip.clone(),
                service,
                program,
                remote_ip: f.remote_ip.clone(),
                remote_port: f.remote_port,
                bytes,
                blacklisted: f.geo.blacklisted,
            });
        }
        flows.sort_by(|a, b| {
            b.bytes
                .cmp(&a.bytes)
                .then_with(|| a.remote_ip.cmp(&b.remote_ip))
                .then_with(|| a.remote_port.cmp(&b.remote_port))
                .then_with(|| a.service.cmp(&b.service))
        });
        let hosts = distribution(flows.iter().map(|f| (f.host.as_str(), f.bytes)));
        let services = distribution(
            flows
                .iter()
                .filter(|f| f.service != "-" && !f.service.is_empty())
                .map(|f| (f.service.as_str(), f.bytes)),
        );
        NotifyInput {
            timestamp_ms,
            elapsed_ms: sample.elapsed_ms,
            in_bytes: sample.in_bytes,
            out_bytes: sample.out_bytes,
            in_packets: sample.in_packets,
            out_packets: sample.out_packets,
            flows,
            hosts,
            services,
        }
    }
}

/// Top-5 byte distribution used by the threshold notification expansion.
fn distribution<'a, I: Iterator<Item = (&'a str, u64)>>(items: I) -> Vec<DistributionRow> {
    let mut map: HashMap<&'a str, u64> = HashMap::new();
    for (name, bytes) in items {
        let entry = map.entry(name).or_insert(0);
        *entry = entry.saturating_add(bytes);
    }
    let total: u64 = map.values().copied().fold(0u64, |a, b| a.saturating_add(b));
    let mut rows: Vec<DistributionRow> = map
        .into_iter()
        .map(|(name, bytes)| DistributionRow {
            name: name.to_string(),
            bytes,
            share: if total == 0 {
                0.0
            } else {
                (bytes as f64) * 100.0 / (total as f64)
            },
        })
        .collect();
    rows.sort_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| a.name.cmp(&b.name)));
    rows.truncate(5);
    rows
}

fn rank_rows<I: Iterator<Item = (String, u64, u64, u64, u64)>>(items: I, sort: RankSort) -> Vec<RankRow> {
    // name -> (rate_bps, rate_pps, bytes, packets, connections)
    let mut map: HashMap<String, (u64, u64, u64, u64, u32)> = HashMap::new();
    for (name, rate, rate_pps, bytes, packets) in items {
        let e = map.entry(name).or_insert((0, 0, 0, 0, 0));
        e.0 = e.0.saturating_add(rate);
        e.1 = e.1.saturating_add(rate_pps);
        e.2 = e.2.saturating_add(bytes);
        e.3 = e.3.saturating_add(packets);
        e.4 = e.4.saturating_add(1);
    }
    let total_rate: u64 = map.values().map(|v| v.0).sum();
    let total_pps: u64 = map.values().map(|v| v.1).sum();
    let total_bytes: u64 = map.values().map(|v| v.2).sum();
    let total_packets: u64 = map.values().map(|v| v.3).sum();
    let pct = |part: u64, total: u64| -> f64 {
        if total == 0 {
            0.0
        } else {
            (part as f64) * 100.0 / (total as f64)
        }
    };
    let mut rows: Vec<RankRow> = map
        .into_iter()
        .map(|(name, (rate, rate_pps, bytes, packets, connections))| RankRow {
            name,
            rate_bps: rate,
            rate_pps,
            total_bytes: bytes,
            packets,
            connections,
            rate_share: pct(rate, total_rate),
            packet_rate_share: pct(rate_pps, total_pps),
            byte_share: pct(bytes, total_bytes),
            packet_share: pct(packets, total_packets),
        })
        .collect();
    sort_rank_rows(&mut rows, sort);
    rows.truncate(TOP_N);
    rows
}

fn sort_rank_rows(rows: &mut [RankRow], sort: RankSort) {
    match sort {
        RankSort::Rate => rows.sort_by(|a, b| {
            b.rate_bps
                .cmp(&a.rate_bps)
                .then(b.total_bytes.cmp(&a.total_bytes))
                .then(b.name.cmp(&a.name))
        }),
        RankSort::PacketRate => rows.sort_by(|a, b| {
            b.rate_pps
                .cmp(&a.rate_pps)
                .then(b.packets.cmp(&a.packets))
                .then(b.name.cmp(&a.name))
        }),
        RankSort::Total => rows.sort_by(|a, b| {
            b.total_bytes
                .cmp(&a.total_bytes)
                .then(b.rate_bps.cmp(&a.rate_bps))
                .then(b.name.cmp(&a.name))
        }),
        RankSort::Packets => rows.sort_by(|a, b| {
            b.packets
                .cmp(&a.packets)
                .then(b.total_bytes.cmp(&a.total_bytes))
                .then(b.name.cmp(&a.name))
        }),
    }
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
    settings: Mutex<Option<TrafficSettingsFile>>,
    notify: Arc<Mutex<NotifyState>>,
    app: Mutex<Option<AppHandle>>,
    notify_loaded: AtomicBool,
}

#[cfg(test)]
static TEST_SETTINGS_PATH: Mutex<Option<PathBuf>> = Mutex::new(None);

fn manager() -> &'static TrafficManager {
    static M: OnceLock<TrafficManager> = OnceLock::new();
    M.get_or_init(|| TrafficManager {
        active: Mutex::new(None),
        last: Mutex::new(None),
        settings: Mutex::new(None),
        notify: Arc::new(Mutex::new(NotifyState::default())),
        app: Mutex::new(None),
        notify_loaded: AtomicBool::new(false),
    })
}

fn settings_store_path() -> Result<PathBuf, String> {
    #[cfg(test)]
    {
        if let Some(p) = lock(&TEST_SETTINGS_PATH).clone() {
            return Ok(p);
        }
    }
    settings::default_settings_path()
}

fn current_settings(mgr: &TrafficManager) -> TrafficSettingsFile {
    let mut guard = lock(&mgr.settings);
    if guard.is_none() {
        let loaded = match settings_store_path() {
            Ok(p) => settings::load_settings_file(&p),
            Err(_) => TrafficSettingsFile::default(),
        };
        *guard = Some(loaded);
    }
    guard.clone().unwrap_or_default()
}

fn persist_settings(mgr: &TrafficManager, cfg: TrafficSettingsFile) -> Result<(), String> {
    let path = settings_store_path()?;
    settings::save_settings_file(&path, &cfg)?;
    *lock(&mgr.settings) = Some(cfg);
    Ok(())
}

fn session_is_running(mgr: &TrafficManager) -> bool {
    let active = lock(&mgr.active);
    active
        .as_ref()
        .map(|s| lock(&s.data).running)
        .unwrap_or(false)
}

/// Rejects a start while a session is running; a finished offline session is
/// discarded so the next start replaces it cleanly.
fn ensure_no_running_session(mgr: &TrafficManager) -> Result<(), String> {
    let mut active = lock(&mgr.active);
    if let Some(sess) = active.as_ref() {
        if lock(&sess.data).running {
            return Err("已有抓包会话在运行，请先停止".to_string());
        }
        if let Some(mut old) = active.take() {
            old.stop.store(true, Ordering::SeqCst);
            if let Some(j) = old.join.take() {
                let _ = j.join();
            }
        }
    }
    Ok(())
}

fn settings_view(cfg: &TrafficSettingsFile, read_only: bool) -> TrafficSettingsView {
    TrafficSettingsView {
        country_mmdb: cfg.general.country_mmdb.clone(),
        asn_mmdb: cfg.general.asn_mmdb.clone(),
        blacklist_path: cfg.general.blacklist_path.clone(),
        notify: cfg.notify.clone(),
        favorites: cfg.favorites.clone(),
        read_only,
        country_status: geo::country_status(&cfg.general.country_mmdb),
        asn_status: geo::asn_status(&cfg.general.asn_mmdb),
        blacklist_status: geo::blacklist_status(&cfg.general.blacklist_path),
    }
}

static CHANNEL_ZH: AtomicBool = AtomicBool::new(true);

fn notify_center_path() -> Result<PathBuf, String> {
    Ok(settings_store_path()?.with_file_name("traffic-notify-center.json"))
}

/// Loads the persisted notification-center log once per process, when the
/// user has the notification-center retention channel enabled.
fn ensure_notify_center_loaded(mgr: &TrafficManager) {
    if mgr.notify_loaded.swap(true, Ordering::SeqCst) {
        return;
    }
    let cfg = current_settings(mgr);
    if !cfg.notify.channel_center {
        return;
    }
    let Ok(path) = notify_center_path() else {
        return;
    };
    let events = notify::load_persisted_events(&path);
    if !events.is_empty() {
        lock(&mgr.notify).restore_events(events);
    }
}

fn persist_notify_center(mgr: &TrafficManager, channel_center: bool) {
    let Ok(path) = notify_center_path() else {
        return;
    };
    if !channel_center {
        notify::clear_persisted_events(&path);
        return;
    }
    let events = lock(&mgr.notify).events();
    if events.is_empty() {
        notify::clear_persisted_events(&path);
    } else {
        let _ = notify::save_persisted_events(&path, &events);
    }
}

fn update_tray_badge(mgr: &TrafficManager, notify_cfg: &NotifySettings, unread: usize) {
    let app = lock(&mgr.app).clone();
    if let Some(app) = app {
        crate::platform::tray::set_traffic_badge(&app, unread, notify_cfg.channel_tray_badge);
    }
}

fn sync_tray_badge(mgr: &TrafficManager) {
    let cfg = current_settings(mgr);
    let unread = lock(&mgr.notify).unread_count();
    update_tray_badge(mgr, &cfg.notify, unread);
}

#[allow(deprecated)] // match the ring provider installed by the updater/plugin
fn ensure_rustls_provider() {
    if rustls::crypto::CryptoProvider::get_default().is_none() {
        let _ = rustls::crypto::ring::default_provider().install_default();
    }
}

fn spawn_webhook(url: String, events: Vec<NotifyEvent>) {
    ensure_rustls_provider();
    let payload = serde_json::json!({
        "source": "dockio",
        "type": "trafficNotification",
        "sentAt": now_ms(),
        "events": events,
    });
    tauri::async_runtime::spawn(async move {
        let client = match reqwest::Client::builder()
            .timeout(Duration::from_secs(8))
            .redirect(reqwest::redirect::Policy::none())
            .build()
        {
            Ok(c) => c,
            Err(e) => {
                eprintln!("dockio: traffic webhook client error: {e}");
                return;
            }
        };
        match client.post(&url).json(&payload).send().await {
            Ok(resp) => {
                let status = resp.status();
                if !status.is_success() {
                    eprintln!("dockio: traffic webhook returned {status}");
                }
            }
            Err(e) => eprintln!("dockio: traffic webhook failed: {e}"),
        }
    });
}

fn dispatch_notify_channels(mgr: &TrafficManager, cfg: &NotifySettings, events: &[NotifyEvent]) {
    if events.is_empty() {
        return;
    }
    if cfg.channel_system {
        let app = lock(&mgr.app).clone();
        if let Some(app) = app {
            let zh = CHANNEL_ZH.load(Ordering::Relaxed);
            for ev in events {
                let (title, body) = notify::format_event(ev, zh);
                let _ = app
                    .notification()
                    .builder()
                    .title(title)
                    .body(body)
                    .show();
            }
        }
    }
    if cfg.webhook_enabled && !cfg.webhook_url.is_empty() {
        spawn_webhook(cfg.webhook_url.clone(), events.to_vec());
    }
}

/// Registers the app handle used by native notifications and the tray badge.
/// Called once from the Tauri setup hook after the tray has been created.
pub fn init_channels(app: &AppHandle, zh: bool) {
    CHANNEL_ZH.store(zh, Ordering::Relaxed);
    let mgr = manager();
    *lock(&mgr.app) = Some(app.clone());
    ensure_notify_center_loaded(mgr);
    sync_tray_badge(mgr);
}

fn evaluate_manager_notify(input: NotifyInput) {
    let mgr = manager();
    ensure_notify_center_loaded(mgr);
    let cfg = current_settings(mgr);
    let (new_events, all_events, unread) = {
        let mut state = lock(&mgr.notify);
        let before = state.latest_seq();
        let changed = state.evaluate(&cfg.notify, &cfg.favorites, &input);
        let new_events = if changed {
            state.events_newer_than(before)
        } else {
            Vec::new()
        };
        (new_events, state.events(), state.unread_count())
    };
    if new_events.is_empty() {
        return;
    }
    if cfg.notify.channel_center {
        if let Ok(path) = notify_center_path() {
            let _ = notify::save_persisted_events(&path, &all_events);
        }
    }
    update_tray_badge(mgr, &cfg.notify, unread);
    dispatch_notify_channels(mgr, &cfg.notify, &new_events);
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
    ensure_no_running_session(mgr)?;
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
        source: "device".to_string(),
        file_path: String::new(),
        file_size: 0,
        program_supported: true,
    };
    let cfg = current_settings(mgr);
    let geo = GeoStore::load_lenient(&cfg.general);
    let mut data = CaptureData::with_geo(meta, geo);
    if let Ok(rows) = port_usage::query() {
        data.merge_port_map(build_port_map(&rows));
    }
    let data = Arc::new(Mutex::new(data));
    let stop = Arc::new(AtomicBool::new(false));
    let paused = Arc::new(AtomicBool::new(false));
    lock(&mgr.notify).reset_session(cfg.notify.channel_center);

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

    let snap = lock(&data).snapshot(RankSort::Rate);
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
                let sample = guard.tick(now);
                let mut stat = PcapStat::default();
                if unsafe { (w.stats)(pcap.0, &mut stat) } == 0 {
                    guard.dropped_packets = stat.ps_drop as u64;
                }
                let input = guard.notify_input(sample, now_ms());
                drop(guard);
                evaluate_manager_notify(input);
            }
        } else if rc == 0 {
            let now = Instant::now();
            let mut guard = lock(&data);
            if now.duration_since(guard.last_tick) >= Duration::from_millis(1000) {
                let sample = guard.tick(now);
                let mut stat = PcapStat::default();
                if unsafe { (w.stats)(pcap.0, &mut stat) } == 0 {
                    guard.dropped_packets = stat.ps_drop as u64;
                }
                let input = guard.notify_input(sample, now_ms());
                drop(guard);
                evaluate_manager_notify(input);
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

/// Offline PCAP analysis: reads the file through Npcap (`pcap_open_offline`),
/// applies the optional BPF filter, and feeds packets into the same flow
/// aggregation as live capture. No network adapter or process lookup is
/// involved; program attribution is reported as unsupported in the snapshot.
#[tauri::command]
pub fn traffic_start_pcap(
    path: String,
    bpf: Option<String>,
) -> Result<TrafficSnapshot, String> {
    let mgr = manager();
    ensure_no_running_session(mgr)?;
    let path = path.trim().to_string();
    if path.is_empty() {
        return Err("请选择 PCAP 文件".to_string());
    }
    let fs_meta = std::fs::metadata(&path).map_err(|e| format!("无法读取 PCAP 文件：{e}"))?;
    if !fs_meta.is_file() {
        return Err("所选路径不是文件".to_string());
    }
    let file_size = fs_meta.len();
    let (w, _) = load_npcap().map_err(|e| format!("抓包驱动未就绪：{e}"))?;
    let c_path = CString::new(path.as_str()).map_err(|_| "PCAP 文件路径非法".to_string())?;
    let mut errbuf = [0 as c_char; 256];
    let pcap = unsafe { (w.open_offline)(c_path.as_ptr(), errbuf.as_mut_ptr()) };
    if pcap.is_null() {
        let msg = errbuf_string(&errbuf);
        return Err(format!(
            "打开 PCAP 文件失败：{}",
            if msg.is_empty() {
                "文件格式不受支持或已损坏".to_string()
            } else {
                msg
            }
        ));
    }
    let datalink = unsafe { (w.datalink)(pcap) };
    let bpf_text = bpf.unwrap_or_default().trim().to_string();
    if !bpf_text.is_empty() {
        let c_bpf = match CString::new(bpf_text.as_str()) {
            Ok(c) => c,
            Err(_) => {
                unsafe { (w.close)(pcap) };
                return Err("BPF 表达式含非法字符".to_string());
            }
        };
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
    let file_name = Path::new(&path)
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.clone());
    let meta = Meta {
        device: String::new(),
        adapter_name: file_name,
        adapter_desc: path.clone(),
        local_ips: Vec::new(),
        link_type: link_type_name(datalink),
        bpf: bpf_text,
        pcap_path: String::new(),
        started_at_ms: now_ms(),
        started: Instant::now(),
        is_loopback: false,
        source: "file".to_string(),
        file_path: path,
        file_size,
        program_supported: false,
    };
    let cfg = current_settings(mgr);
    let geo = GeoStore::load_lenient(&cfg.general);
    let data = Arc::new(Mutex::new(CaptureData::with_geo(meta, geo)));
    let stop = Arc::new(AtomicBool::new(false));
    let paused = Arc::new(AtomicBool::new(false));
    lock(&mgr.notify).reset_session(cfg.notify.channel_center);

    let th_w = Arc::new(w);
    let w_for_err = Arc::clone(&th_w);
    let th_data = Arc::clone(&data);
    let th_stop = Arc::clone(&stop);
    let th_paused = Arc::clone(&paused);
    let pcap_send = SendPtr(pcap);
    let join = thread::Builder::new()
        .name("dockio-traffic-pcap".to_string())
        .spawn(move || offline_loop(th_w, pcap_send, datalink, th_data, th_stop, th_paused))
        .map_err(move |e| {
            unsafe { (w_for_err.close)(pcap) };
            format!("启动离线分析线程失败：{e}")
        })?;
    let snap = lock(&data).snapshot(RankSort::Rate);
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

fn flush_offline_and_notify(data: &Arc<Mutex<CaptureData>>) {
    let (sample, input) = {
        let mut d = lock(data);
        let sample = d.flush_offline_bucket(1000);
        let input = d.notify_input(sample, now_ms());
        (sample, input)
    };
    if sample.in_bytes > 0 || sample.out_bytes > 0 || sample.packets > 0 {
        evaluate_manager_notify(input);
    }
}

fn offline_loop(
    w: Arc<Wpcap>,
    pcap: SendPtr,
    datalink: i32,
    data: Arc<Mutex<CaptureData>>,
    stop: Arc<AtomicBool>,
    paused: Arc<AtomicBool>,
) {
    let mut bucket_sec: Option<i32> = None;
    let mut reached_eof = false;
    loop {
        if stop.load(Ordering::SeqCst) {
            break;
        }
        if paused.load(Ordering::SeqCst) {
            thread::sleep(Duration::from_millis(40));
            lock(&data).paused = true;
            continue;
        }
        let mut hdr: *mut PcapPkthdr = std::ptr::null_mut();
        let mut pkt: *const u8 = std::ptr::null();
        let rc = unsafe { (w.next_ex)(pcap.0, &mut hdr, &mut pkt) };
        if rc == 1 && !hdr.is_null() && !pkt.is_null() {
            let h = unsafe { &*hdr };
            let len = (h.caplen as usize).min(65535);
            let slice = unsafe { std::slice::from_raw_parts(pkt, len) };
            let ts_ms =
                (h.ts_sec.max(0) as u64).saturating_mul(1000) + (h.ts_usec.max(0) as u64) / 1000;
            if let Some(prev) = bucket_sec {
                if prev != h.ts_sec {
                    flush_offline_and_notify(&data);
                }
            }
            bucket_sec = Some(h.ts_sec);
            lock(&data).ingest(slice, h.len, ts_ms, datalink);
        } else if rc == -2 {
            reached_eof = true;
            break;
        } else if rc == -1 {
            let msg = npcap_error(&w, pcap.0);
            let mut d = lock(&data);
            d.error = format!("读取 PCAP 文件失败：{msg}");
            break;
        } else {
            break;
        }
    }
    if bucket_sec.is_some() || reached_eof {
        flush_offline_and_notify(&data);
    }
    let mut d = lock(&data);
    d.running = false;
    d.paused = false;
    drop(d);
    unsafe { (w.close)(pcap.0) };
}

#[tauri::command]
pub fn traffic_pause(paused: bool) -> Result<TrafficSnapshot, String> {
    let mgr = manager();
    let active = lock(&mgr.active);
    let Some(session) = active.as_ref() else {
        return Err("当前没有正在运行的抓包会话".to_string());
    };
    session.paused.store(paused, Ordering::SeqCst);
    let mut snap = {
        let mut data = lock(&session.data);
        data.paused = paused;
        data.snapshot(RankSort::Rate)
    };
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
        let snap = lock(&s.data).snapshot(RankSort::Rate);
        *lock(&mgr.last) = Some(snap.clone());
        Ok(snap)
    } else {
        Ok(lock(&mgr.last).clone().unwrap_or_default())
    }
}

#[tauri::command]
pub fn traffic_snapshot(rank_by: Option<String>) -> Result<TrafficSnapshot, String> {
    let sort = RankSort::parse(rank_by.as_deref());
    let mgr = manager();
    let active = lock(&mgr.active);
    if let Some(s) = active.as_ref() {
        return Ok(lock(&s.data).snapshot(sort));
    }
    let mut snap = lock(&mgr.last).clone().unwrap_or_default();
    sort_snapshot_ranks(&mut snap, sort);
    Ok(snap)
}

fn sort_snapshot_ranks(snap: &mut TrafficSnapshot, sort: RankSort) {
    for rows in [
        &mut snap.top_hosts,
        &mut snap.top_services,
        &mut snap.top_programs,
    ] {
        sort_rank_rows(rows, sort);
    }
    snap.rank_by = sort.as_str().to_string();
}

#[tauri::command]
pub fn traffic_connection_detail(connection_id: String) -> Result<ConnectionDetail, String> {
    let mgr = manager();
    let active = lock(&mgr.active);
    if let Some(s) = active.as_ref() {
        let data = lock(&s.data);
        if let Some(detail) = data.connection_detail(&connection_id) {
            return Ok(detail);
        }
    }
    let last = lock(&mgr.last);
    if let Some(snap) = last.as_ref() {
        if let Some(connection) = snap.connections.iter().find(|c| c.id == connection_id) {
            return Ok(ConnectionDetail {
                connection: connection.clone(),
                history: Vec::new(),
                peak_in_bps: 0,
                peak_out_bps: 0,
            });
        }
    }
    Err("连接已不在当前会话中".to_string())
}

fn ping_ipv4(host: &str, timeout_ms: u32) -> Result<PingResult, String> {
    let host = host.trim();
    if host.is_empty() {
        return Err("目标主机为空".to_string());
    }
    let ipv4 = if let Ok(ip) = host.parse::<std::net::Ipv4Addr>() {
        ip
    } else if host.parse::<std::net::Ipv6Addr>().is_ok() {
        return Err("延迟测量仅支持 IPv4 单播地址".to_string());
    } else {
        use std::net::ToSocketAddrs;
        let addrs = (host, 0)
            .to_socket_addrs()
            .map_err(|e| format!("无法解析主机：{e}"))?;
        addrs
            .filter_map(|addr| match addr.ip() {
                std::net::IpAddr::V4(v4) => Some(v4),
                std::net::IpAddr::V6(_) => None,
            })
            .next()
            .ok_or_else(|| "目标没有 IPv4 地址，延迟测量仅支持 IPv4 单播".to_string())?
    };
    let timeout = timeout_ms.clamp(100, 5000);
    unsafe {
        let handle = IcmpCreateFile().map_err(|e| format!("无法创建 ICMP 句柄：{e}"))?;
        let payload = b"DockioPing";
        let dest = u32::from_ne_bytes(ipv4.octets());
        let mut reply_buf = vec![0u64; 16];
        let reply_size = (reply_buf.len() * 8) as u32;
        let ret = IcmpSendEcho(
            handle,
            dest,
            payload.as_ptr() as *const c_void,
            payload.len() as u16,
            None,
            reply_buf.as_mut_ptr() as *mut c_void,
            reply_size,
            timeout,
        );
        let os_err = std::io::Error::last_os_error();
        let result = if ret == 0 {
            Err(format!("目标无响应或不可达（{os_err}）"))
        } else {
            let reply = &*(reply_buf.as_ptr() as *const ICMP_ECHO_REPLY);
            if reply.Status == IP_SUCCESS {
                Ok(PingResult {
                    host: host.to_string(),
                    ip: ipv4.to_string(),
                    rtt_ms: reply.RoundTripTime,
                    timeout_ms: timeout,
                })
            } else {
                Err(format!("目标无响应或不可达（ICMP 状态 {}）", reply.Status))
            }
        };
        let _ = IcmpCloseHandle(handle);
        result
    }
}

#[tauri::command]
pub fn traffic_ping(host: String, timeout_ms: Option<u32>) -> Result<PingResult, String> {
    ping_ipv4(&host, timeout_ms.unwrap_or(1000))
}

fn csv_escape(value: &str) -> String {
    if value.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", value.replace('"', "\"\""))
    } else {
        value.to_string()
    }
}

fn html_escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

fn render_csv(rows: &[ConnectionRow]) -> String {
    let mut out = String::from(
        "id,direction,local_ip,local_port,remote_ip,remote_port,protocol,service,program,program_path,pid,bytes_in,bytes_out,packets,rate_bps,rate_pps,avg_bps,first_seen_ms,last_seen_ms,messages,country_code,country_name,asn,asn_org,blacklisted\n",
    );
    for c in rows {
        let fields = [
            c.id.clone(),
            c.direction.clone(),
            c.local_ip.clone(),
            c.local_port.to_string(),
            c.remote_ip.clone(),
            c.remote_port.to_string(),
            c.protocol.clone(),
            c.service.clone(),
            c.program.clone(),
            c.program_path.clone(),
            c.pid.to_string(),
            c.bytes_in.to_string(),
            c.bytes_out.to_string(),
            c.packets.to_string(),
            c.rate_bps.to_string(),
            c.rate_pps.to_string(),
            c.avg_bps.to_string(),
            c.first_seen_ms.to_string(),
            c.last_seen_ms.to_string(),
            c.messages.join("; "),
            c.country_code.clone(),
            c.country_name.clone(),
            c.asn.to_string(),
            c.asn_org.clone(),
            c.blacklisted.to_string(),
        ];
        let line: Vec<String> = fields.iter().map(|f| csv_escape(f)).collect();
        out.push_str(&line.join(","));
        out.push('\n');
    }
    out
}

fn render_json(snapshot: &TrafficSnapshot, rows: &[ConnectionRow]) -> Result<String, String> {
    let payload = serde_json::json!({
        "generatedAtMs": now_ms(),
        "adapter": snapshot.adapter_name,
        "adapterDesc": snapshot.adapter_desc,
        "device": snapshot.device,
        "bpf": snapshot.bpf,
        "pcapPath": snapshot.pcap_path,
        "elapsedMs": snapshot.elapsed_ms,
        "totals": {
            "totalBytes": snapshot.total_bytes,
            "inboundBytes": snapshot.inbound_bytes,
            "outboundBytes": snapshot.outbound_bytes,
            "totalPackets": snapshot.total_packets,
            "inboundPackets": snapshot.inbound_packets,
            "outboundPackets": snapshot.outbound_packets,
            "droppedPackets": snapshot.dropped_packets,
        },
        "rows": rows,
    });
    serde_json::to_string_pretty(&payload).map_err(|e| format!("生成 JSON 报告失败：{e}"))
}

fn render_html(snapshot: &TrafficSnapshot, rows: &[ConnectionRow]) -> String {
    let generated = now_ms();
    let mut html = String::new();
    html.push_str("<!doctype html><html lang=\"zh-CN\"><head><meta charset=\"utf-8\"><title>Dockio 流量监控连接报告</title><style>");
    html.push_str("body{font-family:'Segoe UI','Microsoft YaHei',sans-serif;margin:24px;color:#1f2937;background:#fff}h1{font-size:20px;margin:0 0 8px}h2{font-size:14px;margin:20px 0 8px}.meta{font-size:12px;color:#6b7280;line-height:1.8}table{border-collapse:collapse;width:100%;font-size:12px}th,td{border:1px solid #d1d5db;padding:6px 8px;text-align:left;vertical-align:top}th{background:#f3f4f6;font-weight:600}td.mono{font-family:Consolas,monospace}.dir-in{color:#2563eb}.dir-out{color:#b45309}");
    html.push_str("</style></head><body>");
    html.push_str("<h1>Dockio 流量监控连接报告</h1>");
    html.push_str(&format!(
        "<div class=\"meta\">生成时间（Unix ms）：{} · 网卡：{} · 链路：{} · 用时（ms）：{}<br>BPF：{} · PCAP：{}<br>累计：{} 字节 / {} 包（入 {} 字节 / 出 {} 字节，丢弃 {} 包）</div>",
        generated,
        html_escape(&snapshot.adapter_name),
        html_escape(&snapshot.link_type),
        snapshot.elapsed_ms,
        html_escape(if snapshot.bpf.is_empty() { "无过滤" } else { &snapshot.bpf }),
        html_escape(if snapshot.pcap_path.is_empty() { "未开启" } else { &snapshot.pcap_path }),
        snapshot.total_bytes,
        snapshot.total_packets,
        snapshot.inbound_bytes,
        snapshot.outbound_bytes,
        snapshot.dropped_packets,
    ));
    html.push_str(&format!("<h2>连接（{} 条）</h2>", rows.len()));
    html.push_str("<table><thead><tr><th>方向</th><th>本地</th><th>远程</th><th>协议</th><th>服务</th><th>程序</th><th>PID</th><th>入站字节</th><th>出站字节</th><th>包</th><th>当前速率 bps</th><th>平均 bps</th><th>消息</th><th>国家/地区</th><th>ASN</th><th>黑名单</th></tr></thead><tbody>");
    for c in rows {
        let dir_cls = if c.direction == "in" { "dir-in" } else { "dir-out" };
        let country = if c.country_code.is_empty() {
            "-".to_string()
        } else {
            c.country_code.clone()
        };
        let asn = if c.asn == 0 {
            "-".to_string()
        } else if c.asn_org.is_empty() {
            format!("AS{}", c.asn)
        } else {
            format!("AS{} {}", c.asn, c.asn_org)
        };
        html.push_str(&format!(
            "<tr><td class=\"{}\">{}</td><td class=\"mono\">{}:{}</td><td class=\"mono\">{}:{}</td><td>{}</td><td>{}</td><td title=\"{}\">{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td></tr>",
            dir_cls,
            html_escape(&c.direction),
            html_escape(&c.local_ip),
            c.local_port,
            html_escape(&c.remote_ip),
            c.remote_port,
            html_escape(&c.protocol),
            html_escape(&c.service),
            html_escape(&c.program_path),
            html_escape(&c.program),
            c.pid,
            c.bytes_in,
            c.bytes_out,
            c.packets,
            c.rate_bps,
            c.avg_bps,
            html_escape(&c.messages.join(" · ")),
            html_escape(&country),
            html_escape(&asn),
            if c.blacklisted { "命中" } else { "未命中" },
        ));
    }
    html.push_str("</tbody></table></body></html>");
    html
}

#[tauri::command]
pub fn traffic_export_report(
    format: String,
    path: String,
    connection_ids: Option<Vec<String>>,
) -> Result<ReportResult, String> {
    let fmt = format.trim().to_ascii_lowercase();
    if !matches!(fmt.as_str(), "csv" | "json" | "html") {
        return Err("报告格式仅支持 CSV / JSON / HTML".to_string());
    }
    let path = path.trim();
    if path.is_empty() {
        return Err("导出路径为空".to_string());
    }
    let mut snapshot = traffic_snapshot(Some("rate".to_string()))?;
    if snapshot.device.is_empty() && snapshot.total_packets == 0 && snapshot.connections.is_empty() {
        return Err("当前没有可导出的流量数据".to_string());
    }
    let rows: Vec<ConnectionRow> = match connection_ids {
        Some(ids) => {
            let mut selected = Vec::new();
            for id in ids {
                if let Some(c) = snapshot.connections.iter().find(|c| c.id == id) {
                    selected.push(c.clone());
                } else {
                    match traffic_connection_detail(id.clone()) {
                        Ok(detail) => selected.push(detail.connection),
                        Err(_) => return Err(format!("连接已不在当前会话中：{id}")),
                    }
                }
            }
            selected
        }
        None => snapshot.connections.clone(),
    };
    let content = match fmt.as_str() {
        "csv" => render_csv(&rows),
        "json" => render_json(&snapshot, &rows)?,
        _ => render_html(&snapshot, &rows),
    };
    let target = Path::new(path);
    if let Some(parent) = target.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent).map_err(|e| format!("无法创建导出目录：{e}"))?;
        }
    }
    std::fs::write(target, content.as_bytes()).map_err(|e| format!("写入报告失败：{e}"))?;
    // Keep the snapshot metadata in the report consistent with the rows.
    snapshot.rank_by = RankSort::Rate.as_str().to_string();
    Ok(ReportResult {
        path: path.to_string(),
        format: fmt,
        bytes: content.len() as u64,
        rows: rows.len(),
    })
}

#[tauri::command]
pub fn traffic_settings_get() -> Result<TrafficSettingsView, String> {
    let mgr = manager();
    let cfg = current_settings(mgr);
    Ok(settings_view(&cfg, session_is_running(mgr)))
}

/// General settings (country/ASN MMDB and blacklist paths) are read-only
/// while a capture / offline analysis is running.
#[tauri::command]
pub fn traffic_settings_set_general(
    country_mmdb: String,
    asn_mmdb: String,
    blacklist_path: String,
) -> Result<TrafficSettingsView, String> {
    let mgr = manager();
    if session_is_running(mgr) {
        return Err("抓包进行中，常规设置只读；停止监控后可修改并重新开始".to_string());
    }
    let general = GeneralSettings {
        country_mmdb: country_mmdb.trim().to_string(),
        asn_mmdb: asn_mmdb.trim().to_string(),
        blacklist_path: blacklist_path.trim().to_string(),
    };
    geo::validate_general(&general)?;
    let mut cfg = current_settings(mgr);
    cfg.general = general;
    persist_settings(mgr, cfg.clone())?;
    Ok(settings_view(&cfg, session_is_running(mgr)))
}

/// Notification rules can be changed while capturing; the capture thread
/// reads the cached settings on its next tick (about one second).
#[tauri::command]
pub fn traffic_notify_settings_set(settings: NotifySettings) -> Result<NotifySettings, String> {
    let mgr = manager();
    ensure_notify_center_loaded(mgr);
    let notify = settings.normalized()?;
    let mut cfg = current_settings(mgr);
    cfg.notify = notify;
    persist_settings(mgr, cfg.clone())?;
    persist_notify_center(mgr, cfg.notify.channel_center);
    sync_tray_badge(mgr);
    Ok(cfg.notify)
}

#[tauri::command]
pub fn traffic_favorites_set(favorites: Favorites) -> Result<Favorites, String> {
    let mgr = manager();
    let favorites = favorites.normalized()?;
    let mut cfg = current_settings(mgr);
    cfg.favorites = favorites;
    persist_settings(mgr, cfg.clone())?;
    Ok(cfg.favorites)
}

#[tauri::command]
pub fn traffic_notify_list() -> Result<Vec<NotifyEvent>, String> {
    let mgr = manager();
    ensure_notify_center_loaded(mgr);
    Ok(lock(&mgr.notify).events())
}

/// Marks one notification read, or all of them when `id` is omitted.
#[tauri::command]
pub fn traffic_notify_mark_read(id: Option<String>) -> Result<Vec<NotifyEvent>, String> {
    let mgr = manager();
    ensure_notify_center_loaded(mgr);
    let (events, unread) = {
        let mut state = lock(&mgr.notify);
        state.mark_read(id.as_deref());
        (state.events(), state.unread_count())
    };
    let cfg = current_settings(mgr);
    if cfg.notify.channel_center {
        persist_notify_center(mgr, true);
    }
    update_tray_badge(mgr, &cfg.notify, unread);
    Ok(events)
}

#[tauri::command]
pub fn traffic_notify_clear() -> Result<Vec<NotifyEvent>, String> {
    let mgr = manager();
    ensure_notify_center_loaded(mgr);
    let (events, unread) = {
        let mut state = lock(&mgr.notify);
        state.clear_log();
        (state.events(), state.unread_count())
    };
    let cfg = current_settings(mgr);
    if cfg.notify.channel_center {
        persist_notify_center(mgr, true);
    }
    update_tray_badge(mgr, &cfg.notify, unread);
    Ok(events)
}

/// Header-level facts about a selected PCAP file (no packet scan). `link_type`
/// is empty when Npcap is unavailable; the file size is still reported.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PcapInfo {
    pub file_size: u64,
    pub link_type: String,
}

#[tauri::command]
pub fn traffic_probe_pcap(path: String) -> Result<PcapInfo, String> {
    let path = path.trim().to_string();
    if path.is_empty() {
        return Err("请选择 PCAP 文件".to_string());
    }
    let fs_meta = std::fs::metadata(&path).map_err(|e| format!("无法读取 PCAP 文件：{e}"))?;
    if !fs_meta.is_file() {
        return Err("所选路径不是文件".to_string());
    }
    let file_size = fs_meta.len();
    let Ok((w, _)) = load_npcap() else {
        return Ok(PcapInfo {
            file_size,
            link_type: String::new(),
        });
    };
    let c_path = CString::new(path.as_str()).map_err(|_| "PCAP 文件路径非法".to_string())?;
    let mut errbuf = [0 as c_char; 256];
    let pcap = unsafe { (w.open_offline)(c_path.as_ptr(), errbuf.as_mut_ptr()) };
    if pcap.is_null() {
        let msg = errbuf_string(&errbuf);
        return Err(format!(
            "打开 PCAP 文件失败：{}",
            if msg.is_empty() {
                "文件格式不受支持或已损坏".to_string()
            } else {
                msg
            }
        ));
    }
    let datalink = unsafe { (w.datalink)(pcap) };
    unsafe { (w.close)(pcap) };
    Ok(PcapInfo {
        file_size,
        link_type: link_type_name(datalink),
    })
}

const NPCAP_DOWNLOAD_URL: &str = "https://npcap.com/#download";

/// Native open dialog for one PCAP file. Returns `None` when the user cancels.
#[tauri::command]
pub async fn traffic_pick_pcap_file(app: tauri::AppHandle) -> Result<Option<String>, String> {
    use tauri_plugin_dialog::DialogExt;
    let picked = tauri::async_runtime::spawn_blocking(move || {
        app.dialog()
            .file()
            .set_title("选择 PCAP 文件")
            .add_filter("PCAP 抓包文件", &["pcap", "cap"])
            .blocking_pick_file()
    })
    .await
    .map_err(|err| format!("打开文件选择框失败：{err}"))?;
    match picked {
        None => Ok(None),
        Some(file) => {
            let path = file.into_path().map_err(|err| err.to_string())?;
            Ok(Some(path.display().to_string()))
        }
    }
}

/// Native open dialog for an attribution database or blacklist file.
/// `kind` is restricted to the three files editable in the general settings tab.
#[tauri::command]
pub async fn traffic_pick_data_file(
    app: tauri::AppHandle,
    kind: String,
) -> Result<Option<String>, String> {
    use tauri_plugin_dialog::DialogExt;
    let (title, filter_name, exts): (&str, &str, Vec<&str>) = match kind.as_str() {
        "country" => (
            "选择国家/地区 MMDB",
            "MMDB 数据库",
            vec!["mmdb"],
        ),
        "asn" => ("选择 ASN MMDB", "MMDB 数据库", vec!["mmdb"]),
        "blacklist" => (
            "选择 IP 黑名单文件",
            "黑名单文件",
            vec!["txt", "list"],
        ),
        other => return Err(format!("未知的数据文件类型：{other}")),
    };
    let picked = tauri::async_runtime::spawn_blocking(move || {
        app.dialog()
            .file()
            .set_title(title)
            .add_filter(filter_name, &exts)
            .blocking_pick_file()
    })
    .await
    .map_err(|err| format!("打开文件选择框失败：{err}"))?;
    match picked {
        None => Ok(None),
        Some(file) => {
            let path = file.into_path().map_err(|err| err.to_string())?;
            Ok(Some(path.display().to_string()))
        }
    }
}

/// Native folder picker for the PCAP export directory.
#[tauri::command]
pub async fn traffic_pick_directory(app: tauri::AppHandle) -> Result<Option<String>, String> {
    use tauri_plugin_dialog::DialogExt;
    let picked = tauri::async_runtime::spawn_blocking(move || {
        app.dialog()
            .file()
            .set_title("选择 PCAP 保存目录")
            .blocking_pick_folder()
    })
    .await
    .map_err(|err| format!("打开目录选择框失败：{err}"))?;
    match picked {
        None => Ok(None),
        Some(folder) => {
            let path = folder.into_path().map_err(|err| err.to_string())?;
            Ok(Some(path.display().to_string()))
        }
    }
}

/// Opens the fixed Npcap download page in the default browser; no arbitrary
/// URL is accepted from the frontend.
#[tauri::command]
pub fn traffic_open_npcap_download() -> Result<(), String> {
    std::process::Command::new("rundll32.exe")
        .args(["url.dll,FileProtocolHandler", NPCAP_DOWNLOAD_URL])
        .spawn()
        .map(|_| ())
        .map_err(|err| format!("无法打开 Npcap 下载页：{err}"))
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    /// Live tests share the process-wide capture manager; run them one at a time.
    static LIVE_LOCK: Mutex<()> = Mutex::new(());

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
            source: "device".to_string(),
            file_path: String::new(),
            file_size: 0,
            program_supported: true,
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
        let snap = d.snapshot(RankSort::Rate);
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
        let snap = d.snapshot(RankSort::Rate);
        assert_eq!(snap.connections[0].program, "-");
        assert_eq!(snap.connections[0].service, "-");
    }

    #[test]
    fn tick_emits_history_and_resets_second_counters() {
        let mut d = CaptureData::new(meta("192.168.1.2", false));
        let pkt = eth_ipv4_tcp([192, 168, 1, 2], [142, 250, 72, 14], 52344, 443, 0x10, 100);
        d.ingest(&pkt, pkt.len() as u32, 10, 1);
        let now = d.last_tick + Duration::from_secs(1);
        d.tick(now);
        assert_eq!(d.history.len(), 1);
        assert!(d.rate_out_bps > 0);
        assert!(d.history[0].out_pps > 0);
        assert_eq!(d.history[0].in_pps, 0);
        let flow = d.flows.values().next().expect("flow exists");
        assert!(flow.history[0].out_pps > 0);
        assert_eq!(flow.sec_out_packets, 0);
        assert_eq!(flow.sec_in_packets, 0);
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

    #[test]
    fn http_tls_dns_quic_messages_are_read_from_payload() {
        assert_eq!(http_message(b"GET / HTTP/1.1\r\nHost: x"), Some("HTTP GET"));
        assert_eq!(http_message(b"POST /api HTTP/1.1"), Some("HTTP POST"));
        assert_eq!(http_message(b"HTTP/1.1 200 OK"), Some("HTTP Response"));
        assert_eq!(http_message(b"\x16\x03\x01"), None);

        let mut tls = vec![0u8; 8];
        tls[0] = 0x16;
        tls[5] = 1;
        assert_eq!(tls_message(&tls), Some("TLS ClientHello"));
        tls[5] = 2;
        assert_eq!(tls_message(&tls), Some("TLS ServerHello"));
        tls[0] = 0x15;
        assert_eq!(tls_message(&tls), Some("TLS Alert"));

        let mut dns_query = vec![0u8; 12];
        dns_query[2] = 0x01;
        assert_eq!(dns_message(&dns_query), Some("DNS Query"));
        dns_query[2] = 0x81;
        assert_eq!(dns_message(&dns_query), Some("DNS Response"));

        let quic_initial = [0xc0u8, 0x00, 0x00, 0x00, 0x01, 0, 0, 0];
        assert_eq!(quic_message(&quic_initial), Some("QUIC Initial"));
        let quic_handshake = [0xe0u8, 0x00, 0x00, 0x00, 0x01, 0, 0, 0];
        assert_eq!(quic_message(&quic_handshake), Some("QUIC Handshake"));
        let quic_v2_initial = [0xd0u8, 0x6b, 0x33, 0x43, 0xcf, 0, 0, 0];
        assert_eq!(quic_message(&quic_v2_initial), Some("QUIC Initial"));
        let quic_short = [0x41u8, 0, 0, 0, 0];
        assert_eq!(quic_message(&quic_short), Some("QUIC 1-RTT"));
    }

    fn eth_ipv4_udp(src: [u8; 4], dst: [u8; 4], sp: u16, dp: u16, payload: &[u8]) -> Vec<u8> {
        let mut p = vec![0u8; 14 + 20 + 8 + payload.len()];
        p[12] = 0x08;
        p[13] = 0x00;
        let ip = 14;
        p[ip] = 0x45;
        p[ip + 9] = 17;
        p[ip + 12..ip + 16].copy_from_slice(&src);
        p[ip + 16..ip + 20].copy_from_slice(&dst);
        let udp = ip + 20;
        p[udp..udp + 2].copy_from_slice(&sp.to_be_bytes());
        p[udp + 2..udp + 4].copy_from_slice(&dp.to_be_bytes());
        p[udp + 8..].copy_from_slice(payload);
        p
    }

    #[test]
    fn ingest_records_application_messages_for_web_and_dns() {
        let mut d = CaptureData::new(meta("192.168.1.2", false));
        let mut http = eth_ipv4_tcp([192, 168, 1, 2], [93, 184, 216, 34], 52344, 80, 0x18, 17);
        http[14 + 20 + 20..].copy_from_slice(b"GET /index.html!!");
        d.ingest(&http, http.len() as u32, 10, 1);

        let mut dns_payload = vec![0u8; 12];
        dns_payload[2] = 0x01;
        let dns = eth_ipv4_udp([192, 168, 1, 2], [223, 5, 5, 5], 51914, 53, &dns_payload);
        d.ingest(&dns, dns.len() as u32, 20, 1);

        let snap = d.snapshot(RankSort::Rate);
        let http_row = snap.connections.iter().find(|c| c.protocol == "TCP").unwrap();
        assert!(http_row.messages.contains(&"TCP PSH".to_string()));
        assert!(http_row.messages.contains(&"HTTP GET".to_string()));
        let dns_row = snap.connections.iter().find(|c| c.protocol == "UDP").unwrap();
        assert_eq!(dns_row.service, "DNS");
        assert!(dns_row.messages.contains(&"DNS Query".to_string()));
    }

    #[test]
    fn connection_trend_peak_and_average_are_real() {
        let mut d = CaptureData::new(meta("192.168.1.2", false));
        let pkt = eth_ipv4_tcp([192, 168, 1, 2], [142, 250, 72, 14], 52344, 443, 0x10, 100);
        d.ingest(&pkt, 200, 1000, 1);
        d.ingest(&pkt, 100, 1100, 1);
        d.tick(Instant::now() + Duration::from_secs(1));
        let id = d.flows.keys().next().unwrap().clone();
        let first = d.connection_detail(&id).expect("detail after first tick");
        assert!(first.connection.rate_pps > 0);
        assert!(first.connection.avg_bps > 0);
        d.tick(Instant::now() + Duration::from_secs(2));
        let detail = d.connection_detail(&id).expect("detail");
        assert_eq!(detail.history.len(), 2);
        assert!(detail.history[0].in_bps > 0 || detail.history[0].out_bps > 0);
        assert_eq!(detail.history[1].in_bps, 0);
        assert_eq!(detail.history[1].out_bps, 0);
        assert!(detail.peak_in_bps > 0 || detail.peak_out_bps > 0);
        assert_eq!(detail.connection.rate_pps, 0);
        assert!(d.connection_detail("missing").is_none());
    }

    #[test]
    fn rank_sort_follows_selected_metric_with_consistent_shares() {
        let items = vec![
            ("fast".to_string(), 1000u64, 5u64, 100u64, 10u64),
            ("bulky".to_string(), 500u64, 1u64, 10_000u64, 20u64),
            ("chatty".to_string(), 100u64, 50u64, 500u64, 200u64),
        ];
        let by_rate = rank_rows(items.clone().into_iter(), RankSort::Rate);
        assert_eq!(by_rate[0].name, "fast");
        let by_pps = rank_rows(items.clone().into_iter(), RankSort::PacketRate);
        assert_eq!(by_pps[0].name, "chatty");
        let by_total = rank_rows(items.clone().into_iter(), RankSort::Total);
        assert_eq!(by_total[0].name, "bulky");
        let by_packets = rank_rows(items.into_iter(), RankSort::Packets);
        assert_eq!(by_packets[0].name, "chatty");

        let total_rate: f64 = by_rate.iter().map(|r| r.rate_share).sum();
        let total_bytes: f64 = by_rate.iter().map(|r| r.byte_share).sum();
        let total_packets: f64 = by_rate.iter().map(|r| r.packet_share).sum();
        let total_pps: f64 = by_rate.iter().map(|r| r.packet_rate_share).sum();
        assert!((total_rate - 100.0).abs() < 0.01);
        assert!((total_bytes - 100.0).abs() < 0.01);
        assert!((total_packets - 100.0).abs() < 0.01);
        assert!((total_pps - 100.0).abs() < 0.01);
        let fast = by_rate.iter().find(|r| r.name == "fast").unwrap();
        assert!((fast.rate_share - 1000.0 * 100.0 / 1600.0).abs() < 0.01);
        assert_eq!(RankSort::parse(Some("packetRate")), RankSort::PacketRate);
        assert_eq!(RankSort::parse(Some("TOTAL")), RankSort::Total);
        assert_eq!(RankSort::parse(None), RankSort::Rate);
    }

    #[test]
    fn csv_escaping_and_report_renderers_include_rows() {
        assert_eq!(csv_escape("plain"), "plain");
        assert_eq!(csv_escape("a,b"), "\"a,b\"");
        assert_eq!(csv_escape("say \"hi\""), "\"say \"\"hi\"\"\"");
        assert_eq!(html_escape("<a>&\"'"), "&lt;a&gt;&amp;&quot;&#39;");

        let mut d = CaptureData::new(meta("192.168.1.2", false));
        d.merge_port_map(HashMap::from([(
            "TCP:52344".to_string(),
            PortOwner { process: "chrome, \"beta\".exe".to_string(), pid: 4242 },
        )]));
        let pkt = eth_ipv4_tcp([192, 168, 1, 2], [142, 250, 72, 14], 52344, 443, 0x18, 4);
        d.ingest(&pkt, pkt.len() as u32, 1234, 1);
        let snap = d.snapshot(RankSort::Rate);
        let csv = render_csv(&snap.connections);
        assert!(csv.contains("\"chrome, \"\"beta\"\".exe\""));
        assert!(csv.lines().count() == 2);
        let json = render_json(&snap, &snap.connections).unwrap();
        assert!(json.contains("\"rows\""));
        assert!(json.contains("142.250.72.14"));
        let html = render_html(&snap, &snap.connections);
        assert!(html.starts_with("<!doctype html>"));
        assert!(html.contains("chrome, &quot;beta&quot;.exe"));
        assert!(!html.contains("<script"));
    }

    #[test]
    fn current_process_path_is_resolved() {
        let path = query_process_path(std::process::id());
        let exe = std::env::current_exe().expect("current exe");
        assert_eq!(
            path.to_ascii_lowercase(),
            exe.to_string_lossy().to_ascii_lowercase()
        );
        assert!(path.to_ascii_lowercase().ends_with(".exe"));
        assert!(query_process_path(0).is_empty());
        assert!(query_process_path(0xffff_fff0).is_empty());
    }

    #[test]
    fn ping_loopback_returns_rtt_and_rejects_ipv6_or_empty() {
        let result = ping_ipv4("127.0.0.1", 1000).expect("loopback ping");
        assert_eq!(result.ip, "127.0.0.1");
        assert!(result.rtt_ms < 1000);
        assert!(ping_ipv4("", 1000).is_err());
        assert!(ping_ipv4("::1", 1000).is_err());
        assert!(ping_ipv4("this-host-does-not-exist.invalid", 500).is_err());
    }

    fn reset_manager_test() {
        let mgr = manager();
        if let Some(mut s) = lock(&mgr.active).take() {
            s.stop.store(true, Ordering::SeqCst);
            if let Some(j) = s.join.take() {
                let _ = j.join();
            }
        }
        *lock(&mgr.last) = None;
        *lock(&mgr.settings) = None;
        lock(&mgr.notify).reset_session(false);
        mgr.notify_loaded.store(false, Ordering::SeqCst);
    }

    /// Classic little-endian pcap container (Ethernet linktype 1).
    fn write_test_pcap(path: &std::path::Path, pkts: &[(u32, u32, Vec<u8>)]) {
        let mut out = Vec::new();
        out.extend_from_slice(&0xa1b2c3d4u32.to_le_bytes());
        out.extend_from_slice(&2u16.to_le_bytes());
        out.extend_from_slice(&4u16.to_le_bytes());
        out.extend_from_slice(&0i32.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&65535u32.to_le_bytes());
        out.extend_from_slice(&1u32.to_le_bytes());
        for (sec, usec, data) in pkts {
            out.extend_from_slice(&sec.to_le_bytes());
            out.extend_from_slice(&usec.to_le_bytes());
            out.extend_from_slice(&(data.len() as u32).to_le_bytes());
            out.extend_from_slice(&(data.len() as u32).to_le_bytes());
            out.extend_from_slice(data);
        }
        std::fs::write(path, out).unwrap();
    }

    #[test]
    fn offline_orientation_folds_bidirectional_and_hides_program() {
        let mut m = meta("", false);
        m.source = "file".to_string();
        m.local_ips.clear();
        m.program_supported = false;
        m.file_path = "C:\\captures\\demo.pcap".to_string();
        m.file_size = 4096;
        let mut d = CaptureData::new(m);
        let out = eth_ipv4_tcp([10, 0, 0, 5], [93, 184, 216, 34], 52344, 443, 0x02, 0);
        let back = eth_ipv4_tcp([93, 184, 216, 34], [10, 0, 0, 5], 443, 52344, 0x12, 0);
        d.ingest(&out, out.len() as u32, 1_000, 1);
        d.ingest(&back, back.len() as u32, 1_100, 1);
        let snap = d.snapshot(RankSort::Rate);
        assert_eq!(snap.connections.len(), 1);
        let c = &snap.connections[0];
        assert_eq!(c.local_ip, "10.0.0.5");
        assert_eq!(c.local_port, 52344);
        assert_eq!(c.remote_ip, "93.184.216.34");
        assert_eq!(c.remote_port, 443);
        assert_eq!(c.program, "-");
        assert_eq!(c.pid, 0);
        assert!(c.bytes_in > 0 && c.bytes_out > 0);
        assert!(c.messages.iter().any(|m| m == "TCP SYN"));
        assert_eq!(snap.source, "file");
        assert_eq!(snap.file_path, "C:\\captures\\demo.pcap");
        assert_eq!(snap.file_size, 4096);
        assert!(!snap.program_supported);
    }

    #[test]
    fn blacklist_file_marks_connection_and_notifications_cover_all_rules() {
        let dir = std::env::temp_dir().join("dockio-traffic-ck7-unit");
        let _ = std::fs::create_dir_all(&dir);
        let bl = dir.join("blacklist-rules.txt");
        std::fs::write(&bl, "93.184.216.34\n").unwrap();
        let general = GeneralSettings {
            blacklist_path: bl.to_string_lossy().into_owned(),
            ..Default::default()
        };
        let geo = GeoStore::load_lenient(&general);
        assert_eq!(geo.lookup("93.184.216.34").blacklisted, true);
        assert_eq!(geo.lookup("8.8.8.8").blacklisted, false);
        let mut d = CaptureData::with_geo(meta("10.0.0.5", false), geo);
        let pkt = eth_ipv4_tcp([10, 0, 0, 5], [93, 184, 216, 34], 52344, 443, 0x18, 1200);
        let bytes = pkt.len() as u64;
        d.ingest(&pkt, pkt.len() as u32, 1_000, 1);
        let sample = d.tick(Instant::now());
        let elapsed_ms = sample.elapsed_ms.max(1) as f64;
        let snap = d.snapshot(RankSort::Rate);
        assert_eq!(snap.connections.len(), 1);
        assert!(snap.connections[0].blacklisted);
        let input = d.notify_input(sample, 1_000);
        let mut ns = NotifySettings::default();
        ns.threshold_enabled = true;
        ns.threshold_unit = "bytes".to_string();
        ns.threshold_value = 100.0;
        ns.favorites_enabled = true;
        ns.blacklist_enabled = true;
        let favorites = Favorites {
            hosts: vec!["93.184.216.34".to_string()],
            services: vec!["HTTPS".to_string()],
            programs: vec![],
        };
        let mut state = NotifyState::default();
        assert!(state.evaluate(&ns, &favorites, &input));
        let events = state.events();
        let kinds: Vec<_> = events.iter().map(|e| e.kind.as_str()).collect();
        for want in ["threshold", "favorite", "blacklist", "newProtocol"] {
            assert!(kinds.contains(&want), "missing {want}: {kinds:?}");
        }
        let thr = events.iter().find(|e| e.kind == "threshold").unwrap();
        let expected_rate = bytes as f64 * 1000.0 / elapsed_ms;
        assert!((thr.observed_value - expected_rate).abs() < 1e-3, "{} vs {expected_rate}", thr.observed_value);
        assert!(thr.enhanced);
        assert!(thr.hosts.iter().any(|h| h.name == "93.184.216.34"));
        assert!(thr.services.iter().any(|s| s.name == "HTTPS"));
        let bl_event = events.iter().find(|e| e.kind == "blacklist").unwrap();
        assert!(!bl_event.enhanced);
        let _ = std::fs::remove_file(&bl);
        let _ = std::fs::remove_dir(&dir);
    }

    #[test]
    fn settings_commands_validate_persist_and_are_read_only_while_running() {
        let _guard = LIVE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join("dockio-traffic-ck7-settings-test");
        let _ = std::fs::create_dir_all(&dir);
        let store = dir.join("traffic-settings.json");
        let bl = dir.join("bl.txt");
        let bad = dir.join("bad.mmdb");
        std::fs::write(&bl, "1.2.3.4\n10.0.0.0/8\n").unwrap();
        std::fs::write(&bad, b"not-mmdb").unwrap();
        for p in [&store] {
            let _ = std::fs::remove_file(p);
        }
        *lock(&TEST_SETTINGS_PATH) = Some(store.clone());
        reset_manager_test();

        let v0 = traffic_settings_get().unwrap();
        assert!(!v0.read_only);
        assert!(v0.blacklist_path.is_empty());
        assert_eq!(v0.notify.volume, 70);
        assert!(!v0.blacklist_status.loaded);

        let v1 = traffic_settings_set_general(
            String::new(),
            String::new(),
            bl.to_string_lossy().into_owned(),
        )
        .unwrap();
        assert!(v1.blacklist_status.loaded);
        assert_eq!(v1.blacklist_status.count, 2);
        assert!(store.exists());
        assert!(traffic_settings_set_general(
            String::new(),
            String::new(),
            dir.join("missing.txt").to_string_lossy().into_owned()
        )
        .is_err());
        assert!(traffic_settings_set_general(
            bad.to_string_lossy().into_owned(),
            String::new(),
            bl.to_string_lossy().into_owned()
        )
        .is_err());
        assert_eq!(
            traffic_settings_get().unwrap().blacklist_path,
            bl.to_string_lossy()
        );

        let mut bad_notify = NotifySettings::default();
        bad_notify.threshold_unit = "mbps".to_string();
        assert!(traffic_notify_settings_set(bad_notify).is_err());
        let mut good = NotifySettings::default();
        good.threshold_enabled = true;
        good.threshold_unit = "bytes".to_string();
        good.threshold_value = 500.0;
        good.volume = 200;
        good.favorites_enabled = true;
        good.blacklist_enabled = true;
        let saved = traffic_notify_settings_set(good).unwrap();
        assert_eq!(saved.volume, 100);
        assert_eq!(saved.threshold_value, 500.0);
        let favs = traffic_favorites_set(Favorites {
            hosts: vec![" Example.COM ".to_string(), "example.com".to_string()],
            services: vec!["HTTPS".to_string()],
            programs: vec![],
        })
        .unwrap();
        assert_eq!(favs.hosts, vec!["Example.COM"]);
        let v2 = traffic_settings_get().unwrap();
        assert_eq!(v2.notify.threshold_value, 500.0);
        assert_eq!(v2.favorites.services, vec!["HTTPS"]);
        let disk = settings::load_settings_file(&store);
        assert_eq!(disk.notify.threshold_value, 500.0);
        assert_eq!(disk.favorites.hosts, vec!["Example.COM"]);

        let mgr = manager();
        {
            let data = CaptureData::new(meta("127.0.0.1", true));
            *lock(&mgr.active) = Some(ActiveSession {
                stop: Arc::new(AtomicBool::new(false)),
                paused: Arc::new(AtomicBool::new(false)),
                join: None,
                data: Arc::new(Mutex::new(data)),
            });
        }
        assert!(traffic_settings_get().unwrap().read_only);
        let err = traffic_settings_set_general(String::new(), String::new(), String::new())
            .unwrap_err();
        assert!(err.contains("只读"), "{err}");
        assert!(traffic_notify_settings_set(NotifySettings::default()).is_ok());
        if let Some(s) = lock(&mgr.active).as_ref() {
            lock(&s.data).running = false;
        }
        assert!(!traffic_settings_get().unwrap().read_only);
        assert!(traffic_settings_set_general(String::new(), String::new(), String::new()).is_ok());

        reset_manager_test();
        {
            let mut ns = NotifySettings::default();
            ns.blacklist_enabled = true;
            let mut input = NotifyInput {
                timestamp_ms: 1,
                elapsed_ms: 1_000,
                ..Default::default()
            };
            input.flows = vec![NotifyFlow {
                id: "c1".to_string(),
                host: "1.2.3.4".to_string(),
                service: "HTTPS".to_string(),
                program: "-".to_string(),
                remote_ip: "1.2.3.4".to_string(),
                remote_port: 443,
                bytes: 100,
                blacklisted: true,
            }];
            lock(&mgr.notify).evaluate(&ns, &Favorites::default(), &input);
        }
        let list = traffic_notify_list().unwrap();
        assert!(!list.is_empty());
        let id = list[0].id.clone();
        let marked = traffic_notify_mark_read(Some(id)).unwrap();
        assert!(marked[0].read);
        let marked_all = traffic_notify_mark_read(None).unwrap();
        assert!(marked_all.iter().all(|e| e.read));
        assert!(traffic_notify_clear().unwrap().is_empty());
        assert!(traffic_notify_list().unwrap().is_empty());

        reset_manager_test();
        *lock(&TEST_SETTINGS_PATH) = None;
        for p in [&store, &bl, &bad] {
            let _ = std::fs::remove_file(p);
        }
        let _ = std::fs::remove_dir(&dir);
    }

    #[test]
    fn notification_center_command_round_trip_survives_reload_and_clears() {
        let _guard = LIVE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join("dockio-traffic-center-test");
        let _ = std::fs::create_dir_all(&dir);
        let store = dir.join("traffic-settings.json");
        let center = dir.join("traffic-notify-center.json");
        let _ = std::fs::remove_file(&store);
        let _ = std::fs::remove_file(&center);
        *lock(&TEST_SETTINGS_PATH) = Some(store.clone());
        reset_manager_test();

        let mut notify = NotifySettings::default();
        notify.channel_system = false;
        notify.channel_tray_badge = false;
        notify.channel_center = true;
        traffic_notify_settings_set(notify).unwrap();

        let input = NotifyInput {
            timestamp_ms: 1000,
            elapsed_ms: 1000,
            flows: vec![NotifyFlow {
                id: "c1".into(),
                host: "example.com".into(),
                service: "HTTPS".into(),
                program: "chrome.exe".into(),
                remote_ip: "93.184.216.34".into(),
                remote_port: 443,
                bytes: 2048,
                blacklisted: false,
            }],
            ..Default::default()
        };
        evaluate_manager_notify(input);
        assert!(center.exists(), "center log must be persisted");
        let first = traffic_notify_list().unwrap();
        assert!(!first.is_empty());
        assert!(first.iter().all(|e| !e.read));

        // Simulate a process restart: manager state is cleared, then the
        // persisted center log is loaded lazily on the first read.
        reset_manager_test();
        let reloaded = traffic_notify_list().unwrap();
        assert_eq!(reloaded.len(), first.len());
        assert_eq!(reloaded[0].id, first[0].id);

        let marked = traffic_notify_mark_read(Some(reloaded[0].id.clone())).unwrap();
        assert!(marked[0].read);
        reset_manager_test();
        let after_mark = traffic_notify_list().unwrap();
        assert!(after_mark[0].read, "read state must persist");
        let on_disk: Vec<NotifyEvent> =
            serde_json::from_str(&std::fs::read_to_string(&center).unwrap()).unwrap();
        assert!(on_disk[0].read);

        assert!(traffic_notify_clear().unwrap().is_empty());
        assert!(!center.exists(), "clearing the log removes the center file");

        reset_manager_test();
        *lock(&TEST_SETTINGS_PATH) = None;
        let _ = std::fs::remove_file(&store);
        let _ = std::fs::remove_file(&center);
        let _ = std::fs::remove_dir(&dir);
    }

    #[test]
    fn webhook_posts_real_json_payload_when_enabled() {
        use std::io::{Read, Write};
        use std::net::TcpListener;
        use std::sync::mpsc;

        let _guard = LIVE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind local webhook");
        let port = listener.local_addr().unwrap().port();
        listener.set_nonblocking(false).unwrap();
        let (tx, rx) = mpsc::channel::<(String, String)>();
        let server = std::thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                let mut buf = Vec::new();
                let mut tmp = [0u8; 4096];
                let mut content_length = 0usize;
                let mut header_end = None;
                loop {
                    match stream.read(&mut tmp) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => {
                            buf.extend_from_slice(&tmp[..n]);
                            if header_end.is_none() {
                                if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                                    header_end = Some(pos + 4);
                                    let head = String::from_utf8_lossy(&buf[..pos]);
                                    for line in head.lines() {
                                        if let Some(v) = line
                                            .to_ascii_lowercase()
                                            .strip_prefix("content-length:")
                                        {
                                            content_length = v.trim().parse().unwrap_or(0);
                                        }
                                    }
                                }
                            }
                            if let Some(end) = header_end {
                                if buf.len() >= end + content_length {
                                    break;
                                }
                            }
                        }
                    }
                }
                let end = header_end.unwrap_or(buf.len());
                let head = String::from_utf8_lossy(&buf[..end]).to_string();
                let body = String::from_utf8_lossy(&buf[end..]).to_string();
                let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok");
                let _ = stream.flush();
                let _ = tx.send((head, body));
            }
        });

        let dir = std::env::temp_dir().join("dockio-traffic-webhook-test");
        let _ = std::fs::create_dir_all(&dir);
        let store = dir.join("traffic-settings.json");
        let center = dir.join("traffic-notify-center.json");
        let _ = std::fs::remove_file(&store);
        let _ = std::fs::remove_file(&center);
        *lock(&TEST_SETTINGS_PATH) = Some(store.clone());
        reset_manager_test();

        let mut notify = NotifySettings::default();
        notify.channel_system = false;
        notify.channel_tray_badge = false;
        notify.channel_center = false;
        notify.webhook_enabled = true;
        notify.webhook_url = format!("http://127.0.0.1:{port}/hook");
        traffic_notify_settings_set(notify).unwrap();

        evaluate_manager_notify(NotifyInput {
            timestamp_ms: 1000,
            elapsed_ms: 1000,
            flows: vec![NotifyFlow {
                id: "c1".into(),
                host: "example.com".into(),
                service: "HTTPS".into(),
                program: "chrome.exe".into(),
                remote_ip: "93.184.216.34".into(),
                remote_port: 443,
                bytes: 2048,
                blacklisted: false,
            }],
            ..Default::default()
        });

        let (head, body) = rx
            .recv_timeout(Duration::from_secs(10))
            .expect("webhook request arrived");
        server.join().unwrap();
        assert!(head.starts_with("POST /hook HTTP/1.1"), "{head}");
        assert!(
            head.to_ascii_lowercase().contains("content-type: application/json"),
            "{head}"
        );
        let payload: serde_json::Value = serde_json::from_str(&body).expect("json payload");
        assert_eq!(payload["source"], "dockio");
        assert_eq!(payload["type"], "trafficNotification");
        let events = payload["events"].as_array().expect("events array");
        assert!(!events.is_empty());
        assert_eq!(events[0]["service"], "HTTPS");
        assert!(events[0]["seq"].as_u64().unwrap() >= 1);

        reset_manager_test();
        *lock(&TEST_SETTINGS_PATH) = None;
        let _ = std::fs::remove_file(&store);
        let _ = std::fs::remove_file(&center);
        let _ = std::fs::remove_dir(&dir);
    }

    /// Live offline smoke: needs Npcap; builds a synthetic PCAP and analyzes it
    /// through the real `traffic_start_pcap` / `offline_loop` path.
    #[test]
    #[ignore = "needs Npcap; builds a synthetic PCAP and analyzes it offline"]
    fn live_offline_pcap_analysis_smoke() {
        let _live = LIVE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let status = load_status();
        assert!(status.npcap_ready, "Npcap must be ready: {}", status.error);
        let dir = std::env::temp_dir().join("dockio-traffic-ck7-pcap");
        let _ = std::fs::create_dir_all(&dir);
        let pcap_path = dir.join("offline-smoke.pcap");
        let bl_path = dir.join("blacklist.txt");
        let store_path = dir.join("traffic-settings.json");
        let junk = dir.join("junk.pcap");
        let _ = std::fs::remove_file(&store_path);
        std::fs::write(&bl_path, "93.184.216.34\n").unwrap();
        let syn = eth_ipv4_tcp([10, 1, 2, 24], [93, 184, 216, 34], 52344, 443, 0x02, 0);
        let synack = eth_ipv4_tcp([93, 184, 216, 34], [10, 1, 2, 24], 443, 52344, 0x12, 0);
        let psh = eth_ipv4_tcp([10, 1, 2, 24], [93, 184, 216, 34], 52344, 443, 0x18, 1400);
        write_test_pcap(
            &pcap_path,
            &[
                (1_700_000_000, 0, syn),
                (1_700_000_000, 1_000, synack),
                (1_700_000_000, 2_000, psh),
            ],
        );
        *lock(&TEST_SETTINGS_PATH) = Some(store_path.clone());
        reset_manager_test();
        let mgr = manager();
        let mut cfg = TrafficSettingsFile::default();
        cfg.general.blacklist_path = bl_path.to_string_lossy().into_owned();
        cfg.notify.threshold_enabled = true;
        cfg.notify.threshold_unit = "bytes".to_string();
        cfg.notify.threshold_value = 100.0;
        cfg.notify.blacklist_enabled = true;
        cfg.notify.favorites_enabled = true;
        cfg.favorites.hosts = vec!["93.184.216.34".to_string()];
        *lock(&mgr.settings) = Some(cfg);

        let snap0 = traffic_start_pcap(pcap_path.to_string_lossy().into_owned(), None)
            .expect("start offline analysis");
        assert_eq!(snap0.source, "file");
        assert!(!snap0.program_supported);
        let snap = {
            let deadline = Instant::now() + std::time::Duration::from_secs(5);
            loop {
                let s = traffic_snapshot(Some("rate".to_string())).unwrap();
                if !s.running {
                    break s;
                }
                assert!(Instant::now() < deadline, "offline analysis did not finish");
                std::thread::sleep(std::time::Duration::from_millis(30));
            }
        };
        assert_eq!(snap.total_packets, 3);
        assert_eq!(snap.connections.len(), 1);
        let c = &snap.connections[0];
        assert_eq!(c.remote_ip, "93.184.216.34");
        assert_eq!(c.remote_port, 443);
        assert_eq!(c.local_ip, "10.1.2.24");
        assert_eq!(c.local_port, 52344);
        assert_eq!(c.service, "HTTPS");
        assert_eq!(c.program, "-");
        assert!(c.blacklisted);
        assert!(c.bytes_in > 0 && c.bytes_out > 0);
        assert!(c.messages.iter().any(|m| m == "TCP SYN"));
        assert_eq!(snap.source, "file");
        assert_eq!(snap.file_path, pcap_path.to_string_lossy());
        assert_eq!(snap.file_size, std::fs::metadata(&pcap_path).unwrap().len());
        let detail = traffic_connection_detail(c.id.clone()).expect("detail");
        assert!(detail.history.is_empty());
        let events = traffic_notify_list().unwrap();
        let kinds: Vec<_> = events.iter().map(|e| e.kind.as_str()).collect();
        for want in ["threshold", "favorite", "blacklist", "newProtocol"] {
            assert!(kinds.contains(&want), "missing {want}: {kinds:?}");
        }
        let thr = events.iter().find(|e| e.kind == "threshold").unwrap();
        assert!(thr.hosts.iter().any(|h| h.name == "93.184.216.34"));
        assert!(thr.services.iter().any(|s| s.name == "HTTPS"));

        // BPF filter that excludes TCP: analysis still runs, zero packets.
        let bpf_snap = traffic_start_pcap(
            pcap_path.to_string_lossy().into_owned(),
            Some("udp port 53".to_string()),
        )
        .expect("start offline with BPF");
        assert_eq!(bpf_snap.source, "file");
        let deadline = Instant::now() + std::time::Duration::from_secs(5);
        let filtered = loop {
            let s = traffic_snapshot(None).unwrap();
            if !s.running {
                break s;
            }
            assert!(Instant::now() < deadline, "filtered offline analysis did not finish");
            std::thread::sleep(std::time::Duration::from_millis(20));
        };
        assert_eq!(filtered.total_packets, 0);
        assert!(filtered.connections.is_empty());

        // Invalid inputs are rejected with errors, not crashes.
        assert!(traffic_start_pcap(
            pcap_path.to_string_lossy().into_owned(),
            Some("not a bpf (".to_string())
        )
        .is_err());
        assert!(traffic_start_pcap(String::new(), None).is_err());
        assert!(traffic_start_pcap(
            dir.join("missing.pcap").to_string_lossy().into_owned(),
            None
        )
        .is_err());
        std::fs::write(&junk, b"this is not a pcap file").unwrap();
        assert!(traffic_start_pcap(junk.to_string_lossy().into_owned(), None).is_err());
        println!(
            "offline smoke: packets={} flows={} bytes_in={} bytes_out={} events={} kinds={:?}",
            snap.total_packets,
            snap.connections.len(),
            c.bytes_in,
            c.bytes_out,
            events.len(),
            kinds
        );

        // Probe reports the header facts before analysis starts.
        let info = traffic_probe_pcap(pcap_path.to_string_lossy().into_owned()).expect("probe pcap");
        assert_eq!(info.file_size, std::fs::metadata(&pcap_path).unwrap().len());
        assert_eq!(info.link_type, "Ethernet");
        assert!(traffic_probe_pcap(String::new()).is_err());
        assert!(traffic_probe_pcap(dir.join("missing.pcap").to_string_lossy().into_owned()).is_err());
        let junk_info = traffic_probe_pcap(junk.to_string_lossy().into_owned());
        assert!(junk_info.is_err(), "junk file must be rejected by probe");

        let _ = traffic_stop();
        reset_manager_test();
        *lock(&TEST_SETTINGS_PATH) = None;
        for p in [&pcap_path, &bl_path, &store_path, &junk] {
            let _ = std::fs::remove_file(p);
        }
        let _ = std::fs::remove_dir(&dir);
    }

    /// Live smoke test: needs a real Npcap install. Run explicitly with
    /// `cargo test modules::traffic::tests::live_capture_smoke -- --ignored --nocapture`.
    #[test]
    #[ignore = "needs Npcap + live loopback"]
    fn live_capture_smoke() {
        let _live = LIVE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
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
        let snap = traffic_snapshot(None).expect("snapshot");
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
        let exe = std::env::current_exe().expect("current exe");
        assert_eq!(
            snap.connections[0].program_path.to_ascii_lowercase(),
            exe.to_string_lossy().to_ascii_lowercase(),
            "program path should be the full image path"
        );
        let ranked = traffic_snapshot(Some("packets".to_string())).expect("ranked snapshot");
        assert_eq!(ranked.rank_by, "packets");
        assert_eq!(ranked.top_programs[0].name, snap.connections[0].program);
        assert!(ranked.top_programs[0].packet_share > 0.0);
        let detail = traffic_connection_detail(snap.connections[0].id.clone()).expect("detail");
        assert!(!detail.history.is_empty(), "detail should carry per-connection trend");
        assert!(detail.peak_in_bps > 0 || detail.peak_out_bps > 0);
        assert!(detail.connection.avg_bps > 0);
        assert!(detail.connection.rate_pps > 0);

        let paused = traffic_pause(true).expect("pause");
        assert!(paused.paused);
        let resumed = traffic_pause(false).expect("resume");
        assert!(!resumed.paused);

        let stopped = traffic_stop().expect("stop");
        assert!(!stopped.running);
        assert_eq!(stopped.total_packets, snap.total_packets);
        let retained = traffic_snapshot(None).expect("retained snapshot");
        assert!(!retained.running);

        let report_dir = r"E:\cargo-target\dockio\tmp\traffic-ck6";
        let conn_id = stopped.connections[0].id.clone();
        for fmt in ["csv", "json", "html"] {
            let report_path = format!("{}\\live-report.{}", report_dir, fmt);
            let result = traffic_export_report(
                fmt.to_string(),
                report_path.clone(),
                Some(vec![conn_id.clone()]),
            )
            .unwrap_or_else(|e| panic!("export {fmt}: {e}"));
            assert_eq!(result.format, fmt);
            assert_eq!(result.rows, 1);
            assert!(result.bytes > 0);
            let text = std::fs::read_to_string(&report_path).expect("report file");
            match fmt {
                "csv" => assert!(text.contains("TCP") && text.contains("dockio")),
                "json" => {
                    let value: serde_json::Value = serde_json::from_str(&text).expect("json");
                    assert_eq!(value["rows"].as_array().expect("rows").len(), 1);
                    assert_eq!(value["rows"][0]["id"], conn_id);
                }
                _ => {
                    assert!(text.contains("<!doctype html>"));
                    assert!(text.contains("dockio-"));
                }
            }
            println!("report {fmt}: {} bytes -> {}", result.bytes, result.path);
        }
        assert!(traffic_export_report("xml".to_string(), format!("{}\\x.xml", report_dir), None).is_err());
        assert!(traffic_export_report("csv".to_string(), "".to_string(), None).is_err());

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
        let _live = LIVE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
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
            if traffic_snapshot(None).map(|s| s.running).unwrap_or(false) {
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
            let snap = traffic_snapshot(None).unwrap_or_default();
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
