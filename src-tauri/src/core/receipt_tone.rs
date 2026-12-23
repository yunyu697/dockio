//! 处置回执的「语气」：这一句该让用户当成好消息、待办，还是故障。
//!
//! 同一个 outcome 在三个页面此前各配一套颜色：体检页把「动了手没删到」画黄、
//! 「到期没动」画红；规则页把这两档都画黄、把「成了」画成中性灰；计划页又是第三种。
//! 同一件事在三个页面三个颜色，用户没法形成稳定预期——颜色本身就是一条判据。
//!
//! 语气只有四档，且从 `checkup_dock` 那条回执刻度推出来，不另立第二套序：
//!
//! - `ok`   动过手、成了；
//! - `wait` 在等（刚处置完 / 还没到点）；
//! - `warn` 到期没动、量不到——需要看一眼，但不算已经出错；
//! - `bad`  动过手却没删到——承诺落空了；
//! - `mute` 没有回执（或不显示）。

/// 回执语气：动过手、成了。
pub const TONE_OK: &str = "ok";
/// 回执语气：在等。
pub const TONE_WAIT: &str = "wait";
/// 回执语气：需要看一眼。
pub const TONE_WARN: &str = "warn";
/// 回执语气：承诺落空。
pub const TONE_BAD: &str = "bad";
/// 回执语气：没有回执。
pub const TONE_MUTE: &str = "mute";

/// 回执 → 语气。
///
/// 刻意从 `checkup_dock::outcome_severity` 推：那里已经定了「失败 > 到期 > 量不到 >
/// 在等」的先后，语气再另排一次，迟早两边打架（比如把「量不到」调得比「到期没动」还急，
/// 摘要却仍点名另一条）。空串与「成了」不属于刻度（刻度 0 里混着三种含义），单独说。
pub fn tone_of(outcome: &str) -> &'static str {
    use crate::core::checkup_dock;
    match outcome {
        "" => TONE_MUTE,
        "fired_ok" => TONE_OK,
        "pending" | "waiting" => TONE_WAIT,
        _ => match checkup_dock::outcome_severity(outcome) {
            // 断了：开了头没跑完，要看一眼并排下一步，但它不是「承诺落空」。
            checkup_dock::SEV_BROKEN => TONE_WARN,
            checkup_dock::SEV_FAILED => TONE_BAD,
            checkup_dock::SEV_EXPIRED | checkup_dock::SEV_BLIND => TONE_WARN,
            checkup_dock::SEV_WAITING => TONE_WAIT,
            // 剩下的（刻度 0 与未知）按「要看一眼」处理，绝不静默成没事。
            _ => TONE_WARN,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 四档都要落到该落的语气上；空回执不许染成待办。
    #[test]
    fn every_receipt_lands_on_one_tone() {
        assert_eq!(tone_of("fired_ok"), TONE_OK);
        assert_eq!(tone_of("waiting"), TONE_WAIT);
        assert_eq!(tone_of("pending"), TONE_WAIT);
        assert_eq!(tone_of("expired"), TONE_WARN);
        assert_eq!(tone_of("blind"), TONE_WARN);
        assert_eq!(tone_of("fired_fail"), TONE_BAD);
        assert_eq!(tone_of(""), TONE_MUTE);
    }

    /// 语气必须跟着回执刻度走：把「失败」调得比「到期」急，语气也不能反过来。
    #[test]
    fn tone_follows_the_receipt_ladder() {
        use crate::core::checkup_dock::outcome_severity;
        assert!(outcome_severity("fired_fail") > outcome_severity("expired"));
        // 越急的那一档，语气越重（bad > warn > wait > ok）。
        let rank = |tone: &str| match tone {
            TONE_BAD => 3,
            TONE_WARN => 2,
            TONE_WAIT => 1,
            _ => 0,
        };
        for (hot, cold) in [
            ("fired_fail", "expired"),
            ("expired", "waiting"),
            ("waiting", "fired_ok"),
        ] {
            assert!(
                rank(tone_of(hot)) > rank(tone_of(cold)),
                "{hot} 应比 {cold} 更重"
            );
        }
    }

    /// 没写进词表的回执按「要看一眼」算，不静默成没事。
    #[test]
    fn an_unknown_receipt_is_not_silent() {
        assert_eq!(tone_of("brand_new_outcome"), TONE_WARN);
    }
}
