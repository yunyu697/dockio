// 「这条规则上一轮后台真的看过它吗、看到多少」——落盘的评估证据。
//
// 只靠台账回答不了这件事：被门槛挡下的一轮**不写台账**（那不是一次清理），
// 于是「处置后一直没越线」和「后台根本没在看它」在两处读数里长得一模一样。
// 规则行要能认「我上次改的那一下生效了没有」，就必须有一份「评估过」的证据，
// 而且它要落盘——只存内存的话，重启一次所有规则就都变成「从没被看过」。
//
// 写盘有节流：档位、读数、门槛都没变时，半小时才刷新一次时刻。5 分钟一轮、
// 十几条规则，不节流就是每隔 5 分钟整表重写一遍，纯属自己给自己加 IO。

use crate::core::config::RuleConfig;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use tauri::AppHandle;
use tauri_plugin_store::StoreExt;

pub const STORE_PATH: &str = "rule-evals.json";
pub const STORE_KEY: &str = "evals";
/// 证据的保质期。比回执期短：它要回答的是「最近有没有人在看」，
/// 不是长期履历，留着只会让文件越长越大。
pub const KEEP_SECS: i64 = 7 * 24 * 3600;
/// 值没变时，最多这么久刷新一次时刻。
const REFRESH_SECS: i64 = 30 * 60;

/// 一条规则最近一次被后台评估的结果。
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct EvalNote {
    /// Unix 秒。
    pub at: i64,
    /// 那一轮判到哪一档：`under` / `blind` / `cooling` / `waiting` / `notify` / `live`。
    pub verdict: String,
    /// 当时的读数；`-1` = 量不到。
    pub metric: i64,
    /// 当时的门槛。规则没设门槛就是 0。
    pub threshold: i64,
}

pub type EvalMap = BTreeMap<String, EvalNote>;

/// 一组规则最近一次评估的汇总。
///
/// 体检行问的是「这个目标后台到底看没看」，而一个目标可能被两三条规则盯着：
/// 只看有没有记录会漏，只看一条会答错。量不到的条数单独数出来——「读过、没到线」
/// 和「一条都读不到」在体检表上是两种结论，混成一种就会把人支去查错方向。
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct EvalAgg {
    /// 有评估证据的规则条数。
    pub seen: usize,
    /// 其中最近一次判为「量不到」的条数。
    pub blind: usize,
    /// 这批规则里最近一次被评估的时刻（0 = 一条都没评估过）。
    pub last_at: i64,
}

/// 只管给定的这些规则 id，别的规则在不在文件里与本次判定无关。
pub fn agg_of(map: &EvalMap, ids: &[String]) -> EvalAgg {
    let mut agg = EvalAgg::default();
    for id in ids {
        let Some(note) = map.get(id) else {
            continue;
        };
        agg.seen += 1;
        if note.verdict == "blind" {
            agg.blind += 1;
        }
        if note.at > agg.last_at {
            agg.last_at = note.at;
        }
    }
    agg
}

/// 记一条评估。返回是否真的写了盘（没变且不到刷新间隔就是 false）。
///
/// 纯函数版本，测试直接用：落盘与否只是 IO，判定必须能单独验。
pub fn note_in(
    map: &mut EvalMap,
    id: &str,
    at: i64,
    verdict: &str,
    metric: i64,
    threshold: i64,
) -> bool {
    let changed = match map.get(id) {
        None => true,
        Some(prev) => {
            prev.verdict != verdict
                || prev.metric != metric
                || prev.threshold != threshold
                || at - prev.at >= REFRESH_SECS
        }
    };
    if !changed {
        return false;
    }
    map.insert(
        id.to_string(),
        EvalNote {
            at,
            verdict: verdict.to_string(),
            metric,
            threshold,
        },
    );
    true
}

/// 清掉过期的证据。返回清掉几条。
pub fn prune_in(map: &mut EvalMap, now: i64) -> usize {
    let before = map.len();
    map.retain(|_, note| now - note.at < KEEP_SECS);
    before - map.len()
}

fn load(app: &AppHandle) -> EvalMap {
    let Ok(store) = app.store(STORE_PATH) else {
        return EvalMap::new();
    };
    let Some(value) = store.get(STORE_KEY) else {
        return EvalMap::new();
    };
    serde_json::from_value(value).unwrap_or_default()
}

fn save(app: &AppHandle, map: &EvalMap) -> Result<(), String> {
    let store = app.store(STORE_PATH).map_err(|e| e.to_string())?;
    let value = serde_json::to_value(map).map_err(|e| e.to_string())?;
    store.set(STORE_KEY, value);
    store.save().map_err(|e| e.to_string())
}

pub fn note(app: &AppHandle, id: &str, at: i64, verdict: &str, metric: i64, threshold: i64) {
    let mut map = load(app);
    // 顺手清掉过期的：规则删掉时的那次清理不一定发生在有人保存设置的时刻，
    // 靠这里把窗口外的证据带走，文件才不会无限长。
    let pruned = prune_in(&mut map, at);
    if !note_in(&mut map, id, at, verdict, metric, threshold) {
        if pruned > 0 {
            let _ = save(app, &map);
        }
        return;
    }
    let _ = save(app, &map);
}

/// 规则表一变，顺手把已经不在表里的证据清掉：规则都删了，
/// 还留着「它昨天评估过」只会误导下一次同 id 的新规则。
pub fn retain_rules(app: &AppHandle, rules: &[RuleConfig]) {
    let mut map = load(app);
    let before = map.len();
    map.retain(|id, _| rules.iter().any(|r| &r.id == id));
    if map.len() != before {
        let _ = save(app, &map);
    }
}

pub fn all(app: &AppHandle) -> EvalMap {
    load(app)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(at: i64, verdict: &str) -> EvalNote {
        EvalNote {
            at,
            verdict: verdict.into(),
            metric: 10,
            threshold: 20,
        }
    }

    /// 体检行问「这个目标后台看没看」时拿到的那一份汇总：数得清几条有证据、
    /// 几条读不到、最近一次是什么时候。三条规则各占一种，一次全验。
    #[test]
    fn agg_counts_seen_and_blind() {
        let mut map = EvalMap::new();
        map.insert("a".into(), sample(100, "under"));
        map.insert("b".into(), sample(300, "blind"));
        map.insert("c".into(), sample(200, "live"));
        let ids: Vec<String> = ["a", "b", "c", "d"].iter().map(|s| s.to_string()).collect();
        let agg = agg_of(&map, &ids);
        assert_eq!(agg.seen, 3);
        assert_eq!(agg.blind, 1);
        assert_eq!(agg.last_at, 300);

        // 没证据的那条不参与，也不能把 last_at 拉成 0 以外的值。
        let only_missing: Vec<String> = vec!["d".to_string()];
        assert_eq!(agg_of(&map, &only_missing), EvalAgg::default());
    }

    #[test]
    fn first_sight_always_writes() {
        let mut map = EvalMap::new();
        assert!(note_in(&mut map, "r", 1000, "under", 100, 200));
        assert_eq!(map["r"].verdict, "under");
        assert_eq!(map["r"].metric, 100);
    }

    #[test]
    fn unchanged_values_are_throttled() {
        let mut map = EvalMap::new();
        note_in(&mut map, "r", 1000, "under", 100, 200);
        // 5 分钟一轮，什么都没变：不写。
        assert!(!note_in(&mut map, "r", 1300, "under", 100, 200));
        // 档位一变就写：这一轮和上一轮说的不是一回事。
        assert!(note_in(&mut map, "r", 1300, "live", 300, 200));
        // 读数变了也要写：规则行要能说「刚刚看到多少」。
        assert!(note_in(&mut map, "r", 1400, "live", 320, 200));
        // 什么都没变，但过了刷新间隔：刷新时刻，别让「最近评估」停在半小时前。
        assert!(note_in(&mut map, "r", 1400 + REFRESH_SECS, "live", 320, 200));
        assert_eq!(map["r"].at, 1400 + REFRESH_SECS);
    }

    #[test]
    fn old_evidence_is_pruned() {
        let mut map = EvalMap::new();
        note_in(&mut map, "old", 1000, "under", 1, 2);
        note_in(&mut map, "fresh", 1000 + KEEP_SECS, "under", 1, 2);
        let now = 1000 + KEEP_SECS + 10;
        assert_eq!(prune_in(&mut map, now), 1);
        assert!(!map.contains_key("old"));
        assert!(map.contains_key("fresh"));
    }
}
