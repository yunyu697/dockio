// 排除规则：有些东西清了会立刻长回来，有些东西清了就是错的。
//
// 「删不掉的」那张榜单把问题一项项摊开以后，处置只有一半：结束占用、提权重试都是
// 一次性动作，下周同一个目录照样失败。要么把条件改对（年龄线、门槛），要么承认
// 「这里就该留着」——后者需要一个能被计划执行时读到的规则，而不是再写进一句备注。
//
// 三种规则就够用，都有硬边界：
//   `folder` 整个目录不参与清理（计划点名的目录里被它盖住的部分也不动）；
//   `ext`    这类扩展名不动（`.iso`、`.vhd` 这种删了就找不回来的）；
//   `name`   文件名里含这段字的不动（`-backup`、`.partial` 之类）。
//
// 判定必须是纯的、能在每次遍历里便宜地跑：它挂在目录清理那条最热的路径上，
// 一份快照常驻内存，改规则时同时写盘与换快照。

use serde::{Deserialize, Serialize};
use std::path::Path;
use std::sync::{Mutex, OnceLock};
use tauri::AppHandle;
use tauri_plugin_store::StoreExt;

const STORE_PATH: &str = "cleanup-skips.json";
const STORE_KEY: &str = "skips";

/// 一条排除规则。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SkipRule {
    pub id: String,
    /// `folder` / `ext` / `name`。
    pub kind: String,
    /// 目录绝对路径 / 以点开头的扩展名 / 名字片段。
    pub value: String,
    /// 为什么排除（用户能看懂的一句话，可为空）。
    #[serde(default)]
    pub note: String,
    /// 建立时刻（unix 秒）。
    #[serde(default)]
    pub at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct SkipFile {
    #[serde(default)]
    skips: Vec<SkipRule>,
}

/// 判定用的快照。字段拆开存，遍历里只做字符串比较；每条都带着规则身份，
/// 命中以后才说得清「是谁把它挡下的」——只回一个 bool，规则设宽了也没人看得出来。
#[derive(Debug, Clone, Default)]
pub struct SkipSet {
    folder: Vec<SkipKey>,
    ext: Vec<SkipKey>,
    name: Vec<SkipKey>,
}

/// 一条规则在快照里的样子：`key` 只用于比较，另外两个字段原样带回给用户看。
#[derive(Debug, Clone, Default)]
struct SkipKey {
    key: String,
    id: String,
    value: String,
}

/// 命中的是哪一条规则。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkipMatch {
    pub rule_id: String,
    pub kind: String,
    pub value: String,
}

impl SkipSet {
    pub fn from_rules(rules: &[SkipRule]) -> Self {
        let mut set = SkipSet::default();
        for rule in rules {
            let key = SkipKey {
                // 目录要归一大小写与斜杠；扩展名与名字片段只做小写，它们不含路径。
                key: if rule.kind == "folder" {
                    normalize(&rule.value)
                } else {
                    rule.value.to_lowercase()
                },
                id: rule.id.clone(),
                value: rule.value.clone(),
            };
            match rule.kind.as_str() {
                "folder" => set.folder.push(key),
                "ext" => set.ext.push(key),
                "name" => set.name.push(key),
                _ => {}
            }
        }
        set
    }

    pub fn is_empty(&self) -> bool {
        self.folder.is_empty() && self.ext.is_empty() && self.name.is_empty()
    }

    /// 谁把这个文件挡下了。没命中返回 `None`。
    ///
    /// 目录规则先判：它是最具体的那一条（用户点名的整块），同一个文件同时被
    /// 「目录」和「名字片段」盖住时，报目录更贴近用户当时的意图。
    pub fn hit(&self, path: &Path) -> Option<SkipMatch> {
        if self.is_empty() {
            return None;
        }
        let matched = |key: &SkipKey, kind: &str| SkipMatch {
            rule_id: key.id.clone(),
            kind: kind.to_string(),
            value: key.value.clone(),
        };
        if !self.folder.is_empty() {
            let full = normalize(&path.to_string_lossy());
            for dir in &self.folder {
                // 目录边界要判：`C:\Temp` 不该盖住 `C:\Temp-old`。
                if full == dir.key || full.starts_with(&format!("{}\\", dir.key)) {
                    return Some(matched(dir, "folder"));
                }
            }
        }
        if !self.ext.is_empty() {
            if let Some(ext) = path.extension() {
                let ext = format!(".{}", ext.to_string_lossy().to_lowercase());
                if let Some(hit) = self.ext.iter().find(|wanted| wanted.key == ext) {
                    return Some(matched(hit, "ext"));
                }
            }
        }
        if !self.name.is_empty() {
            if let Some(name) = path.file_name() {
                let name = name.to_string_lossy().to_lowercase();
                if let Some(hit) = self.name.iter().find(|frag| name.contains(frag.key.as_str())) {
                    return Some(matched(hit, "name"));
                }
            }
        }
        None
    }

    /// 这个文件要不要放过。
    ///
    /// 生产路径一律走 `hit`——「放过」这件事必须带着规则身份，否则报不出是谁挡的。
    /// 这个布尔入口只留给断言读起来更像人话的测试。
    #[cfg(test)]
    pub fn skips(&self, path: &Path) -> bool {
        self.hit(path).is_some()
    }
}

/// 统一大小写与分隔符：规则里手写的 `/` 与 `\`、大小写都不该影响匹配。
fn normalize(path: &str) -> String {
    path.trim().replace('/', "\\").to_lowercase()
}

fn cache() -> &'static Mutex<SkipSet> {
    static CACHE: OnceLock<Mutex<SkipSet>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(SkipSet::default()))
}

/// 启动时（以及每次改规则后）把盘上的规则装进快照。
pub fn warm(app: &AppHandle) {
    let set = SkipSet::from_rules(&read_rules(app));
    if let Ok(mut slot) = cache().lock() {
        *slot = set;
    }
}

/// 当前快照的一份拷贝。
///
/// 目录遍历拿一份、整趟都按这一份判：中途改规则不该让同一趟里前后判两套规则，
/// 那会让「放过多少」变成两个时刻混起来的数。
pub fn current() -> SkipSet {
    // 取不到锁就当作没有规则：少跳过几个文件，也比让清理卡住强。
    match cache().lock() {
        Ok(set) => set.clone(),
        Err(_) => SkipSet::default(),
    }
}

fn read_rules(app: &AppHandle) -> Vec<SkipRule> {
    let Ok(store) = app.store(STORE_PATH) else {
        return Vec::new();
    };
    let Some(value) = store.get(STORE_KEY) else {
        return Vec::new();
    };
    serde_json::from_value::<SkipFile>(value)
        .map(|file| file.skips)
        .unwrap_or_default()
}

fn write_rules(app: &AppHandle, rules: &[SkipRule]) -> Result<(), String> {
    let store = app.store(STORE_PATH).map_err(|e| e.to_string())?;
    let value = serde_json::to_value(SkipFile {
        skips: rules.to_vec(),
    })
    .map_err(|e| e.to_string())?;
    store.set(STORE_KEY, value);
    store.save().map_err(|e| e.to_string())?;
    if let Ok(mut slot) = cache().lock() {
        *slot = SkipSet::from_rules(rules);
    }
    Ok(())
}

pub fn list(app: &AppHandle) -> Vec<SkipRule> {
    let mut rules = read_rules(app);
    rules.sort_by(|a, b| b.at.cmp(&a.at));
    rules
}

/// 校验并落一条规则。形状不对的一律拒：这些规则会直接改变真删的范围。
fn validate(kind: &str, value: &str) -> Result<String, String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Err("规则内容不能为空".into());
    }
    match kind {
        "folder" => {
            let path = Path::new(trimmed);
            if !path.is_absolute() {
                return Err("目录规则必须是绝对路径".into());
            }
            if crate::modules::large_files::is_volume_root(path) {
                return Err("不能排除整个盘符".into());
            }
            if let Some(name) = crate::modules::large_files::protected_dir_name(path) {
                return Err(format!("{name} 是系统目录，不能（也不需要）排除"));
            }
            Ok(trimmed.to_string())
        }
        "ext" => {
            let lower = trimmed.to_lowercase();
            if !lower.starts_with('.') || lower.len() < 2 || lower.len() > 16 {
                return Err("扩展名规则要写成 `.log` 这样（1–16 字符）".into());
            }
            if lower.contains(['\\', '/', ' ']) {
                return Err("扩展名规则里不能有路径分隔符或空格".into());
            }
            Ok(lower)
        }
        "name" => {
            if trimmed.chars().count() < 3 {
                return Err("名字片段至少 3 个字符：太短会把别的文件一起放过".into());
            }
            if trimmed.contains(['\\', '/']) {
                return Err("名字片段里不能有路径分隔符".into());
            }
            Ok(trimmed.to_string())
        }
        _ => Err(format!("未知的规则类型：{kind}")),
    }
}

pub fn add(app: &AppHandle, kind: &str, value: &str, note: &str) -> Result<SkipRule, String> {
    let value = validate(kind, value)?;
    let mut rules = read_rules(app);
    let same = |rule: &SkipRule| {
        rule.kind == kind
            && if kind == "folder" {
                normalize(&rule.value) == normalize(&value)
            } else {
                rule.value.to_lowercase() == value.to_lowercase()
            }
    };
    if rules.iter().any(same) {
        return Err("这条规则已经有了".into());
    }
    let rule = SkipRule {
        id: new_id(),
        kind: kind.to_string(),
        value,
        note: note.trim().to_string(),
        at: now_epoch(),
    };
    rules.push(rule.clone());
    write_rules(app, &rules)?;
    Ok(rule)
}

pub fn remove(app: &AppHandle, id: &str) -> Result<bool, String> {
    let mut rules = read_rules(app);
    let before = rules.len();
    rules.retain(|rule| rule.id != id);
    if rules.len() == before {
        return Ok(false);
    }
    write_rules(app, &rules)?;
    Ok(true)
}

/// 台账里的一项转成排除规则。
///
/// 只有目录项说得清「哪一块以后别碰」。固定动作（临时目录、回收站、缩略图、WSL、
/// 系统占用）没有「这一块」的边界，硬生成一条会盖住整个动作——那不叫排除，叫关掉。
pub fn from_log_key(app: &AppHandle, key: &str) -> Result<SkipRule, String> {
    let path = key
        .strip_prefix("folder:")
        .ok_or_else(|| "只有目录项能转成排除规则；固定动作没有「这一块」的边界".to_string())?;
    add(
        app,
        "folder",
        path,
        "从台账「删不掉的」一项生成：这个目录以后不清",
    )
}

fn new_id() -> String {
    let stamp = now_epoch();
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0);
    format!("skip-{stamp}-{nanos}")
}

fn now_epoch() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn set(rules: &[(&str, &str)]) -> SkipSet {
        let rules: Vec<SkipRule> = rules
            .iter()
            .map(|(kind, value)| SkipRule {
                id: format!("{kind}-{value}"),
                kind: (*kind).to_string(),
                value: (*value).to_string(),
                note: String::new(),
                at: 0,
            })
            .collect();
        SkipSet::from_rules(&rules)
    }

    #[test]
    fn folder_rules_respect_directory_boundaries() {
        let set = set(&[("folder", "C:\\Temp")]);
        assert!(set.skips(&PathBuf::from("C:\\Temp\\a\\b.log")));
        assert!(set.skips(&PathBuf::from("c:/temp/A.BIN")), "大小写与斜杠都不该影响");
        // 前缀相同但不是子目录：`C:\Temp-old` 必须照常清理。
        assert!(!set.skips(&PathBuf::from("C:\\Temp-old\\a.log")));
    }

    #[test]
    fn ext_and_name_rules_only_touch_what_they_name() {
        let set = set(&[("ext", ".iso"), ("name", "backup")]);
        assert!(set.skips(&PathBuf::from("D:\\x\\win.iso")));
        assert!(set.skips(&PathBuf::from("D:\\x\\My-Backup.tar")));
        assert!(!set.skips(&PathBuf::from("D:\\x\\win.iso.txt")));
        assert!(!set.skips(&PathBuf::from("D:\\x\\plain.log")));
    }

    #[test]
    fn rules_are_viewed_as_empty_until_warmed() {
        // 快照默认是空的：没配规则就等于不跳过，绝不能让「没读到」变成「全跳过」。
        assert!(SkipSet::default().is_empty());
        assert!(!SkipSet::default().skips(PathBuf::from("C:\\Temp\\a.log").as_path()));
    }

    #[test]
    fn validation_refuses_shapes_that_would_widen_the_cleanup() {
        assert!(validate("folder", "relative\\dir").is_err());
        assert!(validate("folder", "C:\\").is_err());
        assert!(validate("folder", "C:\\Windows").is_err());
        assert!(validate("ext", "iso").is_err());
        assert!(validate("ext", ".iso/../x").is_err());
        assert!(validate("name", "ab").is_err());
        assert!(validate("kind", "x").is_err());
        assert_eq!(validate("ext", ".ISO").unwrap(), ".iso");
    }

    #[test]
    fn hit_names_the_rule_that_matched() {
        let set = set(&[("folder", "C:\\Temp"), ("ext", ".iso"), ("name", "backup")]);
        let hit = set.hit(&PathBuf::from("C:\\Temp\\a.iso")).expect("该命中");
        assert_eq!(hit.kind, "folder", "同一文件被多条规则盖住时报最具体的那条");
        let hit = set.hit(&PathBuf::from("D:\\x\\win.iso")).expect("该命中");
        assert_eq!((hit.kind.as_str(), hit.value.as_str()), ("ext", ".iso"));
        let hit = set
            .hit(&PathBuf::from("D:\\x\\my-backup.tar"))
            .expect("该命中");
        assert_eq!(hit.kind, "name");
        assert_eq!(hit.rule_id, "name-backup", "带回的是规则身份，不是路径");
        assert!(set.hit(&PathBuf::from("D:\\x\\plain.log")).is_none());
    }
}
