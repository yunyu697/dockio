//! 「这一行为什么是这个结论」：键和参数由后端给，界面只翻译。
//!
//! 这句话此前在渲染层有**两份拷贝**，而且参数集不一样：
//!
//! - 行首的 `title` 传了 `days/size/avg/attempts/used/now/seen/at`，没门槛时
//!   `now` 是 `—`；
//! - 展开面板正文又拼了一遍，`now` 写的是 `formatBytes(row.threshold ?? 0)`，
//!   于是**没配门槛被说成「门槛是 0 B」**——这是两个相反的结论（0 B 意味着
//!   任何占用都能越过，`—` 意味着这条线根本不存在）；`pending` 那档还漏了
//!   `{{when}}`，把花括号原样漏到界面上。
//! - 目录行更彻底：这句解释只存在于 `title` 里，也就是**只有鼠标够得着**。
//!
//! 现在只在这里定。两条规矩：
//!
//! 1. **一句话只有一份**：`why` 随行下发，界面两处拿的是同一份；
//! 2. **参数缺席就不放这个洞**，界面渲染成「—」。绝不拿 0 冒充「没配」。

use crate::core::say::Say;

/// 每轮平均回收多少。`runs = 0` 时没有「平均」可言，但只有 `ok` / `thin`
/// 会读这个数，而那两档必然跑过，所以这里给 0 不会被说到。
fn avg_of(bytes: i64, runs: usize) -> i64 {
    if runs > 0 {
        bytes.max(0) / runs as i64
    } else {
        0
    }
}

/// 目录行的「为什么」。目录没有门槛，能说的只有回收量、每轮平均、跑了几回。
pub fn folder_why(
    verdict: &str,
    days: u32,
    bytes: i64,
    runs: usize,
    attempts: usize,
    since: i64,
) -> Say {
    match verdict {
        "ok" => Say::of("tools.frHint_ok")
            .p("days", days as i64)
            .p("size", bytes.max(0))
            .p("avg", avg_of(bytes, runs)),
        "thin" => Say::of("tools.frHint_thin").p("avg", avg_of(bytes, runs)),
        "silent" => Say::of("tools.frHint_silent")
            .p("days", days as i64)
            .p("attempts", attempts as i64),
        "unused" => Say::of("tools.frHint_unused").p("days", days as i64),
        // 处置后还在等：这句话的主语就是那个时刻，缺了它就是一句没有主语的话。
        "pending" => Say::of("tools.frHint_pending").p("when", since),
        // 目录没有门槛，其余档位不该出现；真出现了也不编一句假话。
        _ => Say::default(),
    }
}

/// 固定目标行的「为什么」。
///
/// 门槛只有**存在**时才是一个数：`threshold: None` 意味着这条配置根本没设门槛，
/// 这时候把 `now` 放进去（哪怕是 0）都会让界面说「门槛是 0 B」。
pub fn target_why(
    verdict: &str,
    days: u32,
    bytes: i64,
    runs: usize,
    attempts: usize,
    since: i64,
    used: i64,
    threshold: Option<i64>,
    eval_seen: usize,
) -> Say {
    let mut say = match verdict {
        "ok" => Say::of("tools.frHint_ok")
            .p("days", days as i64)
            .p("size", bytes.max(0))
            .p("avg", avg_of(bytes, runs)),
        "thin" => Say::of("tools.frHint_thin").p("avg", avg_of(bytes, runs)),
        "silent" => Say::of("tools.frHint_silent")
            .p("days", days as i64)
            .p("attempts", attempts as i64),
        "unused" => Say::of("tools.frHint_unused").p("days", days as i64),
        "notify_only" => Say::of("tools.frHint_notify_only"),
        "gated" => Say::of("tools.frHint_gated")
            .p("days", days as i64)
            .p("attempts", attempts as i64)
            .p("used", used.max(0)),
        "unreachable" => Say::of("tools.frHint_unreachable").p("used", used.max(0)),
        "watching" => Say::of("tools.frHint_watching")
            .p("days", days as i64)
            .p("used", used.max(0)),
        "blind" => Say::of("tools.frHint_blind")
            .p("days", days as i64)
            .p("seen", eval_seen as i64),
        "pending" => Say::of("tools.frHint_pending").p("when", since),
        _ => Say::default(),
    };
    if let Some(threshold) = threshold {
        say = say.p("now", threshold);
    }
    say
}

#[cfg(test)]
mod tests {
    use super::*;

    const ZH: &str = include_str!("../../../src/i18n/locales/zh-CN.ts");
    const EN: &str = include_str!("../../../src/i18n/locales/en-US.ts");

    /// 文案正文：从 `leaf:` 往后找第一对引号里的内容。折行写法（键一行、串一行）、
    /// 单行写法都能取到。
    fn template_of(src: &str, leaf: &str) -> Option<String> {
        let at = src.find(&format!("{leaf}:"))?;
        let rest = &src[at..];
        let open = rest.find('"')? + 1;
        let close = rest[open..].find('"')? + open;
        Some(rest[open..close].to_string())
    }

    /// 模板里的洞名。洞只有一种写法：单花括号。
    fn holes_of(tpl: &str) -> Vec<String> {
        let mut out = Vec::new();
        let bytes = tpl.as_bytes();
        let mut i = 0;
        while i < bytes.len() {
            if bytes[i] == b'{' {
                if let Some(end) = tpl[i + 1..].find('}') {
                    let name = &tpl[i + 1..i + 1 + end];
                    let ok = !name.is_empty()
                        && name
                            .chars()
                            .all(|c| c.is_ascii_alphanumeric() || c == '_');
                    if ok {
                        out.push(name.to_string());
                    }
                    i += end + 2;
                    continue;
                }
            }
            i += 1;
        }
        out
    }

    /// 目录五档 + 目标十档：每一档都得有一句话，且两侧语言文件里都在。
    #[test]
    fn every_verdict_has_one_sentence() {
        for verdict in ["ok", "thin", "silent", "unused", "pending"] {
            let say = folder_why(verdict, 30, 900, 3, 4, 1_700_000_000);
            assert_eq!(say.key, format!("tools.frHint_{verdict}"));
            assert!(template_of(ZH, &format!("frHint_{verdict}")).is_some(), "zh 缺 {verdict}");
            assert!(template_of(EN, &format!("frHint_{verdict}")).is_some(), "en 缺 {verdict}");
        }
        for verdict in [
            "ok",
            "thin",
            "silent",
            "unused",
            "notify_only",
            "gated",
            "unreachable",
            "watching",
            "blind",
            "pending",
        ] {
            let say = target_why(verdict, 30, 900, 3, 4, 1_700_000_000, 800, Some(500), 2);
            assert_eq!(say.key, format!("tools.frHint_{verdict}"));
            assert!(template_of(ZH, &format!("frHint_{verdict}")).is_some(), "zh 缺 {verdict}");
            assert!(template_of(EN, &format!("frHint_{verdict}")).is_some(), "en 缺 {verdict}");
        }
        // 目录没有门槛，别的档位不给话，也不编一句假的。
        assert!(folder_why("gated", 30, 900, 3, 4, 1).key.is_empty());
        assert!(folder_why("blind", 30, 900, 3, 4, 1).key.is_empty());
    }

    /// **没配门槛就不许出现「门槛」这个数。**
    ///
    /// 展开面板曾写 `formatBytes(row.threshold ?? 0)`，把「没门槛」说成「门槛 0 B」，
    /// 而界面上另一处（行首 title）说的是「—」。同一件事两处两个结论，这里钉住。
    #[test]
    fn no_threshold_means_no_number() {
        let none = target_why("watching", 30, 0, 0, 0, 0, 800, None, 0);
        assert!(!none.params.contains_key("now"), "没门槛却给了 now");
        assert_eq!(none.params["used"], 800);

        let some = target_why("watching", 30, 0, 0, 0, 0, 800, Some(500), 0);
        assert_eq!(some.params["now"], 500);

        // 门槛真的是 0 的时候，0 就是一个数，不能和「没配」混为一谈。
        let zero = target_why("watching", 30, 0, 0, 0, 0, 800, Some(0), 0);
        assert_eq!(zero.params["now"], 0);
    }

    /// 模板里要的每个数，后端都给了——**这样界面上就不会出现「—」**。
    ///
    /// 反过来说：`gated` / `unreachable` / `watching` 在没有门槛时会缺 `now`，
    /// 那是真缺，界面显示「—」是对的，不是漏参。
    #[test]
    fn every_hole_has_a_value() {
        let mut bad = 0;
        for verdict in ["ok", "thin", "silent", "unused", "pending"] {
            let say = folder_why(verdict, 30, 900, 3, 4, 1_700_000_000);
            let leaf = leaf_of(&say);
            let tpl = template_of(ZH, &leaf).unwrap();
            for hole in holes_of(&tpl) {
                if !say.params.contains_key(&hole) {
                    bad += 1;
                    println!("缺参：folder/{verdict} 要 {hole}");
                }
            }
        }
        for verdict in [
            "ok",
            "thin",
            "silent",
            "unused",
            "notify_only",
            "gated",
            "unreachable",
            "watching",
            "blind",
            "pending",
        ] {
            let say = target_why(verdict, 30, 900, 3, 4, 1_700_000_000, 800, Some(500), 2);
            let leaf = leaf_of(&say);
            for src in [ZH, EN] {
                let tpl = template_of(src, &leaf).unwrap();
                for hole in holes_of(&tpl) {
                    if !say.params.contains_key(&hole) {
                        bad += 1;
                        println!("缺参：target/{verdict} 要 {hole}");
                    }
                }
            }
        }
        assert_eq!(bad, 0, "有档位漏了参数，界面会显示「—」");
    }

    /// 句子里的数都是原始值，格式化交给界面：`size` / `avg` / `used` / `now` 是字节，
    /// `days` / `attempts` / `seen` 是次数与天数，`when` 是时刻。
    #[test]
    fn params_keep_their_raw_units() {
        let ok = folder_why("ok", 30, 900, 3, 3, 0);
        assert_eq!(ok.params["days"], 30);
        assert_eq!(ok.params["size"], 900);
        assert_eq!(ok.params["avg"], 300);

        let silent = folder_why("silent", 30, 0, 0, 7, 0);
        assert_eq!(silent.params["attempts"], 7);
        assert!(!silent.params.contains_key("size"));

        let pending = target_why("pending", 30, 0, 0, 1, 1_700_000_000, 0, None, 0);
        assert_eq!(pending.params["when"], 1_700_000_000);

        let blind = target_why("blind", 30, 0, 0, 0, 0, 0, None, 4);
        assert_eq!(blind.params["seen"], 4);
    }

    fn leaf_of(say: &Say) -> String {
        say.key.rsplit('.').next().unwrap_or("").to_string()
    }

    /// 真机探针：把两族十五档在这台机器上打成一张表，每句都拿到**真实发布的**
    /// 两侧语言文件里对着看——键在不在、洞有没有值、文案长什么样。
    ///
    /// 这是本轮那条事故的直接防线：句子在渲染层拼的时候，「模板要 `{when}`、
    /// 界面没传」这种错只能等用户看见花括号。现在模板与值在同一个探针里对齐。
    #[test]
    #[ignore]
    fn probe_real_why_from_shipped_locale() {
        let mut rows: Vec<(String, Say)> = Vec::new();
        for verdict in ["ok", "thin", "silent", "unused", "pending"] {
            rows.push((
                format!("folder/{verdict}"),
                folder_why(verdict, 30, 900, 3, 4, 1_700_000_000),
            ));
        }
        for verdict in [
            "ok",
            "thin",
            "silent",
            "unused",
            "notify_only",
            "gated",
            "unreachable",
            "watching",
            "blind",
            "pending",
        ] {
            rows.push((
                format!("target/{verdict}"),
                target_why(verdict, 30, 900, 3, 4, 1_700_000_000, 800, Some(500), 2),
            ));
        }
        // 没门槛的那三档：洞必须缺席，界面显示「—」而不是「0 B」。
        for verdict in ["gated", "unreachable", "watching"] {
            rows.push((
                format!("target/{verdict}+no_threshold"),
                target_why(verdict, 30, 900, 3, 4, 1_700_000_000, 800, None, 2),
            ));
        }

        println!("=== 一句为什么：{} 档 ===", rows.len());
        let mut missing_key = 0;
        let mut missing_value = 0;
        let mut double_brace = 0;
        for (label, say) in &rows {
            let leaf = leaf_of(say);
            let zh = template_of(ZH, &leaf);
            let en = template_of(EN, &leaf);
            if zh.is_none() || en.is_none() {
                missing_key += 1;
                println!("[{label}] {} 缺文案 zh={} en={}", say.key, zh.is_some(), en.is_some());
                continue;
            }
            let holes = holes_of(zh.as_deref().unwrap_or(""));
            let blank: Vec<&str> = holes
                .iter()
                .map(String::as_str)
                .filter(|h| !say.params.contains_key(*h))
                .collect();
            if zh.as_deref().unwrap_or("").contains("{{") || en.as_deref().unwrap_or("").contains("{{") {
                double_brace += 1;
            }
            let expected_blank = label.ends_with("+no_threshold");
            // 没门槛的那三档**应该**缺 `now`（界面显示「—」）；其余档位一个洞都不许空。
            let wrong = if expected_blank {
                blank.is_empty()
            } else {
                !blank.is_empty()
            };
            if wrong {
                missing_value += 1;
            }
            println!("[{label}] {} params={:?}", say.key, say.params);
            println!("   洞 {:?}  空 {:?}   zh {}", holes, blank, zh.as_deref().unwrap_or(""));
            println!("                                  en {}", en.as_deref().unwrap_or(""));
        }
        println!(
            "=== 缺文案 {missing_key} 处；该有值却没有 {missing_value} 处；双花括号 {double_brace} 处 ==="
        );
        assert_eq!(missing_key, 0, "有档位在一侧没有文案");
        assert_eq!(missing_value, 0, "模板要的洞后端没给值——界面会出现「—」");
        assert_eq!(double_brace, 0, "语言文件里还有双花括号，插值不会生效");
    }
}
