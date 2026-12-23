// 规则「越线」的历史：这条规则在过去这些天里，真的越过门槛几次。
//
// 为什么要单独记：规则页只能说「现在 11 GB，没到 20 GB 门槛，涨过才会动」，
// 但用户真正想知道的是「它到底会不会涨到那儿」。回收站清了会掉回去、目录通常
// 单调上涨、缩略图缓存来回波动——三种走势下同一个「没到门槛」含义完全不同。
//
// 内存里的趋势环只留 60 个样本（约 5 小时），撑不起这个判断，所以越线事实要
// 单独落盘，并且**记下从什么时候开始记**：刚装上这版就报「近 30 天 0 次」是
// 假话，只能说「自 12-23 起 0 次」。

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use tauri::AppHandle;
use tauri_plugin_store::StoreExt;

pub(crate) const STORE_PATH: &str = "rule-crossings.json";
const STORE_KEY: &str = "trails";
/// 每条规则最多留这么多次越线事件，够 90 天用。
const CAP: usize = 240;
/// 超过这个时间的越线事件在写入时顺手清掉。
const KEEP_SECS: i64 = 90 * 24 * 3600;

/// 一次越线：什么时候、当时多少、门槛多少。
///
/// 门槛一起存是必要的：用户改过门槛之后，旧事件是按旧门槛算的，
/// 「近 30 天越线几次」这件事只有在门槛没变过的前提下才可比。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Crossing {
    pub at: i64,
    pub bytes: i64,
    pub threshold: i64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Trail {
    /// 从什么时候开始盯着这条规则（unix 秒）。第一次观察到它时写入。
    pub since: i64,
    /// 越线事件，时间升序。
    #[serde(default)]
    pub crossings: Vec<Crossing>,
}

/// 每轮观察时用的「上一轮越没越线」。`None` = 还没有基线（进程刚起 / 规则刚建）。
///
/// 这个状态**不能落盘**：重启后如果把「现在已越线」当成一次新的上升沿，每次开机
/// 都会凭空多记一次越线，历史立刻失真。宁可丢一次跨越也不许编一次。
fn edges() -> &'static Mutex<HashMap<String, bool>> {
    static EDGES: OnceLock<Mutex<HashMap<String, bool>>> = OnceLock::new();
    EDGES.get_or_init(|| Mutex::new(HashMap::new()))
}

/// 越线历史的存储入口。
///
/// 产品和测试走同一套逻辑：产品是 store 文件，测试是内存表。不抽这一层的话
/// 「上升沿记一条」「没有新事实不写盘」这些真正会出错的地方只能靠人眼读代码。
pub trait TrailStore {
    fn load(&self) -> HashMap<String, Trail>;
    fn save(&self, trails: &HashMap<String, Trail>);
}

struct StoreFile<'a>(&'a AppHandle);

impl TrailStore for StoreFile<'_> {
    fn load(&self) -> HashMap<String, Trail> {
        let Ok(store) = self.0.store(STORE_PATH) else {
            return HashMap::new();
        };
        let Some(value) = store.get(STORE_KEY) else {
            return HashMap::new();
        };
        serde_json::from_value(value).unwrap_or_default()
    }

    fn save(&self, trails: &HashMap<String, Trail>) {
        let Ok(store) = self.0.store(STORE_PATH) else {
            return;
        };
        let Ok(value) = serde_json::to_value(trails) else {
            return;
        };
        store.set(STORE_KEY, value);
        let _ = store.save();
    }
}

/// 这一步算不算一次新的越线。`prev == None` 是首次观察，只立基线不记事件。
fn is_new_crossing(prev: Option<bool>, over: bool) -> bool {
    prev == Some(false) && over
}

/// 写入前顺手裁剪：留 90 天、最多 CAP 条。
fn trim(crossings: &mut Vec<Crossing>, now: i64) {
    let cutoff = now - KEEP_SECS;
    crossings.retain(|c| c.at >= cutoff);
    if crossings.len() > CAP {
        let drop = crossings.len() - CAP;
        crossings.drain(0..drop);
    }
}

/// 窗口内越线几次 + 记录是否覆盖满整个窗口。纯计算，不碰盘。
fn window(trail: &Trail, now: i64, days: i64) -> (usize, bool) {
    let window_start = now - days * 24 * 3600;
    let n = trail
        .crossings
        .iter()
        .filter(|c| c.at >= window_start)
        .count();
    (n, trail.since != 0 && trail.since <= window_start)
}

/// 每轮采集后调一次：把这一轮的「越没越线」喂进来，越线的那一跳记一条。
///
/// 只从「没越线」跳到「越线」时记（上升沿）。一直越线不重复记——那不是新事实，
/// 只是同一件事还在继续；掉回门槛以下再涨上来，才算第二次。
pub fn observe(app: &AppHandle, rule_id: &str, now: i64, bytes: i64, threshold: i64) {
    observe_in(&StoreFile(app), rule_id, now, bytes, threshold);
}

pub(crate) fn observe_in(
    store: &dyn TrailStore,
    rule_id: &str,
    now: i64,
    bytes: i64,
    threshold: i64,
) {
    if bytes < 0 || threshold <= 0 {
        return;
    }
    let over = bytes >= threshold;

    // 先只算「这一步算不算越线」，不在锁里做 IO。
    let crossed = {
        let Ok(mut map) = edges().lock() else {
            return;
        };
        let prev = map.insert(rule_id.to_string(), over);
        is_new_crossing(prev, over)
    };

    let mut trails = store.load();
    let entry = trails.entry(rule_id.to_string()).or_default();
    let mut dirty = false;
    if entry.since == 0 {
        entry.since = now;
        dirty = true;
    }
    if crossed {
        entry.crossings.push(Crossing {
            at: now,
            bytes,
            threshold,
        });
        trim(&mut entry.crossings, now);
        dirty = true;
    }
    // 没有新事实就不写盘：这条路径每 5 分钟走一次，稳定期不该产生任何 IO。
    if dirty {
        store.save(&trails);
    }
}

/// 规则被删掉时把它那截历史一起清掉，别在文件里留孤儿。
pub fn forget(app: &AppHandle, rule_id: &str) {
    forget_in(&StoreFile(app), rule_id);
}

fn forget_in(store: &dyn TrailStore, rule_id: &str) {
    if let Ok(mut map) = edges().lock() {
        map.remove(rule_id);
    }
    let mut trails = store.load();
    if trails.remove(rule_id).is_some() {
        store.save(&trails);
    }
}

pub fn trail(app: &AppHandle, rule_id: &str) -> Option<Trail> {
    trail_in(&StoreFile(app), rule_id)
}

fn trail_in(store: &dyn TrailStore, rule_id: &str) -> Option<Trail> {
    store.load().remove(rule_id)
}

/// 近 `days` 天越线几次，以及记录是否真的覆盖了这么久。
///
/// 返回 `(n, covered)`：`covered == false` 表示开始记录的时点还在窗口之内，
/// 这时候 `n` 只能念成「自 X 起 n 次」，不能说「近 30 天 n 次」。
pub fn count_recent(app: &AppHandle, rule_id: &str, now: i64, days: i64) -> Option<(usize, bool)> {
    count_recent_in(&StoreFile(app), rule_id, now, days)
}

fn count_recent_in(
    store: &dyn TrailStore,
    rule_id: &str,
    now: i64,
    days: i64,
) -> Option<(usize, bool)> {
    let trail = trail_in(store, rule_id)?;
    if trail.since == 0 {
        return None;
    }
    Some(window(&trail, now, days))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    /// 内存版存储：只为实现存在性，测试结束后一起丢。
    #[derive(Default)]
    struct MemStore {
        trails: RefCell<HashMap<String, Trail>>,
        saves: RefCell<usize>,
    }

    impl TrailStore for MemStore {
        fn load(&self) -> HashMap<String, Trail> {
            self.trails.borrow().clone()
        }
        fn save(&self, trails: &HashMap<String, Trail>) {
            *self.saves.borrow_mut() += 1;
            *self.trails.borrow_mut() = trails.clone();
        }
    }

    impl MemStore {
        fn saves(&self) -> usize {
            *self.saves.borrow()
        }
    }

    /// 只测纯逻辑：上升沿、窗口计数、裁剪。落盘那一层要 AppHandle，进真机探针。
    #[test]
    fn only_the_rising_edge_counts() {
        let mut prev: Option<bool> = None;
        let mut events = 0;
        // 一直是「越线」不算；掉下去再涨上来才算第二次。
        for over in [true, true, true, false, true, true, false, false, true] {
            if is_new_crossing(prev, over) {
                events += 1;
            }
            prev = Some(over);
        }
        // 第一次见（prev=None）只立基线，哪怕当时已经越线也不算一次。
        assert_eq!(events, 2);
    }

    /// 开机第一次就撞上门槛不能凭空多一条：这条路径一年会走几百次。
    #[test]
    fn first_sighting_never_invents_an_event() {
        assert!(!is_new_crossing(None, true));
        assert!(!is_new_crossing(None, false));
        assert!(is_new_crossing(Some(false), true));
        assert!(!is_new_crossing(Some(true), true));
        assert!(!is_new_crossing(Some(true), false));
    }

    #[test]
    fn window_counting_respects_the_start_of_recording() {
        let now = 1_000_000_000i64;
        let day = 24 * 3600;
        let mut trail = Trail {
            since: now - 10 * day,
            crossings: vec![
                Crossing {
                    at: now - 40 * day,
                    bytes: 1,
                    threshold: 1,
                },
                Crossing {
                    at: now - 2 * day,
                    bytes: 1,
                    threshold: 1,
                },
            ],
        };
        // 窗口外的旧事件不算；但 since 落在窗口内，所以不能念成「近 30 天」。
        assert_eq!(window(&trail, now, 30), (1, false));
        // 记录够老，才允许说满 30 天。
        trail.since = now - 60 * day;
        assert_eq!(window(&trail, now, 30), (1, true));
    }

    /// 90 天和 CAP 两道闸都要真的裁，不然文件会一年一年地胖下去。
    #[test]
    fn trimming_drops_old_and_excess_events() {
        let now = 1_000_000_000i64;
        let day = 24 * 3600;
        let mut events: Vec<Crossing> = (0..CAP as i64 + 10)
            .map(|i| Crossing {
                at: now - i * 3600,
                bytes: 1,
                threshold: 1,
            })
            .collect();
        // 两条 100 天前的，必须按时间被清掉。
        events.push(Crossing {
            at: now - 100 * day,
            bytes: 1,
            threshold: 1,
        });
        trim(&mut events, now);
        assert_eq!(events.len(), CAP);
        assert!(events.iter().all(|c| c.at >= now - KEEP_SECS));
    }

    /// 走真实路径：首次只立基线、越线记一条、稳定期一次盘都不写。
    #[test]
    fn observe_writes_only_when_something_new_happens() {
        let store = MemStore::default();
        let id = "unit-observe-io";
        let base = 1_700_000_000i64;

        // 第一轮：立基线（since 落盘一次），没有越线事件。
        observe_in(&store, id, base, 10, 100);
        assert_eq!(store.saves(), 1);
        let t = store.load().remove(id).unwrap();
        assert_eq!(t.since, base);
        assert!(t.crossings.is_empty());

        // 第二轮：还在门槛下 → 什么都不写。
        observe_in(&store, id, base + 300, 50, 100);
        assert_eq!(store.saves(), 1);

        // 第三轮：越线 → 记一条。
        observe_in(&store, id, base + 600, 120, 100);
        assert_eq!(store.saves(), 2);
        // 第四轮：继续越线 → 不是新事实，不写。
        observe_in(&store, id, base + 900, 150, 100);
        assert_eq!(store.saves(), 2);

        // 掉下去再涨回来 → 第二条。
        observe_in(&store, id, base + 1200, 10, 100);
        observe_in(&store, id, base + 1500, 130, 100);
        let t = store.load().remove(id).unwrap();
        assert_eq!(t.crossings.len(), 2);
        assert_eq!(t.crossings[0].at, base + 600);
        assert_eq!(t.crossings[1].at, base + 1500);
        // 读数负数（量不到）不入账，免得留下一条假越线。
        observe_in(&store, id, base + 1800, -1, 100);
        assert_eq!(store.load().remove(id).unwrap().crossings.len(), 2);
        forget_in(&store, id);
    }

    /// 删规则要连历史一起清，否则同名新规则会继承别人的战绩。
    #[test]
    fn forget_clears_store_and_edge_state() {
        let store = MemStore::default();
        let id = "unit-forget";
        let base = 1_700_000_000i64;
        observe_in(&store, id, base, 0, 100);
        observe_in(&store, id, base + 300, 200, 100);
        assert!(count_recent_in(&store, id, base + 300, 30).is_some());
        forget_in(&store, id);
        assert!(count_recent_in(&store, id, base + 300, 30).is_none());
        // 边沿状态也清了：重新观察时按「第一次见」处理，不会补记一条。
        let saves_before = store.saves();
        observe_in(&store, id, base + 600, 300, 100);
        assert_eq!(store.saves(), saves_before + 1);
        assert!(store.load().remove(id).unwrap().crossings.is_empty());
    }
}
