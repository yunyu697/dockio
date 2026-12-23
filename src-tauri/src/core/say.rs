//! 「那一行到底怎么着了」的那句话：由后端给键和参数，界面只翻译。
//!
//! 此前句子是界面拼的：规则页一个 `switch (fires_as)`、再一个 `switch (outcome)`，
//! 计划页又一个 `switch (outcome)`。**「这一档该说哪句话」本身是判据**，写在渲染层
//! 就有三个后果：换档位得改三处；同一档在三页措辞不一；界面上拼参数（`{{when}}` +
//! `{{age}}`）时，缺一个值就露出「{{age}}」或「— 天」。
//!
//! 现在后端只给 `Say { key, params }`，界面 `t(key, params)`。
//! 参数一律给原始数：`at` 是时刻、`size`/`now`/`threshold` 是字节、`wait` 是秒，
//! 格式（日期、字节、多久）由界面按语言习惯渲染——语言相关的部分留在语言层。

use std::collections::BTreeMap;

/// 一句话：键 + 参数（全是原始数，格式化交给界面）。
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize, PartialEq)]
pub struct Say {
    pub key: String,
    #[serde(default)]
    pub params: BTreeMap<String, i64>,
}

impl Say {
    pub(crate) fn of(key: &str) -> Self {
        Self {
            key: key.to_string(),
            params: BTreeMap::new(),
        }
    }

    pub(crate) fn p(mut self, name: &str, value: i64) -> Self {
        self.params.insert(name.to_string(), value);
        self
    }
}

/// 规则行的处置回执：一句话说清「处置之后后台看没看它、动没动手」。
///
/// `eval_at` 是最近一次后台评估的时刻、`metric`/`threshold` 是那次评估的读数；
/// 够不着门槛那一档要说清「现在多少、门槛多少」，否则用户只能自己去猜差多少。
pub fn rule_watch(
    outcome: &str,
    since: i64,
    at: i64,
    freed_bytes: i64,
    eval_at: i64,
    metric: i64,
    threshold: i64,
) -> Option<Say> {
    Some(match outcome {
        "fired_ok" => Say::of("rules.watchOk").p("at", at).p("size", freed_bytes),
        "fired_fail" => Say::of("rules.watchFail").p("at", at),
        "blind" => Say::of("rules.watchBlind").p("at", eval_at),
        "waiting" => Say::of("rules.watchWaiting")
            .p("at", eval_at)
            .p("now", metric)
            .p("threshold", threshold),
        "expired" => Say::of("rules.watchExpired").p("at", since),
        "pending" => Say::of("rules.watchPending").p("at", since),
        _ => return None,
    })
}

/// 计划行的处置回执。计划没有「评估」这一环，等待一律从处置时刻算。
pub fn plan_watch(outcome: &str, since: i64, at: i64, freed_bytes: i64) -> Option<Say> {
    Some(match outcome {
        "fired_ok" => Say::of("tools.cpWatchOk")
            .p("at", at)
            .p("size", freed_bytes),
        "fired_fail" => Say::of("tools.cpWatchFail").p("at", at),
        "fired_broken" => Say::of("tools.cpWatchBroken").p("at", at),
        "expired" => Say::of("tools.cpWatchExpired").p("at", since),
        "waiting" => Say::of("tools.cpWatchWaiting").p("at", since),
        _ => return None,
    })
}

/// 体检行（目录 / 固定目标）的处置回执：处置过之后，后台看没看见它动过手。
///
/// 与上面两条同一个入口：**哪一档说哪句话**是判据，不该由界面各拼一套模板。
/// `age` 是「处置到现在过了几天」，由后端拿真实时刻算，界面不自己减。
pub fn checkup_receipt(
    outcome: &str,
    since: i64,
    first_after: i64,
    first_bytes: i64,
    now: i64,
) -> Option<Say> {
    if outcome.is_empty() {
        return None;
    }
    let key = format!("tools.frReceipt_{outcome}");
    // 「已等几天」按日历上跨了几天算：处置当天就是 1 天，不显示「已等 0 天」。
    let age = if since > 0 {
        (((now - since).max(0) + 86_399) / 86_400).max(1)
    } else {
        0
    };
    Some(
        Say::of(&key)
            .p("when", since)
            .p("at", first_after)
            .p("age", age)
            .p("size", first_bytes),
    )
}

/// 规则行「到点到底会不会动」的结论句。
///
/// `live` 一档分两种说法：目录规则用的是年龄线，说「按年龄线会动」比说「越线」准确，
/// 所以 `is_folder` 也由后端给——界面不该再回头去看规则配置。
pub fn rule_fires(
    fires_as: &str,
    why: &str,
    metric: i64,
    threshold: i64,
    cooling_secs: i64,
    is_folder: bool,
) -> Say {
    match fires_as {
        "off" => Say::of("rules.firesOff"),
        "blind" => Say::of(&format!(
            "rules.firesBlind.{}",
            if why.is_empty() { "unreadable" } else { why }
        )),
        "under" => Say::of("rules.firesUnder")
            .p("now", metric)
            .p("threshold", threshold),
        "cooling" => Say::of("rules.firesCooling").p("wait", cooling_secs),
        "waiting" => Say::of("rules.firesWaiting"),
        "notify" => Say::of("rules.firesNotify"),
        _ if is_folder => Say::of("rules.firesLiveFolder"),
        _ => Say::of("rules.firesLive"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ZH: &str = include_str!("../../../src/i18n/locales/zh-CN.ts");
    const EN: &str = include_str!("../../../src/i18n/locales/en-US.ts");

    /// 两侧都得有这条文案。句子改由后端给之后，`check_i18n_refs` 只扫界面里的
    /// 字面量 `t("…")`，扫不到后端拼出来的键——缺一边会静默漏翻，只能在这里拦。
    fn assert_both_sides(key: &str) {
        let leaf = key.rsplit('.').next().unwrap_or(key);
        // 先认全键（如 `rules.watchOk`），再认叶子名（`firesBlind.no_path` 是嵌套两级）。
        let full = key.replace("rules.", "").replace("tools.", "");
        let hit = |src: &str| src.contains(&format!("{full}:")) || src.contains(&format!("{leaf}:"));
        assert!(hit(ZH), "zh-CN 缺 {key}");
        assert!(hit(EN), "en-US 缺 {key}");
    }

    /// 回执六档、计划四档、到点七档，每一档的键两侧都要在。
    #[test]
    fn every_sentence_exists_on_both_sides() {
        for outcome in [
            "fired_ok",
            "fired_fail",
            "blind",
            "waiting",
            "expired",
            "pending",
            "",
        ] {
            if let Some(say) = rule_watch(outcome, 1, 2, 3, 4, 5, 6) {
                assert_both_sides(&say.key);
            }
            if let Some(say) = plan_watch(outcome, 1, 2, 3) {
                assert_both_sides(&say.key);
            }
        }
        for outcome in ["waiting", "fired_ok", "fired_fail", "expired", "blind", "pending"] {
            let say = checkup_receipt(outcome, 1, 2, 3, 4).unwrap();
            assert_both_sides(&say.key);
        }
        assert!(checkup_receipt("", 1, 2, 3, 4).is_none());
        // 处置当天就是 1 天，不是 0 天：界面曾经在渲染层补这个进位，现在归后端。
        assert_eq!(checkup_receipt("waiting", 1_000, 0, 0, 1_060).unwrap().params["age"], 1);
        assert_eq!(
            checkup_receipt("waiting", 1_000, 0, 0, 1_000 + 3 * 86_400).unwrap().params["age"],
            3
        );

        for (fires_as, why, folder) in [
            ("off", "", false),
            ("under", "", false),
            ("cooling", "", false),
            ("waiting", "", false),
            ("notify", "", false),
            ("live", "", false),
            ("live", "", true),
            ("blind", "no_path", false),
            ("blind", "guarded", false),
            ("blind", "missing", false),
            ("blind", "unreadable", false),
        ] {
            assert_both_sides(&rule_fires(fires_as, why, 1, 2, 3, folder).key);
        }
    }

    /// 没有回执就一句话都不给：界面不该凭空冒出「处置过」。
    #[test]
    fn no_receipt_no_sentence() {
        assert!(rule_watch("", 1, 2, 3, 4, 5, 6).is_none());
        assert!(plan_watch("", 1, 2, 3).is_none());
        assert!(rule_watch("brand_new", 1, 2, 3, 4, 5, 6).is_none());
    }

    /// 真机探针：把每一档的键拿到**真实发布的**两侧语言文件里查一遍，并把原文打出来。
    ///
    /// 单测只断言「键在」，看不到文案长什么样；探针打印译文，改坏一句话肉眼立刻能发现。
    #[test]
    #[ignore]
    fn probe_real_say_from_shipped_locale() {
        fn line_of(src: &str, key: &str) -> String {
            let leaf = key.rsplit('.').next().unwrap_or(key);
            src.lines()
                .find(|l| {
                    let t = l.trim();
                    t.starts_with(&format!("{leaf}:"))
                        || t.contains(&format!("{}:", key.replace("rules.", "").replace("tools.", "")))
                })
                .map(|l| l.trim().to_string())
                .unwrap_or_else(|| format!("<缺 {key}>"))
        }

        let mut rows: Vec<(String, Say)> = Vec::new();
        for outcome in ["fired_ok", "fired_fail", "waiting", "expired", "blind", "pending"] {
            if let Some(s) = checkup_receipt(outcome, 1_700_000_000, 1_700_003_600, 12_345, 1_700_259_200) {
                rows.push((format!("checkup/{outcome}"), s));
            }
            if let Some(s) = rule_watch(outcome, 1_700_000_000, 1_700_003_600, 12_345, 1_700_259_200, 111, 222) {
                rows.push((format!("rule/{outcome}"), s));
            }
            if let Some(s) = plan_watch(outcome, 1_700_000_000, 1_700_003_600, 12_345) {
                rows.push((format!("plan/{outcome}"), s));
            }
        }
        for (fires_as, why, folder) in [
            ("off", "", false),
            ("blind", "no_path", false),
            ("blind", "guarded", false),
            ("blind", "missing", false),
            ("blind", "unreadable", false),
            ("under", "", false),
            ("cooling", "", false),
            ("waiting", "", false),
            ("notify", "", false),
            ("live", "", false),
            ("live", "", true),
        ] {
            rows.push((
                format!("fires/{fires_as}+{why}+folder={folder}"),
                rule_fires(fires_as, why, 111, 222, 900, folder),
            ));
        }

        println!("=== 一句话一处定稿：{} 档，键全部取自真实语言文件 ===", rows.len());
        let mut missing = 0;
        for (label, say) in &rows {
            let zh = line_of(ZH, &say.key);
            let en = line_of(EN, &say.key);
            if zh.starts_with("<缺") || en.starts_with("<缺") {
                missing += 1;
            }
            println!("[{label}] {} params={:?}", say.key, say.params);
            println!("   zh {zh}");
            println!("   en {en}");
        }
        println!("=== 缺文案：{missing} 处 ===");
        assert_eq!(missing, 0, "有档位在某一侧没有文案");
    }

    /// 参数名决定界面怎么格式化：日期 / 字节 / 多久，三者不能混。
    #[test]
    fn params_keep_their_raw_units() {
        let ok = rule_watch("fired_ok", 10, 20, 30, 40, 50, 60).unwrap();
        assert_eq!(ok.key, "rules.watchOk");
        assert_eq!(ok.params["at"], 20);
        assert_eq!(ok.params["size"], 30);

        let thin = rule_watch("waiting", 10, 20, 30, 40, 50, 60).unwrap();
        assert_eq!(thin.params["at"], 40);
        assert_eq!(thin.params["now"], 50);
        assert_eq!(thin.params["threshold"], 60);

        let cool = rule_fires("cooling", "", -1, 0, 900, false);
        assert_eq!(cool.params["wait"], 900);

        // 量不到的原因是键的一部分，不是参数。
        let blind = rule_fires("blind", "guarded", -1, 0, 0, false);
        assert_eq!(blind.key, "rules.firesBlind.guarded");
        assert!(blind.params.is_empty());
    }
}
