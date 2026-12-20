// Persisted application settings and automation rules, backed by the
// tauri-plugin-store JSON file. A missing or corrupt record falls back to the
// built-in defaults instead of failing startup.

use crate::core::config::AppSettings;
use serde_json::Value;
use tauri::AppHandle;
use tauri_plugin_store::StoreExt;

const STORE_PATH: &str = "settings.json";
const SETTINGS_KEY: &str = "settings";

/// Whether the current binary lives under Program Files, i.e. it was installed
/// machine-wide (perMachine) rather than per-user under %LOCALAPPDATA%.
pub fn installed_machine_wide() -> bool {
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    let path = exe.to_string_lossy().to_lowercase();
    path.starts_with(r"c:\program files\") || path.starts_with(r"c:\program files (x86)\")
}

/// Fill the elevation default from the install scope when the user has not
/// picked a mode explicitly yet. Machine-wide installs default to elevated.
/// 同理，没选过更新通道时跟随当前构建所在的通道。
pub fn apply_install_defaults(mut settings: AppSettings) -> AppSettings {
    if !settings.elevation_chosen {
        settings.elevation = if installed_machine_wide() {
            "elevated".into()
        } else {
            "uac".into()
        };
    }
    // 通道只认 test / stable；旧版存过 alpha、beta、rc 的一律归到测试版，
    // 否则拼出来的清单地址会 404。
    if !crate::core::updater::CHANNELS.contains(&settings.update_channel.as_str()) {
        settings.update_channel = crate::core::updater::build_channel().to_string();
    }
    settings
}

/// Load settings from the store; defaults when absent or unreadable.
pub fn load_settings(app: &AppHandle) -> AppSettings {
    let Ok(store) = app.store(STORE_PATH) else {
        return apply_install_defaults(AppSettings::default());
    };
    let settings = match store.get(SETTINGS_KEY) {
        Some(value) => serde_json::from_value::<AppSettings>(value.clone()).unwrap_or_default(),
        None => AppSettings::default(),
    };
    apply_install_defaults(settings)
}

/// Write settings to the store and flush to disk.
pub fn save_settings(app: &AppHandle, mut settings: AppSettings) -> Result<(), String> {
    // Any persisted settings write counts as an explicit elevation choice, so
    // the install-scope default no longer overrides it on later launches.
    settings.elevation_chosen = true;
    let store = app.store(STORE_PATH).map_err(|e| e.to_string())?;
    let value: Value = serde_json::to_value(&settings).map_err(|e| e.to_string())?;
    store.set(SETTINGS_KEY, value);
    store.save().map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_round_trips_through_json() {
        let original = AppSettings::default();
        let value = serde_json::to_value(&original).expect("serialize");
        let back: AppSettings = serde_json::from_value(value).expect("deserialize");
        assert_eq!(back.rules.len(), original.rules.len());
        assert_eq!(back.rules[0].target, original.rules[0].target);
    }
}
