// Persisted traffic-monitor settings: personal MMDB / blacklist paths,
// notification rules and favorites. Stored next to Dockio's settings.json in
// the app data directory so the core settings schema stays untouched.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub const NOTIFY_LOG_LIMIT: usize = 30;

const SOUNDS: [&str; 4] = ["gulp", "pop", "swish", "none"];
const UNITS: [&str; 3] = ["bits", "bytes", "packets"];

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct GeneralSettings {
    pub country_mmdb: String,
    pub asn_mmdb: String,
    pub blacklist_path: String,
}

impl Default for GeneralSettings {
    fn default() -> Self {
        Self {
            country_mmdb: String::new(),
            asn_mmdb: String::new(),
            blacklist_path: String::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct NotifySettings {
    /// Total volume 0-100%.
    pub volume: u8,
    pub threshold_enabled: bool,
    /// "bits" | "bytes" | "packets"
    pub threshold_unit: String,
    /// Threshold value per second, expressed in the base unit above
    /// (bits/s, bytes/s or packets/s).
    pub threshold_value: f64,
    pub favorites_enabled: bool,
    pub blacklist_enabled: bool,
    /// "gulp" | "pop" | "swish" | "none"
    pub sound_threshold: String,
    pub sound_favorites: String,
    pub sound_blacklist: String,
    pub channel_system: bool,
    pub channel_tray_badge: bool,
    pub channel_center: bool,
    pub channel_sound: bool,
    pub webhook_enabled: bool,
    pub webhook_url: String,
}

impl Default for NotifySettings {
    fn default() -> Self {
        Self {
            volume: 70,
            threshold_enabled: false,
            threshold_unit: "bytes".to_string(),
            threshold_value: 1_000_000.0,
            favorites_enabled: false,
            blacklist_enabled: false,
            sound_threshold: "gulp".to_string(),
            sound_favorites: "pop".to_string(),
            sound_blacklist: "swish".to_string(),
            channel_system: true,
            channel_tray_badge: true,
            channel_center: true,
            channel_sound: true,
            webhook_enabled: false,
            webhook_url: String::new(),
        }
    }
}

impl NotifySettings {
    /// Strict validation used by the save command. Returns the normalized
    /// value (clamped volume, trimmed unit/sound).
    pub fn normalized(mut self) -> Result<Self, String> {
        self.threshold_unit = self.threshold_unit.trim().to_ascii_lowercase();
        if !UNITS.contains(&self.threshold_unit.as_str()) {
            return Err("数据阈值单位仅支持 bits / bytes / packets".to_string());
        }
        if !self.threshold_value.is_finite() || self.threshold_value < 0.0 {
            return Err("数据阈值必须是非负有限数值".to_string());
        }
        if self.threshold_enabled && self.threshold_value <= 0.0 {
            return Err("数据阈值必须大于 0".to_string());
        }
        if self.volume > 100 {
            self.volume = 100;
        }
        for sound in [
            &mut self.sound_threshold,
            &mut self.sound_favorites,
            &mut self.sound_blacklist,
        ] {
            *sound = sound.trim().to_ascii_lowercase();
            if !SOUNDS.contains(&sound.as_str()) {
                return Err("提示音仅支持 gulp / pop / swish / none".to_string());
            }
        }
        self.webhook_url = self.webhook_url.trim().to_string();
        if self.webhook_url.chars().count() > 2048 {
            return Err("Webhook URL 不能超过 2048 个字符".to_string());
        }
        if !self.webhook_url.is_empty() && !valid_webhook_url(&self.webhook_url) {
            return Err("Webhook URL 必须是 http:// 或 https:// 地址".to_string());
        }
        if self.webhook_enabled && self.webhook_url.is_empty() {
            return Err("启用远程 Webhook 前请先填写 URL".to_string());
        }
        Ok(self)
    }

    /// Lenient repair for values read from disk: a corrupt field falls back to
    /// the default instead of discarding the whole file.
    fn sanitize_loose(mut self) -> Self {
        let d = NotifySettings::default();
        if self.volume > 100 {
            self.volume = if self.volume == u8::MAX { d.volume } else { 100 };
        }
        self.threshold_unit = self.threshold_unit.trim().to_ascii_lowercase();
        if !UNITS.contains(&self.threshold_unit.as_str()) {
            self.threshold_unit = d.threshold_unit;
        }
        if !self.threshold_value.is_finite() || self.threshold_value < 0.0 {
            self.threshold_value = d.threshold_value;
        }
        if self.threshold_enabled && self.threshold_value <= 0.0 {
            self.threshold_value = d.threshold_value;
        }
        let fix_sound = |s: &mut String, fallback: &str| {
            let low = s.trim().to_ascii_lowercase();
            *s = if SOUNDS.contains(&low.as_str()) {
                low
            } else {
                fallback.to_string()
            };
        };
        fix_sound(&mut self.sound_threshold, &d.sound_threshold);
        fix_sound(&mut self.sound_favorites, &d.sound_favorites);
        fix_sound(&mut self.sound_blacklist, &d.sound_blacklist);
        self.webhook_url = self.webhook_url.trim().to_string();
        if self.webhook_url.chars().count() > 2048 || !valid_webhook_url(&self.webhook_url) {
            self.webhook_url.clear();
        }
        if self.webhook_enabled && self.webhook_url.is_empty() {
            self.webhook_enabled = false;
        }
        self
    }
}

/// Outbound webhook URLs are restricted to plain HTTP(S) with a host. No
/// credentials or whitespace are accepted so malformed values fail at save
/// time instead of surfacing as an opaque request error later.
fn valid_webhook_url(raw: &str) -> bool {
    if raw.trim() != raw || raw.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return false;
    }
    let Ok(url) = reqwest::Url::parse(raw) else {
        return false;
    };
    matches!(url.scheme(), "http" | "https")
        && url.host_str().map(|h| !h.is_empty()).unwrap_or(false)
        && url.username().is_empty()
        && url.password().is_none()
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Favorites {
    pub hosts: Vec<String>,
    pub services: Vec<String>,
    pub programs: Vec<String>,
}

impl Favorites {
    pub fn normalized(self) -> Result<Self, String> {
        let clean = |items: Vec<String>, label: &str| -> Result<Vec<String>, String> {
            let mut out: Vec<String> = Vec::new();
            for raw in items {
                let item = raw.trim();
                if item.is_empty() {
                    continue;
                }
                if item.chars().count() > 260 {
                    return Err(format!("收藏项 {label} 过长"));
                }
                if !out.iter().any(|x| x.eq_ignore_ascii_case(item)) {
                    out.push(item.to_string());
                }
                if out.len() > 128 {
                    return Err(format!("收藏项 {label} 数量超过 128 个"));
                }
            }
            Ok(out)
        };
        Ok(Favorites {
            hosts: clean(self.hosts, "hosts")?,
            services: clean(self.services, "services")?,
            programs: clean(self.programs, "programs")?,
        })
    }

    fn sanitize_loose(self) -> Self {
        self.normalized().unwrap_or_default()
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct TrafficSettingsFile {
    pub general: GeneralSettings,
    pub notify: NotifySettings,
    pub favorites: Favorites,
}

impl TrafficSettingsFile {
    fn sanitize_loose(self) -> Self {
        Self {
            general: GeneralSettings {
                country_mmdb: self.general.country_mmdb.trim().to_string(),
                asn_mmdb: self.general.asn_mmdb.trim().to_string(),
                blacklist_path: self.general.blacklist_path.trim().to_string(),
            },
            notify: self.notify.sanitize_loose(),
            favorites: self.favorites.sanitize_loose(),
        }
    }
}

/// `%APPDATA%\com.dockio.desktop\traffic-settings.json`.
pub fn default_settings_path() -> Result<PathBuf, String> {
    let appdata = std::env::var("APPDATA").map_err(|_| "无法定位应用数据目录".to_string())?;
    if appdata.trim().is_empty() {
        return Err("无法定位应用数据目录".to_string());
    }
    Ok(PathBuf::from(appdata)
        .join("com.dockio.desktop")
        .join("traffic-settings.json"))
}

/// Missing or corrupt files fall back to defaults; unreadable JSON is
/// reported as the default config rather than crashing the module.
pub fn load_settings_file(path: &Path) -> TrafficSettingsFile {
    let Ok(text) = std::fs::read_to_string(path) else {
        return TrafficSettingsFile::default();
    };
    match serde_json::from_str::<TrafficSettingsFile>(&text) {
        Ok(cfg) => cfg.sanitize_loose(),
        Err(_) => TrafficSettingsFile::default(),
    }
}

pub fn save_settings_file(path: &Path, cfg: &TrafficSettingsFile) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent).map_err(|e| format!("无法创建设置目录：{e}"))?;
        }
    }
    let json = serde_json::to_string_pretty(cfg).map_err(|e| format!("序列化设置失败：{e}"))?;
    let tmp = path.with_extension("json.tmp");
    if let Err(e) = std::fs::write(&tmp, json.as_bytes()) {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("写入设置失败：{e}"));
    }
    if let Err(e) = std::fs::rename(&tmp, path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("保存设置失败：{e}"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_path(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join("dockio-traffic-settings-tests");
        let _ = std::fs::create_dir_all(&dir);
        dir.join(name)
    }

    #[test]
    fn settings_round_trip_and_defaults() {
        let path = temp_path("round-trip.json");
        let mut cfg = TrafficSettingsFile::default();
        cfg.general.country_mmdb = "C:\\geo\\Country.mmdb".to_string();
        cfg.notify.threshold_enabled = true;
        cfg.notify.threshold_unit = "bits".to_string();
        cfg.notify.threshold_value = 8_000_000.0;
        cfg.favorites.hosts = vec!["example.com".to_string()];
        save_settings_file(&path, &cfg).expect("save");
        let back = load_settings_file(&path);
        assert_eq!(back, cfg);
        let _ = std::fs::remove_file(&path);
        // Missing file gives defaults instead of failing.
        let missing = load_settings_file(&temp_path("does-not-exist.json"));
        assert_eq!(missing, TrafficSettingsFile::default());
    }

    #[test]
    fn corrupt_settings_fall_back_to_default() {
        let path = temp_path("corrupt.json");
        std::fs::write(&path, b"{not json").unwrap();
        assert_eq!(load_settings_file(&path), TrafficSettingsFile::default());
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn notify_validation_rejects_bad_units_sounds_and_thresholds() {
        let mut s = NotifySettings::default();
        s.threshold_unit = "mbps".to_string();
        assert!(s.normalized().is_err());

        let mut s = NotifySettings::default();
        s.threshold_enabled = true;
        s.threshold_value = 0.0;
        assert!(s.normalized().is_err());

        let mut s = NotifySettings::default();
        s.threshold_value = -1.0;
        assert!(s.normalized().is_err());

        let mut s = NotifySettings::default();
        s.sound_favorites = "boom".to_string();
        assert!(s.normalized().is_err());

        let mut s = NotifySettings::default();
        s.volume = 200;
        s.threshold_unit = " Bytes ".to_string();
        s.sound_threshold = " POP ".to_string();
        let ok = s.normalized().expect("valid after normalization");
        assert_eq!(ok.volume, 100);
        assert_eq!(ok.threshold_unit, "bytes");
        assert_eq!(ok.sound_threshold, "pop");
    }

    #[test]
    fn webhook_validation_accepts_http_urls_and_rejects_bad_schemes() {
        let mut s = NotifySettings::default();
        s.webhook_enabled = true;
        assert!(s.clone().normalized().is_err(), "enabled webhook needs a URL");

        s.webhook_url = " https://example.com/hook ".into();
        let ok = s.normalized().expect("https url");
        assert_eq!(ok.webhook_url, "https://example.com/hook");

        for bad in [
            "ftp://example.com/hook",
            "example.com/hook",
            "https://",
            "https://user:pass@example.com/hook",
            "https://example.com/a b",
        ] {
            let mut s = NotifySettings::default();
            s.webhook_url = bad.into();
            assert!(s.normalized().is_err(), "must reject {bad}");
        }

        let mut disabled = NotifySettings::default();
        disabled.webhook_url = String::new();
        assert!(disabled.normalized().is_ok(), "disabled empty webhook is valid");
    }

    #[test]
    fn favorites_are_trimmed_deduped_and_limited() {
        let fav = Favorites {
            hosts: vec![
                " example.com ".into(),
                "EXAMPLE.COM".into(),
                "".into(),
                "a.test".into(),
            ],
            services: vec!["HTTPS".into()],
            programs: vec!["chrome.exe".into(), "Chrome.exe".into()],
        };
        let out = fav.normalized().expect("normalize");
        assert_eq!(out.hosts, vec!["example.com", "a.test"]);
        assert_eq!(out.programs, vec!["chrome.exe"]);

        let too_many = Favorites {
            hosts: (0..200).map(|i| format!("h{i}.test")).collect(),
            ..Default::default()
        };
        assert!(too_many.normalized().is_err());
    }
}
