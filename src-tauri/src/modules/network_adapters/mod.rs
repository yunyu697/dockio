// Local network adapter enumeration, plus the one write this page offers:
// enabling / disabling a single network connection at the NDIS level.
//
// Reads use GetAdaptersAddresses (addresses, gateway, DNS) joined with
// GetIfTable2 (administrative state, interface index). The join key is the
// NetCfg instance GUID — the same string Windows uses for the connection, so
// the row the user picks is the row we act on.
//
// The write is per *connection*, not per physical device: this machine has one
// Wi-Fi PCI device behind three connections (WLAN 2 / 4 / 6), so a device-level
// toggle would hit rows the user never selected.

use std::collections::HashMap;
use std::os::windows::process::CommandExt;
use std::process::Command;

use serde::Serialize;
use windows::core::{GUID, PSTR, PWSTR};
use windows::Win32::NetworkManagement::IpHelper::{
    FreeMibTable, GetAdaptersAddresses, GetIfTable2, GAA_FLAG_INCLUDE_GATEWAYS,
    IP_ADAPTER_ADDRESSES_LH, IP_ADAPTER_DNS_SERVER_ADDRESS_XP, IP_ADAPTER_GATEWAY_ADDRESS_LH,
    IP_ADAPTER_UNICAST_ADDRESS_LH, MIB_IF_TABLE2,
};
use windows::Win32::Networking::WinSock::{
    SOCKADDR_IN, SOCKADDR_IN6, SOCKET_ADDRESS, AF_INET, AF_INET6,
};

/// One network connection surfaced to the UI.
#[derive(Debug, Clone, Serialize)]
pub struct AdapterInfo {
    /// Friendly name shown in Network Connections (e.g. "Wi-Fi").
    pub name: String,
    /// Adapter driver / description.
    pub description: String,
    /// NetCfg instance GUID, `{XXXXXXXX-...}`; unique per connection.
    pub guid: String,
    /// Interface index, the handle the write path needs.
    pub if_index: u32,
    /// Physical (MAC) address, colon-separated uppercase; empty when absent.
    pub mac: String,
    /// Administrative state: `up` | `down` | `testing` | `unknown`.
    pub admin: String,
    /// Operational state: `up` | `down` | `unknown`.
    pub status: String,
    /// Unicast IPv4 / IPv6 addresses assigned to the adapter.
    pub addresses: Vec<String>,
    /// Default gateway addresses. A connection that carries one is the one
    /// this machine is most likely online through — the UI says so in words.
    pub gateways: Vec<String>,
    /// Configured DNS server addresses.
    pub dns: Vec<String>,
    /// Maximum transmission unit in bytes; 0 when unavailable.
    pub mtu: u32,
}

/// What an enable / disable left behind.
#[derive(Debug, Clone, Serialize)]
pub struct AdapterOutcome {
    pub guid: String,
    pub name: String,
    /// `enable` | `disable`.
    pub action: String,
    pub admin_before: String,
    pub admin_after: String,
    /// True only when the re-read shows the state the caller asked for.
    pub applied: bool,
    pub waited_ms: u64,
}

/// Why a toggle did not happen or did not land.
#[derive(Debug, Clone, Serialize)]
pub struct AdapterFailure {
    pub code: String,
    pub detail: String,
}

impl AdapterFailure {
    fn new(code: &str, detail: impl Into<String>) -> Self {
        Self {
            code: code.to_string(),
            detail: detail.into(),
        }
    }
}

/// So `run_blocking` can hand back a join failure without a wrapper per command.
impl From<String> for AdapterFailure {
    fn from(detail: String) -> Self {
        Self::new("failed", detail)
    }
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

/// `AdapterName` is ANSI even on the wide struct; it is the NetCfg GUID string.
unsafe fn pstr_to_string(p: PSTR) -> String {
    if p.is_null() {
        return String::new();
    }
    let mut len = 0usize;
    while *p.0.add(len) != 0 {
        len += 1;
    }
    String::from_utf8_lossy(std::slice::from_raw_parts(p.0, len)).to_string()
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

fn admin_label(value: i32) -> String {
    match value {
        1 => "up".into(),
        2 => "down".into(),
        3 => "testing".into(),
        _ => "unknown".into(),
    }
}

/// GUID in the same `{XXXXXXXX-XXXX-...}` shape `AdapterName` uses, so the two
/// tables can be joined by string without caring about braces or case.
fn guid_string(g: &GUID) -> String {
    format!(
        "{{{:08X}-{:04X}-{:04X}-{:02X}{:02X}-{:02X}{:02X}{:02X}{:02X}{:02X}{:02X}}}",
        g.data1,
        g.data2,
        g.data3,
        g.data4[0],
        g.data4[1],
        g.data4[2],
        g.data4[3],
        g.data4[4],
        g.data4[5],
        g.data4[6],
        g.data4[7]
    )
}

/// `guid -> (admin, if_index)` straight from the interface table. Separate from
/// GetAdaptersAddresses because only this table exposes the administrative bit:
/// a connection the user disabled and one whose cable is unplugged both report
/// OperStatus down, and the two must not look alike on screen.
fn admin_states() -> HashMap<String, (String, u32)> {
    let mut map = HashMap::new();
    unsafe {
        let mut table: *mut MIB_IF_TABLE2 = std::ptr::null_mut();
        if GetIfTable2(&mut table).0 != 0 || table.is_null() {
            return map;
        }
        let rows = std::slice::from_raw_parts((*table).Table.as_ptr(), (*table).NumEntries as usize);
        for row in rows {
            map.insert(
                guid_string(&row.InterfaceGuid),
                (admin_label(row.AdminStatus.0), row.InterfaceIndex),
            );
        }
        FreeMibTable(table as *const _);
    }
    map
}

/// List all non-loopback connections with their address data and admin state.
pub fn query() -> Result<Vec<AdapterInfo>, String> {
    let states = admin_states();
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
        let mut adapter: *mut IP_ADAPTER_ADDRESSES_LH =
            buf.as_mut_ptr() as *mut IP_ADAPTER_ADDRESSES_LH;

        while !adapter.is_null() {
            let entry = &*adapter;

            if entry.IfType != IF_TYPE_LOOPBACK {
                let status = match entry.OperStatus.0 {
                    1 => "up",
                    2 => "down",
                    _ => "unknown",
                };

                let guid = pstr_to_string(entry.AdapterName).to_uppercase();
                let (admin, if_index) = states
                    .get(&guid)
                    .cloned()
                    .unwrap_or_else(|| {
                        ("unknown".to_string(), entry.Anonymous1.Anonymous.IfIndex)
                    });

                let addresses =
                    collect_addresses!(entry.FirstUnicastAddress, IP_ADAPTER_UNICAST_ADDRESS_LH);
                let gateways =
                    collect_addresses!(entry.FirstGatewayAddress, IP_ADAPTER_GATEWAY_ADDRESS_LH);
                let dns = collect_addresses!(entry.FirstDnsServerAddress, IP_ADAPTER_DNS_SERVER_ADDRESS_XP);

                out.push(AdapterInfo {
                    name: pwstr_to_string(entry.FriendlyName),
                    description: pwstr_to_string(entry.Description),
                    guid,
                    if_index,
                    mac: format_mac(&entry.PhysicalAddress, entry.PhysicalAddressLength),
                    admin: admin.to_string(),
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

/// Enable or disable one network connection and wait for the re-read to agree.
///
/// Elevation is checked before anything is spawned: without an elevated token
/// both `netsh` and `Disable-NetAdapter` answer with an unrelated message
/// ("No more data is available"), which would be shown to the user as if the
/// connection did not exist.
pub fn set_enabled(guid: &str, enabled: bool) -> Result<AdapterOutcome, AdapterFailure> {
    if !crate::modules::namespace_icons::is_elevated() {
        // Stop before spawning anything: as a non-admin PowerShell would only
        // give us an unrelated message, so the reason is decided here.
        return Err(AdapterFailure::new("denied", "not elevated"));
    }

    let before = query().map_err(|e| AdapterFailure::new("failed", e))?;
    let row = before
        .iter()
        .find(|a| a.guid.eq_ignore_ascii_case(guid))
        .ok_or_else(|| AdapterFailure::new("not_found", ""))?;

    let want = if enabled { "up" } else { "down" };
    if row.admin == want {
        return Err(AdapterFailure::new("same_state", ""));
    }

    let verb = if enabled {
        "Enable-NetAdapter"
    } else {
        "Disable-NetAdapter"
    };
    let script = format!("{verb} -InterfaceIndex {} -Confirm:$false", row.if_index);
    let output = Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", &script])
        .creation_flags(0x0800_0000) // CREATE_NO_WINDOW: never steal the desktop
        .output()
        .map_err(|e| AdapterFailure::new("failed", e.to_string()))?;

    if !output.status.success() {
        let text = String::from_utf8_lossy(&output.stderr);
        let detail = text.lines().map(str::trim).find(|l| !l.is_empty());
        let detail = detail.unwrap_or("").to_string();
        let denied = detail.contains("拒绝访问")
            || detail.to_lowercase().contains("access is denied")
            || detail.to_lowercase().contains("requires elevation");
        return Err(AdapterFailure::new(
            if denied { "denied" } else { "failed" },
            detail,
        ));
    }

    // The answer is the re-read, not the exit code.
    let mut waited_ms = 0u64;
    let mut admin_after = row.admin.clone();
    let mut applied = false;
    while waited_ms < 3000 {
        std::thread::sleep(std::time::Duration::from_millis(200));
        waited_ms += 200;
        let now = query().map_err(|e| AdapterFailure::new("failed", e))?;
        match now.iter().find(|a| a.guid.eq_ignore_ascii_case(guid)) {
            Some(now_row) => {
                admin_after = now_row.admin.clone();
                if admin_after == want {
                    applied = true;
                    break;
                }
            }
            // A disabled connection can drop out of the enumeration for a
            // moment; keep polling until the budget runs out.
            None => continue,
        }
    }

    Ok(AdapterOutcome {
        guid: row.guid.clone(),
        name: row.name.clone(),
        action: if enabled { "enable" } else { "disable" }.to_string(),
        admin_before: row.admin.clone(),
        admin_after,
        applied,
        waited_ms,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guid_shape_matches_adapter_name() {
        let g = GUID::from_u128(0x9CEB6C81A3534B35B0784CBEC428BD77);
        assert_eq!(guid_string(&g), "{9CEB6C81-A353-4B35-B078-4CBEC428BD77}");
    }

    #[test]
    fn admin_labels() {
        assert_eq!(admin_label(1), "up");
        assert_eq!(admin_label(2), "down");
        assert_eq!(admin_label(3), "testing");
        assert_eq!(admin_label(0), "unknown");
    }

    /// Writes what the machine actually reports so the off-screen probe measures
    /// real rows instead of a hand-written fixture.
    #[test]
    #[ignore]
    fn dump_adapter_snapshot() {
        let list = query().expect("query failed");
        let dir = std::path::PathBuf::from(std::env::var("TEMP").unwrap_or_default())
            .join("dockio-net");
        std::fs::create_dir_all(&dir).expect("mkdir");
        let path = dir.join("adapters.json");
        std::fs::write(&path, serde_json::to_string_pretty(&list).expect("json"))
            .expect("write");
        println!("wrote {} ({} rows)", path.display(), list.len());
    }

    /// Real machine: proves the join between the two tables lands, and that the
    /// write path says `denied` rather than a made-up reason when not elevated.
    #[test]
    #[ignore]
    fn real_adapter_smoke() {
        let started = std::time::Instant::now();
        let list = query().expect("query failed");
        println!("read took {} ms", started.elapsed().as_millis());
        println!("adapters: {}", list.len());
        let mut with_gateway = 0;
        for a in &list {
            if !a.gateways.is_empty() {
                with_gateway += 1;
            }
            println!(
                "{} | admin {} | oper {} | ifIndex {} | gw {} | guid {}",
                a.name,
                a.admin,
                a.status,
                a.if_index,
                a.gateways.join(","),
                a.guid
            );
        }
        let unique = {
            let mut g: Vec<&String> = list.iter().map(|a| &a.guid).collect();
            g.sort();
            g.dedup();
            g.len()
        };
        println!(
            "guids unique: {} of {} | with gateway: {} | elevated: {}",
            unique,
            list.len(),
            with_gateway,
            crate::modules::namespace_icons::is_elevated()
        );

        let target = list.iter().find(|a| a.admin == "up");
        if let Some(a) = target {
            let outcome = set_enabled(&a.guid, false);
            match outcome {
                Ok(o) => println!(
                    "disable '{}' -> applied {} ({} -> {}, {} ms)",
                    o.name, o.applied, o.admin_before, o.admin_after, o.waited_ms
                ),
                Err(e) => println!("disable '{}' -> {} / {}", a.name, e.code, e.detail),
            }
        }
        match set_enabled("{00000000-0000-0000-0000-000000000000}", false) {
            Ok(_) => println!("unknown guid -> ok?!"),
            Err(e) => println!("unknown guid -> {} / {}", e.code, e.detail),
        }
    }
}
