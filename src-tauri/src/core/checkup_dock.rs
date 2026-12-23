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
    /// 这一类处置回执：`waiting` / `fired_ok` / `fired_fail` / `expired` / `blind` / `pending`。
    pub outcome: String,
    /// 回执之后还能做什么，名字取自 `core::exit_action`。
    pub actions: Vec<String>,
    pub enabled: bool,
    #[serde(default)]
    pub snoozed: bool,
    #[serde(default)]
    pub snooze_until: i64,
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
    }
}

/// 这一处还有几条被放着——表尾要报这个数，不能让收起变成悄悄消失。
pub fn parked(docks: &[Dock]) -> usize {
    docks.iter().filter(|dock| dock.snoozed).count()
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
        assert_eq!(parked(&docks), 1);
        // 结论翻档：同一条认领当场失效。
        let mut flipped = vec![dock(KIND_RULE, "r1", "folder:a", "fired_ok")];
        mark_snoozed(&mut flipped, &claims, NOW);
        assert!(!flipped[0].snoozed);
        assert_eq!(parked(&flipped), 0);
    }
}
