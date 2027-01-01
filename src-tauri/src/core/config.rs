use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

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
    /// 侧栏收成大图标栏。界面偏好，跟着设置走而不是浏览器本地存储：换机器
    /// 或重装后恢复同一形态，也不会出现「缓存清了界面就变样」。
    #[serde(default)]
    pub sidebar_collapsed: bool,
    /// 每个工具被打开过几次，网格的「最近用过」排序读它。只存次数、不存时间：
    /// 界面上要回答的是「哪几个我常开」，不是「几点开的」。本地文件、不联网、
    /// 不进清理台账（它属于界面偏好，跟 sidebar_collapsed 同类）。
    #[serde(default)]
    pub tool_use: BTreeMap<String, u32>,
    /// 最近打开过的工具视图，按最近使用倒序。仪表盘顶部「最近使用」读它。
    #[serde(default)]
    pub tool_recent: Vec<String>,
    /// 是否已经用旧 `tool_use` 次数表补过一次 `tool_recent`。只补第一次，
    /// 用户把最近清空后不会在下次启动又回流。
    #[serde(default)]
    pub tool_recent_seeded: bool,
    /// 仪表盘右侧自定义固定工具，按用户排列顺序，最多 QUICK_TOOLS_LIMIT 个。
    #[serde(default)]
    pub quick_tools: Vec<String>,
}

/// 仪表盘顶部一行能同时放下的两侧数量：最近 3 个、自定义最多 3 个。
pub const QUICK_TOOLS_LIMIT: usize = 3;
/// 最近使用序列只留最近这些条；仪表盘只取前 3 个，其余备用。
pub const TOOL_RECENT_LIMIT: usize = 32;
/// 工具视图名的最大长度，与 `bump_tool_use` 的入口守卫一致。
pub const TOOL_VIEW_MAX_LEN: usize = 48;

/// 把一个工具视图记进「最近使用」：已有就提到最前，没有就插到最前，超上限截掉。
pub fn remember_tool_recent(recent: &mut Vec<String>, view: &str) {
    let view = view.trim();
    if view.is_empty() || view.len() > TOOL_VIEW_MAX_LEN {
        return;
    }
    recent.retain(|item| item != view);
    recent.insert(0, view.to_string());
    recent.truncate(TOOL_RECENT_LIMIT);
}

/// 旧版只存了次数表：第一次升级时按次数降序、同次数按视图名升序补出最近列表。
pub fn seed_tool_recent(tool_use: &BTreeMap<String, u32>) -> Vec<String> {
    let mut rows: Vec<(&String, &u32)> = tool_use.iter().collect();
    rows.sort_by(|a, b| b.1.cmp(a.1).then_with(|| a.0.cmp(b.0)));
    rows.into_iter()
        .take(TOOL_RECENT_LIMIT)
        .map(|(view, _)| view.clone())
        .collect()
}

/// 自定义固定工具：去掉空值、超长值与重复项，保留首次出现顺序，最多 3 个。
pub fn sanitize_quick_tools(views: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    for raw in views {
        let view = raw.trim();
        if view.is_empty() || view.len() > TOOL_VIEW_MAX_LEN {
            continue;
        }
        if out.iter().any(|item| item == view) {
            continue;
        }
        out.push(view.to_string());
        if out.len() >= QUICK_TOOLS_LIMIT {
            break;
        }
    }
    out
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
            sidebar_collapsed: false,
            tool_use: BTreeMap::new(),
            tool_recent: Vec::new(),
            tool_recent_seeded: false,
            quick_tools: Vec::new(),
            rules: vec![
                // 默认一律 **不启用**、也不自动执行：装完就删用户数据不是「默认」，
                // 是事故。真机 2026-12-21 就是因为这三条默认 enabled + auto_execute，
                // 后台每轮命中就拿 1–2 个核去清回收站（E: 16.9 万项，单卷一次 164 s），
                // 用户从来没同意过。
                RuleConfig {
                    id: "rule-bin".into(),
                    enabled: false,
                    target: "recycle_bin".into(),
                    threshold_bytes: Some(2 * GB),
                    schedule: None,
                    action: "notify_only".into(),
                    path: None,
                    older_days: None,
                    junk_scope: None,
                    junk_exclude: None,
                },
                RuleConfig {
                    id: "rule-index".into(),
                    enabled: false,
                    target: "search_index".into(),
                    threshold_bytes: Some(5 * GB),
                    schedule: None,
                    action: "notify_only".into(),
                    path: None,
                    older_days: None,
                    junk_scope: None,
                    junk_exclude: None,
                },
                RuleConfig {
                    id: "rule-thumb".into(),
                    enabled: false,
                    target: "thumbnail_cache".into(),
                    threshold_bytes: Some(300 * MB),
                    schedule: None,
                    action: "notify_only".into(),
                    path: None,
                    older_days: None,
                    junk_scope: None,
                    junk_exclude: None,
                },
            ],
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RuleConfig {
    pub id: String,
    pub enabled: bool,
    /// recycle_bin | search_index | thumbnail_cache | temp_files | folder | system_junk
    /// Only recycle_bin and thumbnail_cache have a background action; the rest
    /// are threshold alerts and are forced to `notify_only` by the UI.
    ///
    /// `folder` 是个例外：它的「自动执行」不是当场删，而是备一批待确认
    /// （和清理计划的复核窗口同一套机制），所以它进 `supports_auto`。
    ///
    /// `system_junk` 也只清安全档，谨慎档／只报项任何时候都要人来点。
    pub target: String,
    /// Threshold in bytes, when the metric is size-based.
    pub threshold_bytes: Option<i64>,
    /// Cron-like schedule, when time-based. Not evaluated by this build's
    /// scheduler (fixed 300s poll); the UI offers no entry for it.
    pub schedule: Option<String>,
    /// auto_execute | notify_only
    pub action: String,
    /// `target == "folder"` 时要量的那个目录。缺字段时规则无效（跳过），
    /// 不当成「整块盘」。
    #[serde(default)]
    pub path: Option<String>,
    /// `target == "folder"` 时的年龄线（天）：备批只收这么久没动过的文件。
    #[serde(default)]
    pub older_days: Option<u32>,
    /// `target == "system_junk"` 时的清理范围：`safe`（缺省，只清安全档）或
    /// `safe_careful`（连谨慎档一起）。**阈值的读数按同一个范围算**，否则界面
    /// 报 13 MB、后台能清 350 MB，两边说的不是一件事。
    #[serde(default)]
    pub junk_scope: Option<String>,
    /// `target == "system_junk"` 时点名不动的项（按 id）。范围是「最多清到哪」，
    /// 排除项是「这些别动」——用户真正想要的是后者，例如「宽范围，但留着
    /// Windows.old 以防要回滚」。只认清单里的可删 id，写错的一律忽略。
    #[serde(default)]
    pub junk_exclude: Option<Vec<String>>,
}

/// 目录规则的去重键：大小写不敏感、去掉尾部反斜杠/斜杠。
///
/// Windows 上 `D:\Apps`、`d:\apps\`、`D:\Apps\\` 是同一个目录；不归一化就会出现
/// 两条规则盯着同一个目录、各自备一批，用户看到两遍同一件事。
pub fn folder_key(path: &str) -> String {
    // 正斜杠也要归一：用户在框里手打 `D:/Apps` 是常事，Rust 的 `Path` 认它，
    // 但字符串比较不认。
    path.trim()
        .trim_end_matches(['\\', '/'])
        .replace('/', "\\")
        .to_ascii_lowercase()
}

/// 去掉 `canonicalize` 在 Windows 上加的 `\\?\` 前缀（UNC 要还原成 `\\server\share`）。
fn strip_verbatim(path: &str) -> String {
    if let Some(rest) = path.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{rest}")
    } else if let Some(rest) = path.strip_prefix(r"\\?\") {
        rest.to_string()
    } else {
        path.to_string()
    }
}

/// 目录键：先展开成系统长名，再走 `folder_key`。
///
/// `folder_key` 只认字符串层面的差异（大小写、斜杠、尾斜杠）。Windows 的 8.3 短名
/// （`C:\Users\TYLERZ~1\...`）与长名指的是同一个目录，字符串归一永远看不出来：从资源
/// 管理器地址栏或环境变量里复制出来的路径经常是短名形态，于是同一个目录会被当成两处
/// ——重复配置守卫放行、体检出两行、成效各算一份（见 DT-1433）。
///
/// 路径不存在或读不到时回落字符串归一：一个暂时离线的盘不该让配置失配，也不该让
/// 守卫因为读不到就放行两条同样的配置（回落之后仍然按字符串判重）。
pub fn resolve_folder(path: &str) -> String {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    match std::fs::canonicalize(trimmed) {
        Ok(resolved) => folder_key(&strip_verbatim(&resolved.to_string_lossy())),
        Err(_) => folder_key(trimmed),
    }
}

/// 还开着、且盯着这处目录的规则 id。
///
/// 一处目录本该只有一处调度：规则和清理计划都盯同一处时，谁先到点谁备批，另一处
/// 会被 `folder_waiting` 挡下来——用户看到的是「这条规则一次都没跑」，而不是
/// 「两个东西抢一个目录」。归口时用它挑出要停的规则。
pub fn rules_watching_folder(rules: &[RuleConfig], path: &str) -> Vec<String> {
    let want = resolve_folder(path);
    if want.is_empty() {
        return Vec::new();
    }
    rules
        .iter()
        .filter(|r| r.target == "folder" && r.enabled)
        .filter(|r| {
            r.path
                .as_deref()
                .map(|p| resolve_folder(p) == want)
                .unwrap_or(false)
        })
        .map(|r| r.id.clone())
        .collect()
}

/// 规则表的写入前校验。目前只管一件事：**两条目录规则不许盯同一个目录**。
///
/// 放在后端而不是只放前端：规则也能被 JSON 直接改，守卫不能只活在界面上。
pub fn validate_rules(rules: &[RuleConfig]) -> Result<(), String> {
    let mut seen: Vec<(String, String)> = Vec::new();
    for rule in rules.iter().filter(|r| r.target == "folder") {
        let Some(path) = rule.path.as_deref().map(str::trim).filter(|p| !p.is_empty()) else {
            continue;
        };
        let key = resolve_folder(path);
        if let Some((_, other)) = seen.iter().find(|(k, _)| *k == key) {
            return Err(format!(
                "「{path}」已经被另一条目录规则（{other}）监控了，同一个目录只留一条"
            ));
        }
        seen.push((key, rule.id.clone()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder_rule(id: &str, path: &str) -> RuleConfig {
        RuleConfig {
            id: id.into(),
            enabled: true,
            target: "folder".into(),
            threshold_bytes: Some(1024),
            schedule: None,
            action: "notify_only".into(),
            path: Some(path.into()),
            older_days: Some(30),
            junk_scope: None,
            junk_exclude: None,
        }
    }

    #[test]
    fn short_and_long_paths_resolve_to_one_key() {
        let dir = std::env::temp_dir().join("dockio-resolve-key");
        std::fs::create_dir_all(&dir).expect("建目录");
        // 注意：`temp_dir()` 在开了 8.3 的机器上返回的就是短名形态
        // （本机是 `C:\Users\TYLERZ~1\...`），所以基准要取 canonicalize 的结果。
        let raw = dir.to_string_lossy().to_string();
        let canonical = std::fs::canonicalize(&dir)
            .expect("canonicalize")
            .to_string_lossy()
            .to_string();
        let canonical = strip_verbatim(&canonical);

        assert_eq!(
            resolve_folder(&raw),
            folder_key(&canonical),
            "短名要展开成长名（raw={raw}）"
        );
        assert_eq!(
            resolve_folder(&format!("{raw}\\")),
            folder_key(&canonical),
            "尾斜杠不影响"
        );
        assert_eq!(
            resolve_folder(&canonical),
            folder_key(&canonical),
            "长名自洽"
        );

        // 不存在的路径回落字符串归一：不 panic、不返回空、仍能被守卫比较。
        let missing = dir.join("nope-not-there");
        let missing = missing.to_string_lossy().to_string();
        assert_eq!(resolve_folder(&missing), folder_key(&missing));
        assert_eq!(resolve_folder("   "), "", "空路径只回空串");

        std::fs::remove_dir_all(&dir).ok();
    }

    /// 真机取 8.3 短名，验证短名与长名归到同一个键（DT-1433 的实证）。
    /// `cargo test --offline probe_real_short_name -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn probe_real_short_name() {
        let dir = std::env::temp_dir().join("dockio-shortname-probe");
        std::fs::create_dir_all(&dir).expect("建目录");
        let long = dir.to_string_lossy().to_string();
        // cmd 的 `for %I ... %~sI` 在这台机的输出会多一层前缀，改用 Shell 的短名 API：
        // `Scripting.FileSystemObject.GetFolder(...).ShortPath` 返回纯 8.3 名。
        let out = std::process::Command::new("powershell")
            .args([
                "-NoProfile",
                "-Command",
                &format!(
                    "(New-Object -ComObject Scripting.FileSystemObject).GetFolder('{long}').ShortPath"
                ),
            ])
            .output()
            .expect("调用 powershell 取短名");
        let short = String::from_utf8_lossy(&out.stdout).trim().to_string();
        println!("长名：{long}");
        println!("短名：{short}");
        println!("长名键（新）：{}", resolve_folder(&long));
        println!("短名键（新）：{}", resolve_folder(&short));
        println!(
            "长名键（旧）：{} / 短名键（旧）：{}",
            folder_key(&long),
            folder_key(&short)
        );
        assert!(!short.is_empty(), "没拿到短名");
        assert_eq!(
            resolve_folder(&long),
            resolve_folder(&short),
            "短名与长名必须是同一个键"
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn rules_watching_a_folder_ignores_disabled_and_other_paths() {
        let mut off = folder_rule("off", "C:\\Apps");
        off.enabled = false;
        let rules = vec![
            folder_rule("on", "C:\\Apps"),
            off,
            folder_rule("other", "C:\\Games"),
            // 非目录规则（回收站、缩略图）即便是启用状态也不该被归口挑中。
            RuleConfig {
                target: "recycle_bin".into(),
                ..folder_rule("bin", "C:\\Apps")
            },
        ];
        assert_eq!(
            rules_watching_folder(&rules, "c:/apps/"),
            vec!["on".to_string()],
            "只有启用中、盯着同一处的目录规则才算"
        );
        assert!(
            rules_watching_folder(&rules, "   ").is_empty(),
            "空路径不挑任何规则"
        );
    }

    #[test]
    fn two_folder_rules_may_not_watch_the_same_directory() {
        let ok = vec![
            folder_rule("a", "D:\\Apps"),
            folder_rule("b", "D:\\Games"),
        ];
        assert!(validate_rules(&ok).is_ok(), "两个不同目录可以并存");

        // 同一个目录的不同写法也算重复：大小写、尾斜杠、前后空格。
        for twin in ["d:\\apps", "D:\\Apps\\", "  D:\\Apps  "] {
            let bad = vec![folder_rule("a", "D:\\Apps"), folder_rule("b", twin)];
            let err = validate_rules(&bad).expect_err("同目录必须被拒");
            assert!(err.contains("D:\\Apps") || err.contains(twin.trim()), "错误里要点出是哪个目录：{err}");
        }

        // 没有 path 的目录规则（还没填完）不参与去重，不该因此拦住整张表。
        let mut draft = folder_rule("a", "D:\\Apps");
        draft.path = Some("   ".into());
        assert!(validate_rules(&[draft]).is_ok());
    }

    #[test]
    fn folder_keys_are_case_and_separator_insensitive() {
        assert_eq!(folder_key("D:\\Apps"), folder_key("d:/apps/"));
        assert_ne!(folder_key("D:\\Apps"), folder_key("D:\\Apps-old"));
        // 盘符根去掉尾部分隔符后只剩 `d:`，两条根路径仍然相等（不会互相放过）。
        assert_eq!(folder_key("D:\\"), folder_key("d:"));
    }

    #[test]
    fn recent_tools_move_to_front_and_stay_capped() {
        let mut recent = vec!["largeFiles".to_string(), "processes".to_string()];
        remember_tool_recent(&mut recent, "traffic");
        assert_eq!(recent, vec!["traffic", "largeFiles", "processes"]);
        remember_tool_recent(&mut recent, "largeFiles");
        assert_eq!(recent, vec!["largeFiles", "traffic", "processes"]);
        remember_tool_recent(&mut recent, "");
        remember_tool_recent(&mut recent, &"x".repeat(TOOL_VIEW_MAX_LEN + 1));
        assert_eq!(recent.len(), 3, "空名与超长名不入表");
        for i in 0..(TOOL_RECENT_LIMIT + 8) {
            remember_tool_recent(&mut recent, &format!("view-{i}"));
        }
        assert_eq!(recent.len(), TOOL_RECENT_LIMIT);
        assert_eq!(recent[0], format!("view-{}", TOOL_RECENT_LIMIT + 7));
    }

    #[test]
    fn legacy_use_counts_seed_recent_once_by_count_then_name() {
        let mut tool_use = BTreeMap::new();
        tool_use.insert("startup".to_string(), 4);
        tool_use.insert("largeFiles".to_string(), 4);
        tool_use.insert("traffic".to_string(), 9);
        assert_eq!(
            seed_tool_recent(&tool_use),
            vec!["traffic", "largeFiles", "startup"],
            "次数降序，同次数按视图名稳定排列"
        );
    }

    #[test]
    fn quick_tools_drop_blank_long_and_duplicates_then_cap_at_three() {
        let raw = vec![
            " largeFiles ".to_string(),
            String::new(),
            "largeFiles".to_string(),
            "x".repeat(TOOL_VIEW_MAX_LEN + 1),
            "systemJunk".to_string(),
            "startup".to_string(),
            "traffic".to_string(),
        ];
        assert_eq!(
            sanitize_quick_tools(&raw),
            vec!["largeFiles", "systemJunk", "startup"],
            "保留首次出现的顺序，最多三个"
        );
    }
}
