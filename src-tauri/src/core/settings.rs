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
    // 旧版只有打开次数，没有时间顺序：第一次加载时按次数补出最近列表并打标，
    // 只补一次。之后即使用户把最近使用全部移除，也不会在下次启动又回流。
    if !settings.tool_recent_seeded {
        settings.tool_recent_seeded = true;
        if settings.tool_recent.is_empty() && !settings.tool_use.is_empty() {
            settings.tool_recent = crate::core::config::seed_tool_recent(&settings.tool_use);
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
    // 被删掉的规则，把它的越线历史一起清掉：留着不但占地方，还会在同名新规则
    // 复用 id 时冒充「这条规则历史越线 N 次」。
    let before = load_settings(app);
    for old in &before.rules {
        if !settings.rules.iter().any(|r| r.id == old.id) {
            crate::core::rule_history::forget(app, &old.id);
        }
    }
    // Any persisted settings write counts as an explicit elevation choice, so
    // the install-scope default no longer overrides it on later launches.
    settings.elevation_chosen = true;
    write_settings(app, &settings)
}

/// 记一次「打开过这个工具」，返回最新的计数表。网格的「最近用过」排序读它。
///
/// 刻意不走 `save_settings`：那条路会把 `elevation_chosen` 置 true（用户只是点开
/// 一个工具，不该被理解成选定了提权方式），还要跑一遍规则表校验。这里只搬计数。
pub fn bump_tool_use(
    app: &AppHandle,
    view: &str,
) -> Result<std::collections::BTreeMap<String, u32>, String> {
    let mut settings = load_settings(app);
    if view.is_empty() || view.len() > 48 {
        return Ok(settings.tool_use);
    }
    let next = settings
        .tool_use
        .get(view)
        .copied()
        .unwrap_or(0)
        .saturating_add(1)
        .min(99_999);
    settings.tool_use.insert(view.to_string(), next);
    crate::core::config::remember_tool_recent(&mut settings.tool_recent, view);
    settings.tool_recent_seeded = true;
    // 键最多留 64 个：TOOLS 只有 34 个视图，余量留给改过名的旧键。再多就是脏数据，
    // 按最小计数先扔——否则 settings.json 会无限长，而这个表只影响一种排序。
    while settings.tool_use.len() > 64 {
        let victim = settings
            .tool_use
            .iter()
            .min_by_key(|(_, n)| **n)
            .map(|(k, _)| k.clone());
        match victim {
            Some(key) => {
                settings.tool_use.remove(&key);
            }
            None => break,
        }
    }
    write_settings(app, &settings)?;
    Ok(settings.tool_use)
}

/// 保存仪表盘右侧自定义固定工具，返回规范化后的顺序（去重、上限 3）。
///
/// 单独写路径：只搬这一项，不把 `elevation_chosen` 置 true，也不重跑规则校验。
pub fn set_quick_tools(app: &AppHandle, views: Vec<String>) -> Result<Vec<String>, String> {
    let mut settings = load_settings(app);
    let next = crate::core::config::sanitize_quick_tools(&views);
    if settings.quick_tools != next {
        settings.quick_tools = next.clone();
        write_settings(app, &settings)?;
    }
    Ok(next)
}

/// 从仪表盘「最近使用」里移除一个工具；不改它在网格里的使用次数。
pub fn forget_recent_tool(app: &AppHandle, view: &str) -> Result<Vec<String>, String> {
    let mut settings = load_settings(app);
    let before = settings.tool_recent.len();
    settings.tool_recent.retain(|item| item != view);
    settings.tool_recent_seeded = true;
    if settings.tool_recent.len() != before {
        write_settings(app, &settings)?;
    }
    Ok(settings.tool_recent)
}

/// 打开或关闭**一个目标下**的所有规则。返回真的变了的条数。
///
/// 体检表里「配了没跑」最常见的原因就是这一组规则全被停着，而它们往往不止一条。
/// 一条条点太慢，也没必要：同一个目标的多条规则对用户是一个决定。只动开关，
/// 动作与阈值原样保留——阈值还没被这轮体检验证过，不能顺手改。
pub fn apply_target_enabled(rules: &mut [RuleConfig], target: &str, enabled: bool) -> usize {
    let mut changed = 0;
    for rule in rules.iter_mut().filter(|r| r.target == target) {
        if rule.enabled != enabled {
            rule.enabled = enabled;
            changed += 1;
        }
    }
    changed
}

pub fn set_target_rules_enabled(
    app: &AppHandle,
    target: &str,
    enabled: bool,
) -> Result<usize, String> {
    let mut settings = load_settings(app);
    let changed = apply_target_enabled(&mut settings.rules, target, enabled);
    if changed > 0 {
        write_settings(app, &settings)?;
    }
    Ok(changed)
}

/// 改一个目标下所有规则的动作。
///
/// 两条守卫是必要的：动作只认这两个值；目标本身没有后台动作时，「自动执行」直接拒。
/// 存下去的话它会变成一条**永远不会动**的配置，界面却显示「已自动执行」——
/// 正是 Alpha9 花一整轮修掉的那种假象，不能从写入口再放回来。
pub fn apply_target_action(
    rules: &mut [RuleConfig],
    target: &str,
    action: &str,
) -> Result<usize, String> {
    match action {
        "auto_execute" | "notify_only" => {}
        other => return Err(format!("未知的动作：{other}")),
    }
    if action == "auto_execute" && !crate::core::scheduler::supports_auto(target) {
        return Err(format!(
            "{target} 在后台没有自动动作，改成自动执行也不会清——这类目标只能提醒或手动清"
        ));
    }
    let mut changed = 0;
    for rule in rules.iter_mut().filter(|r| r.target == target) {
        if rule.action != action {
            rule.action = action.to_string();
            changed += 1;
        }
    }
    Ok(changed)
}

pub fn set_target_action(app: &AppHandle, target: &str, action: &str) -> Result<usize, String> {
    let mut settings = load_settings(app);
    let changed = apply_target_action(&mut settings.rules, target, action)?;
    if changed > 0 {
        write_settings(app, &settings)?;
    }
    Ok(changed)
}

/// 把一个目标的门槛压到 `new_bytes`。**只降不升**：这个入口是给「规则响了却
/// 没删到东西」收尾的，升门槛等于把规则调得更不可能动，那是另一个决定，
/// 不能由「修一下」这个按钮顺手做掉。
pub fn apply_target_threshold(rules: &mut [RuleConfig], target: &str, new_bytes: i64) -> usize {
    let mut changed = 0;
    for rule in rules.iter_mut().filter(|r| r.target == target) {
        match rule.threshold_bytes {
            Some(current) if current > new_bytes => {
                rule.threshold_bytes = Some(new_bytes);
                changed += 1;
            }
            _ => {}
        }
    }
    changed
}

pub fn set_target_threshold(
    app: &AppHandle,
    target: &str,
    new_bytes: i64,
) -> Result<usize, String> {
    let mut settings = load_settings(app);
    let changed = apply_target_threshold(&mut settings.rules, target, new_bytes);
    if changed > 0 {
        write_settings(app, &settings)?;
    }
    Ok(changed)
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

    /// 「跑过没删到」的修法是降门槛，而修法不能顺手把门槛升高——
    /// 升门槛等于把规则调得更不可能动，那是另一个决定。
    #[test]
    fn relaxing_a_threshold_only_ever_lowers_it() {
        let mut rules = AppSettings::default().rules.clone();
        let others: Vec<_> = rules
            .iter()
            .filter(|r| r.target != "recycle_bin")
            .map(|r| (r.id.clone(), r.threshold_bytes))
            .collect();
        let before = rules
            .iter()
            .filter(|r| r.target == "recycle_bin")
            .count();
        let floor = 64 * 1024 * 1024;
        assert_eq!(apply_target_threshold(&mut rules, "recycle_bin", floor), before);
        for rule in rules.iter().filter(|r| r.target == "recycle_bin") {
            assert_eq!(rule.threshold_bytes, Some(floor), "{} 该被压到地板价", rule.id);
        }
        // 再往上调：一条都不许动。
        assert_eq!(
            apply_target_threshold(&mut rules, "recycle_bin", 4 * 1024 * 1024 * 1024),
            0
        );
        // 别的目标原样。
        for (id, threshold) in others {
            let rule = rules.iter().find(|r| r.id == id).expect("规则不该消失");
            assert_eq!(rule.threshold_bytes, threshold, "{id} 被带动了");
        }
    }

    #[test]
    fn target_actions_touch_only_that_target_and_refuse_what_cannot_run() {
        let mut rules = AppSettings::default().rules.clone();
        // 给回收站配两条：一条开着、一条停着，验证是「整组」而不是「第一条」。
        let mut extra = rules
            .iter()
            .find(|r| r.target == "recycle_bin")
            .cloned()
            .expect("默认规则里应该有回收站");
        extra.id = "rule-bin-2".into();
        rules.push(extra);
        let index_before = rules
            .iter()
            .find(|r| r.target == "search_index")
            .cloned()
            .expect("默认规则里应该有搜索索引");

        assert_eq!(apply_target_enabled(&mut rules, "recycle_bin", true), 2);
        for rule in rules.iter().filter(|r| r.target == "recycle_bin") {
            assert!(rule.enabled, "{} 应该被打开", rule.id);
            // 只动开关：动作仍是原来那个。
            assert_eq!(rule.action, "notify_only");
        }
        // 搜索索引那条不受牵连。
        let index_after = rules
            .iter()
            .find(|r| r.target == "search_index")
            .cloned()
            .expect("搜索索引规则不该消失");
        assert_eq!(index_after.enabled, index_before.enabled);
        assert_eq!(index_after.action, index_before.action);

        // 回收站支持后台动手：允许改自动。
        assert_eq!(
            apply_target_action(&mut rules, "recycle_bin", "auto_execute"),
            Ok(2)
        );
        // 搜索索引没有后台动作：改自动必须被拒，而不是存一条永远不动的配置。
        assert!(apply_target_action(&mut rules, "search_index", "auto_execute").is_err());
        // 没有规则盯着这个目标：改不出来，也不能报成功。
        assert_eq!(apply_target_action(&mut rules, "temp_files", "notify_only"), Ok(0));
        // 未知动作一律拒。
        assert!(apply_target_action(&mut rules, "recycle_bin", "delete_all").is_err());
        // 改回只提醒是允许的（随时能反悔）。
        assert_eq!(
            apply_target_action(&mut rules, "recycle_bin", "notify_only"),
            Ok(2)
        );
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

    #[test]
    fn old_settings_without_quick_fields_starts_empty_and_seeds_from_use_counts() {
        let old: AppSettings = serde_json::from_value(serde_json::json!({
            "tool_use": { "traffic": 4, "largeFiles": 4, "startup": 9 }
        }))
        .expect("old settings deserialize");
        assert!(!old.tool_recent_seeded);
        assert!(old.tool_recent.is_empty());
        assert!(old.quick_tools.is_empty());
        assert_eq!(
            crate::core::config::seed_tool_recent(&old.tool_use),
            vec!["startup", "largeFiles", "traffic"],
            "首次迁移按次数降序、同次数按名称升序"
        );
    }
}
