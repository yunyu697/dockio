//! 归口下沉：体检页每一处（目录 / 固定目标）自带「盯着它的配置与处置回执」。
//!
//! 在这之前，处置回执单独占一张表，按规则、计划各一行。结果是同一处目录会露两次：
//! 目录表里一行说「配了没跑」，归口表里再一行说「到期一直没动」——同一件事，两个
//! 说法，还得在一屏里找两遍。
//!
//! 下沉之后，回执挂到它真正盯着的那一处：认领、处置、看流水都在那一行里完成。
//! 归属由后端算（目录键要过 `resolve_folder`，8.3 短名与长名混着写也要落到同一行），
//! 界面只认 `owner` 字符串。

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

use super::checkup_snooze::{self, ClaimMap};

pub const KIND_RULE: &str = "rule";
pub const KIND_PLAN: &str = "plan";
pub const OWNER_FOLDER: &str = "folder";
pub const OWNER_TARGET: &str = "target";

/// 一条挂在某处下面的配置回执。
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Dock {
    /// `rule` / `plan`。
    pub kind: String,
    /// 规则 id / 计划 id。
    pub id: String,
    /// 界面显示的名字（规则的目标、计划名）。
    pub label: String,
    /// 归属：`folder:<目录键>` / `target:<目标>`。与行身份同口径。
    pub owner: String,
    /// 这一类处置回执：`waiting` / `fired_ok` / `fired_fail` / `fired_broken` / `expired` /
    /// `blind` / `pending`。
    pub outcome: String,
    /// 回执之后还能做什么，名字取自 `core::exit_action`。
    pub actions: Vec<String>,
    pub enabled: bool,
    #[serde(default)]
    pub snoozed: bool,
    #[serde(default)]
    pub snooze_until: i64,
    /// 这条回执该不该先看（0 = 不用看 → 5 = 承诺动手却失败）。
    ///
    /// 一处下面挂几条配置时，界面只出一句摘要，得先挑出「最该看的那条」。
    /// 挑谁是判断，所以在这里算，界面只比大小，不自己拿 outcome 拍序。
    #[serde(default)]
    pub severity: u8,
    /// 回执语气，见 `core::receipt_tone`（三页共用一档，别再各配颜色）。
    #[serde(default)]
    pub tone: String,
}

/// 回执刻度：被放着（用户已认领）与已经清成功，都不用再看。
pub const SEV_SETTLED: u8 = 0;
/// 刚处置完在等第一次动手。
pub const SEV_WAITING: u8 = 1;
/// 量不到：坐实了「读不出来」，要去看权限或路径。
pub const SEV_BLIND: u8 = 2;
/// 到期一直没动。
pub const SEV_EXPIRED: u8 = 3;
/// 开了头却没跑完（动手期间进程被结束、断电）。比「到期没动」急——它可能删了一半；
/// 又不能并进「失败」：失败是计划干完了没删到，断是根本没干完。
pub const SEV_BROKEN: u8 = 4;
/// 真动手却失败。
pub const SEV_FAILED: u8 = 5;

/// 回执 → 刻度。未知回执按「量不到」算：宁可看一眼，也不静默当成没事。
pub fn outcome_severity(outcome: &str) -> u8 {
    match outcome {
        "fired_broken" => SEV_BROKEN,
        "fired_fail" => SEV_FAILED,
        "expired" => SEV_EXPIRED,
        "blind" => SEV_BLIND,
        "waiting" => SEV_WAITING,
        "pending" | "fired_ok" | "" => SEV_SETTLED,
        _ => SEV_BLIND,
    }
}

/// 一条配置盯着哪儿：目录规则看 `path`，其余固定目标看目标名。
///
/// 目录必须过 `resolve_folder` 归一，否则 8.3 短名（`PROGRA~1`）和长名会落到两行。
pub fn owner_of(target: &str, folder: Option<&str>) -> String {
    match folder.map(str::trim).filter(|path| !path.is_empty()) {
        Some(path) => format!("{OWNER_FOLDER}:{}", crate::core::config::resolve_folder(path)),
        None => format!("{OWNER_TARGET}:{target}"),
    }
}

/// 按归属分组。同一条计划点了三处目录，就会在三行里各出现一次——
/// 它确实同时管着那三处，藏掉哪一处都会让那一行看起来没人管。
pub fn group(docks: Vec<Dock>) -> BTreeMap<String, Vec<Dock>> {
    let mut out: BTreeMap<String, Vec<Dock>> = BTreeMap::new();
    for dock in docks {
        out.entry(dock.owner.clone()).or_default().push(dock);
    }
    for list in out.values_mut() {
        // 规则在前、计划在后：同族内保持后端给的顺序。
        list.sort_by_key(|dock| if dock.kind == KIND_RULE { 0 } else { 1 });
    }
    out
}

/// 把认领状态打到每条回执上。认的仍是「这一刻这一档」，结论一变就不算。
pub fn mark_snoozed(docks: &mut [Dock], claims: &ClaimMap, now: i64) {
    for dock in docks.iter_mut() {
        let key = checkup_snooze::key_of(&dock.kind, &dock.id);
        let until = checkup_snooze::claimed_in(claims, &key, &dock.outcome, now);
        dock.snoozed = until.is_some();
        dock.snooze_until = until.unwrap_or(0);
        // 被用户明确放着的这条不该再抢「最该看」的位置：认领就是让它安静。
        dock.severity = if dock.snoozed {
            SEV_SETTLED
        } else {
            outcome_severity(&dock.outcome)
        };
        // 被放着的这条也不该再染成待办：语气跟着刻度一起压掉。
        dock.tone = if dock.snoozed {
            crate::core::receipt_tone::TONE_MUTE.to_string()
        } else {
            crate::core::receipt_tone::tone_of(&dock.outcome).to_string()
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_700_000_000;

    fn dock(kind: &str, id: &str, owner: &str, outcome: &str) -> Dock {
        Dock {
            kind: kind.into(),
            id: id.into(),
            label: id.into(),
            owner: owner.into(),
            outcome: outcome.into(),
            actions: vec!["run_now".into()],
            enabled: true,
            ..Default::default()
        }
    }

    /// 固定目标按目标名归属；目录规则必须落到目录键上，不能落成 `target:folder`。
    #[test]
    fn a_folder_rule_docks_to_its_folder_not_to_a_target() {
        assert_eq!(owner_of("recycle_bin", None), "target:recycle_bin");
        // 目录规则没填路径时只能退回目标名，别 panic，也别丢这一条。
        assert_eq!(owner_of("folder", None), "target:folder");
        assert_eq!(owner_of("folder", Some("   ")), "target:folder");
        let with_path = owner_of("folder", Some(r"C:\Windows\Temp"));
        assert!(with_path.starts_with("folder:"), "{with_path}");
        // 大小写与尾斜杠都要归一，否则同一处目录会落成两行。
        assert_eq!(with_path, owner_of("folder", Some(r"c:\windows\temp\")));
        assert!(with_path.to_lowercase().ends_with("temp"), "{with_path}");
    }

    /// 分组按归属走，同一条计划管三处就在三处各出现一次。
    #[test]
    fn one_config_docks_to_every_place_it_watches() {
        let docks = vec![
            dock(KIND_PLAN, "p1", "folder:a", "fired_fail"),
            dock(KIND_PLAN, "p1", "folder:b", "fired_fail"),
            dock(KIND_RULE, "r1", "target:recycle_bin", "waiting"),
        ];
        let map = group(docks);
        assert_eq!(map.len(), 3);
        assert_eq!(map["folder:a"].len(), 1);
        assert_eq!(map["folder:b"][0].id, "p1");
        assert_eq!(map["target:recycle_bin"][0].kind, KIND_RULE);
    }

    /// 同一处下面规则排在前、计划排在后：两族的出口不一样，混着排会让人找不到。
    #[test]
    fn rules_come_before_plans_under_one_owner() {
        let docks = vec![
            dock(KIND_PLAN, "p1", "folder:a", "waiting"),
            dock(KIND_RULE, "r1", "folder:a", "waiting"),
            dock(KIND_PLAN, "p2", "folder:a", "waiting"),
        ];
        let map = group(docks);
        let list = &map["folder:a"];
        assert_eq!(list[0].kind, KIND_RULE);
        assert_eq!(list[1].kind, KIND_PLAN);
        assert_eq!(list[2].kind, KIND_PLAN);
    }

    /// 回执刻度：失败 > 到期没动 > 量不到 > 在等 > 已处理。
    #[test]
    fn a_failed_run_outranks_a_missed_one() {
        assert!(outcome_severity("fired_fail") > outcome_severity("expired"));
        assert!(outcome_severity("expired") > outcome_severity("blind"));
        assert!(outcome_severity("blind") > outcome_severity("waiting"));
        assert!(outcome_severity("waiting") > outcome_severity("pending"));
        assert_eq!(outcome_severity("fired_ok"), SEV_SETTLED);
        assert_eq!(outcome_severity(""), SEV_SETTLED);
        // 没写进词表的回执不能静默当没事。
        assert_eq!(outcome_severity("brand_new_outcome"), SEV_BLIND);
    }

    /// 被放着的那条不再抢「最该看」：认领就是让它安静。
    #[test]
    fn a_parked_dock_stops_competing_for_attention() {
        let mut claims = ClaimMap::new();
        checkup_snooze::claim_in(&mut claims, "rule:r1", "fired_fail", NOW, 0);
        let mut docks = vec![
            dock(KIND_RULE, "r1", "folder:a", "fired_fail"),
            dock(KIND_RULE, "r2", "folder:a", "waiting"),
        ];
        mark_snoozed(&mut docks, &claims, NOW);
        assert!(docks[0].snoozed);
        assert_eq!(docks[0].severity, SEV_SETTLED, "放着的那条让位");
        assert_eq!(docks[1].severity, SEV_WAITING, "没被放的照常算");
        // 结论翻了档（失败 → 到期没动），原认领立刻失效，它立刻回到该先看的位置。
        let mut flipped = vec![dock(KIND_RULE, "r1", "folder:a", "expired")];
        mark_snoozed(&mut flipped, &claims, NOW);
        assert!(!flipped[0].snoozed);
        assert_eq!(flipped[0].severity, SEV_EXPIRED);
    }

    /// 认领下沉后仍按「这一刻这一档」生效：结论变了这条回执必须重新露出来。
    #[test]
    fn a_docked_claim_dies_with_its_own_verdict() {
        let mut claims = ClaimMap::new();
        checkup_snooze::claim_in(&mut claims, "rule:r1", "waiting", NOW, 0);
        let mut docks = vec![
            dock(KIND_RULE, "r1", "folder:a", "waiting"),
            dock(KIND_RULE, "r2", "folder:a", "waiting"),
        ];
        mark_snoozed(&mut docks, &claims, NOW);
        assert!(docks[0].snoozed);
        assert_eq!(docks[0].snooze_until, NOW + checkup_snooze::WINDOW_SECS);
        // 没认领的那条不受影响；数出来的是「这一处被放着几条」。
        assert!(!docks[1].snoozed);
        assert_eq!(docks.iter().filter(|dock| dock.snoozed).count(), 1);
        // 结论翻档：同一条认领当场失效。
        let mut flipped = vec![dock(KIND_RULE, "r1", "folder:a", "fired_ok")];
        mark_snoozed(&mut flipped, &claims, NOW);
        assert!(!flipped[0].snoozed);
        assert_eq!(flipped.iter().filter(|dock| dock.snoozed).count(), 0);
    }
}
