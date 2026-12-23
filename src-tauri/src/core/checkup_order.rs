//! 两族体检行（目录 / 固定目标）压到同一条刻度上。
//!
//! 目录的结论是 `unused / silent / thin / ok / pending`，固定目标多四档
//! （`notify_only / unreachable / gated / watching / blind`）。两套词表各自都对，
//! 但界面里它们同处一张表，用户看到的是「这一处到底要不要管」——那就只能有
//! 一条刻度，且只能在这里定。
//!
//! 刻度随行下发（`severity` / `todo`），界面只按这个数排序与计数，不再自己判档。
//!
//! 注意刻度与「待办」不是一件事：`notify_only`（只提醒）排在最高档（它确实不会
//! 自动清），但它是用户有意选的配置方式，不该一进页面就红一片；所以「要不要动手」
//! 单独由 [`needs_work`] 判，而不是拿刻度一刀切。

/// 以为配上了，其实不会清：规则没开、动作是只提醒。
pub const T_OFF: u8 = 5;
/// 够不着：门槛比占用还高、一直被挡、或量不到占用——按现在的配置永远等不到。
pub const T_BLOCKED: u8 = 4;
/// 跑了（或被挡/失败），一次都没真删到东西。
pub const T_IDLE: u8 = 3;
/// 删到了，但每回都很薄，跟没配差不多。
pub const T_THIN: u8 = 2;
/// 在等越线、或正在正常清。
pub const T_FINE: u8 = 1;

/// 「要处理」的刻度线：`severity >= NEED` 才有资格算待办（还要过 [`needs_work`]）。
pub const NEED: u8 = T_THIN;

/// 用户有意选的配置方式：不作为待办数给他。四处明确写下，其余一律按刻度判。
const NOT_A_TODO: [&str; 4] = ["ok", "pending", "watching", "notify_only"];

/// 结论 → 刻度。未知结论按「要处理」算，不静默放行：宁可多看一眼，
/// 也不能让一个新加的档位因为没进表就悄悄沉到「正常」里。
pub fn severity(verdict: &str) -> u8 {
    match verdict {
        "unused" | "notify_only" => T_OFF,
        "unreachable" | "gated" | "blind" => T_BLOCKED,
        "silent" => T_IDLE,
        "thin" => T_THIN,
        "watching" | "ok" | "pending" => T_FINE,
        _ => T_IDLE,
    }
}

/// 这一处要不要动手：刻度够高，且不是用户有意选的配置方式。
pub fn needs_work(verdict: &str) -> bool {
    if NOT_A_TODO.contains(&verdict) {
        return false;
    }
    severity(verdict) >= NEED
}


#[cfg(test)]
mod tests {
    use super::*;

    /// 两族词表都要落在同一刻度上，缺一个就会悄悄排错位。
    #[test]
    fn both_vocabularies_land_on_one_ladder() {
        assert_eq!(severity("unused"), T_OFF);
        assert_eq!(severity("notify_only"), T_OFF);
        assert_eq!(severity("unreachable"), T_BLOCKED);
        assert_eq!(severity("gated"), T_BLOCKED);
        assert_eq!(severity("blind"), T_BLOCKED);
        assert_eq!(severity("silent"), T_IDLE);
        assert_eq!(severity("thin"), T_THIN);
        assert_eq!(severity("watching"), T_FINE);
        assert_eq!(severity("ok"), T_FINE);
        assert_eq!(severity("pending"), T_FINE);
    }

    /// 只提醒是配置方式、待观察是刚修完，都不该被数成待办；但「只提醒」
    /// 仍排在最高档——它确实不会自动清，用户要能一眼看见。
    #[test]
    fn waiting_and_watching_are_not_todos() {
        assert!(!needs_work("watching"));
        assert!(!needs_work("pending"));
        assert!(!needs_work("notify_only"));
        assert_eq!(severity("notify_only"), T_OFF);
    }

    /// 清得太少也算要处理：和「一处没动」一样是配置没调好。
    #[test]
    fn thin_output_counts_as_work() {
        assert!(needs_work("thin"));
        assert!(!needs_work("ok"));
    }

    /// 没写进词表的新结论不能沉到「正常」：宁可多看一眼。
    #[test]
    fn an_unknown_verdict_is_not_silently_fine() {
        assert_eq!(severity("brand_new_thing"), T_IDLE);
        assert!(needs_work("brand_new_thing"));
    }
}
