//! 台账口径：一条流水算不算「真回收」，这笔回收记在谁头上。
//!
//! 这两件事原先各算各的，一共七处：
//! - `ok && !dry_run && !skipped`（汇总、目录成效、两条回执各写一遍，顺序还不一样）
//! - `skipped || dry_run || !ok`（目录历史、目录聚合，写成「不是就跳过」）
//!
//! 记账更乱：汇总把 `topup` 算进计划，周趋势与逐动作表却只认 `plan`，于是同一条
//! 补清记录在「本周计划省了多少」里算手动。三处口径不同，用户看到的数永远对不上。
//!
//! 这里只回答两个问题，其余地方一律来问：
//! 1. [`counts_as_reclaim`]：这条算不算真的删掉了东西？
//! 2. [`Credit::of`]：这笔回收记谁头上？

use crate::core::entry_word::Source;

/// 真实回收：做成了、不是试运行、不是有意跳过。
///
/// 试运行是量尺，跳过是「有意没做」，失败是没做成——三者都不该进回收量。
/// 这一条是不是「整轮」占位行（`run_state` 非空），而不是一条动作结果。
///
/// 占位行只回答「这轮开始过没有」，`key` / `bytes` / `ok` 全是占位值：
/// 拿它去算回收量、失败数、按动作分组，报出来的都是假数。
pub fn is_run_marker(run_state: &str) -> bool {
    !run_state.is_empty()
}

pub fn counts_as_reclaim(ok: bool, skipped: bool, dry_run: bool) -> bool {
    ok && !skipped && !dry_run
}

/// 这笔回收记谁头上。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Credit {
    /// 计划到点跑的、它的续（提权补清）、以及被撤销的待确认批次。
    ///
    /// 补清是同一轮的续，钱算同一笔；撤销批次的回收量为 0（一个文件都没删），
    /// 归到计划是因为它本来就是那条计划的一轮，只是没走到删。
    Plan,
    /// 规则命中阈值自己动手的。
    Rule,
    /// 用户点的。
    Manual,
    /// 认不出来。**不并进 `Manual`**：把来源不明说成「你手动清的」是一条假事实。
    Unknown,
}

impl Credit {
    pub fn of(source: &str) -> Credit {
        match Source::of(source) {
            Source::Plan | Source::Topup | Source::Guard => Credit::Plan,
            Source::Rule => Credit::Rule,
            Source::Manual => Credit::Manual,
            Source::Cancelled => Credit::Plan,
            Source::Unknown => Credit::Unknown,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reclaim_is_done_and_measured_and_wanted() {
        assert!(counts_as_reclaim(true, false, false));
        // 三种都不算：没做成、有意跳过、只有试运行。
        assert!(!counts_as_reclaim(false, false, false));
        assert!(!counts_as_reclaim(true, true, false));
        assert!(!counts_as_reclaim(true, false, true));
        // 同时踩两个也还是不算，不能因为「另一个为假」翻回来。
        assert!(!counts_as_reclaim(false, true, true));
    }

    /// 补清是计划那一轮的续：钱记在计划头上，这是本次要修的那个洞。
    #[test]
    fn a_run_marker_is_not_an_action() {
        assert!(is_run_marker("running"));
        assert!(is_run_marker("interrupted"));
        assert!(!is_run_marker(""));
    }

    #[test]
    fn topup_is_credited_to_the_plan() {
        assert_eq!(Credit::of("plan"), Credit::Plan);
        assert_eq!(Credit::of("topup"), Credit::Plan);
        assert_eq!(Credit::of("rule"), Credit::Rule);
        assert_eq!(Credit::of("manual"), Credit::Manual);
    }

    /// 认不出的来源既不进计划也不进手动，单列一档。
    #[test]
    fn unknown_is_its_own_bucket() {
        for raw in ["", "scheduled", "Manual", "rule "] {
            assert_eq!(Credit::of(raw), Credit::Unknown, "{raw:?}");
        }
        assert_ne!(Credit::of("nope"), Credit::Manual);
    }

    /// 一条记录只会落进一个桶：四个桶互斥，加起来等于总条数。
    #[test]
    fn every_source_lands_in_exactly_one_bucket() {
        let mut seen = Vec::new();
        for raw in ["plan", "topup", "rule", "manual", "cancelled", "whatever"] {
            seen.push(Credit::of(raw));
        }
        // 六个来源值 → 四个桶（plan / topup / cancelled 合流到计划），其余互不重叠。
        assert_eq!(seen.len(), 6);
        assert_eq!(
            seen.iter().filter(|c| **c == Credit::Plan).count(),
            3,
            "计划桶要收下 plan、topup 与 cancelled 三条"
        );
        assert_eq!(
            seen.last(),
            Some(&Credit::Unknown),
            "认不出的仍要单列一档"
        );
    }
}
