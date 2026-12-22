// Persisted application settings and automation rules, backed by the
// tauri-plugin-store JSON file. A missing or corrupt record falls back to the
// built-in defaults instead of failing startup.

use crate::core::config::{AppSettings, RuleConfig};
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
    let loaded = match store.get(SETTINGS_KEY) {
        Some(value) => serde_json::from_value::<AppSettings>(value.clone()).unwrap_or_default(),
        None => AppSettings::default(),
    };
    // 老版本把三条规则以 enabled + auto_execute 写进了 store。用户从没点过任何
    // 开关，升级后却会继续删他的回收站和缩略图缓存，所以这里按内容识别一次旧默认，
    // 原地降级成「不启用 + 只提醒」并回写。识别按内容而不是版本号，前端把设置整块
    // 回传时也不会把已经降级过的配置再当成旧默认。
    let mut settings = loaded;
    if is_legacy_auto_rules(&settings.rules) {
        for rule in &mut settings.rules {
            rule.enabled = false;
            rule.action = "notify_only".into();
        }
        let _ = write_settings(app, &settings);
    }
    apply_install_defaults(settings)
}

/// 旧默认规则的指纹：三条全开，其中回收站与缩略图缓存是 `auto_execute`。
fn is_legacy_auto_rules(rules: &[RuleConfig]) -> bool {
    rules.len() == 3
        && rules.iter().all(|r| r.enabled)
        && rules
            .iter()
            .any(|r| r.id == "rule-bin" && r.action == "auto_execute")
        && rules
            .iter()
            .any(|r| r.id == "rule-thumb" && r.action == "auto_execute")
        && rules.iter().any(|r| r.id == "rule-index")
}

/// 原样写回设置，不掺任何「这算不算用户明确选择」的副作用。
fn write_settings(app: &AppHandle, settings: &AppSettings) -> Result<(), String> {
    let store = app.store(STORE_PATH).map_err(|e| e.to_string())?;
    let value: Value = serde_json::to_value(settings).map_err(|e| e.to_string())?;
    store.set(SETTINGS_KEY, value);
    store.save().map_err(|e| e.to_string())
}

/// Write settings to the store and flush to disk.
pub fn save_settings(app: &AppHandle, mut settings: AppSettings) -> Result<(), String> {
    // 规则表在这里过一道守卫：两条目录规则盯同一个目录会被拒（同一个目录
    // 备两批 = 用户看两遍同一件事，删的却是同一批文件）。前端也拦，但 JSON
    // 能直接改，守卫不能只活在界面上。
    crate::core::config::validate_rules(&settings.rules)?;
    // Any persisted settings write counts as an explicit elevation choice, so
    // the install-scope default no longer overrides it on later launches.
    settings.elevation_chosen = true;
    write_settings(app, &settings)
}

/// 只改一条规则的开关。返回 `Some(是否真的改了)`，规则不存在时返回 `None`。
///
/// 体检页要给「规则·停用」的目录一个就地打开的出口，但开的时候不能顺手改别的：
/// 其它规则原样、动作与阈值原样、提权选择与主题原样——打开的是用户当初配的那条。
pub fn apply_rule_enabled(rules: &mut [RuleConfig], id: &str, enabled: bool) -> Option<bool> {
    let rule = rules.iter_mut().find(|r| r.id == id)?;
    if rule.enabled == enabled {
        return Some(false);
    }
    rule.enabled = enabled;
    Some(true)
}

/// 打开或关闭一条规则并回写。轻量 store 写，刻意不走 `save_settings`：
/// 改一个开关不等于用户重新选了提权方式，也不该在这里产生任何额外副作用。
pub fn set_rule_enabled(app: &AppHandle, id: &str, enabled: bool) -> Result<bool, String> {
    let mut settings = load_settings(app);
    match apply_rule_enabled(&mut settings.rules, id, enabled) {
        None => Err(format!("没有找到这条规则：{id}")),
        Some(false) => Ok(false),
        Some(true) => {
            write_settings(app, &settings)?;
            Ok(true)
        }
    }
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
    fn default_rules_never_auto_delete() {
        let settings = AppSettings::default();
        assert!(!settings.rules.is_empty());
        for rule in &settings.rules {
            assert!(!rule.enabled, "{} 默认不能是启用态", rule.id);
            assert_eq!(rule.action, "notify_only", "{} 默认不能自动执行", rule.id);
        }
    }

    #[test]
    fn legacy_auto_rules_are_detected_and_downgraded() {
        let mut legacy = AppSettings::default().rules.clone();
        for rule in &mut legacy {
            rule.enabled = true;
        }
        legacy[0].action = "auto_execute".into();
        legacy[2].action = "auto_execute".into();
        assert!(is_legacy_auto_rules(&legacy));

        for rule in &mut legacy {
            rule.enabled = false;
            rule.action = "notify_only".into();
        }
        // 降级一次之后就不再是旧默认，重复加载不会反复触发。
        assert!(!is_legacy_auto_rules(&legacy));
    }

    #[test]
    fn user_enabled_rule_is_not_treated_as_legacy() {
        // 用户自己只开了一条：不是旧默认指纹，不能被动关掉。
        let mut own = AppSettings::default().rules.clone();
        own[1].enabled = true;
        assert!(!is_legacy_auto_rules(&own));
    }

    #[test]
    fn rule_enable_touches_only_the_named_rule() {
        let mut rules = AppSettings::default().rules.clone();
        let target = rules[0].id.clone();
        // 邻居规则逐字段留底：改开关最容易犯的错就是顺手把整表重写。
        let neighbour = &rules[1];
        let snapshot = (
            neighbour.id.clone(),
            neighbour.enabled,
            neighbour.target.clone(),
            neighbour.action.clone(),
            neighbour.path.clone(),
            neighbour.threshold_bytes,
        );

        assert_eq!(apply_rule_enabled(&mut rules, &target, true), Some(true));
        assert!(rules[0].enabled);
        let after = &rules[1];
        assert_eq!(
            (
                after.id.clone(),
                after.enabled,
                after.target.clone(),
                after.action.clone(),
                after.path.clone(),
                after.threshold_bytes,
            ),
            snapshot,
            "别的规则不能被带动"
        );
        // 已经是目标值：不重复写盘。
        assert_eq!(apply_rule_enabled(&mut rules, &target, true), Some(false));
        // 找不到就是找不到，不能静默成功。
        assert_eq!(apply_rule_enabled(&mut rules, "rule-nope", true), None);
        assert_eq!(rules.len(), AppSettings::default().rules.len());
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
