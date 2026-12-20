use serde::{Deserialize, Serialize};

/// Persisted application settings and automation rules.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppSettings {
    /// dark | light | system
    pub theme: String,
    /// zh-CN | en-US
    pub locale: String,
    /// uac | elevated
    pub elevation: String,
    /// Whether the user has explicitly picked an elevation mode. Until then,
    /// the default follows the install scope (machine-wide => elevated).
    #[serde(default)]
    pub elevation_chosen: bool,
    pub autostart: bool,
    pub rules: Vec<RuleConfig>,
    /// CLSIDs blocked from showing under This PC. The background guard removes
    /// matching HKCU entries on every poll; machine-wide entries need elevation.
    #[serde(default)]
    pub blocked_namespace: Vec<String>,
    /// 订阅的更新通道：alpha | beta | rc | stable。空串表示跟随当前构建所在
    /// 通道（装 Alpha 默认订 alpha），由 load_settings 补齐。
    #[serde(default)]
    pub update_channel: String,
}

impl Default for AppSettings {
    fn default() -> Self {
        const GB: i64 = 1024 * 1024 * 1024;
        const MB: i64 = 1024 * 1024;
        Self {
            theme: "dark".into(),
            locale: "zh-CN".into(),
            elevation: "uac".into(),
            elevation_chosen: false,
            autostart: false,
            blocked_namespace: Vec::new(),
            update_channel: String::new(),
            rules: vec![
                RuleConfig {
                    id: "rule-bin".into(),
                    enabled: true,
                    target: "recycle_bin".into(),
                    threshold_bytes: Some(2 * GB),
                    schedule: None,
                    action: "auto_execute".into(),
                },
                RuleConfig {
                    id: "rule-index".into(),
                    enabled: true,
                    target: "search_index".into(),
                    threshold_bytes: Some(5 * GB),
                    schedule: None,
                    action: "notify_only".into(),
                },
                RuleConfig {
                    id: "rule-thumb".into(),
                    enabled: true,
                    target: "thumbnail_cache".into(),
                    threshold_bytes: Some(300 * MB),
                    schedule: None,
                    action: "auto_execute".into(),
                },
            ],
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RuleConfig {
    pub id: String,
    pub enabled: bool,
    /// recycle_bin | search_index | thumbnail_cache | temp_files
    /// Only recycle_bin and thumbnail_cache have a background action; the rest
    /// are threshold alerts and are forced to `notify_only` by the UI.
    pub target: String,
    /// Threshold in bytes, when the metric is size-based.
    pub threshold_bytes: Option<i64>,
    /// Cron-like schedule, when time-based. Not evaluated by this build's
    /// scheduler (fixed 300s poll); the UI offers no entry for it.
    pub schedule: Option<String>,
    /// auto_execute | notify_only
    pub action: String,
}
