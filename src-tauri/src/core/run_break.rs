//! 「跑到一半断了」到几次才算真问题。
//!
//! 一轮中断可以是一次意外（用户刚好关机、任务管理器里结束了一次）。连续两轮都在
//! 动手期间断掉，性质就变了：不是计划没配好，而是它在动手那段时间里总会没了。
//! 这两种情况得说成两句话，否则「断过一次」与「每次都断」在界面上一模一样。

/// 断过一次：说一句，不劝。
pub const VERDICT_ONCE: &str = "once";
/// 连着断：这不是意外，得给出方向。
pub const VERDICT_REPEAT: &str = "repeat";

/// 从末尾往前数连续中断的轮数。`rounds` 按时间正序给（末尾 = 最近一轮）。
pub fn streak_of(rounds: &[bool]) -> usize {
    rounds.iter().rev().take_while(|broken| **broken).count()
}

/// 连续中断次数 → 结论档。0 次没有结论（空串），界面不显示。
pub fn verdict_of(streak: usize) -> &'static str {
    match streak {
        0 => "",
        1 => VERDICT_ONCE,
        _ => VERDICT_REPEAT,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_streak_counts_only_the_tail() {
        // 中间断过、后来又跑成了，不算「连着断」：看的是最近这一串。
        assert_eq!(streak_of(&[true, false, true, true]), 2);
        assert_eq!(streak_of(&[true, false, false]), 0);
        assert_eq!(streak_of(&[true, true, true]), 3);
        assert_eq!(streak_of(&[]), 0);
        // 最近一轮跑成了：前面断过多少次都不算。
        assert_eq!(streak_of(&[true, true, false]), 0);
    }

    #[test]
    fn one_break_is_a_note_and_two_are_a_problem() {
        assert_eq!(verdict_of(0), "");
        assert_eq!(verdict_of(1), VERDICT_ONCE);
        assert_eq!(verdict_of(2), VERDICT_REPEAT);
        assert_eq!(verdict_of(9), VERDICT_REPEAT);
    }
}
