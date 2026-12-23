// 「这条规则到点到底会不会动」——一处判定，两边共用。
//
// 规则页过去只写「自动执行 / 只提醒」和一行阈值，用户得自己拼：现在占用多少、
// 有没有过门槛、上次什么时候动过手、是不是还在平静期里、目录还量不量得到。
// 拼错一次就会以为规则在干活（或以为它坏了）。所以判定收在这里，后台调度用它
// 决定要不要触发，界面用它说人话——同一份判据，不可能两处说出两种结论。

use crate::core::config::RuleConfig;
use crate::core::rule_engine::{evaluate_size_rule, RuleVerdict};
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

/// 一条规则此刻处于哪一档。顺序就是后台判定的顺序，前四档都不会动手。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FireVerdict {
    /// 停用：到点什么都不做。
    Off,
    /// 量不到当前占用：这一轮跳过，不是当成 0 字节。
    Blind,
    /// 没到门槛：只有占用涨过门槛才会动。
    Under,
    /// 已越线，但上次动手还在平静期里。
    Cooling,
    /// 目录已经有一批在等确认：结掉之前不再备一批。
    Waiting,
    /// 会触发，但这条规则只发通知、不动手。
    Notify,
    /// 会触发并真的动手。
    Live,
}

impl FireVerdict {
    pub fn as_str(self) -> &'static str {
        match self {
            FireVerdict::Off => "off",
            FireVerdict::Blind => "blind",
            FireVerdict::Under => "under",
            FireVerdict::Cooling => "cooling",
            FireVerdict::Waiting => "waiting",
            FireVerdict::Notify => "notify",
            FireVerdict::Live => "live",
        }
    }
}

/// 判定所需的现场事实，全部由调用方量好传进来——判定本身不做 IO，才测得住。
///
/// 「量不到的原因」（目录没填 / 被守卫挡 / 目录没了 / 扫盘失败）不在判定里用，
/// `Blind` 一档已足够；原因由调用方随结果一起报给界面说人话。
pub struct Facts {
    /// 当前读数；`-1` = 量不到。
    pub metric: i64,
    pub now_ms: i64,
    /// 这条规则上一次真的触发过的时刻（毫秒）。
    pub last_ms: Option<i64>,
    /// 平静期（毫秒）。0 = 每轮都可以触发（诊断用）。
    pub rearm_ms: i64,
    /// 目录规则：这个目录是不是已经有一批在等确认。
    pub waiting: bool,
    /// 这条规则有没有后台动作可做（动作是 auto_execute 且目标支持）。
    pub auto_ok: bool,
}

/// 后台调度与界面共用的唯一判定。
pub fn verdict_of(rule: &RuleConfig, facts: &Facts) -> FireVerdict {
    if !rule.enabled {
        return FireVerdict::Off;
    }
    if facts.metric < 0 {
        return FireVerdict::Blind;
    }
    if evaluate_size_rule(rule, facts.metric) != RuleVerdict::Triggered {
        return FireVerdict::Under;
    }
    if !may_fire(facts.now_ms, facts.last_ms, facts.rearm_ms) {
        return FireVerdict::Cooling;
    }
    // 目录规则的批次闸：等确认的那批还没结掉，再备一批就是让用户看两遍。
    if facts.waiting {
        return FireVerdict::Waiting;
    }
    if facts.auto_ok {
        FireVerdict::Live
    } else {
        FireVerdict::Notify
    }
}

/// 这一刻能不能触发：没触发过 → 可以；触发过 → 必须过了平静期。
pub fn may_fire(now_ms: i64, last_ms: Option<i64>, rearm_ms: i64) -> bool {
    match last_ms {
        None => true,
        Some(at) => now_ms.saturating_sub(at) >= rearm_ms,
    }
}

/// 平静期还剩多少毫秒（不剩就是 0）。界面说「还要等几小时」用它。
pub fn cooling_left(now_ms: i64, last_ms: Option<i64>, rearm_ms: i64) -> i64 {
    match last_ms {
        Some(at) => (at + rearm_ms - now_ms).max(0),
        None => 0,
    }
}

/// 上次触发时刻。只存内存：它只用来压住「同一件事一天之内反复来」，
/// 进程重启后最多多发一次，不值得为它落盘（与原来的本地 map 同口径）。
fn fires() -> &'static Mutex<HashMap<String, i64>> {
    static FIRES: OnceLock<Mutex<HashMap<String, i64>>> = OnceLock::new();
    FIRES.get_or_init(|| Mutex::new(HashMap::new()))
}

pub fn note_fire(id: &str, at_ms: i64) {
    if let Ok(mut map) = fires().lock() {
        map.insert(id.to_string(), at_ms);
    }
}

/// 指标掉回门槛以下时清掉状态：下一次越线要能立刻响，不能被上一次的平静期压住。
pub fn forget(id: &str) {
    if let Ok(mut map) = fires().lock() {
        map.remove(id);
    }
}

pub fn last_fire(id: &str) -> Option<i64> {
    fires().lock().ok().and_then(|map| map.get(id).copied())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(enabled: bool, target: &str, action: &str, threshold: i64) -> RuleConfig {
        RuleConfig {
            id: "r".into(),
            enabled,
            target: target.into(),
            threshold_bytes: Some(threshold),
            schedule: None,
            action: action.into(),
            path: None,
            older_days: None,
            junk_scope: None,
            junk_exclude: None,
        }
    }

    fn facts(metric: i64) -> Facts {
        Facts {
            metric,
            now_ms: 1_000_000,
            last_ms: None,
            rearm_ms: 24 * 3600 * 1000,
            waiting: false,
            auto_ok: true,
        }
    }

    #[test]
    fn every_switch_lands_in_exactly_one_bucket() {
        let auto = rule(true, "recycle_bin", "auto_execute", 1000);

        // 停用优先于一切：门槛再低、读数再大也不动。
        assert_eq!(
            verdict_of(&rule(false, "recycle_bin", "auto_execute", 1), &facts(9999)),
            FireVerdict::Off
        );

        // 量不到既不是 0 也不是越线。
        assert_eq!(verdict_of(&auto, &facts(-1)), FireVerdict::Blind);

        // 门槛是「达到即触发」，差一字节就是没到。
        assert_eq!(verdict_of(&auto, &facts(999)), FireVerdict::Under);
        assert_eq!(verdict_of(&auto, &facts(1000)), FireVerdict::Live);

        // 平静期：刚动过手 → 压住；满 24 小时 → 再动。
        let mut cooling = facts(2000);
        cooling.last_ms = Some(1_000_000 - 3 * 3600 * 1000);
        assert_eq!(verdict_of(&auto, &cooling), FireVerdict::Cooling);
        cooling.last_ms = Some(1_000_000 - 24 * 3600 * 1000);
        assert_eq!(verdict_of(&auto, &cooling), FireVerdict::Live);

        // 等确认的批次挡住的是「再备一批」，不是「动手」。
        let mut waiting = facts(2000);
        waiting.waiting = true;
        assert_eq!(verdict_of(&auto, &waiting), FireVerdict::Waiting);
    }

    #[test]
    fn no_background_action_reads_as_notify_not_live() {
        let notify_only = rule(true, "search_index", "notify_only", 10);
        let mut f = facts(100);
        f.auto_ok = false;
        assert_eq!(verdict_of(&notify_only, &f), FireVerdict::Notify);
        // 有动作才动手；只提醒这一档只是「会响」。
        assert_ne!(FireVerdict::Notify.as_str(), FireVerdict::Live.as_str());
    }

    #[test]
    fn cooling_never_goes_negative() {
        let rearm = 24 * 3600 * 1000;
        assert_eq!(cooling_left(1_000_000, None, rearm), 0);
        assert_eq!(cooling_left(1_000_000, Some(1_000_000), rearm), rearm);
        // 早就过了平静期：不返回负数。
        assert_eq!(cooling_left(200_000_000, Some(0), rearm), 0);
    }

    #[test]
    fn fire_memory_is_per_rule_and_forgettable() {
        note_fire("tt-a", 111);
        note_fire("tt-b", 222);
        assert_eq!(last_fire("tt-a"), Some(111));
        assert_eq!(last_fire("tt-b"), Some(222));
        forget("tt-a");
        assert_eq!(last_fire("tt-a"), None);
        assert_eq!(last_fire("tt-b"), Some(222));
    }
}
