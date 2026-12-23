//! 一处看全：规则行与计划行放进同一张表，用同一套结论词与出口。
//!
//! 体检页此前只回答「目录 / 固定目标配了有没有在干活」。可用户真正会抱怨的那两句
//! 常常出自另外两族：规则页说「够不着门槛」、计划页说「到点没跑成」。三页三套结论，
//! 想拼出「我这台机器到底哪几处配了白配」得来回翻。
//!
//! 这里只做归口，不重新判定：结论与出口仍由各族自己算（`RuleWatch` / `PlanWatch`），
//! 这一步负责把它们摆进同一张表、按「谁最需要人管」排序、并把出口收成词汇表里的词。

use serde::Serialize;

use crate::core::exit_action as exit;
use crate::modules::cleanup_log::RuleWatch;
use crate::modules::cleanup_plan::PlanWatch;

/// 规则族。
pub const KIND_RULE: &str = "rule";
/// 计划族。
pub const KIND_PLAN: &str = "plan";

/// 归口表里的一行。字段是四族里这一族真有的那些，缺的留空/0，不给界面猜。
#[derive(Debug, Clone, Serialize, Default)]
pub struct UnionRow {
    /// `rule` / `plan`。
    pub kind: String,
    /// 族内 id（规则 id / 计划 id），界面用它跳回对应页定位。
    pub id: String,
    /// 显示名：规则用目标（目录就是路径），计划用计划名。
    pub label: String,
    /// 规则盯的目标 / 目录；计划没有这一格。
    pub target: String,
    /// 配置当前是不是启用的。停用的留着这一行只为说明「它不会动」。
    pub enabled: bool,
    /// 处置时刻（Unix 秒）。
    pub since: i64,
    /// 处置后第一次真动手的时刻（0 = 还没动过）。
    pub at: i64,
    /// 那一次真删到的字节数。
    pub bytes: i64,
    /// `fired_ok` / `fired_fail` / `fired_broken` / `waiting` / `pending` / `blind` / `expired`。
    pub outcome: String,
    /// 规则侧最近一次评估的档位原话；计划没有这一格。
    pub verdict: String,
    /// 计划侧第一轮的结论原话（被门槛挡住的原因 / 失败）；规则没有这一格。
    pub note: String,
    /// 这一行能给哪些出口，词来自 `core::exit_action`，顺序也由它定。
    pub actions: Vec<String>,
    /// 这一行此刻是不是被「先放着」认领着。
    pub snoozed: bool,
    /// 认领到什么时候（0 = 没认领）。到期自己回来，不需要谁来撤销。
    pub snooze_until: i64,
}

/// 谁最需要人管，谁排前面。档位词四族共用（回执口径），所以排序也只需要这一处。
pub fn rank(outcome: &str) -> u8 {
    match outcome {
        // 动过手却没删到：最坏，用户在等结果却等来个空。
        "fired_fail" => 0,
        // 开了头没跑完：可能删了一半，比「压根没动」更该先看。
        "fired_broken" => 1,
        // 到期一直没动：配置在，人以为它在干活。
        "expired" => 2,
        // 量不到：连判断都做不了。
        "blind" => 3,
        "waiting" => 4,
        "pending" => 5,
        "fired_ok" => 6,
        _ => 7,
    }
}

/// 一条规则变成归口表的一行。
///
/// `label` 由调用方给（规则表里的目标名）；给不出就退回规则 id——宁可难看，
/// 也不能让一行没有名字。
pub fn rule_row(w: &RuleWatch, label: &str, target: &str, enabled: bool) -> UnionRow {
    UnionRow {
        kind: KIND_RULE.into(),
        id: w.rule_id.clone(),
        label: if label.is_empty() {
            w.rule_id.clone()
        } else {
            label.to_string()
        },
        target: target.to_string(),
        enabled,
        since: w.since,
        at: w.at,
        bytes: w.freed_bytes,
        outcome: w.outcome.clone(),
        verdict: w.verdict.clone(),
        note: String::new(),
        // 族里存的可能是旧名（`suggest` 之类）：过一遍词汇表，界面只认现名。
        actions: exit::canonical(&w.actions),
        // 认领标记由 `mark_snoozed` 统一打：族里不知道自己有没有被放着。
        snoozed: false,
        snooze_until: 0,
    }
}

/// 一条计划变成归口表的一行。
pub fn plan_row(w: &PlanWatch, label: &str, enabled: bool) -> UnionRow {
    UnionRow {
        kind: KIND_PLAN.into(),
        id: w.plan_id.clone(),
        label: if label.is_empty() {
            w.plan_id.clone()
        } else {
            label.to_string()
        },
        target: String::new(),
        enabled,
        since: w.since,
        at: w.at,
        bytes: w.freed_bytes,
        outcome: w.outcome.clone(),
        verdict: String::new(),
        note: w.note.clone(),
        actions: exit::canonical(&w.actions),
        // 认领标记由 `mark_snoozed` 统一打：族里不知道自己有没有被放着。
        snoozed: false,
        snooze_until: 0,
    }
}

/// 按认领表给行打标记：结论变了或到期了就不算认领，界面会把这一行放回来。
///
/// 标记放在排序之后做：认领不改变「谁最需要人管」，只决定这一行此刻要不要展开。
pub fn mark_snoozed(rows: &mut [UnionRow], claims: &crate::core::checkup_snooze::ClaimMap, now: i64) {
    for row in rows.iter_mut() {
        let key = crate::core::checkup_snooze::key_of(&row.kind, &row.id);
        let until = crate::core::checkup_snooze::claimed_in(claims, &key, &row.outcome, now);
        row.snoozed = until.is_some();
        row.snooze_until = until.unwrap_or(0);
    }
}

/// 排序：先按「多需要人管」，同档先规则后计划，再按名字。
///
/// 同档为什么按族排而不是按时间：这张表是给人扫的，混着时间排会让同一族的行散开，
/// 「规则全在够不着」这件事反而看不出来。
pub fn union(mut rows: Vec<UnionRow>) -> Vec<UnionRow> {
    rows.sort_by(|a, b| {
        rank(&a.outcome)
            .cmp(&rank(&b.outcome))
            .then(kind_rank(&a.kind).cmp(&kind_rank(&b.kind)))
            .then(a.label.cmp(&b.label))
    });
    rows
}

/// 同档里族的先后：规则在前（一条规则就是一处具体配置），计划在后（它是一批动作）。
/// 不能直接比字符串——`plan` 的字典序在 `rule` 前面，等于把规则族整族排到计划后面。
fn kind_rank(kind: &str) -> u8 {
    match kind {
        KIND_RULE => 0,
        KIND_PLAN => 1,
        _ => 2,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule_watch(outcome: &str, actions: &[&str]) -> RuleWatch {
        RuleWatch {
            rule_id: "r1".into(),
            since: 1_700_000_000,
            action: "tune".into(),
            outcome: outcome.into(),
            at: 0,
            freed_bytes: 0,
            eval_at: 0,
            verdict: String::new(),
            metric: -1,
            threshold: 0,
            actions: actions.iter().map(|s| s.to_string()).collect(),
            tone: crate::core::receipt_tone::tone_of(outcome).to_string(),
            say: None,
        }
    }

    fn plan_watch(id: &str, outcome: &str, actions: &[&str]) -> PlanWatch {
        PlanWatch {
            plan_id: id.into(),
            since: 1_700_000_000,
            action: "tune".into(),
            outcome: outcome.into(),
            note: String::new(),
            at: 0,
            freed_bytes: 0,
            actions: actions.iter().map(|s| s.to_string()).collect(),
            tone: crate::core::receipt_tone::tone_of(outcome).to_string(),
            say: None,
        }
    }

    /// 排序档位本身是判据：改档位顺序等于改「先看见哪一行」。
    #[test]
    fn the_worst_outcome_ranks_first() {
        let order = [
            "fired_fail",
            "expired",
            "blind",
            "waiting",
            "pending",
            "fired_ok",
            "",
        ];
        for pair in order.windows(2) {
            assert!(
                rank(pair[0]) < rank(pair[1]),
                "{} 应排在 {} 前面",
                pair[0],
                pair[1]
            );
        }
    }

    /// 族里存的旧出口名要在这一层归一，否则界面拿到的键点不动。
    #[test]
    fn a_rule_row_speaks_the_shared_vocabulary() {
        let row = rule_row(&rule_watch("waiting", &["suggest", "suggest"]), "r1", "/tmp/x", true);
        assert_eq!(row.actions, vec!["tune".to_string()]);
        assert_eq!(row.label, "r1");
        assert_eq!(row.target, "/tmp/x");
    }

    /// 计划族不给「按读数改门槛」：这里不该冒出 tune。
    #[test]
    fn a_plan_row_never_offers_a_tune() {
        let row = plan_row(&plan_watch("p1", "fired_fail", &["edit", "go_log"]), "夜间清理", true);
        assert!(row.actions.contains(&"edit".to_string()));
        assert!(!row.actions.contains(&"tune".to_string()));
        assert_eq!(row.label, "夜间清理");
    }

    /// 真机：把本机配过的规则与计划真算一遍，看归口表摆成什么样。
    ///
    /// 只读。盘上没有守候记录的对象不会出现在这张表里——它没被处置过，
    /// 也就没有「等结果」这回事。本机没配就是 0 行，如实打 0。
    #[test]
    #[ignore]
    fn probe_real_checkup_union() {
        use crate::core::config::RuleConfig;
        use crate::core::rule_eval::EvalNote;
        use crate::modules::cleanup_log::{plan_watch_key, rule_watch_key, LogEntry, WatchMap};
        use crate::modules::cleanup_plan::{self, CleanupPlan};
        use std::collections::BTreeMap;

        let base = match std::env::var("APPDATA") {
            Ok(v) => std::path::PathBuf::from(v).join("com.dockio.desktop"),
            Err(_) => {
                println!("没有 APPDATA，跳过");
                return;
            }
        };
        let read = |name: &str| -> serde_json::Value {
            let path = base.join(name);
            match std::fs::read_to_string(&path) {
                Ok(text) => serde_json::from_str(&text).unwrap_or(serde_json::Value::Null),
                Err(_) => serde_json::Value::Null,
            }
        };
        let rules: Vec<RuleConfig> = read("settings.json")
            .get("rules")
            .cloned()
            .and_then(|v| serde_json::from_value(v).ok())
            .unwrap_or_default();
        let plans: Vec<CleanupPlan> = read("cleanup-plans.json")
            .get("plans")
            .cloned()
            .and_then(|v| serde_json::from_value(v).ok())
            .unwrap_or_default();
        let entries: Vec<LogEntry> = read("cleanup-log.json")
            .get("log")
            .cloned()
            .and_then(|v| serde_json::from_value(v).ok())
            .unwrap_or_default();
        let watches: WatchMap = read("cleanup-watch.json")
            .get("watch")
            .cloned()
            .and_then(|v| serde_json::from_value(v).ok())
            .unwrap_or_default();
        let evals: BTreeMap<String, EvalNote> = read("rule-evals.json")
            .get("evals")
            .cloned()
            .and_then(|v| serde_json::from_value(v).ok())
            .unwrap_or_default();
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);

        let mut rows = Vec::new();
        for rule in &rules {
            let Some(watch) = watches.get(&rule_watch_key(&rule.id)) else {
                continue;
            };
            let first_hit = entries
                .iter()
                .filter(|e| e.rule_id == rule.id && e.at >= watch.at)
                .min_by_key(|e| e.at)
                .map(|e| (e.at, e.ok && !e.skipped && !e.dry_run));
            let w = crate::modules::cleanup_log::rule_watch_of(
                &rule.id,
                watch.at,
                &watch.action,
                first_hit,
                evals.get(&rule.id),
                now,
            );
            rows.push(rule_row(&w, &rule.target, &rule.target, rule.enabled));
        }
        for plan in &plans {
            let Some(watch) = watches.get(&plan_watch_key(&plan.id)) else {
                continue;
            };
            let w = cleanup_plan::watch_of(plan, watch.at, &watch.action, &entries, now);
            rows.push(plan_row(&w, &plan.name, plan.enabled));
        }

        let sorted = union(rows);
        for row in &sorted {
            println!(
                "· {:<5} {:<28} {} / {} 出口 {:?}（启用 {}）",
                row.kind, row.label, row.outcome, row.verdict, row.actions, row.enabled
            );
            for name in &row.actions {
                assert!(
                    crate::core::exit_action::is_known(name),
                    "{}：出口 {name} 不在词汇表里",
                    row.label
                );
            }
        }
        for pair in sorted.windows(2) {
            assert!(
                rank(&pair[0].outcome) <= rank(&pair[1].outcome),
                "排序坏了：{} 排在 {} 前面",
                pair[0].outcome,
                pair[1].outcome
            );
        }
        println!(
            "汇总：规则 {} 条 / 计划 {} 条 / 处置过的归口行 {} 条",
            rules.len(),
            plans.len(),
            sorted.len()
        );
    }

    /// 认领标记：结论没变才留着，变了立刻放回来。
    #[test]
    fn a_claim_only_hides_the_verdict_it_was_made_on() {
        use crate::core::checkup_snooze::{claim_in, ClaimMap};
        let now = 1_700_000_000;
        let mut rows = vec![
            plan_row(&plan_watch("p1", "fired_fail", &["edit"]), "夜间清理", true),
            plan_row(&plan_watch("p2", "waiting", &["run_now"]), "周清理", true),
        ];
        let mut claims = ClaimMap::new();
        claim_in(&mut claims, "plan:p1", "fired_fail", now, 7);
        claim_in(&mut claims, "plan:p2", "fired_fail", now, 7);
        mark_snoozed(&mut rows, &claims, now + 60);
        // p1 的结论与认领时一致：收起来。
        assert!(rows[0].snoozed);
        assert!(rows[0].snooze_until > now);
        // p2 认领的是 fired_fail，现在结论是 waiting：认领作废，行放回来。
        assert!(!rows[1].snoozed);
        assert_eq!(rows[1].snooze_until, 0);
    }

    /// 混排：先坏的，再同档按族、按名字。混着时间排会让同一族的行散开。
    #[test]
    fn rows_are_sorted_by_how_much_they_need_a_human() {
        let rows = vec![
            plan_row(&plan_watch("p2", "fired_ok", &[]), "B 计划", true),
            rule_row(&rule_watch("fired_fail", &["tune"]), "z 目录", "z", true),
            plan_row(&plan_watch("p1", "fired_fail", &["edit"]), "A 计划", false),
            rule_row(&rule_watch("waiting", &["tune"]), "a 目录", "a", true),
        ];
        let sorted = union(rows);
        let got: Vec<String> = sorted
            .iter()
            .map(|r| format!("{}:{}", r.kind, r.label))
            .collect();
        assert_eq!(
            got,
            vec![
                "rule:z 目录".to_string(),
                "plan:A 计划".to_string(),
                "rule:a 目录".to_string(),
                "plan:B 计划".to_string()
            ]
        );
    }
}
