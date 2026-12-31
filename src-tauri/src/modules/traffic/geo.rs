// Local offline GeoIP / ASN / IP-blacklist lookups. Nothing here touches the
// network: MMDB files are read-only local databases and the blacklist is a
// plain text file with one IP or CIDR per line.

use super::settings::GeneralSettings;
use maxminddb::{geoip2, Reader};
use serde::Serialize;
use std::collections::HashMap;
use std::net::IpAddr;
use std::path::Path;
use time::OffsetDateTime;

#[derive(Debug, Clone, Default, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct GeoInfo {
    pub country_code: String,
    pub country_name: String,
    pub asn: u32,
    pub asn_org: String,
    pub blacklisted: bool,
}

#[derive(Debug, Clone, Default, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct GeoDbStatus {
    pub path: String,
    pub loaded: bool,
    pub error: String,
    /// File modification date `YYYY-MM-DD` for MMDB files; empty otherwise.
    pub updated_date: String,
    /// Number of imported entries (blacklist only).
    pub count: usize,
}

#[derive(Debug, Clone, Default)]
pub struct Blacklist {
    v4: HashMap<u8, Vec<u32>>,
    v6: HashMap<u8, Vec<u128>>,
    count: usize,
}

impl Blacklist {
    pub fn parse_file(path: &str) -> Result<Self, String> {
        let text = std::fs::read_to_string(path).map_err(|e| format!("无法读取黑名单文件：{e}"))?;
        Self::parse_str(&text)
    }

    pub fn parse_str(text: &str) -> Result<Self, String> {
        let mut bl = Blacklist::default();
        for (idx, raw) in text.lines().enumerate() {
            let lineno = idx + 1;
            let line = raw.split('#').next().unwrap_or("").trim();
            if line.is_empty() {
                continue;
            }
            let (ip_part, prefix_part) = match line.split_once('/') {
                Some((ip, p)) => (ip.trim(), Some(p.trim())),
                None => (line, None),
            };
            let ip: IpAddr = ip_part
                .parse()
                .map_err(|_| format!("黑名单第 {lineno} 行无法解析：{line}"))?;
            match ip {
                IpAddr::V4(v4) => {
                    let prefix = match prefix_part {
                        Some(p) => p
                            .parse::<u8>()
                            .map_err(|_| format!("黑名单第 {lineno} 行前缀无效：{line}"))?,
                        None => 32,
                    };
                    if prefix > 32 {
                        return Err(format!("黑名单第 {lineno} 行前缀超出范围：{line}"));
                    }
                    let base = u32::from(v4);
                    let masked = if prefix == 0 {
                        0
                    } else {
                        base & (u32::MAX << (32 - prefix))
                    };
                    bl.v4.entry(prefix).or_default().push(masked);
                }
                IpAddr::V6(v6) => {
                    let prefix = match prefix_part {
                        Some(p) => p
                            .parse::<u8>()
                            .map_err(|_| format!("黑名单第 {lineno} 行前缀无效：{line}"))?,
                        None => 128,
                    };
                    if prefix > 128 {
                        return Err(format!("黑名单第 {lineno} 行前缀超出范围：{line}"));
                    }
                    let base = u128::from(v6);
                    let masked = if prefix == 0 {
                        0
                    } else {
                        base & (u128::MAX << (128 - prefix))
                    };
                    bl.v6.entry(prefix).or_default().push(masked);
                }
            }
            bl.count += 1;
        }
        Ok(bl)
    }

    pub fn count(&self) -> usize {
        self.count
    }

    pub fn is_blacklisted(&self, ip: IpAddr) -> bool {
        let ip = match ip {
            IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
                Some(v4) => IpAddr::V4(v4),
                None => IpAddr::V6(v6),
            },
            other => other,
        };
        match ip {
            IpAddr::V4(v4) => {
                let n = u32::from(v4);
                self.v4.iter().any(|(len, nets)| {
                    let mask = if *len == 0 {
                        0
                    } else {
                        u32::MAX << (32 - *len)
                    };
                    let target = n & mask;
                    nets.iter().any(|x| *x == target)
                })
            }
            IpAddr::V6(v6) => {
                let n = u128::from(v6);
                self.v6.iter().any(|(len, nets)| {
                    let mask = if *len == 0 {
                        0
                    } else {
                        u128::MAX << (128 - *len)
                    };
                    let target = n & mask;
                    nets.iter().any(|x| *x == target)
                })
            }
        }
    }
}

pub struct GeoStore {
    country: Option<Reader<Vec<u8>>>,
    asn: Option<Reader<Vec<u8>>>,
    blacklist: Blacklist,
}

impl Default for GeoStore {
    fn default() -> Self {
        Self {
            country: None,
            asn: None,
            blacklist: Blacklist::default(),
        }
    }
}

fn load_country_reader(path: &str) -> Result<Reader<Vec<u8>>, String> {
    let p = Path::new(path);
    if !p.is_file() {
        return Err("文件不存在".to_string());
    }
    let reader = Reader::open_readfile(p).map_err(|e| format!("无法读取 MMDB：{e}"))?;
    let db = reader.metadata().database_type.to_ascii_uppercase();
    if !(db.contains("COUNTRY") || db.contains("CITY")) {
        return Err(format!("不是国家/地区数据库（{db}）"));
    }
    Ok(reader)
}

fn load_asn_reader(path: &str) -> Result<Reader<Vec<u8>>, String> {
    let p = Path::new(path);
    if !p.is_file() {
        return Err("文件不存在".to_string());
    }
    let reader = Reader::open_readfile(p).map_err(|e| format!("无法读取 MMDB：{e}"))?;
    let db = reader.metadata().database_type.to_ascii_uppercase();
    if !db.contains("ASN") {
        return Err(format!("不是 ASN 数据库（{db}）"));
    }
    Ok(reader)
}

/// Strict validation used when saving general settings: every non-empty path
/// must exist and parse as the expected file kind.
pub fn validate_general(general: &GeneralSettings) -> Result<(), String> {
    let country = general.country_mmdb.trim();
    if !country.is_empty() {
        load_country_reader(country).map_err(|e| format!("国家/地区 MMDB 无效：{e}"))?;
    }
    let asn = general.asn_mmdb.trim();
    if !asn.is_empty() {
        load_asn_reader(asn).map_err(|e| format!("ASN MMDB 无效：{e}"))?;
    }
    let bl = general.blacklist_path.trim();
    if !bl.is_empty() {
        Blacklist::parse_file(bl).map_err(|e| format!("IP 黑名单文件无效：{e}"))?;
    }
    Ok(())
}

fn file_date(path: &str) -> String {
    std::fs::metadata(path)
        .ok()
        .and_then(|m| m.modified().ok())
        .map(|t| {
            let dt = OffsetDateTime::from(t);
            format!("{:04}-{:02}-{:02}", dt.year(), dt.month() as u8, dt.day())
        })
        .unwrap_or_default()
}

pub fn country_status(path: &str) -> GeoDbStatus {
    let path = path.trim();
    let mut status = GeoDbStatus {
        path: path.to_string(),
        ..Default::default()
    };
    if path.is_empty() {
        return status;
    }
    match load_country_reader(path) {
        Ok(_) => {
            status.loaded = true;
            status.updated_date = file_date(path);
        }
        Err(e) => status.error = e,
    }
    status
}

pub fn asn_status(path: &str) -> GeoDbStatus {
    let path = path.trim();
    let mut status = GeoDbStatus {
        path: path.to_string(),
        ..Default::default()
    };
    if path.is_empty() {
        return status;
    }
    match load_asn_reader(path) {
        Ok(_) => {
            status.loaded = true;
            status.updated_date = file_date(path);
        }
        Err(e) => status.error = e,
    }
    status
}

pub fn blacklist_status(path: &str) -> GeoDbStatus {
    let path = path.trim();
    let mut status = GeoDbStatus {
        path: path.to_string(),
        ..Default::default()
    };
    if path.is_empty() {
        return status;
    }
    match Blacklist::parse_file(path) {
        Ok(bl) => {
            status.loaded = true;
            status.count = bl.count();
            status.updated_date = file_date(path);
        }
        Err(e) => status.error = e,
    }
    status
}

impl GeoStore {
    /// Best-effort loader for starting a capture: a broken optional database
    /// never blocks packet capture; the settings view reports the error.
    pub fn load_lenient(general: &GeneralSettings) -> Self {
        let country = {
            let p = general.country_mmdb.trim();
            if p.is_empty() {
                None
            } else {
                load_country_reader(p).ok()
            }
        };
        let asn = {
            let p = general.asn_mmdb.trim();
            if p.is_empty() {
                None
            } else {
                load_asn_reader(p).ok()
            }
        };
        let blacklist = {
            let p = general.blacklist_path.trim();
            if p.is_empty() {
                Blacklist::default()
            } else {
                Blacklist::parse_file(p).unwrap_or_default()
            }
        };
        Self {
            country,
            asn,
            blacklist,
        }
    }

    pub fn lookup(&self, ip_str: &str) -> GeoInfo {
        let mut info = GeoInfo::default();
        let Ok(ip) = ip_str.parse::<IpAddr>() else {
            return info;
        };
        if let Some(reader) = &self.country {
            if let Ok(res) = reader.lookup(ip) {
                if let Ok(Some(record)) = res.decode::<geoip2::Country>() {
                    let data = if record.country.iso_code.is_some() {
                        &record.country
                    } else {
                        &record.registered_country
                    };
                    if let Some(code) = data.iso_code {
                        info.country_code = code.to_ascii_uppercase();
                    }
                    if let Some(name) = data.names.english.or(data.names.simplified_chinese) {
                        info.country_name = name.to_string();
                    }
                }
            }
        }
        if let Some(reader) = &self.asn {
            if let Ok(res) = reader.lookup(ip) {
                if let Ok(Some(record)) = res.decode::<geoip2::Asn>() {
                    info.asn = record.autonomous_system_number.unwrap_or(0);
                    info.asn_org = record
                        .autonomous_system_organization
                        .unwrap_or("")
                        .to_string();
                }
            }
        }
        info.blacklisted = self.blacklist.is_blacklisted(ip);
        info
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{Ipv4Addr, Ipv6Addr};

    #[test]
    fn blacklist_parses_single_ips_cidrs_and_comments() {
        let text = "# comment\n\n1.2.3.4\n10.0.0.0/8  # lan\n2001:db8::/32\n::1\n";
        let bl = Blacklist::parse_str(text).expect("parse");
        assert_eq!(bl.count(), 4);
        assert!(bl.is_blacklisted("1.2.3.4".parse().unwrap()));
        assert!(!bl.is_blacklisted("1.2.3.5".parse().unwrap()));
        assert!(bl.is_blacklisted("10.255.1.9".parse().unwrap()));
        assert!(!bl.is_blacklisted("11.0.0.1".parse().unwrap()));
        assert!(bl.is_blacklisted("2001:db8:1::5".parse().unwrap()));
        assert!(!bl.is_blacklisted("2001:db9::1".parse().unwrap()));
        assert!(bl.is_blacklisted("::1".parse().unwrap()));
        // IPv4-mapped IPv6 form must match IPv4 entries.
        let mapped: Ipv6Addr = "::ffff:1.2.3.4".parse().unwrap();
        assert!(bl.is_blacklisted(IpAddr::V6(mapped)));
    }

    #[test]
    fn blacklist_rejects_invalid_lines_with_line_number() {
        let err = Blacklist::parse_str("1.2.3.4\nnot-an-ip\n").unwrap_err();
        assert!(err.contains("第 2 行"), "{err}");
        let err = Blacklist::parse_str("10.0.0.0/33\n").unwrap_err();
        assert!(err.contains("前缀"), "{err}");
    }

    #[test]
    fn empty_or_missing_geo_files_report_unloaded_status() {
        let empty = country_status("");
        assert!(!empty.loaded);
        assert!(empty.error.is_empty());
        let missing = asn_status("Z:\\definitely\\missing.mmdb");
        assert!(!missing.loaded);
        assert!(!missing.error.is_empty());
        let bad_bl = blacklist_status("Z:\\definitely\\missing.txt");
        assert!(!bad_bl.loaded);
        assert!(bad_bl.error.contains("无法读取"));
    }

    #[test]
    fn validate_general_rejects_wrong_or_missing_files() {
        let mut g = GeneralSettings::default();
        assert!(validate_general(&g).is_ok());
        g.country_mmdb = "Z:\\nope.mmdb".to_string();
        let err = validate_general(&g).unwrap_err();
        assert!(err.contains("国家/地区 MMDB"), "{err}");
        g.country_mmdb.clear();
        g.asn_mmdb = "Z:\\nope.mmdb".to_string();
        let err = validate_general(&g).unwrap_err();
        assert!(err.contains("ASN MMDB"), "{err}");
        g.asn_mmdb.clear();
        let path = std::env::temp_dir().join("dockio-traffic-bl-validate.txt");
        std::fs::write(&path, "bad-line\n").unwrap();
        g.blacklist_path = path.to_string_lossy().into_owned();
        let err = validate_general(&g).unwrap_err();
        assert!(err.contains("IP 黑名单"), "{err}");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn empty_store_lookup_returns_neutral_info() {
        let store = GeoStore::default();
        let info = store.lookup("8.8.8.8");
        assert_eq!(info, GeoInfo::default());
        let info = store.lookup("not-an-ip");
        assert_eq!(info, GeoInfo::default());
        // A valid IPv4 address parsed from string must work even without DBs.
        let _ = Ipv4Addr::new(127, 0, 0, 1);
    }

    /// Real MMDB verification: point the two env vars at MaxMind's public
    /// test databases (run with `--ignored --nocapture`).
    #[test]
    #[ignore = "needs DOCKIO_TEST_COUNTRY_MMDB / DOCKIO_TEST_ASN_MMDB"]
    fn live_mmdb_lookup_from_env() {
        let country = std::env::var("DOCKIO_TEST_COUNTRY_MMDB").unwrap_or_default();
        let asn = std::env::var("DOCKIO_TEST_ASN_MMDB").unwrap_or_default();
        if country.is_empty() || asn.is_empty() {
            println!("skip: MMDB env vars not set");
            return;
        }
        let g = GeneralSettings {
            country_mmdb: country,
            asn_mmdb: asn,
            blacklist_path: String::new(),
        };
        validate_general(&g).expect("validate mmdb files");
        assert!(country_status(&g.country_mmdb).loaded);
        assert!(asn_status(&g.asn_mmdb).loaded);
        let store = GeoStore::load_lenient(&g);
        let info = store.lookup("81.2.69.142");
        println!("81.2.69.142 => {info:?}");
        assert!(!info.country_code.is_empty(), "expected country code: {info:?}");
        assert!(!info.country_name.is_empty(), "expected country name: {info:?}");
        let info2 = store.lookup("1.128.0.1");
        println!("1.128.0.1 => {info2:?}");
        assert!(info2.asn > 0, "expected ASN: {info2:?}");
        assert!(!info2.asn_org.is_empty(), "expected ASN org: {info2:?}");
    }
}
