//! 归口表上的「先放着」：认领一行，到点或结论变了自动回来。
//!
//! 归口表的价值在于「哪几处配了白配」，可一旦配了十几条规则，那些「我已经知道、
//! 现在不想动手」的行会把真正该看的那几条淹掉。隐藏又不行——藏起来就没人记得
//! 它是被藏过的。
//!
//! 所以认领记的是**「这一刻这一档我知道了」**，不是「这行永远别管」：
//! 到点（默认 7 天）自己回来；结论一变（`fired_fail` → `fired_ok` 之类）立刻回来。
//! 用户按的是「暂缓」，不是「别再告诉我」。

use serde::{Deserialize, Serialize};
use tauri::AppHandle;
use tauri_plugin_store::StoreExt;

const STORE_PATH: &str = "checkup-snooze.json";
const STORE_KEY: &str = "snooze";
/// 默认认领时长：一周。
pub const WINDOW_SECS: i64 = 7 * 24 * 3600;
/// 一次最多认领 30 天：再长就等于关掉这张表了。
pub const MAX_DAYS: i64 = 30;
/// 认领记录的键数上限。规则改了又改也不该把它撑成一本账。
pub const CAP: usize = 200;

/// 一条认领。
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Claim {
    /// 按下「先放着」的时刻（Unix 秒）。
    pub at: i64,
    /// 到这一刻自动回来。
    pub until: i64,
    /// 按下那一刻这一行的结论。结论一变就失效。
    #[serde(default)]
    pub outcome: String,
}

pub type ClaimMap = std::collections::BTreeMap<String, Claim>;

/// 认领键与归口表的行键同口径：`rule:<id>` / `plan:<id>`。
pub fn key_of(kind: &str, id: &str) -> String {
    format!("{kind}:{id}")
}

/// 认领时长：给了就按给的（上限 [`MAX_DAYS`]），没给或给了个非正数就按默认一周。
pub fn span_secs(days: i64) -> i64 {
    if days <= 0 {
        WINDOW_SECS
    } else {
        days.min(MAX_DAYS) * 24 * 3600
    }
}

/// 清掉已经过期的认领。只动内存里的这份，落盘由调用方决定。
pub fn prune_in(map: &mut ClaimMap, now: i64) {
    map.retain(|_, claim| claim.until > now);
}

/// 记一条认领，返回到期时刻。先清过期条目，再按上限挤掉最早的那条。
pub fn claim_in(map: &mut ClaimMap, key: &str, outcome: &str, now: i64, days: i64) -> i64 {
    prune_in(map, now);
    if map.len() >= CAP && !map.contains_key(key) {
        // 挤掉最早到期的那条：它已经最接近自己回来，少它一天不改变什么。
        if let Some(oldest) = map
            .iter()
            .min_by_key(|(_, claim)| claim.until)
            .map(|(k, _)| k.clone())
        {
            map.remove(&oldest);
        }
    }
    let until = now + span_secs(days);
    map.insert(
        key.to_string(),
        Claim {
            at: now,
            until,
            outcome: outcome.to_string(),
        },
    );
    until
}

/// 这一行此刻算不算被认领着；算了就返回到期时刻。
///
/// 两个条件缺一不可：还没到期，且结论文本没变。**结论变了必须立刻回来**——
/// 用户认领的是某一档结论，不是这个对象；对象已经换了一种状态，还藏着它等于骗人。
pub fn claimed_in(map: &ClaimMap, key: &str, outcome: &str, now: i64) -> Option<i64> {
    map.get(key)
        .filter(|claim| claim.until > now && claim.outcome == outcome)
        .map(|claim| claim.until)
}

/// 盘上的认领表。读不出来就当空的：多显示几行总比整块表空掉好。
pub fn load(app: &AppHandle) -> ClaimMap {
    let Ok(store) = app.store(STORE_PATH) else {
        return ClaimMap::new();
    };
    let Some(value) = store.get(STORE_KEY) else {
        return ClaimMap::new();
    };
    serde_json::from_value(value).unwrap_or_default()
}

pub fn save(app: &AppHandle, map: &ClaimMap) -> Result<(), String> {
    let store = app.store(STORE_PATH).map_err(|e| e.to_string())?;
    let value = serde_json::to_value(map).map_err(|e| e.to_string())?;
    store.set(STORE_KEY, value);
    store.save().map_err(|e| e.to_string())
}

/// 记一条认领并落盘，返回到期时刻。
pub fn claim(
    app: &AppHandle,
    key: &str,
    outcome: &str,
    now: i64,
    days: i64,
) -> Result<i64, String> {
    let mut map = load(app);
    let until = claim_in(&mut map, key, outcome, now, days);
    save(app, &map)?;
    Ok(until)
}

/// 一批一起认领（「这一族都先放着」），返回这次新认下的条数。
///
/// 已经按同一档认领着的行不再重复计入：用户连点两下不该报「又收起 5 条」。
/// 结论变了的行会被重新认领——那是因为它已经换了一档，重新按下才算数。
pub fn claim_many_in(map: &mut ClaimMap, pairs: &[(String, String)], now: i64, days: i64) -> usize {
    let mut fresh = 0;
    for (key, outcome) in pairs {
        if claimed_in(map, key, outcome, now).is_some() {
            continue;
        }
        claim_in(map, key, outcome, now, days);
        fresh += 1;
    }
    fresh
}

/// 让单独一行回来；返回这一行原本是否真被放着。
pub fn release_in(map: &mut ClaimMap, key: &str) -> bool {
    map.remove(key).is_some()
}

/// 让某一族（`rule` / `plan`）被放着的行全部回来，返回放回来几条。
pub fn release_kind_in(map: &mut ClaimMap, kind: &str) -> usize {
    let prefix = format!("{kind}:");
    let keys: Vec<String> = map
        .keys()
        .filter(|key| key.starts_with(&prefix))
        .cloned()
        .collect();
    for key in &keys {
        map.remove(key);
    }
    keys.len()
}

/// 让所有被放着的行回来，返回放回来几条。
pub fn release_all(app: &AppHandle) -> Result<usize, String> {
    let mut map = load(app);
    let count = map.len();
    map.clear();
    save(app, &map)?;
    Ok(count)
}

/// 一批一起认领并落盘，返回新认下的条数。
pub fn claim_many(
    app: &AppHandle,
    pairs: &[(String, String)],
    now: i64,
    days: i64,
) -> Result<usize, String> {
    let mut map = load(app);
    let fresh = claim_many_in(&mut map, pairs, now, days);
    save(app, &map)?;
    Ok(fresh)
}

/// 让单独一行回来并落盘。
pub fn release(app: &AppHandle, key: &str) -> Result<bool, String> {
    let mut map = load(app);
    let had = release_in(&mut map, key);
    save(app, &map)?;
    Ok(had)
}

/// 让某一族被放着的行全部回来并落盘。
pub fn release_kind(app: &AppHandle, kind: &str) -> Result<usize, String> {
    let mut map = load(app);
    let count = release_kind_in(&mut map, kind);
    save(app, &map)?;
    Ok(count)
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_700_000_000;

    /// 认领不是隐藏：到点必须自己回来，不需要谁来撤销。
    #[test]
    fn a_claim_comes_back_when_it_expires() {
        let mut map = ClaimMap::new();
        claim_in(&mut map, "plan:p1", "fired_fail", NOW, 0);
        assert_eq!(claimed_in(&map, "plan:p1", "fired_fail", NOW), Some(NOW + WINDOW_SECS));
        // 到期那一刻起就不再算被认领。
        assert_eq!(claimed_in(&map, "plan:p1", "fired_fail", NOW + WINDOW_SECS), None);
    }

    /// 结论一变必须立刻回来：用户认领的是「这一档」，不是这个对象。
    #[test]
    fn a_claim_dies_the_moment_the_verdict_changes() {
        let mut map = ClaimMap::new();
        claim_in(&mut map, "rule:r1", "fired_fail", NOW, 7);
        assert!(claimed_in(&map, "rule:r1", "fired_fail", NOW + 60).is_some());
        assert_eq!(claimed_in(&map, "rule:r1", "fired_ok", NOW + 60), None);
        // 回到老结论也不算——认领已经作废了，不认二茬。
        assert!(claimed_in(&map, "rule:r1", "fired_fail", NOW + 60).is_some());
    }

    /// 认领时长有上限，且过期条目会被清掉，别让它变成一本流水。
    #[test]
    fn claims_are_bounded_and_pruned() {
        let mut map = ClaimMap::new();
        assert_eq!(span_secs(0), WINDOW_SECS);
        assert_eq!(span_secs(90), MAX_DAYS * 24 * 3600);
        claim_in(&mut map, "rule:old", "waiting", NOW - 40 * 24 * 3600, 7);
        assert_eq!(map.len(), 1);
        // 下一次认领顺手把过期那条清掉。
        claim_in(&mut map, "rule:new", "waiting", NOW, 7);
        assert_eq!(map.len(), 1);
        assert!(map.contains_key("rule:new"));
    }

    /// 真机：盘上被放着的行现在还算不算数。
    ///
    /// 只读。逐条打印键、认领时刻、到期时刻；已经过期的必须不再算认领，
    /// 否则「放着」就变成了永久隐藏。
    #[test]
    #[ignore]
    fn probe_real_snooze() {
        let base = match std::env::var("APPDATA") {
            Ok(v) => std::path::PathBuf::from(v).join("com.dockio.desktop"),
            Err(_) => {
                println!("没有 APPDATA，跳过");
                return;
            }
        };
        let path = base.join("checkup-snooze.json");
        let raw = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(_) => {
                println!("本机还没有 checkup-snooze.json（从没按过「先放着」）——如实打 0");
                return;
            }
        };
        let map: ClaimMap = serde_json::from_str::<serde_json::Value>(&raw)
            .ok()
            .and_then(|v| v.get(STORE_KEY).cloned())
            .and_then(|v| serde_json::from_value(v).ok())
            .unwrap_or_default();
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        let mut active = 0;
        for (key, claim) in &map {
            let live = claim.until > now;
            if live {
                active += 1;
            }
            println!(
                "· {key:<28} {:<10} 认领于 {} 到期 {} 剩余 {:.1} 天",
                claim.outcome,
                claim.at,
                claim.until,
                (claim.until - now) as f64 / 86400.0
            );
            assert!(
                key.starts_with("rule:") || key.starts_with("plan:"),
                "{key} 的键不在归口表的键空间里"
            );
            // 过期的不能还被当成认领。
            assert_eq!(
                claimed_in(&map, key, &claim.outcome, now).is_some(),
                live,
                "{key} 的到期判定与「还算不算认领」不一致"
            );
        }
        println!("汇总：盘上 {} 条认领 / 此刻仍生效 {active} 条", map.len());
    }

    /// 「这一族一起先放着」只认给它的那几行，且重复按不重复计数。
    #[test]
    fn a_batch_claim_takes_only_what_it_is_given() {
        let mut map = ClaimMap::new();
        let batch = vec![
            ("rule:r1".to_string(), "waiting".to_string()),
            ("rule:r2".to_string(), "fired_fail".to_string()),
        ];
        assert_eq!(claim_many_in(&mut map, &batch, NOW, 0), 2);
        assert_eq!(map.len(), 2);
        // 计划族一行都没被碰。
        assert!(claimed_in(&map, "plan:p1", "waiting", NOW).is_none());
        // 再按一次：已经认着的两行不算新的。
        assert_eq!(claim_many_in(&mut map, &batch, NOW, 0), 0);
        // 其中一行结论翻档了，重新认领要算一条——它确实换了档。
        let again = vec![("rule:r2".to_string(), "fired_ok".to_string())];
        assert_eq!(claim_many_in(&mut map, &again, NOW, 0), 1);
        assert_eq!(
            claimed_in(&map, "rule:r2", "fired_ok", NOW),
            Some(NOW + WINDOW_SECS)
        );
        assert!(claimed_in(&map, "rule:r2", "fired_fail", NOW).is_none());
    }

    /// 单行撤销只动那一行，别把同族别的行也放回来。
    #[test]
    fn releasing_one_row_leaves_the_rest_parked() {
        let mut map = ClaimMap::new();
        claim_in(&mut map, "rule:r1", "waiting", NOW, 0);
        claim_in(&mut map, "rule:r2", "waiting", NOW, 0);
        assert!(release_in(&mut map, "rule:r1"));
        assert_eq!(map.len(), 1);
        assert!(claimed_in(&map, "rule:r1", "waiting", NOW).is_none());
        assert!(claimed_in(&map, "rule:r2", "waiting", NOW).is_some());
        // 再撤一次：本来就不在，如实报 false。
        assert!(!release_in(&mut map, "rule:r1"));
    }

    /// 族级撤销只放本族，别顺手把另一族也放回来。
    #[test]
    fn releasing_a_family_spares_the_other_family() {
        let mut map = ClaimMap::new();
        claim_in(&mut map, "rule:r1", "waiting", NOW, 0);
        claim_in(&mut map, "rule:r2", "blind", NOW, 0);
        claim_in(&mut map, "plan:p1", "fired_fail", NOW, 0);
        assert_eq!(release_kind_in(&mut map, "rule"), 2);
        assert_eq!(map.len(), 1);
        assert!(claimed_in(&map, "plan:p1", "fired_fail", NOW).is_some());
        assert_eq!(release_kind_in(&mut map, "rule"), 0);
    }

    /// 挤爆上限时先扔最早到期的那条：它本来就最接近自己回来。
    #[test]
    fn the_soonest_to_expire_makes_room() {
        let mut map = ClaimMap::new();
        for i in 0..CAP {
            claim_in(&mut map, &format!("rule:r{i}"), "waiting", NOW, 1);
        }
        // 让其中一条更早到期，它应该先被挤掉。
        map.get_mut("rule:r7").unwrap().until = NOW + 10;
        claim_in(&mut map, "rule:new", "waiting", NOW, 7);
        assert_eq!(map.len(), CAP);
        assert!(!map.contains_key("rule:r7"));
        assert!(map.contains_key("rule:new"));
    }
}
