//! 处置出口的唯一词汇表。
//!
//! 体检行、规则行、计划行说的是三种对象，可「下一步能点哪个」其实是一套动作：
//! 启用、改成自动、现在跑一次、按读数改门槛、改配置、看流水、关掉。此前三个
//! 行族各起各的名——同一个「按现在的读数把门槛改到够得着」，体检行叫 `suggest`、
//! 回执上叫 `lower_threshold`、规则行叫 `tune`。同一件事三个键，界面得三套派发，
//! 谁也不敢删任何一个，最后就是两页同一个结论给不同按钮。
//!
//! 这里只做两件事：定义一份词汇；给旧名一个归一出口，让存量数据与旧界面都还能认。

/// 一条停用的配置：先启用，别谈别的。
pub const ENABLE: &str = "enable";
/// 只提醒 → 改成自动执行。
pub const AUTO: &str = "auto";
/// 现在跑一次（不等周期）。也是「读不到」唯一能推进事的出口。
pub const RUN_NOW: &str = "run_now";
/// 按这台机器现在的读数，把门槛 / 年龄线改到够得着的地方。
pub const TUNE: &str = "tune";
/// 改配置本身：换范围、换目录、换时间。
pub const EDIT: &str = "edit";
/// 关掉这条配置。回执说「没生效」之后多半要走这一步重配。
pub const OFF: &str = "off";
/// 去看流水上这几轮到底怎么写的。
pub const GO_LOG: &str = "go_log";

/// 全部合法出口，按界面该排的顺序：先给能立刻推进事的，再给要改配置的，
/// 最后才是关掉。
pub fn all() -> [&'static str; 7] {
    [ENABLE, AUTO, RUN_NOW, TUNE, EDIT, GO_LOG, OFF]
}

/// 旧名归一。存量的守候记录、旧前端、写过的文档里都有 `suggest` /
/// `lower_threshold`，它们和 `tune` 是同一个动作。
pub fn normalize(name: &str) -> Option<&'static str> {
    Some(match name {
        ENABLE => ENABLE,
        AUTO => AUTO,
        RUN_NOW => RUN_NOW,
        TUNE | "suggest" | "lower_threshold" => TUNE,
        EDIT => EDIT,
        OFF => OFF,
        GO_LOG => GO_LOG,
        _ => return None,
    })
}

pub fn is_known(name: &str) -> bool {
    normalize(name).is_some()
}

/// 去重 + 按 `all()` 的顺序排。行族只管「给哪些」，顺序由这里定——
/// 否则三处各排一次，同一条回执在不同页面按钮顺序都不一样。
pub fn sort_unique(actions: &[&'static str]) -> Vec<&'static str> {
    debug_assert!(
        actions.iter().all(|name| is_known(name)),
        "行族给出了词汇表以外的出口：{actions:?}"
    );
    all()
        .into_iter()
        .filter(|name| actions.iter().any(|a| a == name))
        .collect()
}

/// 把一批字符串形状的动作收成规范名：旧名归一、去重、按 `all()` 排序。
///
/// 归口表要把各族存下来的出口摆进同一列，不能指望每个族都已经用新名。
pub fn canonical(actions: &[String]) -> Vec<String> {
    let names: Vec<&'static str> = actions.iter().filter_map(|a| normalize(a)).collect();
    sort_unique(&names).into_iter().map(str::to_string).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 同一件事曾经三个名字：这个映射是给存量数据用的，不能少任何一个。
    #[test]
    fn legacy_names_normalize_to_one_action() {
        assert_eq!(normalize("suggest"), Some(TUNE));
        assert_eq!(normalize("lower_threshold"), Some(TUNE));
        assert_eq!(normalize("tune"), Some(TUNE));
        assert_eq!(normalize("run_now"), Some(RUN_NOW));
        // 不认识的不能悄悄放过：那会变成界面上一个没有行为的按钮。
        assert_eq!(normalize("retry"), None);
        assert!(!is_known(""));
    }

    /// 顺序与去重由这一处定：两个行族各给各的，出来必须一样。
    #[test]
    fn sort_unique_fixes_the_order_and_drops_repeats() {
        assert_eq!(sort_unique(&[OFF, TUNE, OFF]), vec![TUNE, OFF]);
        assert_eq!(
            sort_unique(&[GO_LOG, EDIT, TUNE, RUN_NOW]),
            vec![RUN_NOW, TUNE, EDIT, GO_LOG]
        );
        assert!(sort_unique(&[]).is_empty());
    }

    /// 收口一批存下来的动作：旧名归一、重复去掉、顺序按词汇表。
    #[test]
    fn canonical_folds_legacy_names_into_one_list() {
        let stored = vec![
            "lower_threshold".to_string(),
            "suggest".to_string(),
            "off".to_string(),
            "retry".to_string(),
        ];
        assert_eq!(
            canonical(&stored),
            vec!["tune".to_string(), "off".to_string()]
        );
        assert!(canonical(&[]).is_empty());
    }

    /// 词汇表两两不重：否则 `sort_unique` 的 filter 会同时命中两次。
    #[test]
    fn every_action_is_distinct_and_known() {
        let names = all();
        for (i, a) in names.iter().enumerate() {
            assert!(is_known(a));
            assert_eq!(names[i + 1..].iter().filter(|b| *b == a).count(), 0);
        }
    }
}
