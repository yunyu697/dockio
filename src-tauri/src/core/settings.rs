// Persisted application settings and automation rules, backed by the
// tauri-plugin-store JSON file. A missing or corrupt record falls back to the
// built-in defaults instead of failing startup.

use crate::core::config::AppSettings;
use serde_json::Value;
use tauri::AppHandle;
use tauri_plugin_store::StoreExt;

const STORE_PATH: &str = "settings.json";
const SETTINGS_KEY: &str = "settings";

/// 二进制到底是从哪跑起来的。真机实测过一件事：安装在 Program Files 的机器级
/// 副本、装在 %LOCALAPPDATA%\Programs 的当前用户副本、以及从任意目录直接跑的
/// 便携副本，界面里原来的「机器级 / 当前用户」二选一会把便携运行说成「当前用户
/// 安装」，属于把猜测当事实。所以这里分三档，界面照实说。
pub fn install_kind() -> &'static str {
    let Ok(exe) = std::env::current_exe() else {
        return "portable";
    };
    let local = std::env::var("LOCALAPPDATA").unwrap_or_default();
    kind_of(&exe.to_string_lossy(), &local)
}

fn kind_of(exe_path: &str, local_appdata: &str) -> &'static str {
    let path = exe_path.to_lowercase();
    if path.starts_with(r"c:\program files\") || path.starts_with(r"c:\program files (x86)\") {
        return "machine";
    }
    let local = local_appdata.to_lowercase();
    if !local.is_empty() && path.starts_with(&format!(r"{local}\programs\")) {
        return "user";
    }
    "portable"
}

/// Whether the current binary lives under Program Files, i.e. it was installed
/// machine-wide (perMachine) rather than per-user under %LOCALAPPDATA%.
pub fn installed_machine_wide() -> bool {
    install_kind() == "machine"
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

    #[test]
    fn install_kind_separates_machine_user_and_portable() {
        let local = r"C:\Users\Tyler Zhang\AppData\Local";
        assert_eq!(
            kind_of(r"C:\Program Files\Dockio\dockio.exe", local),
            "machine"
        );
        assert_eq!(
            kind_of(
                r"C:\Users\Tyler Zhang\AppData\Local\Programs\Dockio\dockio.exe",
                local
            ),
            "user"
        );
        // 便携运行不能被冒充成「当前用户安装」。
        assert_eq!(
            kind_of(r"D:\cargo-target\dockio\release\dockio.exe", local),
            "portable"
        );
    }
}
