//! 一条流水「叫什么」：来源与状态这两个词。
//!
//! 词表原先是三份：台账页认四种来源、仪表盘只认两种（`rule` 与 `topup` 落到
//! 「手动」那一支，于是规则夜里自己清掉 3 GB，仪表盘说是「手动 · 3 GB」）、
//! CSV 又自带一张中文表。同一件事三种叫法，改一处永远改不全。
//!
//! 这里只做两件事：把来源与状态收成闭集，且**认不出的来源不许冒充手动**。
//! 界面拿 [`Source::key`] / [`State::key`] 去查自己的词表（`tools.clSource_*`），
//! CSV 拿 [`Source::zh`] —— 中文只留这一份。

use serde::Serialize;

/// 一条流水从哪来。闭集：写进日志的只有这四个值。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    /// 计划到点自己跑的。
    Plan,
    /// 计划那一轮被权限挡住，提权后补跑的续。
    Topup,
    /// 规则命中阈值自己动手的。
    Rule,
    /// 用户在工具页/体检行点的。
    Manual,
    /// 计划到点前排进复核窗口、又在窗口内被撤销的那一批（一个文件都没删）。
    Cancelled,
    /// 磁盘水位守卫在盘见底时替用户跑的那一遍计划。
    ///
    /// 与 `Plan` 分开记：同一条计划，一个是「到点自己跑」，一个是「盘满了才跑」。
    /// 合成一档的话，用户看见夜里多跑一轮会以为时间设错了。
    Guard,
    /// 认不出来。老记录、手工改过的文件、将来新增还没接上词表的来源都落这里。
    ///
    /// 关键在于它**不是** `Manual`：来源不明说「来源不明」，不能替用户断言「你手动清的」。
    Unknown,
}

impl Source {
    pub fn of(raw: &str) -> Source {
        match raw {
            "plan" => Source::Plan,
            "topup" => Source::Topup,
            "rule" => Source::Rule,
            "manual" => Source::Manual,
            "cancelled" => Source::Cancelled,
            "guard" => Source::Guard,
            _ => Source::Unknown,
        }
    }

    /// 界面词表的后缀：`tools.clSource_{key}`。
    pub fn key(self) -> &'static str {
        match self {
            Source::Plan => "plan",
            Source::Topup => "topup",
            Source::Rule => "rule",
            Source::Manual => "manual",
            Source::Cancelled => "cancelled",
            Source::Guard => "guard",
            Source::Unknown => "unknown",
        }
    }

    /// CSV 是拿去 Excel 里看的，不走 i18n，所以这里留一份中文——全项目只有这一份。
    pub fn zh(self) -> &'static str {
        match self {
            Source::Plan => "计划",
            Source::Topup => "计划补清",
            Source::Rule => "规则",
            Source::Manual => "手动",
            Source::Cancelled => "已撤销",
            Source::Guard => "水位守卫",
            Source::Unknown => "来源不明",
        }
    }
}

/// 这一条的结果。四个值互斥，优先级固定：跳过 > 试运行 > 成功 > 失败。
///
/// 这三个布尔是落盘字段（老记录也在），「哪两个同时为真时算什么」属于口径，
/// 不能每个界面各拍一次：台账页写的是四级判断，仪表盘写的是
/// `!ok && !dry_run && !skipped` —— 结论碰巧一样，但没人保证下次改还一样。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    Done,
    Dry,
    Skipped,
    Failed,
    /// 这一轮已经开始、还没收尾。
    Running,
    /// 这一轮开始过，但没等到收尾（进程被结束、机器断电）。
    Interrupted,
}

impl State {
    pub fn of(ok: bool, skipped: bool, dry_run: bool) -> State {
        if skipped {
            State::Skipped
        } else if dry_run {
            State::Dry
        } else if ok {
            State::Done
        } else {
            State::Failed
        }
    }

    /// 一条流水的状态：先看持久化的 `run_state`（整轮占位行带来的），
    /// 没有才由 ok / skipped / dry_run 推。优先级只在这里定一次。
    pub fn of_run(run_state: &str, ok: bool, skipped: bool, dry_run: bool) -> State {
        match run_state {
            "running" => State::Running,
            "interrupted" => State::Interrupted,
            _ => State::of(ok, skipped, dry_run),
        }
    }

    /// 界面词表的后缀：`tools.clState{首字母大写}`——沿用早先就有的键名。
    pub fn key(self) -> &'static str {
        match self {
            State::Done => "done",
            State::Dry => "dry",
            State::Skipped => "skipped",
            State::Failed => "failed",
            State::Running => "running",
            State::Interrupted => "interrupted",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_source_gets_its_own_word() {
        // 每加一档来源，词表都要跟上：`cancelled` 曾经一直由计划页写进流水
        // （`record_run(app, "cancelled", …)`）却没有词，台账上显示成「来源不明」；
        // `guard` 是这一档——水位守卫替用户跑的那一遍，不能并进「计划」。
        const RAW: [&str; 6] = ["plan", "topup", "rule", "manual", "cancelled", "guard"];
        let keys: Vec<&str> = RAW.iter().map(|raw| Source::of(raw).key()).collect();
        assert_eq!(keys, vec!["plan", "topup", "rule", "manual", "cancelled", "guard"]);
        // 中文同样六档，不许两档撞成一个词。
        let mut zh: Vec<&str> = RAW.iter().map(|raw| Source::of(raw).zh()).collect();
        let n = zh.len();
        zh.sort_unstable();
        zh.dedup();
        assert_eq!(zh.len(), n, "六个来源必须有六个不同的中文词");
    }

    /// 这条是本次要修的那个洞：`rule` 曾经在仪表盘上显示成「手动」。
    #[test]
    fn unknown_never_masquerades_as_manual() {
        for raw in ["", "manual ", "Manual", "PLAN", "scheduled", "0"] {
            assert_eq!(Source::of(raw), Source::Unknown, "{raw:?} 不该被认成任何已知来源");
        }
        assert_ne!(Source::of("rule"), Source::Manual);
        assert_ne!(Source::of("topup"), Source::Manual);
        assert_eq!(Source::of("unknown").zh(), "来源不明");
    }

    #[test]
    fn skip_outranks_dry_and_dry_outranks_done() {
        assert_eq!(State::of(true, true, true), State::Skipped);
        assert_eq!(State::of(false, true, false), State::Skipped);
        assert_eq!(State::of(true, false, true), State::Dry);
        assert_eq!(State::of(false, false, true), State::Dry);
        assert_eq!(State::of(true, false, false), State::Done);
        assert_eq!(State::of(false, false, false), State::Failed);
    }

    #[test]
    fn a_run_marker_outranks_its_own_placeholder_flags() {
        // 占位行落盘时 ok=false，若只看 ok 会被念成「失败」——明明是「还没跑完」。
        assert_eq!(State::of_run("running", false, false, false), State::Running);
        assert_eq!(
            State::of_run("interrupted", false, false, false),
            State::Interrupted
        );
        // 没有占位标记的普通流水照旧由三个结果位推。
        assert_eq!(State::of_run("", true, false, false), State::Done);
    }

    #[test]
    fn every_state_has_its_own_word() {
        let mut keys: Vec<&str> = [true, false]
            .iter()
            .flat_map(|ok| {
                [true, false].iter().flat_map(move |skipped| {
                    [true, false].iter().map(move |dry| State::of(*ok, *skipped, *dry).key())
                })
            })
            .collect();
        keys.sort_unstable();
        keys.dedup();
        assert_eq!(keys, vec!["done", "dry", "failed", "skipped"]);
    }
}
