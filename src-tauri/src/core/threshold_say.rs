//! 「这一轮会清多少、占到多少、差多少才越线」压成一句结论。
//!
//! 体检行此前把这几个数摊在四五个位置：占用、谨慎档、现有门槛、建议门槛、
//! 评估证据。每个数都对，但用户看完还得自己在心里做减法——「460 MB 却只自动清
//! 13 MB」这种误解就是这么来的。
//!
//! 结论只在这里算一次：门槛是拿**自动轮真会清的那份**（`used`）判的，不是拿磁盘上
//! 总共多少判的。判据写在这一处，界面只负责翻译，不再各算一套。

use serde::{Deserialize, Serialize};

/// 已经越线：这一轮会真的动手。
pub const OVER: &str = "over";
/// 差着门槛：这一轮会被挡下。
pub const UNDER: &str = "under";
/// 这一轮手里没什么可清，门槛再低也不会动。
pub const EMPTY: &str = "empty";
/// 没设门槛：有就清，不靠门槛判。
pub const NO_THRESHOLD: &str = "no_threshold";
/// 这次量不到占用。
pub const UNKNOWN: &str = "unknown";

/// 一行结论。数字留给界面格式化，判据留在这里。
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct ThresholdSay {
    /// `over` / `under` / `empty` / `no_threshold` / `unknown`。
    pub state: String,
    /// 自动轮这一轮真会清的那份；`-1` = 量不到。
    pub used: i64,
    /// 其中自动轮不碰的谨慎档。
    pub held: i64,
    /// 现有门槛；`0` = 没配。
    pub threshold: i64,
    /// 还差多少才越线（`over` 时是「越出多少」）。其它档为 0。
    pub gap: i64,
}

/// `used < 0` 表示量不到。`threshold` 为 `None` 或非正数表示没配门槛。
pub fn say_of(used: i64, held: i64, threshold: Option<i64>) -> ThresholdSay {
    let held = held.max(0);
    if used < 0 {
        return ThresholdSay {
            state: UNKNOWN.into(),
            used,
            held,
            threshold: threshold.unwrap_or(0).max(0),
            gap: 0,
        };
    }
    let now = threshold.unwrap_or(0).max(0);
    // 没门槛，谈不上「差多少」：有东西就清，这才是用户配了自动执行后的真实行为。
    if now == 0 {
        return ThresholdSay {
            state: if used > 0 { NO_THRESHOLD } else { EMPTY }.into(),
            used,
            held,
            threshold: 0,
            gap: 0,
        };
    }
    if used <= 0 {
        // 手里 0 B：门槛压到多低都不会动，问题不在门槛。
        return ThresholdSay {
            state: EMPTY.into(),
            used,
            held,
            threshold: now,
            gap: now,
        };
    }
    if used >= now {
        ThresholdSay {
            state: OVER.into(),
            used,
            held,
            threshold: now,
            gap: used - now,
        }
    } else {
        ThresholdSay {
            state: UNDER.into(),
            used,
            held,
            threshold: now,
            gap: now - used,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 越线要说清「越出多少」，不是只说「已经超过」。
    #[test]
    fn over_says_how_far_it_cleared_the_bar() {
        let say = say_of(900, 0, Some(500));
        assert_eq!(say.state, OVER);
        assert_eq!(say.gap, 400);
        assert_eq!(say.threshold, 500);
    }

    /// 差着门槛要说清「还差多少」——差 1 MB 和差 4 GB，处理方式完全不同。
    #[test]
    fn under_says_how_much_is_missing() {
        let say = say_of(120, 0, Some(500));
        assert_eq!(say.state, UNDER);
        assert_eq!(say.gap, 380);
    }

    /// 手里 0 B：再压门槛也不会动，这时候「降门槛」是假出口。
    #[test]
    fn an_empty_hand_is_not_a_threshold_problem() {
        let say = say_of(0, 0, Some(500));
        assert_eq!(say.state, EMPTY);
        assert_eq!(say.gap, 500);
        // 没门槛也没东西可清，同样是空手。
        assert_eq!(say_of(0, 0, None).state, EMPTY);
    }

    /// 没门槛但有东西：会照清，不许报成「差多少」。
    #[test]
    fn no_threshold_still_cleans() {
        let say = say_of(800, 0, None);
        assert_eq!(say.state, NO_THRESHOLD);
        assert_eq!(say.gap, 0);
        // 门槛配成 0 与没配同义。
        assert_eq!(say_of(800, 0, Some(0)).state, NO_THRESHOLD);
    }

    /// 量不到就如实说量不到，别拿 0 当结论。
    #[test]
    fn an_unread_size_is_not_zero() {
        let say = say_of(-1, 0, Some(500));
        assert_eq!(say.state, UNKNOWN);
        assert_eq!(say.used, -1);
    }

    /// 谨慎档要单独带出去：不然「占 460 MB 只清 13 MB」看起来像规则偷懒。
    #[test]
    fn the_held_part_rides_along() {
        let say = say_of(13, 447, Some(10));
        assert_eq!(say.state, OVER);
        assert_eq!(say.held, 447);
        assert_eq!(say.used + say.held, 460);
        // 负数的谨慎档当 0，不出现「不碰的部分是负的」。
        assert_eq!(say_of(13, -5, Some(10)).held, 0);
    }
}
