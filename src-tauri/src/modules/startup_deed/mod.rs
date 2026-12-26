//! 启动项处置账：关掉之后谁认账。
//!
//! 3.5.0 起能关、3.6.0 起能顺着慢应用追到来源，但「关掉省了多少」一直没人认账：
//! 用户关完一条只能等着，下次开机也没人告诉他那次到底跑没跑。这本账就是认账的
//! 依据——每次处置（禁用 / 移除 / 重新启用）落一条，记下**处置当时**的耗时与当时
//! 的「上一次开机时刻」；下次开机后拿新的开机时刻和全量应用耗时表回来对账。
//!
//! 四条硬口径：
//! 1. 只对同一个 id 的**最新一笔**出回执。用户先关再开，旧账不能再拿去吹省下多少。
//! 2. 「没跑到」必须有新开机事件作证：开机时刻和处置时记的一样，就是 `pending`，
//!    不许把「还没开机过」说成「已省下」。
//! 3. 判定「它这次跑没跑」只看那次启动事件里**有没有这个镜像名**，不设耗时下限——
//!    跑了 300 ms 也是跑了；所以这里也不用 `boot_perf::SLOW_APP_FLOOR_MS`。
//! 4. 认不出来的（命令行解析不出镜像名）进 `unknown`，不给结论；宁可不说，不许乱说。
//!
//! 落盘 `startup-deeds.json`，只保留最近 [`CAP`] 条：这是回执，不是档案库。

use serde::{Deserialize, Serialize};
use std::sync::Mutex;
use tauri::AppHandle;
use tauri_plugin_store::StoreExt;

use super::boot_perf::{self, AppCosts};
use super::startup::{StartupItem, StartupOutcome};

const STORE_PATH: &str = "startup-deeds.json";
const STORE_KEY: &str = "deeds";
/// 留多少条处置：够覆盖最近几轮折腾就行，太老的账开机日志也早已滚掉。
const CAP: usize = 60;

/// 动作码，前端据此说话；`disable` / `enable` / `remove`。
pub const ACT_DISABLE: &str = "disable";
pub const ACT_ENABLE: &str = "enable";
pub const ACT_REMOVE: &str = "remove";

/// 结局码。
/// `pending` 还没经历过新开机；`kept` 新开机里它没跑（省下了）；
/// `still` 新开机里它照样跑了；`undone` 处置已被撤（又开回来 / 又长回来）；
/// `unknown` 认不出镜像名，判不了。
pub const V_PENDING: &str = "pending";
pub const V_KEPT: &str = "kept";
pub const V_STILL: &str = "still";
pub const V_UNDONE: &str = "undone";
pub const V_UNKNOWN: &str = "unknown";

/// 一笔处置。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Deed {
    /// `<source>:<name>`，与 `StartupItem::id` 同一套。
    pub id: String,
    pub name: String,
    /// 启动项命令行解析出的镜像名（小写）；解析不出就是 `None`。
    pub image: Option<String>,
    /// [`ACT_DISABLE`] / [`ACT_ENABLE`] / [`ACT_REMOVE`]。
    pub action: String,
    /// 处置时刻（epoch 秒）。
    pub at: i64,
    /// 处置当时读到的「上一次开机时刻」（UTC ISO）。读不到是空串，不准。
    pub boot_at: String,
    /// 处置当时这条记录在那次开机里花的总时间。读不到就是 `None`。
    pub total_ms: Option<u64>,
    /// 其中比预期多花的部分。
    pub extra_ms: Option<u64>,
}

/// 一笔账的对账结果，前端逐条说话用。
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct DeedReceipt {
    pub id: String,
    pub name: String,
    pub image: Option<String>,
    pub action: String,
    pub at: i64,
    /// [`V_PENDING`] / [`V_KEPT`] / [`V_STILL`] / [`V_UNDONE`] / [`V_UNKNOWN`]。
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

/// 落一笔处置。
///
/// `item` 是**写之前**枚举到的那一行（移除之后它就查不到了，所以必须由调用方先取），
/// `costs` 是写之前读到的上次开机耗时表（提权受限时是 `Err`，调用方给 `None`）。
/// 记账是副产物：失败不改变处置本身的结论，所以调用方忽略返回值。
pub fn record(
    app: &AppHandle,
    outcome: &StartupOutcome,
    action: &str,
    item: Option<&StartupItem>,
    costs: Option<&AppCosts>,
) -> Result<(), String> {
    let _guard = DEED_WRITE.lock().map_err(|e| e.to_string())?;
    let mut deeds = load(app);

    // 镜像名：优先按这次写之前的命令行解析；解析不出就沿用同一个 id 上一笔记过的
    // （禁用过的条目还在清单里，命令行不会变；移除后的命令行已不可得）。
    let image = item
        .and_then(|i| boot_perf::image_of(&i.command))
        .or_else(|| {
            deeds
                .iter()
                .rev()
                .find(|d| d.id == outcome.id)
                .and_then(|d| d.image.clone())
        });
    let at = costs.map(|c| c.at.clone()).unwrap_or_default();
    let cost = image
        .as_ref()
        .zip(costs)
        .and_then(|(img, c)| c.apps.iter().find(|a| &a.image == img));

    deeds.push(Deed {
        id: outcome.id.clone(),
        name: outcome.name.clone(),
        image,
        action: action.to_string(),
        at: now_epoch(),
        boot_at: at,
        total_ms: cost.map(|c| c.total_ms),
        extra_ms: cost.map(|c| c.extra_ms),
    });
    if deeds.len() > CAP {
        let drop = deeds.len() - CAP;
        deeds.drain(0..drop);
    }
    save(app, &deeds)
}

/// 读整本账并现算回执。
pub fn ledger(app: &AppHandle, items: &[StartupItem], costs: &AppCosts) -> DeedLedger {
    reconcile(&load(app), items, costs)
}

/// 对账。纯计算，便于单测：只吃账、当前清单、上次开机耗时表。
pub fn reconcile(deeds: &[Deed], items: &[StartupItem], costs: &AppCosts) -> DeedLedger {
    // 每个 id 只认最新一笔：按 at 倒序扫，先见到的就是最新。
    let mut order: Vec<&Deed> = deeds.iter().collect();
    order.sort_by_key(|d| d.at);
    order.reverse();
    let mut seen: Vec<&str> = Vec::new();
    let mut ledger = DeedLedger::default();

    for deed in order {
        if seen.contains(&deed.id.as_str()) {
            continue;
        }
        seen.push(deed.id.as_str());

        let present = items.iter().find(|i| i.id == deed.id);
        // 处置是否还在位：禁用又开了、移除了又长回来，都算被撤。
        let reverted = match deed.action.as_str() {
            ACT_ENABLE => true,
            ACT_DISABLE => present.map(|i| !i.disabled).unwrap_or(false),
            ACT_REMOVE => present.is_some(),
            _ => true,
        };
        // 有没有经历过新的开机：时刻变了才算。旧格式（空串）按「有新开机」处理，
        // 因为那时还没这条基线，只能靠当前这次开机去判。
        let fresh_boot = !costs.at.is_empty() && costs.at != deed.boot_at;

        let (verdict, seen_ms) = if reverted {
            (V_UNDONE, None)
        } else if deed.image.is_none() {
            (V_UNKNOWN, None)
        } else if !fresh_boot {
            (V_PENDING, None)
        } else {
            let img = deed.image.as_deref().unwrap_or_default();
            match costs.apps.iter().find(|a| a.image == img) {
                Some(app_cost) => (V_STILL, Some(app_cost.total_ms)),
                None => (V_KEPT, None),
            }
        };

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
            action: deed.action.clone(),
            at: deed.at,
            verdict: verdict.to_string(),
            seen_ms,
            saved_ms: if verdict == V_KEPT { deed.total_ms } else { None },
            boot_at: costs.at.clone(),
        });
    }
    ledger
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modules::boot_perf::AppCost;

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
            action: action.to_string(),
            at: 100,
            boot_at: boot_at.to_string(),
            total_ms: Some(4000),
            extra_ms: Some(2500),
        }
    }

    fn costs(at: &str, apps: &[(&str, u64)]) -> AppCosts {
        AppCosts {
            at: at.to_string(),
            apps: apps
                .iter()
                .map(|(image, total)| AppCost {
                    image: image.to_string(),
                    total_ms: *total,
                    extra_ms: 0,
                })
                .collect(),
        }
    }

    /// 开机时刻没变 = 还没开机过，不许说省下。
    #[test]
    fn unchanged_boot_stays_pending() {
        let d = [deed("a:x", Some("x.exe"), ACT_DISABLE, "2026-12-26T01:00:00Z")];
        let i = [item("a:x", true)];
        let c = costs("2026-12-26T01:00:00Z", &[]);
        let l = reconcile(&d, &i, &c);
        assert_eq!(l.pending, 1);
        assert_eq!(l.kept, 0);
        assert_eq!(l.saved_ms, 0);
    }

    /// 经历新开机且镜像没出现 = 认账，省下处置时记的那段。
    #[test]
    fn new_boot_without_image_is_kept() {
        let d = [deed("a:x", Some("x.exe"), ACT_DISABLE, "2026-12-26T01:00:00Z")];
        let i = [item("a:x", true)];
        let c = costs("2026-12-26T09:00:00Z", &[("y.exe", 500)]);
        let l = reconcile(&d, &i, &c);
        assert_eq!(l.kept, 1);
        assert_eq!(l.saved_ms, 4000);
        assert_eq!(l.receipts[0].boot_at, "2026-12-26T09:00:00Z");
    }

    /// 新开机里它照样跑了 = 没认账，给出这次的实际耗时。
    #[test]
    fn new_boot_with_image_is_still() {
        let d = [deed("a:x", Some("x.exe"), ACT_REMOVE, "2026-12-26T01:00:00Z")];
        let c = costs("2026-12-26T09:00:00Z", &[("x.exe", 1200)]);
        let l = reconcile(&d, &[], &c);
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
        let c = costs("2026-12-26T09:00:00Z", &[("x.exe", 3800)]);
        let l = reconcile(&[old, new], &i, &c);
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
        let c = costs("2026-12-26T09:00:00Z", &[]);
        let l = reconcile(&d, &i, &c);
        assert_eq!(l.undone, 1);
    }

    /// 认不出镜像名的不给结论。
    #[test]
    fn unknown_image_gives_no_verdict() {
        let d = [deed("a:x", None, ACT_DISABLE, "2026-12-26T01:00:00Z")];
        let i = [item("a:x", true)];
        let c = costs("2026-12-26T09:00:00Z", &[]);
        let l = reconcile(&d, &i, &c);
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
}
