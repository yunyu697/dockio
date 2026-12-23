//! 一行里几段话的**顺序与去重**：门槛结论、谨慎档、处置回执，一处定序。
//!
//! 体检页的固定目标行此前是两段并排：一段「门槛结论」（`core::threshold_say`），
//! 一段「处置回执」（`core::say::checkup_receipt`），各占一行、各配一套颜色。
//! 两段都没错，但放在一起读会出现三件事：
//!
//! 1. **同一件事说两遍**——量不到占用时，门槛那句说「这次量不到」，回执那句说
//!    「评估时量不到」，用户看到两行几乎一样的字；
//! 2. **顺序靠排版偶然决定**——哪句在上取决于 JSX 的先后，不取决于哪句是结论；
//! 3. **颜色两套**——门槛段用 `SAY_COLOR`，回执段用 `toneClass`，同一行两种刻度。
//!
//! 现在由这里给一条 `trail`：顺序固定（结论 → 谨慎档补充 → 回执），同一事实只留
//! 一句（留带时刻的那句），语气统一走 `core::receipt_tone` 一套刻度。界面只按分隔
//! 符把 `trail` 摆成一行，不再自己决定先说什么、要不要说。

use std::collections::BTreeMap;

use crate::core::receipt_tone::{TONE_MUTE, TONE_OK, TONE_WAIT, TONE_WARN};
use crate::core::say::Say;
use crate::core::threshold_say;

/// 一行里的一句话：键 + 原始参数 + 语气。
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize, PartialEq)]
pub struct Step {
    pub key: String,
    #[serde(default)]
    pub params: BTreeMap<String, i64>,
    #[serde(default)]
    pub tone: String,
}

impl Step {
    fn from_say(say: &Say, tone: &str) -> Self {
        Self {
            key: say.key.clone(),
            params: say.params.clone(),
            tone: tone.to_string(),
        }
    }
}

/// 门槛结论的档位 → 语气。只在 `core::receipt_tone` 那五档里取，别新开一套。
fn threshold_tone(state: &str) -> &'static str {
    match state {
        threshold_say::OVER => TONE_OK,
        threshold_say::UNDER => TONE_WAIT,
        threshold_say::UNKNOWN => TONE_WARN,
        // 「手里 0 B」与「没配门槛」都是说明，不是问题：压门槛也解决不了。
        _ => TONE_MUTE,
    }
}

/// 固定目标行的话：门槛结论 → 谨慎档补充 → 处置回执。
///
/// 去重只有一条硬规则：**量不到占用只说一次**。门槛层说「这次量不到」、回执层说
/// 「X 评估时量不到」，说的是同一件事；留回执那句（它带时刻，能回答「从什么时候
/// 起就量不到」），门槛那句丢掉。反过来没有回执时，门槛那句就是唯一的话，必须留。
pub fn target_trail(say: &threshold_say::ThresholdSay, receipt: Option<&Say>, outcome: &str) -> Vec<Step> {
    let mut trail: Vec<Step> = Vec::new();
    let blind_receipt = outcome == "blind" && receipt.is_some();

    if !(say.state == threshold_say::UNKNOWN && blind_receipt) {
        trail.push(Step {
            key: format!("tools.thr_{}", say.state),
            params: BTreeMap::from([
                ("used".to_string(), say.used.max(0)),
                ("now".to_string(), say.threshold.max(0)),
                ("gap".to_string(), say.gap.max(0)),
            ]),
            tone: threshold_tone(&say.state).to_string(),
        });
    }
    // 谨慎档单列一句：不然「占 460 MB 只清 13 MB」看起来像规则偷懒。
    // 只在门槛真在比数的时候说——量不到的时候说「另有 X 不碰」是假精确。
    if say.held > 0 && say.state != threshold_say::UNKNOWN {
        trail.push(Step {
            key: "tools.thrHeld".to_string(),
            params: BTreeMap::from([("held".to_string(), say.held)]),
            tone: TONE_MUTE.to_string(),
        });
    }
    if let Some(receipt) = receipt {
        trail.push(Step::from_say(
            receipt,
            crate::core::receipt_tone::tone_of(outcome),
        ));
    }
    trail
}

/// 目录行的话：目录没有门槛，所以只有一顿补充——处置回执。
///
/// 形状与固定目标行一样（`Vec<Step>`），这是重点：两族在表里混排，如果一族给
/// 「一串句子」、另一族给「一句话」，前端就得写两套渲染，读法也会分叉。
pub fn folder_trail(receipt: Option<&Say>, outcome: &str) -> Vec<Step> {
    match receipt {
        Some(receipt) => vec![Step::from_say(
            receipt,
            crate::core::receipt_tone::tone_of(outcome),
        )],
        None => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn receipt(outcome: &str) -> Say {
        crate::core::say::checkup_receipt(outcome, 1_700_000_000, 1_700_003_600, 12_345, 1_700_259_200)
            .unwrap()
    }

    /// 顺序是判据：先结论、再补充、最后回执，不靠 JSX 的先后。
    #[test]
    fn conclusion_comes_before_the_receipt() {
        let say = threshold_say::say_of(900, 0, Some(500));
        let trail = target_trail(&say, Some(&receipt("fired_ok")), "fired_ok");
        assert_eq!(trail.len(), 2);
        assert_eq!(trail[0].key, "tools.thr_over");
        assert_eq!(trail[1].key, "tools.frReceipt_fired_ok");
        assert_eq!(trail[0].tone, TONE_OK);
        assert_eq!(trail[1].tone, TONE_OK);
    }

    /// 量不到占用只说一次：有回执就留带时刻的那句。
    #[test]
    fn unmeasurable_is_said_once() {
        let say = threshold_say::say_of(-1, 0, Some(500));
        let trail = target_trail(&say, Some(&receipt("blind")), "blind");
        assert_eq!(trail.len(), 1);
        assert_eq!(trail[0].key, "tools.frReceipt_blind");

        // 没有回执时，门槛那句是唯一的话，不能一起丢掉。
        let alone = target_trail(&say, None, "");
        assert_eq!(alone.len(), 1);
        assert_eq!(alone[0].key, "tools.thr_unknown");
        assert_eq!(alone[0].tone, TONE_WARN);
    }

    /// 谨慎档只在真有那份、且门槛真在比数的时候单列一句。
    #[test]
    fn the_held_part_only_rides_when_it_is_real() {
        let over = threshold_say::say_of(13, 447, Some(10));
        let trail = target_trail(&over, None, "");
        assert_eq!(trail.len(), 2);
        assert_eq!(trail[1].key, "tools.thrHeld");
        assert_eq!(trail[1].params["held"], 447);

        // 量不到时「另有 447 不碰」是假精确。
        let unknown = threshold_say::say_of(-1, 447, Some(10));
        assert_eq!(target_trail(&unknown, None, "").len(), 1);
        // 没有谨慎档就不说。
        assert_eq!(target_trail(&threshold_say::say_of(900, 0, Some(500)), None, "").len(), 1);
    }

    /// 空手与没门槛这两档是说明，不是问题：语气退到 mute，不冒充警告。
    #[test]
    fn an_empty_hand_is_not_a_warning() {
        // 空手：门槛压得再低也不会动。没门槛但也空手，同样只是说明。
        let empty = threshold_say::say_of(0, 0, Some(500));
        assert_eq!(target_trail(&empty, None, "")[0].key, "tools.thr_empty");
        assert_eq!(target_trail(&empty, None, "")[0].tone, TONE_MUTE);
        let none_hand = threshold_say::say_of(0, 0, None);
        assert_eq!(target_trail(&none_hand, None, "")[0].key, "tools.thr_empty");
        // 有东西、只是没配门槛：会照清，同样不是警告。
        let no_threshold = threshold_say::say_of(800, 0, None);
        assert_eq!(
            target_trail(&no_threshold, None, "")[0].key,
            "tools.thr_no_threshold"
        );
        assert_eq!(target_trail(&no_threshold, None, "")[0].tone, TONE_MUTE);
        let under = threshold_say::say_of(120, 0, Some(500));
        assert_eq!(target_trail(&under, None, "")[0].tone, TONE_WAIT);
    }

    /// 真机探针：把「门槛五档 × 回执六档」在本机打成一张表，看每一行到底说几句、
    /// 顺序对不对、有没有把同一件事说两遍。
    ///
    /// 本机真配置 0 条规则 / 0 个目标，所以这里用真实构造函数把矩阵铺满打印——
    /// 判据在 `target_trail` 里，探针保证它对着每一格都只说该说的话。
    #[test]
    #[ignore]
    fn probe_real_receipt_trail() {
        let says = [
            ("over", threshold_say::say_of(900, 0, Some(500))),
            ("under", threshold_say::say_of(120, 0, Some(500))),
            ("empty", threshold_say::say_of(0, 0, Some(500))),
            ("no_threshold", threshold_say::say_of(800, 0, None)),
            ("unknown", threshold_say::say_of(-1, 0, Some(500))),
            ("over+held", threshold_say::say_of(13, 447, Some(10))),
        ];
        let receipts = ["", "waiting", "fired_ok", "fired_fail", "expired", "blind", "pending"];
        let mut lines = 0;
        let mut dup = 0;
        let mut blind_twice = 0;
        println!("=== 一行一段说完：{} 档门槛 × {} 档回执 ===", says.len(), receipts.len());
        for (label, say) in &says {
            for outcome in receipts {
                let receipt = crate::core::say::checkup_receipt(
                    outcome,
                    1_700_000_000,
                    1_700_003_600,
                    12_345,
                    1_700_259_200,
                );
                let trail = target_trail(say, receipt.as_ref(), outcome);
                let keys: Vec<&str> = trail.iter().map(|s| s.key.as_str()).collect();
                // 同一行里同一句话不许出现两次。
                let mut seen = std::collections::HashSet::new();
                for k in &keys {
                    if !seen.insert(*k) {
                        dup += 1;
                    }
                }
                // 量不到只说一次。
                if *label == "unknown" && outcome == "blind" && keys.len() != 1 {
                    blind_twice += 1;
                }
                // 回执永远是最后一句：结论在前，回执在后。
                if outcome == "blind" && trail.last().map(|s| s.key.contains("frReceipt")) != Some(true) {
                    blind_twice += 1;
                }
                lines += 1;
                println!(
                    "[{label:12} × {outcome:10}] {:>2} 句  {}",
                    trail.len(),
                    keys.join("  ·  ")
                );
            }
        }
        println!("=== 组合 {lines} 行；重复句 {dup} 处；量不到重复 {blind_twice} 处 ===");
        assert_eq!(dup, 0, "同一行里出现了两句相同的话");
        assert_eq!(blind_twice, 0, "量不到被说了两遍，或回执不在最后");

        // 目录行：同一形状，只有回执一段；没处置过就一句都没有。
        println!("=== 目录行（只有回执一段）===");
        let mut folder_bad = 0;
        for outcome in receipts {
            let receipt = crate::core::say::checkup_receipt(
                outcome,
                1_700_000_000,
                1_700_003_600,
                12_345,
                1_700_259_200,
            );
            let trail = folder_trail(receipt.as_ref(), outcome);
            let expect = usize::from(!outcome.is_empty());
            if trail.len() != expect {
                folder_bad += 1;
            }
            if let Some(step) = trail.first() {
                if !step.key.starts_with("tools.frReceipt_") {
                    folder_bad += 1;
                }
            }
            println!(
                "[folder × {outcome:10}] {:>2} 句  {}",
                trail.len(),
                trail.iter().map(|s| s.key.as_str()).collect::<Vec<_>>().join("  ·  ")
            );
        }
        println!("=== 目录行不合形状：{folder_bad} 处 ===");
        assert_eq!(folder_bad, 0, "目录行不是「只有回执一段」的形状");
    }

    /// 目录行：没处置过就一句都没有；处置过就只有那一段回执，语气照回执刻度。
    #[test]
    fn a_folder_row_only_has_the_receipt() {
        assert!(folder_trail(None, "").is_empty());
        let trail = folder_trail(Some(&receipt("fired_ok")), "fired_ok");
        assert_eq!(trail.len(), 1);
        assert_eq!(trail[0].key, "tools.frReceipt_fired_ok");
        assert_eq!(trail[0].tone, TONE_OK);
        // 与固定目标行走同一个 Step 形状：两族混排时才不需要两套渲染。
        let target = target_trail(&threshold_say::say_of(900, 0, Some(500)), Some(&receipt("fired_ok")), "fired_ok");
        assert_eq!(trail[0].key, target[1].key);
        assert_eq!(trail[0].tone, target[1].tone);
    }

    /// 没有回执就一句话都不多给：不许凭空冒出「处置过」。
    #[test]
    fn no_receipt_no_extra_step() {
        let say = threshold_say::say_of(900, 0, Some(500));
        assert_eq!(target_trail(&say, None, "fired_ok").len(), 1);
    }
}
