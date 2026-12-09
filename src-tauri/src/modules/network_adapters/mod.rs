// Local network adapter enumeration (read-only).
//
// Uses GetAdaptersAddresses to list every non-loopback adapter together with
// its unicast addresses, default gateway and DNS servers. This module only
// reads configuration; it never changes addresses, routes, DNS or the adapter
// state. Protected / disconnected adapters still appear with whatever fields
// the API exposes, and missing values degrade to empty lists or `unknown`.

use serde::Serialize;
use windows::core::PWSTR;
use windows::Win32::NetworkManagement::IpHelper::{
    GetAdaptersAddresses, GAA_FLAG_INCLUDE_GATEWAYS, IP_ADAPTER_ADDRESSES_LH,
    IP_ADAPTER_DNS_SERVER_ADDRESS_XP, IP_ADAPTER_GATEWAY_ADDRESS_LH,
    IP_ADAPTER_UNICAST_ADDRESS_LH,
};
use windows::Win32::Networking::WinSock::{
    SOCKADDR_IN, SOCKADDR_IN6, SOCKET_ADDRESS, AF_INET, AF_INET6,
};

/// One network adapter surfaced to the UI.
#[derive(Debug, Clone, Serialize)]
pub struct AdapterInfo {
    /// Friendly name shown in Network Connections (e.g. "Wi-Fi").
    pub name: String,
    /// Adapter driver / description.
    pub description: String,
    /// Physical (MAC) address, colon-separated uppercase; empty when absent.
    pub mac: String,
    /// `up` | `down` | `unknown`.
    pub status: String,
    /// Unicast IPv4 / IPv6 addresses assigned to the adapter.
    pub addresses: Vec<String>,
    /// Default gateway addresses.
    pub gateways: Vec<String>,
    /// Configured DNS server addresses.
    pub dns: Vec<String>,
    /// Maximum transmission unit in bytes; 0 when unavailable.
    pub mtu: u32,
}

/// IF_TYPE_SOFTWARE_LOOPBACK — excluded from the list, matching ipconfig.
const IF_TYPE_LOOPBACK: u32 = 24;

unsafe fn pwstr_to_string(p: PWSTR) -> String {
    if p.is_null() {
        return String::new();
    }
    let mut len = 0usize;
    while *p.0.add(len) != 0 {
        len += 1;
    }
    String::from_utf16_lossy(std::slice::from_raw_parts(p.0, len))
}

unsafe fn socket_address_string(addr: &SOCKET_ADDRESS) -> String {
    if addr.lpSockaddr.is_null() {
        return String::new();
    }
    let sa = &*addr.lpSockaddr;
    if sa.sa_family == AF_INET {
        let inet = &*(addr.lpSockaddr as *const SOCKADDR_IN);
        let b = inet.sin_addr.S_un.S_un_b;
        format!("{}.{}.{}.{}", b.s_b1, b.s_b2, b.s_b3, b.s_b4)
    } else if sa.sa_family == AF_INET6 {
        let in6 = &*(addr.lpSockaddr as *const SOCKADDR_IN6);
        let bytes = in6.sin6_addr.u.Byte;
        let groups: Vec<String> = (0..8)
            .map(|i| {
                let hi = bytes[i * 2];
                let lo = bytes[i * 2 + 1];
                format!("{:x}", u16::from_be_bytes([hi, lo]))
            })
            .collect();
        groups.join(":")
    } else {
        String::new()
    }
}

macro_rules! collect_addresses {
    ($head:expr, $ty:ty) => {{
        let mut out: Vec<String> = Vec::new();
        let mut p: *mut $ty = $head;
        while !p.is_null() {
            let entry = &*p;
            let value = socket_address_string(&entry.Address);
            if !value.is_empty() {
                out.push(value);
            }
            p = entry.Next;
        }
        out
    }};
}

fn format_mac(bytes: &[u8], len: u32) -> String {
    let len = (len as usize).min(bytes.len());
    if len == 0 {
        return String::new();
    }
    bytes[..len]
        .iter()
        .map(|b| format!("{b:02X}"))
        .collect::<Vec<_>>()
        .join(":")
}

/// List all non-loopback adapters with their addresses, gateway and DNS.
pub fn query() -> Result<Vec<AdapterInfo>, String> {
    unsafe {
        // First pass: ask how large a buffer the enumeration needs.
        let mut size: u32 = 0;
        GetAdaptersAddresses(
            0, // AF_UNSPEC: return both IPv4 and IPv6 records
            GAA_FLAG_INCLUDE_GATEWAYS,
            None,
            None,
            &mut size,
        );

        if size == 0 {
            return Err("GetAdaptersAddresses reported no adapter data".into());
        }

        let mut buf = vec![0u8; size as usize];
        let rc = GetAdaptersAddresses(
            0,
            GAA_FLAG_INCLUDE_GATEWAYS,
            None,
            Some(buf.as_mut_ptr() as *mut IP_ADAPTER_ADDRESSES_LH),
            &mut size,
        );
        if rc != 0 {
            return Err(format!("GetAdaptersAddresses failed with code {rc}"));
        }

        let mut out: Vec<AdapterInfo> = Vec::new();
        let mut adapter: *mut IP_ADAPTER_ADDRESSES_LH = buf.as_mut_ptr() as *mut IP_ADAPTER_ADDRESSES_LH;

        while !adapter.is_null() {
            let entry = &*adapter;

            if entry.IfType != IF_TYPE_LOOPBACK {
                let status = match entry.OperStatus.0 {
                    1 => "up",
                    2 => "down",
                    _ => "unknown",
                };

                let addresses = collect_addresses!(entry.FirstUnicastAddress, IP_ADAPTER_UNICAST_ADDRESS_LH);
                let gateways = collect_addresses!(entry.FirstGatewayAddress, IP_ADAPTER_GATEWAY_ADDRESS_LH);
                let dns = collect_addresses!(entry.FirstDnsServerAddress, IP_ADAPTER_DNS_SERVER_ADDRESS_XP);

                out.push(AdapterInfo {
                    name: pwstr_to_string(entry.FriendlyName),
                    description: pwstr_to_string(entry.Description),
                    mac: format_mac(&entry.PhysicalAddress, entry.PhysicalAddressLength),
                    status: status.to_string(),
                    addresses,
                    gateways,
                    dns,
                    mtu: entry.Mtu,
                });
            }

            adapter = entry.Next;
        }

        out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
        Ok(out)
    }
}
