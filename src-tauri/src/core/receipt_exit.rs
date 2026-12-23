//! 回执之后的出口：一张表，按各族「能做什么」裁剪。
//!
//! 上一版这一层被三个行族各写了一遍：规则行 `rule_watch_actions`、计划行
//! `plan_watch_actions`、体检行 `receipt_actions`。同一档回执在三页给的东西并不一致——
//! 「动过手却没删到」规则行给「一键改门槛 + 看流水」、计划行给「改配置 + 看流水」、
//! 体检行给「降门槛 + 关掉」。差别不是设计出来的，是三个人各写一遍留下的：谁也没法
//! 说清为什么规则行不给「改配置」、为什么体检行不给「看流水」。
//!
//! 现在只留这里一张表。**同一档回执的差别只允许来自能力**（这一族有没有门槛可调、
//! 有没有配置可改、能不能现在跑、有没有流水可看），不许来自「谁记得写」。
//!
//! 词汇与顺序统一走 `core::exit_action`。

use crate::core::exit_action as exit;

/// 这一族回执能做什么。默认全无 = 什么都给不了。
#[derive(Debug, Clone, Copy, Default)]
pub struct Reach {
    /// 有尺寸门槛可调（能一键按现在的读数压到够得着）。
    pub tune: bool,
    /// 有配置本身可改（范围、目录、时间）。
    pub edit: bool,
    /// 能现在跑一次（不等周期）。
    pub run: bool,
    /// 能停用这条配置。
    pub off: bool,
    /// 有流水可看。
    pub log: bool,
}

impl Reach {
    /// 规则行：能改门槛、能改配置、能停用、有流水；规则不能「单独跑这条」。
    pub fn rule() -> Self {
        Self {
            tune: true,
            edit: true,
            run: false,
            off: true,
            log: true,
        }
    }

    /// 计划行：能改配置、能停用、有流水、启用的能现在跑；计划没有一键改门槛
    /// （`cleanup_plan_tune` 要两个决策参数，计划行不替用户拍这个板）。
    pub fn plan(can_run_now: bool) -> Self {
        Self {
            tune: false,
            edit: true,
            run: can_run_now,
            off: true,
            log: true,
        }
    }

    /// 体检行（固定目标）：带门槛的能一键压门槛、能停用、有流水、能手动跑一次。
    pub fn target(has_threshold: bool, can_run_now: bool) -> Self {
        Self {
            tune: has_threshold,
            edit: false,
            run: can_run_now,
            off: true,
            log: true,
        }
    }
}

/// 回执 → 出口。每一档只给能真正推进事的那一两个，按 `exit_action::all()` 的顺序排。
///
/// - `waiting`（在等）：能现在跑就现在跑，跑不了就按读数改门槛——干等什么也等不来；
/// - `fired_fail`（动过手却没删到）：先改配置（配置改不了才退回一键压门槛），
///   有流水就给一条「它到底怎么写的」。**这一档不给「关掉」**：承诺刚落空就去关，
///   等于把问题藏起来，而「关掉」在「到期一直没动」那一档已经给过了；
/// - `fired_broken`（开了头没跑完）：跑一次看能不能跑到底，跑不了看它断在哪一行；
/// - `expired`（到期没动）：自己跑一次就能分清是配置坏了还是没到点，不想试就停用；
/// - `blind`（量不到）：跑一次看清是权限还是路径；跑不了就去改目录，改门槛没用。
pub fn exits_for(outcome: &str, reach: Reach) -> Vec<&'static str> {
    let mut actions: Vec<&'static str> = Vec::new();
    match outcome {
        "waiting" => {
            if reach.run {
                actions.push(exit::RUN_NOW);
            } else if reach.tune {
                actions.push(exit::TUNE);
            }
        }
        "fired_fail" => {
            if reach.edit {
                actions.push(exit::EDIT);
            } else if reach.tune {
                actions.push(exit::TUNE);
            }
            if reach.log {
                actions.push(exit::GO_LOG);
            }
        }
        "fired_broken" => {
            // 开了头没跑完：自己跑一次能分清是「每次都被打断」还是「那一次刚好断电」；
            // 跑不了就去看流水，它断在哪一行只有台账知道。
            if reach.run {
                actions.push(exit::RUN_NOW);
            }
            if reach.log {
                actions.push(exit::GO_LOG);
            }
        }
        "expired" => {
            if reach.run {
                actions.push(exit::RUN_NOW);
            }
            if reach.off {
                actions.push(exit::OFF);
            }
        }
        "blind" => {
            if reach.run {
                actions.push(exit::RUN_NOW);
            } else if reach.edit {
                actions.push(exit::EDIT);
            }
        }
        // 成了、刚处置完、空回执、没登记的档：没什么要做的，别堆按钮。
        _ => {}
    }
    exit::sort_unique(&actions)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 三族在这一档该给什么，写成一张表；改了表就等于改了三个页面。
    #[test]
    fn one_table_covers_all_three_families() {
        let rule = Reach::rule();
        let plan_on = Reach::plan(true);
        let plan_off = Reach::plan(false);
        let target = Reach::target(true, true);
        let target_thin = Reach::target(false, false);

        // 在等：规则按读数改门槛，计划/目标能现在跑。
        assert_eq!(exits_for("waiting", rule), vec![exit::TUNE]);
        assert_eq!(exits_for("waiting", plan_on), vec![exit::RUN_NOW]);
        assert!(exits_for("waiting", plan_off).is_empty());

        // 动过手却没删到：三族一律「改配置 + 看流水」，没有门槛可调的也一样。
        assert_eq!(
            exits_for("fired_fail", rule),
            vec![exit::EDIT, exit::GO_LOG]
        );
        assert_eq!(
            exits_for("fired_fail", plan_on),
            vec![exit::EDIT, exit::GO_LOG]
        );
        assert_eq!(
            exits_for("fired_fail", target),
            vec![exit::TUNE, exit::GO_LOG]
        );

        // 到期没动：能跑就跑，跑不了就停用。
        assert_eq!(exits_for("expired", rule), vec![exit::OFF]);
        assert_eq!(
            exits_for("expired", plan_on),
            vec![exit::RUN_NOW, exit::OFF]
        );
        assert_eq!(exits_for("expired", target_thin), vec![exit::OFF]);

        // 量不到：跑一次看清是权限还是路径，跑不了才去改目录。
        assert_eq!(exits_for("blind", rule), vec![exit::EDIT]);
        assert_eq!(exits_for("blind", target), vec![exit::RUN_NOW]);

        // 成了 / 空回执：一个按钮都不给。
        for outcome in ["fired_ok", "pending", ""] {
            assert!(exits_for(outcome, rule).is_empty(), "{outcome}");
            assert!(exits_for(outcome, target).is_empty(), "{outcome}");
        }
    }

    /// 差别只许来自能力：关掉一项能力，只能少掉那一项，别的不许连带消失。
    #[test]
    fn capability_is_the_only_source_of_difference() {
        let full = Reach {
            tune: true,
            edit: true,
            run: true,
            off: true,
            log: true,
        };
        let no_log = Reach { log: false, ..full };
        let fired = exits_for("fired_fail", full);
        assert!(fired.contains(&exit::GO_LOG));
        assert!(!exits_for("fired_fail", no_log).contains(&exit::GO_LOG));
        assert!(exits_for("fired_fail", no_log).contains(&exit::EDIT));

        // 没有「改配置」这一项时退回一键压门槛，而不是什么都不给。
        let no_edit = Reach {
            edit: false,
            ..full
        };
        assert_eq!(
            exits_for("fired_fail", no_edit),
            vec![exit::TUNE, exit::GO_LOG]
        );

        // 没有「现在跑」时，在等就退回改门槛。
        let no_run = Reach { run: false, ..full };
        assert_eq!(exits_for("waiting", no_run), vec![exit::TUNE]);
    }

    /// 「动过手却没删到」不许再给「关掉」：承诺刚落空，第一件事是修，不是藏。
    #[test]
    fn a_broken_promise_is_not_closed_but_fixed() {
        for reach in [
            Reach::rule(),
            Reach::plan(true),
            Reach::target(true, true),
            Reach::target(false, true),
            Reach::default(),
        ] {
            assert!(!exits_for("fired_fail", reach).contains(&exit::OFF));
        }
    }
}
