//! 处置账：关掉之后谁认账。
//!
//! 3.7.0 只给启动项记账：处置时记下当时的耗时，下次开机后拿新的开机事件与全量
//! 应用耗时表回来对账，说「它这次真没跑，省了 X 秒」。3.8.0 把账扩到三类来源，
//! 但**判据按类分**，不是一套判据套三类：
//!
//! - 启动项（[`KIND_STARTUP`]）：有没有经历新开机，那个镜像还在不在开机应用表里；
//! - 计划任务（[`KIND_TASK`]）：处置后想要的启用状态，今天还是不是；
//! - 服务（[`KIND_SERVICE`]）：处置后想要的启动类型，今天还是不是。
//!
//! 后两类不扯开机表。计划任务和服务本来就不进「开机应用耗时」那份账，硬套只会
//! 得出「它没跑」这种假结论。它们要认的是「有没有被改回去」——Windows 更新、
//! 别的管家软件、系统还原都会把这两类悄悄改回原样，而用户看不见。
//!
//! 三类共用的硬口径：
//! 1. 只对同一个 id 的**最新一笔**出回执：先关再开，旧账不能再拿去吹省下多少；
//! 2. 条目已不在清单里（被删 / 被改名）= `undone`，不猜；
//! 3. 目标值记不清（旧账没有 `want`）= `unknown`，宁可不说；
//! 4. 启动项「没跑到」必须有新开机作证，且只看镜像在不在、不设耗时下限——
//!    跑了 300 ms 也是跑了。
//!
//! 落盘 `startup-deeds.json`（文件名沿用 3.7.0，改名字会把用户已有的账丢掉），
//! 只保留最近 [`CAP`] 条：这是回执，不是档案库。

use serde::{Deserialize, Serialize};
use std::sync::Mutex;
use tauri::AppHandle;
use tauri_plugin_store::StoreExt;

use super::boot_perf::{self, AppCost, AppCosts};
use super::startup::{StartupItem, StartupOutcome};

const STORE_PATH: &str = "startup-deeds.json";
const STORE_KEY: &str = "deeds";
/// 留多少条处置：够覆盖最近几轮折腾就行，太老的账开机日志也早已滚掉。
const CAP: usize = 60;

/// 三类来源。
pub const KIND_STARTUP: &str = "startup";
pub const KIND_TASK: &str = "task";
pub const KIND_SERVICE: &str = "service";

/// 动作码，前端据此说话。
/// 启动项：`disable` / `enable` / `remove`；计划任务：`disable` / `enable`；
/// 服务：`disable_start`（降档，`want` 是目标档位）。
pub const ACT_DISABLE: &str = "disable";
pub const ACT_ENABLE: &str = "enable";
pub const ACT_REMOVE: &str = "remove";
pub const ACT_DISABLE_START: &str = "disable_start";

/// 结局码。
/// `pending` 还没经历过新开机（只有启动项用得上）；`kept` 处置还在位、账认了；
/// `still` 新开机里它照样跑了；`undone` 处置已被撤（又开回来 / 又长回来 / 被改回）；
/// `unknown` 判据不齐，判不了。
pub const V_PENDING: &str = "pending";
pub const V_KEPT: &str = "kept";
pub const V_STILL: &str = "still";
pub const V_UNDONE: &str = "undone";
pub const V_UNKNOWN: &str = "unknown";

fn default_kind() -> String {
    KIND_STARTUP.to_string()
}

/// 一笔处置。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Deed {
    /// 启动项 `<source>:<name>`；计划任务是全路径（小写）；服务是内部名（小写）。
    pub id: String,
    pub name: String,
    /// 启动项命令行解析出的镜像名（小写）；解析不出就是 `None`。
    pub image: Option<String>,
    /// [`KIND_STARTUP`] / [`KIND_TASK`] / [`KIND_SERVICE`]。
    /// 3.7.0 的旧账没有这一列，读进来按启动项算。
    #[serde(default = "default_kind")]
    pub kind: String,
    /// 处置后**想要**的状态：任务是 `enabled` / `disabled`，服务是启动类型档位
    /// （`auto` / `demand` / `disabled`），启动项留空。旧账没有这一列。
    #[serde(default)]
    pub want: String,
    /// 处置**之前**的状态，恢复时按它回退：服务被禁用前是自动还是手动，
    /// 决定了「恢复自启」该回到哪一档。旧账没有这一列。
    #[serde(default)]
    pub from: String,
    /// [`ACT_DISABLE`] / [`ACT_ENABLE`] / [`ACT_REMOVE`] / [`ACT_DISABLE_START`]。
    pub action: String,
    /// 处置时刻（epoch 秒）。
    pub at: i64,
    /// 处置当时读到的「上一次开机时刻」（UTC ISO）。读不到是空串，不准。
    #[serde(default)]
    pub boot_at: String,
    /// 处置当时这条记录在那次开机里花的总时间。读不到就是 `None`。
    #[serde(default)]
    pub total_ms: Option<u64>,
    /// 其中比预期多花的部分。
    #[serde(default)]
    pub extra_ms: Option<u64>,
}

/// 一笔账的对账结果，前端逐条说话用。
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct DeedReceipt {
    pub id: String,
    pub name: String,
    pub image: Option<String>,
    pub kind: String,
    pub action: String,
    /// 处置前/后想要的状态：前端「恢复自启」靠 `from` 回到原档位。
    pub from: String,
    pub want: String,
    pub at: i64,    /// [`V_PENDING`] / [`V_KEPT`] / [`V_STILL`] / [`V_UNDONE`] / [`V_UNKNOWN`]。
    pub verdict: String,
    /// 这次开机里它实际花了多久（`still` 时有值）。
    pub seen_ms: Option<u64>,
    /// 处置时它花的那段（`kept` 时说「省下」用的就是它）；当时没读到就是 `None`。
    pub saved_ms: Option<u64>,
    /// 认账依据的那次开机时刻（UTC ISO，空串表示还没有新的开机）。
    pub boot_at: String,
}

/// 整本账的对账结果。
#[derive(Debug, Clone, Serialize, Default)]
pub struct DeedLedger {
    /// 每个 id 的最新一笔，按处置时间倒序。
    pub receipts: Vec<DeedReceipt>,
    pub pending: usize,
    pub kept: usize,
    pub still: usize,
    pub undone: usize,
    pub unknown: usize,
    /// 已认账那几笔当初合计省下的毫秒（各自处置时的总耗时相加）。
    pub saved_ms: u64,
    /// 还没认账那几笔当初合计的毫秒（说「等着看」时给个量级）。
    pub waiting_ms: u64,
}

/// 对账要用的当前世界：只带判据用得上的那几列，不把三个模块的类型拖进来。
#[derive(Debug, Clone, Default)]
pub struct Facts {
    /// 上一次开机的 UTC ISO，空串表示读不到（没权限 / 日志已滚）。
    pub boot_at: String,
    /// 那次开机里每个镜像花了多久。
    pub apps: Vec<AppCost>,
    /// 启动项：id → 是否已被禁用。
    pub startup: Vec<(String, bool)>,
    /// 计划任务：全路径（小写）→ 是否启用。
    pub tasks: Vec<(String, bool)>,
    /// 服务：内部名（小写）→ 启动类型档位。
    pub services: Vec<(String, String)>,
}

fn now_epoch() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn load(app: &AppHandle) -> Vec<Deed> {
    let Ok(store) = app.store(STORE_PATH) else {
        return Vec::new();
    };
    let Some(value) = store.get(STORE_KEY) else {
        return Vec::new();
    };
    parse(&value)
}

/// 逐条解析：一条坏行不许把整本账吞掉。
fn parse(value: &serde_json::Value) -> Vec<Deed> {
    let Some(items) = value.as_array() else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|item| serde_json::from_value::<Deed>(item.clone()).ok())
        .collect()
}

fn save(app: &AppHandle, deeds: &[Deed]) -> Result<(), String> {
    let store = app.store(STORE_PATH).map_err(|e| e.to_string())?;
    let value = serde_json::to_value(deeds).map_err(|e| e.to_string())?;
    store.set(STORE_KEY, value);
    store.save().map_err(|e| e.to_string())
}

/// 整本账只有一个写入口，一次只许一个人进：读全量 → 追加 → 裁剪 → 写回，
/// 两次处置同时收尾时后进的那次会把前一次盖掉。
static DEED_WRITE: Mutex<()> = Mutex::new(());

/// 待落的一笔，三类来源共用。
pub struct Entry<'a> {
    pub kind: &'a str,
    pub id: &'a str,
    pub name: &'a str,
    pub image: Option<String>,
    pub action: &'a str,
    pub want: &'a str,
    pub from: &'a str,
    pub boot_at: String,
    pub total_ms: Option<u64>,
    pub extra_ms: Option<u64>,
}

/// 追加一笔。记账是副产物：失败不改变处置本身的结论，所以调用方忽略返回值。
pub fn append(app: &AppHandle, entry: Entry<'_>) -> Result<(), String> {
    let _guard = DEED_WRITE.lock().map_err(|e| e.to_string())?;
    let mut deeds = load(app);
    deeds.push(Deed {
        id: entry.id.to_string(),
        name: entry.name.to_string(),
        image: entry.image,
        kind: entry.kind.to_string(),
        want: entry.want.to_string(),
        from: entry.from.to_string(),
        action: entry.action.to_string(),
        at: now_epoch(),
        boot_at: entry.boot_at,
        total_ms: entry.total_ms,
        extra_ms: entry.extra_ms,
    });
    if deeds.len() > CAP {
        let drop = deeds.len() - CAP;
        deeds.drain(0..drop);
    }
    save(app, &deeds)
}

/// 启动项处置落账。
///
/// `item` 是**写之前**枚举到的那一行（移除之后它就查不到了，所以必须由调用方先取），
/// `costs` 是写之前读到的上次开机耗时表（提权受限时是 `Err`，调用方给 `None`）。
pub fn record(
    app: &AppHandle,
    outcome: &StartupOutcome,
    action: &str,
    item: Option<&StartupItem>,
    costs: Option<&AppCosts>,
) -> Result<(), String> {
    let image = resolve_image(app, outcome, item);
    let boot_at = costs.map(|c| c.at.clone()).unwrap_or_default();
    let cost = image
        .as_ref()
        .zip(costs)
        .and_then(|(img, c)| c.apps.iter().find(|a| &a.image == img));
    append(
        app,
        Entry {
            kind: KIND_STARTUP,
            id: &outcome.id,
            name: &outcome.name,
            image,
            action,
            want: "",
            from: "",
            boot_at,
            total_ms: cost.map(|c| c.total_ms),
            extra_ms: cost.map(|c| c.extra_ms),
        },
    )
}

/// 镜像名：优先按这次写之前的命令行解析；解析不出就沿用同一个 id 上一笔记过的
/// （禁用过的条目还在清单里，命令行不会变；移除后的命令行已不可得）。
fn resolve_image(app: &AppHandle, outcome: &StartupOutcome, item: Option<&StartupItem>) -> Option<String> {
    if let Some(image) = item.and_then(|i| boot_perf::image_of(&i.command)) {
        return Some(image);
    }
    load(app)
        .into_iter()
        .rev()
        .find(|d| d.id == outcome.id)
        .and_then(|d| d.image)
}

/// 读整本账并现算回执。`kind` 只取该类的账：三个页面各看自己那份。
pub fn ledger(app: &AppHandle, kind: &str, facts: &Facts) -> DeedLedger {
    reconcile(&load(app), kind, facts)
}

/// 读整本账（不分类、不排序）。给体检用：它按 `kind + id` 自己配，不按页面分。
pub fn all(app: &AppHandle) -> Vec<Deed> {
    load(app)
}

/// 单笔现算结论。体检只问一句「这笔还在不在位」，不需要整本回执。
pub fn verdict(deed: &Deed, facts: &Facts) -> &'static str {
    verdict_of(deed, facts).0
}

/// 每个对象（`kind + id`）只留最新一笔。体检对账用：同一对象处置过多次时，
/// 只有最后一次算数，否则「先禁用后恢复」会被读成还关着。
pub fn latest(deeds: &[Deed]) -> Vec<Deed> {
    let mut order: Vec<&Deed> = deeds.iter().collect();
    order.sort_by_key(|d| d.at);
    order.reverse();
    let mut seen: Vec<(&str, &str)> = Vec::new();
    let mut out: Vec<Deed> = Vec::new();
    for deed in order {
        let key = (deed.kind.as_str(), deed.id.as_str());
        if seen.iter().any(|(k, i)| *k == key.0 && *i == key.1) {
            continue;
        }
        seen.push(key);
        out.push(deed.clone());
    }
    out
}

/// 对账。纯计算，便于单测。
pub fn reconcile(deeds: &[Deed], kind: &str, facts: &Facts) -> DeedLedger {
    // 每个 id 只认最新一笔：按 at 倒序扫，先见到的就是最新。
    let mut order: Vec<&Deed> = deeds.iter().filter(|d| d.kind == kind).collect();
    order.sort_by_key(|d| d.at);
    order.reverse();
    let mut seen: Vec<&str> = Vec::new();
    let mut ledger = DeedLedger::default();

    for deed in order {
        let id = deed.id.as_str();
        if seen.contains(&id) {
            continue;
        }
        seen.push(id);

        let (verdict, seen_ms) = verdict_of(deed, facts);
        let saved = deed.total_ms.unwrap_or(deed.extra_ms.unwrap_or(0));
        match verdict {
            V_KEPT => {
                ledger.kept += 1;
                ledger.saved_ms += saved;
            }
            V_PENDING => {
                ledger.pending += 1;
                ledger.waiting_ms += saved;
            }
            V_STILL => ledger.still += 1,
            V_UNDONE => ledger.undone += 1,
            _ => ledger.unknown += 1,
        }

        ledger.receipts.push(DeedReceipt {
            id: deed.id.clone(),
            name: deed.name.clone(),
            image: deed.image.clone(),
            kind: deed.kind.clone(),
            action: deed.action.clone(),
            from: deed.from.clone(),
            want: deed.want.clone(),
            at: deed.at,
            verdict: verdict.to_string(),
            seen_ms,
            // 只有启动项能换算成秒数：另两类的耗时根本不在开机应用表里，
            // 报个「省 0 秒」比不报更误导。
            saved_ms: if verdict == V_KEPT && deed.kind == KIND_STARTUP {
                deed.total_ms
            } else {
                None
            },
            boot_at: facts.boot_at.clone(),
        });
    }
    ledger
}

fn verdict_of(deed: &Deed, facts: &Facts) -> (&'static str, Option<u64>) {
    match deed.kind.as_str() {
        KIND_TASK => {
            let Some((_, enabled)) = facts
                .tasks
                .iter()
                .find(|(path, _)| path.eq_ignore_ascii_case(&deed.id))
            else {
                // 任务已经不在了：被删、被改名，处置无从谈起。
                return (V_UNDONE, None);
            };
            if deed.want.is_empty() {
                return (V_UNKNOWN, None);
            }
            // 「恢复启用」这笔本身就是撤销：处置不在了，不能说还保持着。
            if deed.want == "enabled" {
                return (V_UNDONE, None);
            }
            if *enabled {
                (V_UNDONE, None)
            } else {
                (V_KEPT, None)
            }
        }
        KIND_SERVICE => {
            let Some((_, start_type)) = facts
                .services
                .iter()
                .find(|(name, _)| name.eq_ignore_ascii_case(&deed.id))
            else {
                return (V_UNDONE, None);
            };
            if deed.want.is_empty() {
                return (V_UNKNOWN, None);
            }
            // 改回「自动」= 撤销处置；降到「手动」仍算处置在位，但今天被降得
            // 更狠（已禁用）也算在位——用户只要「不自动起」这一个结果。
            if deed.want == "auto" {
                return (V_UNDONE, None);
            }
            let held = match deed.want.as_str() {
                "disabled" => start_type == "disabled",
                "demand" => start_type == "demand" || start_type == "disabled",
                _ => false,
            };
            if held {
                (V_KEPT, None)
            } else {
                (V_UNDONE, None)
            }
        }
        _ => {
            // 启动项：处置还在不在位 → 有没有新开机 → 那个镜像跑没跑。
            let present = facts
                .startup
                .iter()
                .find(|(id, _)| id == &deed.id)
                .map(|(_, disabled)| *disabled);
            let reverted = match deed.action.as_str() {
                ACT_ENABLE => true,
                ACT_DISABLE => present.map(|disabled| !disabled).unwrap_or(false),
                ACT_REMOVE => present.is_some(),
                _ => true,
            };
            if reverted {
                return (V_UNDONE, None);
            }
            let Some(image) = deed.image.as_deref() else {
                return (V_UNKNOWN, None);
            };
            // 旧格式（空串）按「有新开机」处理，因为那时还没这条基线。
            let fresh_boot = !facts.boot_at.is_empty() && facts.boot_at != deed.boot_at;
            if !fresh_boot {
                return (V_PENDING, None);
            }
            match facts.apps.iter().find(|a| a.image == image) {
                Some(app_cost) => (V_STILL, Some(app_cost.total_ms)),
                None => (V_KEPT, None),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(id: &str, disabled: bool) -> StartupItem {
        StartupItem {
            id: id.to_string(),
            name: "X".to_string(),
            command: r"C:\Apps\x.exe".to_string(),
            source: "hkcu_run".to_string(),
            scope: "hkcu".to_string(),
            deletable: true,
            disabled,
        }
    }

    fn deed(id: &str, image: Option<&str>, action: &str, boot_at: &str) -> Deed {
        Deed {
            id: id.to_string(),
            name: "X".to_string(),
            image: image.map(|s| s.to_string()),
            kind: KIND_STARTUP.to_string(),
            want: String::new(),
            from: String::new(),
            action: action.to_string(),
            at: 100,
            boot_at: boot_at.to_string(),
            total_ms: Some(4000),
            extra_ms: Some(2500),
        }
    }

    fn facts(at: &str, apps: &[(&str, u64)], items: &[StartupItem]) -> Facts {
        Facts {
            boot_at: at.to_string(),
            apps: apps
                .iter()
                .map(|(image, total)| AppCost {
                    image: image.to_string(),
                    total_ms: *total,
                    extra_ms: 0,
                })
                .collect(),
            startup: items.iter().map(|i| (i.id.clone(), i.disabled)).collect(),
            ..Facts::default()
        }
    }

    /// 开机时刻没变 = 还没开机过，不许说省下。
    #[test]
    fn unchanged_boot_stays_pending() {
        let d = [deed("a:x", Some("x.exe"), ACT_DISABLE, "2026-12-26T01:00:00Z")];
        let i = [item("a:x", true)];
        let c = facts("2026-12-26T01:00:00Z", &[], &i);
        let l = reconcile(&d, KIND_STARTUP, &c);
        assert_eq!(l.pending, 1);
        assert_eq!(l.kept, 0);
        assert_eq!(l.saved_ms, 0);
    }

    /// 经历新开机且镜像没出现 = 认账，省下处置时记的那段。
    #[test]
    fn new_boot_without_image_is_kept() {
        let d = [deed("a:x", Some("x.exe"), ACT_DISABLE, "2026-12-26T01:00:00Z")];
        let i = [item("a:x", true)];
        let c = facts("2026-12-26T09:00:00Z", &[("y.exe", 500)], &i);
        let l = reconcile(&d, KIND_STARTUP, &c);
        assert_eq!(l.kept, 1);
        assert_eq!(l.saved_ms, 4000);
        assert_eq!(l.receipts[0].boot_at, "2026-12-26T09:00:00Z");
    }

    /// 新开机里它照样跑了 = 没认账，给出这次的实际耗时。
    #[test]
    fn new_boot_with_image_is_still() {
        let d = [deed("a:x", Some("x.exe"), ACT_REMOVE, "2026-12-26T01:00:00Z")];
        let c = facts("2026-12-26T09:00:00Z", &[("x.exe", 1200)], &[]);
        let l = reconcile(&d, KIND_STARTUP, &c);
        assert_eq!(l.still, 1);
        assert_eq!(l.receipts[0].seen_ms, Some(1200));
        assert_eq!(l.saved_ms, 0);
    }

    /// 同一 id 只认最新一笔：先关后开，账上是「已撤销」而不是「省下 4 秒」。
    #[test]
    fn only_latest_deed_counts() {
        let mut old = deed("a:x", Some("x.exe"), ACT_DISABLE, "2026-12-26T01:00:00Z");
        old.at = 100;
        let mut new = deed("a:x", Some("x.exe"), ACT_ENABLE, "2026-12-26T01:00:00Z");
        new.at = 200;
        let i = [item("a:x", false)];
        let c = facts("2026-12-26T09:00:00Z", &[("x.exe", 3800)], &i);
        let l = reconcile(&[old, new], KIND_STARTUP, &c);
        assert_eq!(l.receipts.len(), 1);
        assert_eq!(l.undone, 1);
        assert_eq!(l.kept, 0);
        assert_eq!(l.saved_ms, 0);
    }

    /// 禁用了又被别的入口开回来（disabled 变 false）= 撤销，不认账。
    #[test]
    fn re_enabled_entry_is_undone() {
        let d = [deed("a:x", Some("x.exe"), ACT_DISABLE, "2026-12-26T01:00:00Z")];
        let i = [item("a:x", false)];
        let c = facts("2026-12-26T09:00:00Z", &[], &i);
        let l = reconcile(&d, KIND_STARTUP, &c);
        assert_eq!(l.undone, 1);
    }

    /// 认不出镜像名的不给结论。
    #[test]
    fn unknown_image_gives_no_verdict() {
        let d = [deed("a:x", None, ACT_DISABLE, "2026-12-26T01:00:00Z")];
        let i = [item("a:x", true)];
        let c = facts("2026-12-26T09:00:00Z", &[], &i);
        let l = reconcile(&d, KIND_STARTUP, &c);
        assert_eq!(l.unknown, 1);
        assert_eq!(l.pending, 0);
    }

    /// 坏行不吞整本账。
    #[test]
    fn bad_rows_do_not_swallow_the_book() {
        let value = serde_json::json!([
            {"id": "a:x", "name": "X", "action": "disable", "at": 1, "boot_at": ""},
            {"id": "a:y"}
        ]);
        assert_eq!(parse(&value).len(), 1);
    }

    fn task_deed(path: &str, want: &str) -> Deed {
        Deed {
            id: path.to_string(),
            name: "T".to_string(),
            image: None,
            kind: KIND_TASK.to_string(),
            want: want.to_string(),
            from: String::new(),
            action: ACT_DISABLE.to_string(),
            at: 300,
            boot_at: String::new(),
            total_ms: None,
            extra_ms: None,
        }
    }

    fn service_deed(name: &str, want: &str) -> Deed {
        Deed {
            id: name.to_string(),
            name: name.to_string(),
            image: Some("x.exe".to_string()),
            kind: KIND_SERVICE.to_string(),
            want: want.to_string(),
            from: String::new(),
            action: ACT_DISABLE_START.to_string(),
            at: 400,
            boot_at: String::new(),
            total_ms: Some(3000),
            extra_ms: Some(1000),
        }
    }

    /// 任务仍保持禁用 = 认账；不扯开机表，也不报省下多少秒。
    #[test]
    fn task_still_disabled_is_kept() {
        let d = [task_deed(r"\microsoft\edge", "disabled")];
        let f = Facts {
            tasks: vec![(r"\microsoft\edge".to_string(), false)],
            ..Facts::default()
        };
        let l = reconcile(&d, KIND_TASK, &f);
        assert_eq!(l.kept, 1);
        assert_eq!(l.receipts[0].saved_ms, None);
        assert_eq!(l.saved_ms, 0);
    }

    /// 任务被别的工具改回启用 = 已撤销。
    #[test]
    fn task_re_enabled_is_undone() {
        let d = [task_deed(r"\microsoft\edge", "disabled")];
        let f = Facts {
            tasks: vec![(r"\microsoft\edge".to_string(), true)],
            ..Facts::default()
        };
        assert_eq!(reconcile(&d, KIND_TASK, &f).undone, 1);
    }

    /// 任务被删掉 = 已撤销：处置无从谈起，不许说「还禁着」。
    #[test]
    fn missing_task_is_undone() {
        let d = [task_deed(r"\gone\task", "disabled")];
        assert_eq!(reconcile(&d, KIND_TASK, &Facts::default()).undone, 1);
    }

    /// 旧账没有目标值 = 判不了，不猜。
    #[test]
    fn task_without_want_is_unknown() {
        let d = [task_deed(r"\microsoft\edge", "")];
        let f = Facts {
            tasks: vec![(r"\microsoft\edge".to_string(), false)],
            ..Facts::default()
        };
        assert_eq!(reconcile(&d, KIND_TASK, &f).unknown, 1);
    }

    /// 服务仍是处置后的档位 = 认账；被改回自动 = 已撤销。
    #[test]
    fn service_start_type_is_reconciled() {
        let d = [service_deed("w32time", "disabled")];
        let kept = Facts {
            services: vec![("w32time".to_string(), "disabled".to_string())],
            ..Facts::default()
        };
        assert_eq!(reconcile(&d, KIND_SERVICE, &kept).kept, 1);

        let reverted = Facts {
            services: vec![("w32time".to_string(), "auto".to_string())],
            ..Facts::default()
        };
        assert_eq!(reconcile(&d, KIND_SERVICE, &reverted).undone, 1);
    }

    /// 恢复自启这笔账本身就是撤销；降到手动则仍算处置在位。
    #[test]
    fn service_restore_is_undone_and_lowering_holds() {
        let restored = [service_deed("w32time", "auto")];
        let f = Facts {
            services: vec![("w32time".to_string(), "auto".to_string())],
            ..Facts::default()
        };
        assert_eq!(reconcile(&restored, KIND_SERVICE, &f).undone, 1);

        let lowered = [service_deed("w32time", "demand")];
        let still_demand = Facts {
            services: vec![("w32time".to_string(), "demand".to_string())],
            ..Facts::default()
        };
        assert_eq!(reconcile(&lowered, KIND_SERVICE, &still_demand).kept, 1);

        let dropped = Facts {
            services: vec![("w32time".to_string(), "disabled".to_string())],
            ..Facts::default()
        };
        assert_eq!(reconcile(&lowered, KIND_SERVICE, &dropped).kept, 1);
    }

    /// 三类各算各的：取哪一类只回哪一类的账。
    #[test]
    fn kinds_do_not_leak_into_each_other() {
        let d = [
            deed("a:x", Some("x.exe"), ACT_DISABLE, "2026-12-26T01:00:00Z"),
            task_deed(r"\microsoft\edge", "disabled"),
            service_deed("w32time", "disabled"),
        ];
        let f = Facts {
            boot_at: "2026-12-26T09:00:00Z".to_string(),
            startup: vec![("a:x".to_string(), true)],
            tasks: vec![(r"\microsoft\edge".to_string(), false)],
            services: vec![("w32time".to_string(), "disabled".to_string())],
            ..Facts::default()
        };
        assert_eq!(reconcile(&d, KIND_STARTUP, &f).receipts.len(), 1);
        assert_eq!(reconcile(&d, KIND_TASK, &f).receipts.len(), 1);
        assert_eq!(reconcile(&d, KIND_SERVICE, &f).receipts.len(), 1);
        assert_eq!(reconcile(&d, KIND_TASK, &f).receipts[0].kind, KIND_TASK);
    }

    /// 同一对象处置过多次：体检只认最后一笔，否则「先禁用后恢复」会被读成还关着。
    #[test]
    fn latest_keeps_one_per_object() {
        let mut a = deed("a:x", Some("x.exe"), ACT_DISABLE, "2026-12-26T01:00:00Z");
        a.at = 100;
        let mut b = deed("a:x", Some("x.exe"), ACT_ENABLE, "2026-12-26T01:00:00Z");
        b.at = 300;
        let mut c = deed("a:y", Some("y.exe"), ACT_DISABLE, "2026-12-26T01:00:00Z");
        c.at = 200;
        let out = latest(&[a, b, c]);
        assert_eq!(out.len(), 2);
        let x = out.iter().find(|d| d.id == "a:x").expect("x 应留下");
        assert_eq!(x.action, ACT_ENABLE, "同一对象取 at 更大的那笔");
        assert_eq!(x.at, 300);
    }

    /// 不同类型用同一个 id 时各算各的对象，不许互相盖掉。
    #[test]
    fn latest_does_not_merge_across_kinds() {
        let mut a = deed("w32time", Some("svchost.exe"), ACT_DISABLE, "2026-12-26T01:00:00Z");
        a.at = 100;
        let mut b = a.clone();
        b.kind = KIND_SERVICE.to_string();
        b.at = 200;
        let out = latest(&[a, b]);
        assert_eq!(out.len(), 2);
    }
}
