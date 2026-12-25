// Cleanup plans: run a fixed set of cleanup actions at a wall-clock time on
// chosen weekdays, with a dry run that only measures.
//
// The rule engine already fires on thresholds ("bin over 5 GB"). This is the
// other axis: time ("every Monday 03:30, clean temp + thumbnails"). Both write
// their results the same way so the UI can show what actually happened.
//
// Deletes are irreversible (the product's rule). A plan therefore starts with
// a dry run available at any moment, and every run keeps its per-action
// outcome, including the errors.

use serde::{Deserialize, Serialize};
use tauri::AppHandle;
use tauri::Manager;
use tauri_plugin_store::StoreExt;

use crate::core::entry_word::Source;
use crate::modules::cleanup_log::{self, LogEntry};

const STORE_PATH: &str = "cleanup-plans.json";
const STORE_KEY: &str = "plans";
const HISTORY_CAP: usize = 120;

/// Which actions a plan runs. Every one is an existing module; the plan only
/// decides when they run.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
pub struct CleanupActions {
    #[serde(default)]
    pub temp_files: bool,
    #[serde(default)]
    pub recycle_bin: bool,
    #[serde(default)]
    pub thumbnail_cache: bool,
    /// 压缩 WSL2 发行版的 ext4.vhdx。存在运行中的发行版时整条跳过——压缩要先
    /// `wsl --shutdown`，半夜把跑着容器的发行版踢下来不算「清理」。
    #[serde(default)]
    pub wsl_compact: bool,
    /// 系统占用里「安全」档的那几项（错误报告、传递优化缓存）。
    ///
    /// 只到安全档为止：谨慎档（CBS 日志、Windows.old、预读取、转储）不进自动清理——
    /// 半夜替用户删掉回滚能力、让下次开机变慢，不叫清理。那些必须他亲手点。
    #[serde(default)]
    pub system_junk: bool,
}

impl CleanupActions {
    pub fn any(&self) -> bool {
        self.temp_files
            || self.recycle_bin
            || self.thumbnail_cache
            || self.wsl_compact
            || self.system_junk
    }

    /// 能被「回收量门槛」判定的动作。WSL 压缩的可回收量只有压缩后才知道，
    /// 停着的发行版也不唤醒去估，所以它不参加门槛：门槛不该把它挡掉。
    pub fn measurable(&self) -> bool {
        self.temp_files || self.recycle_bin || self.thumbnail_cache || self.system_junk
    }
}

/// 一个被点名的目录：按年龄清空它里面的文件。
///
/// 这是计划里唯一「目标由用户指定」的动作，也是唯一可能一次动掉成千上万个
/// 文件的地方，所以三个默认值全部往「不动」那一侧倒：年龄默认 30 天、
/// 计划整体默认试运行、系统目录与盘符根在写入和执行两处都拒。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlanTarget {
    pub path: String,
    /// 只清这么多天没动过的文件；0 视为「不限年龄」，但会被夹到 1 天以上。
    #[serde(default = "month")]
    pub older_days: u32,
}

fn month() -> u32 {
    30
}

impl PlanTarget {
    fn days(&self) -> u32 {
        self.older_days.max(1)
    }
}

/// 一次目录清理能走多远。用户点的是一个可能几十万文件的目录，计划在半夜跑，
/// 卡死不如留一句「这一轮只走了一部分，下一轮接着来」。
const TARGET_MAX_FILES: u64 = 200_000;

/// One action's result inside a run.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ActionOutcome {
    /// temp_files | recycle_bin | thumbnail_cache | wsl_compact
    pub key: String,
    pub bytes: i64,
    pub ok: bool,
    /// Human-readable detail: what was removed, or why it failed.
    pub note: String,
    /// 这一条被有意没做（低于门槛、或有发行版在跑），不是失败。
    #[serde(default)]
    pub skipped: bool,
    /// 这一条真清掉的谨慎档。只有「手动确认过的宽范围」才会非空——到点自动跑
    /// 永远只清安全档。空着表示这条动作没碰谨慎档。
    #[serde(default)]
    pub careful: Option<crate::modules::cleanup_log::CarefulClear>,
}

/// 这一轮没清到、但换个条件就能清的项。
///
/// 清理最怕的不是「没清干净」，是「没清干净还没人知道」：未提权时整项跳过的、
/// 无人值守按下来不动的，以前只写在一句 note 里，看一眼就过去了，用户没法
/// 判断该不该补一刀。分成两类记下来——提权能解决的和必须有人看着的，出口不同。
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct JunkLeftover {
    /// 未提权而整项跳过：以管理员身份再跑一次就能清。
    #[serde(default)]
    pub skipped_admin: Vec<String>,
    /// 无人值守按下来没动：谨慎档，得有人看着、点名确认才清。
    #[serde(default)]
    pub withheld: Vec<String>,
}

impl JunkLeftover {
    pub fn is_empty(&self) -> bool {
        self.skipped_admin.is_empty() && self.withheld.is_empty()
    }

    pub fn total(&self) -> usize {
        self.skipped_admin.len() + self.withheld.len()
    }
}

/// 一项「这一轮没清到」的，现场是什么病根、谁占着。
///
/// 计划行原来只说「还差 3 项」，用户点进去还是得自己猜是占用、权限，还是谨慎档。
/// 出口本来就有（提权、现在清），难的是**知道这一项到底卡在哪**——猜错方向比没
/// 出口更费时间。
#[derive(Debug, Clone, Default, Serialize)]
pub struct BlockedItem {
    pub key: String,
    /// `admin`（差一次提权）或 `held`（谨慎档，得有人看着）。
    pub side: String,
    /// `locked` / `denied` / `missing` / `other` / `held` / `unknown`。
    pub cause: String,
    /// 病根原话：那一轮这一项自己写下的 note，界面只放进 title，不解析。
    pub note: String,
    /// 现在占着它的进程名（最多 3 个，能结束的排前面）。
    pub holders: Vec<String>,
    /// 盘上有没有一个可查、可重做的落点（回收站、缩略图缓存这类不是一个文件）。
    pub has_path: bool,
    /// 之后有没有真被清掉（Unix 秒，0 = 还卡着）。
    ///
    /// 运行痕迹记的是「那一轮欠什么」——事实，但会过期：用户按了
    /// 「结束占用并重试」、单条重试也成了之后，那一条不会自己消失。
    /// 不跟台账对一次账，界面就会把已经做完的事一遍遍再催。
    #[serde(default)]
    pub cleared_at: i64,
}

/// 这一项为什么没清掉。
///
/// 谨慎档是「我们有意没动」，不是失败，所以不问 note；其余按失败原话归类。原话
/// 都没有就只能说「不知道」——拿「被占用」硬猜一遍，正是上一版被自己否掉的那种话。
fn blocked_cause(side: &str, note: &str) -> &'static str {
    if side == "held" {
        return "held";
    }
    if note.trim().is_empty() {
        return "unknown";
    }
    crate::modules::cleanup_log::cause_of(note)
}

/// 这一轮之后，台账里这一项真清掉过吗？清掉过就给出那一刻。
///
/// 计划行记的是「那一轮欠什么」——事实，但会过期。用户按了「结束占用并重试」
/// 或单条重试成功之后，运行痕迹里那一条不会自己消失。不对账，界面就在催一件
/// 已经做完的事——而用户手上恰恰是「照你说的做了」。
fn cleared_after(entries: &[LogEntry], after: i64, key: &str) -> i64 {
    entries
        .iter()
        .filter(|e| {
            e.at > after
                && e.key == key
                && !crate::core::tally::is_run_marker(&e.run_state)
                && crate::core::tally::counts_as_reclaim(e.ok, e.skipped, e.dry_run)
        })
        .map(|e| e.at)
        .max()
        .unwrap_or(0)
}

/// 最近一轮真跑的轮次：试运行什么也没动、被门槛挡的一步没走，都不算。
///
/// 这里**不**筛「有没有欠项」：上一版从最近一轮欠项往回找，用户把那一轮
/// 欠的补清之后，若之后那一轮全清、历史里最新一条欠项又还在更早，
/// 界面就一直指着旧账说「还差 3 项」。清干净就该没有。
fn latest_real_run<'a>(runs: &'a [CleanupRun], plan_id: &str) -> Option<&'a CleanupRun> {
    runs.iter()
        .filter(|r| r.plan_id == plan_id && !r.dry_run && !r.gated)
        .max_by_key(|r| r.at)
}

/// 把一轮的欠项摊成逐项清单。`cleared` 给这一项「之后清掉过没有」的时刻。
fn blocked_of_run<F: Fn(&str) -> i64>(run: &CleanupRun, cleared: F) -> Vec<BlockedItem> {
    let mut out: Vec<BlockedItem> = Vec::new();
    for (side, keys) in [
        ("admin", &run.leftover.skipped_admin),
        ("held", &run.leftover.withheld),
    ] {
        for key in keys {
            let note = run
                .outcomes
                .iter()
                .find(|o| &o.key == key)
                .map(|o| o.note.clone())
                .unwrap_or_default();
            out.push(BlockedItem {
                key: key.clone(),
                side: side.to_string(),
                cause: blocked_cause(side, &note).to_string(),
                note,
                holders: Vec::new(),
                has_path: key_path(key).is_some(),
                cleared_at: cleared(key),
            });
        }
    }
    out
}

/// 「现在占着它的进程名」。只有病根是占用、且还没清掉时才问 Restart Manager。
///
/// 已经清掉的项去查占用者，只会查出一个空名单，再被读成「没人占着」——
/// 那时这个答案已经没有意义了。
fn holders_of_item(item: &BlockedItem) -> Vec<String> {
    if item.cause != "locked" || item.cleared_at > 0 {
        return Vec::new();
    }
    key_path(&item.key)
        .as_deref()
        .map(crate::modules::file_holders::holders_of)
        .unwrap_or_default()
        .into_iter()
        .take(3)
        .map(|h| h.name)
        .collect()
}

/// 一轮欠项在一份历史 + 一份台账上的结果：带「之后有没有补清」，不去问占用者。
fn blocked_items_in(
    history: &[CleanupRun],
    entries: &[LogEntry],
    plan_id: &str,
) -> Vec<BlockedItem> {
    let Some(run) = latest_real_run(history, plan_id).filter(|r| !r.leftover.is_empty()) else {
        return Vec::new();
    };
    blocked_of_run(run, |key| cleared_after(entries, run.at, key))
}

/// 最近一轮没清到的项，逐项说清楚：差什么、谁占着、后来补清了没有。
///
/// 「谁占着」只有病根是占用时才有意义：没权限的项问 Restart Manager 一样是空，
/// 那时空列表会被误读成「没人占着」，所以宁可不问。
pub fn blocked_items_of(app: &AppHandle, plan_id: &str) -> Vec<BlockedItem> {
    let history = load_file(app).history;
    let entries = cleanup_log::list(app, 365, None, None);
    let mut items = blocked_items_in(&history, &entries, plan_id);
    for item in items.iter_mut() {
        item.holders = holders_of_item(item);
    }
    items
}

/// 病根固定六档：界面按枚举逐档取键，后端少一档就少一行。
const CAUSES: [&str; 6] = ["locked", "denied", "missing", "other", "held", "unknown"];

/// 跨计划的一句话：现在一共还有多少项没清掉、各卡在哪、哪些已经补清过。
///
/// 单条计划的清单只能回答「这条计划卡在哪」；计划一多，用户还是要一条一条点开
/// 才知道「今天到底有多少东西没清」——而这恰恰是他要不要现在动手的唯一依据。
#[derive(Debug, Clone, Default, Serialize)]
pub struct BlockedSummary {
    /// 还有没清掉的项的计划数。
    pub plans: usize,
    /// 现在还卡着的项数（已补清的不算）。
    pub total: usize,
    /// 之前被挡、之后清掉的项数：不催，也不拿它们撑数。
    pub settled: usize,
    /// 逐档计数，固定按 `CAUSES` 顺序出，零也照出——探针才能逐档核对双语键。
    pub counts: Vec<BlockedCount>,
    /// 还卡着的项，按病根排序（能立即处理的在前）。
    pub rows: Vec<BlockedRow>,
}

#[derive(Debug, Clone, Serialize)]
pub struct BlockedCount {
    pub cause: String,
    pub n: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct BlockedRow {
    pub plan_id: String,
    pub plan_name: String,
    pub key: String,
    pub cause: String,
}

/// 所有计划「现在还没清掉」的项，一次给全。
pub fn blocked_summary(app: &AppHandle) -> BlockedSummary {
    let history = load_file(app).history;
    let entries = cleanup_log::list(app, 365, None, None);
    let mut out = BlockedSummary {
        counts: CAUSES
            .iter()
            .map(|cause| BlockedCount {
                cause: cause.to_string(),
                n: 0,
            })
            .collect(),
        ..Default::default()
    };
    let mut plan_ids: Vec<String> = Vec::new();
    for plan in list(app) {
        for item in blocked_items_in(&history, &entries, &plan.id) {
            if item.cleared_at > 0 {
                out.settled += 1;
                continue;
            }
            out.total += 1;
            if let Some(slot) = out.counts.iter_mut().find(|c| c.cause == item.cause) {
                slot.n += 1;
            }
            if !plan_ids.iter().any(|id| id == &plan.id) {
                plan_ids.push(plan.id.clone());
            }
            out.rows.push(BlockedRow {
                plan_id: plan.id.clone(),
                plan_name: plan.name.clone(),
                key: item.key,
                cause: item.cause,
            });
        }
    }
    out.plans = plan_ids.len();
    let weight = |cause: &str| CAUSES.iter().position(|c| *c == cause).unwrap_or(CAUSES.len());
    out.rows.sort_by_key(|row| weight(&row.cause));
    out
}

/// 能一处批量处置的档位：「结束占用」和「没权限」。
///
/// 没权限这一档原来被否掉，理由是「提权一次只能带一项」——那只是当时的实现限制，
/// 不是 UAC 的限制：一次提权可以把所有项都带进去（`--retry-key=` 可以重复），
/// 用户只按一次「是」。谨慎档要有人看着逐条点名、缺件是目标本身没了、
/// `other`/`unknown` 连病根都没归出来，这三档仍然没有可执行动作。
const BATCH_CAUSES: [&str; 2] = ["locked", "denied"];

/// 一次最多处置几项：结束占用要挨个等进程真退出，几十项一口气跑完，界面像卡死。
const BATCH_LIMIT: usize = 10;

/// 这一档有没有可就地批量处置的出口。
fn batch_allowed(cause: &str) -> bool {
    BATCH_CAUSES.contains(&cause)
}

/// 这一档这一批要去动哪几项：去重保序、截到上限。
///
/// 返回（这次动手的键、因超限留到下一次的项数）。去重是必须的：同一项可能同时被
/// 两条计划欠着（两条都配了回收站），点一次「一并处置」不该把回收站清两遍。
fn batch_take(rows: &[BlockedRow], cause: &str, limit: usize) -> (Vec<String>, usize) {
    let mut keys: Vec<String> = Vec::new();
    for row in rows.iter().filter(|r| r.cause == cause) {
        if !keys.iter().any(|k| k == &row.key) {
            keys.push(row.key.clone());
        }
    }
    let more = keys.len().saturating_sub(limit);
    keys.truncate(limit);
    (keys, more)
}

/// 批量处置之前先把「要动谁」摊开。
///
/// 结束进程是这个应用里唯一可能弄丢别人未保存内容的动作。单条处置时用户看得见
/// 「占着它的是 chrome.exe」；汇总条上一个数字不能替用户认这件事。所以批量分两步：
/// 先摊开要结束哪些进程、哪几个结束不掉，用户点头才动手。
#[derive(Debug, Clone, Default, Serialize)]
pub struct BlockedBatchPlan {
    pub cause: String,
    /// 这次要动的项：与真正执行时同一份取法，界面看到的就是会被处理的。
    pub keys: Vec<String>,
    /// 这次会动几项。
    pub items: usize,
    /// 会被结束的进程（去重），`chrome.exe(1234)`。
    pub holders: Vec<String>,
    /// 不许结束、会继续挡路的：结束不掉就别说「一并处置完」。
    pub kept: Vec<String>,
    /// 没有可查路径、进不了批量的项数。
    pub skipped: usize,
    /// 超过单次上限、留到下一次的项数。
    pub more: usize,
}

/// 只读：摊开这一档批量处置会动到哪些进程。不动手。
pub fn blocked_batch_plan(app: &AppHandle, cause: &str) -> Result<BlockedBatchPlan, String> {
    if !batch_allowed(cause) {
        return Err(format!("这一档没有可就地批量处置的出口：{cause}"));
    }
    let sum = blocked_summary(app);
    let (keys, more) = batch_take(&sum.rows, cause, BATCH_LIMIT);
    let mut out = BlockedBatchPlan {
        cause: cause.to_string(),
        more,
        ..Default::default()
    };
    for key in keys {
        out.keys.push(key.clone());
        // 没权限这一档不涉及结束进程：没有要摊开的对象，只报项数。
        if cause == "denied" {
            out.items += 1;
            continue;
        }
        let Some(path) = key_path(&key) else {
            out.skipped += 1;
            continue;
        };
        out.items += 1;
        for holder in crate::modules::file_holders::holders_of(&path) {
            let name = format!("{}({})", holder.name, holder.pid);
            if holder.may_end {
                if !out.holders.iter().any(|h| h == &name) {
                    out.holders.push(name);
                }
            } else if !out.kept.iter().any(|h| h == &name) {
                out.kept.push(name);
            }
        }
    }
    Ok(out)
}

/// 一批同一病根的项处置完的结果。
#[derive(Debug, Clone, Default, Serialize)]
pub struct BlockedBatch {
    pub cause: String,
    /// 已经交给管理员那一份去办（原进程马上退出，这里的数字不代表结果）。
    pub elevating: bool,
    /// 真动了手的项数。
    pub tried: usize,
    /// 处置成功（这一项现在清掉了）。
    pub ok: usize,
    pub failed: usize,
    pub freed_bytes: i64,
    /// 因超限留到下一次的项数。
    pub more: usize,
    /// 这一档里没法进批量的项数：占用项没有可查路径，结束占用帮不上忙。
    pub skipped: usize,
    /// 先结束掉的进程（去重），界面说一句就够。
    pub ended: Vec<String>,
    /// 逐项结果：成没成、没成的原话。
    pub rows: Vec<BlockedBatchRow>,
    /// 试满次数、这一轮没动、该由人看一眼的项。
    pub manual: Vec<ManualItem>,
}

#[derive(Debug, Clone, Serialize)]
pub struct BlockedBatchRow {
    pub key: String,
    pub ok: bool,
    pub note: String,
}

/// 同一病根的一批项，一次处置完。
///
/// 汇总条原来只能回答「还卡着几项」，用户点进去还得一条一条按十次「结束占用并重试」。
/// 每一项的结果照旧单独写进台账：成没成由账说话，不由这个函数自称。
pub fn blocked_batch(app: &AppHandle, cause: &str) -> Result<BlockedBatch, String> {
    if !batch_allowed(cause) {
        return Err(format!("这一档没有可就地批量处置的出口：{cause}"));
    }
    let sum = blocked_summary(app);
    let (keys, more) = batch_take(&sum.rows, cause, BATCH_LIMIT);
    let mut out = BlockedBatch {
        cause: cause.to_string(),
        more,
        ..Default::default()
    };
    for key in keys {
        // 占用项没有可查路径时，结束占用无从谈起：这类要逐条看原话，不能混进批量。
        if key_path(&key).is_none() {
            out.skipped += 1;
            continue;
        }
        out.tried += 1;
        // 没权限这一档没有进程要结束：直接以当前身份重做，成不成由权限说话。
        if cause == "denied" {
            match retry_key(app, &key) {
                Ok(o) => {
                    if o.ok {
                        out.ok += 1;
                        out.freed_bytes += o.freed_bytes;
                    } else {
                        out.failed += 1;
                    }
                    out.rows.push(BlockedBatchRow {
                        key,
                        ok: o.ok,
                        note: o.note,
                    });
                }
                Err(err) => {
                    out.failed += 1;
                    out.rows.push(BlockedBatchRow {
                        key,
                        ok: false,
                        note: err,
                    });
                }
            }
            continue;
        }
        match release_and_retry(app, &key) {
            Ok(o) => {
                if o.ok {
                    out.ok += 1;
                    out.freed_bytes += o.freed_bytes;
                } else {
                    out.failed += 1;
                }
                for name in o.ended {
                    if !out.ended.iter().any(|n| n == &name) {
                        out.ended.push(name);
                    }
                }
                out.rows.push(BlockedBatchRow {
                    key,
                    ok: o.ok,
                    note: o.note,
                });
            }
            Err(err) => {
                out.failed += 1;
                out.rows.push(BlockedBatchRow {
                    key,
                    ok: false,
                    note: err,
                });
            }
        }
    }
    Ok(out)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CleanupRun {
    /// Unix 秒。
    pub at: i64,
    /// 这一轮属于哪条计划。老记录没有这个字段（那时候也没这个需求），
    /// 缺省空串 = 归不了账；对账只认归得上账的轮次，绝不拿别人的轮次凑数。
    #[serde(default)]
    pub plan_id: String,
    pub dry_run: bool,
    pub freed_bytes: i64,
    pub outcomes: Vec<ActionOutcome>,
    /// 整轮被门槛挡掉（一个文件都没删）。
    #[serde(default)]
    pub gated: bool,
    /// 被挡掉的原因，给历史看。
    #[serde(default)]
    pub reason: String,
    /// 这一轮没清到的项（需管理员 / 无人值守按下）。老记录里没有这个字段，
    /// 缺省当「都清到了」——那时候也还没有这个概念。
    #[serde(default)]
    pub leftover: JunkLeftover,
    /// 开跑前量到的「固定动作可回收量」，与门槛判据同源。
    ///
    /// 到点跑完只有实收：预演说能收 8 GB、实收 200 MB，到底是读数变了还是判据
    /// 漏了，事后从实收一个数推不出来。开跑那一刻把预演钉在这里，两个数并排放，
    /// 差额自己会说明问题。
    #[serde(default)]
    pub forecast_bytes: i64,
    /// 预演里有几项量不准（读数只是下限）。
    #[serde(default)]
    pub forecast_blind: usize,
    /// 这一轮做没做预演：要有可测的固定动作，且没有目录目标（目录不在预演内，
    /// 拿「固定动作的预演」去比「含目录的实收」必然错账）。
    #[serde(default)]
    pub forecast_ok: bool,
    /// 这一轮被排除规则放过的东西（按规则聚好）。
    ///
    /// 落盘是为了事后答得出「上周那轮为什么只动了 11 GB」。只把总数写进 note，
    /// 过一周再问「是 `.iso` 还是我自己那个备份目录」，谁都答不上来。
    #[serde(default)]
    pub skips: Vec<SkipHit>,
    /// 这一轮是「以管理员补清」补出来的：它并回了上一轮的结果，`at` 换成了补清的
    /// 时刻、`outcomes` 还是上一轮那几项各加一条新的系统占用。老记录一律不是补清。
    #[serde(default)]
    pub topup: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CleanupPlan {
    pub id: String,
    pub name: String,
    /// 星期几，`mon`..`sun`；空数组表示每天。
    #[serde(default)]
    pub days: Vec<String>,
    /// `HH:MM`，24 小时制。
    pub time: String,
    pub actions: CleanupActions,
    #[serde(default = "yes")]
    pub enabled: bool,
    #[serde(default)]
    pub last_run: Option<CleanupRun>,
    /// 上一次触发所在的那一分钟（`minute_key`），防同一分钟重复触发。
    #[serde(default)]
    pub last_key: i64,
    /// 回收量门槛（字节）。到点时先按缓存快照估算可回收量，低于这个数就整轮
    /// 不动——每天为几十 MB 折腾一遍临时目录没有意义。0 = 不设门槛。
    #[serde(default)]
    pub min_bytes: i64,
    /// 执行完成后发一条系统通知。
    #[serde(default = "yes")]
    pub notify: bool,
    /// 到这个计划点上只测算、不删除。
    ///
    /// 缺字段时兜底为 `true`：真机 2026-12-21 就是这么丢的 24 GB——手工写进
    /// 文件里的 `dry_run: true` 因为结构里没这个字段被 serde 忽略，计划照着
    /// 「真删」跑，`%TEMP%` 里 119,324 个文件一次性清空。凡是会毁数据的开关，
    /// 缺失时只能往「不动」那一侧倒。
    #[serde(default = "yes")]
    pub dry_run: bool,
    /// 用户点名的目录。空数组 = 只跑上面那四个固定动作。
    #[serde(default)]
    pub targets: Vec<PlanTarget>,
    /// 真跑前的复核窗口（分钟）。带目录目标的计划到点时**不直接删**，先把这一轮
    /// 要删什么摊在界面上，留这么久可以撤销；超时自动执行。0 = 关掉复核，到点就删。
    ///
    /// 缺字段时兜底 10 分钟：新增的能力必须默认「先给人看一眼」，不然老配置升级
    /// 上来就是直接删。
    #[serde(default = "ten")]
    pub review_minutes: u32,
    /// 系统占用这一动作的清到哪：`safe`（缺省）/ `safe_careful`。
    ///
    /// 缺字段时是安全档——老计划升级上来不会因为多了一个字段就半夜去删 Windows.old。
    #[serde(default)]
    pub junk_scope: Option<String>,
    /// 到点**实际会怎么动**：`live` / `dry` / `gated` / `off`，由后端一处判定。
    ///
    /// 这是给界面读的派生字段，不落盘（`skip_serializing_if`），也不参与配置。
    /// 为什么不让前端自己算：`dry_run` 缺字段时后端兜底为 true，`min_bytes` 只对
    /// 可测量的动作生效，`targets` 非空时门槛整个不参与——这三条规则各写一遍，
    /// 界面迟早把「只测算」显示成「真删」。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runs_as: Option<String>,
    /// 系统占用里点名不动的项（按 id）。范围与排除项一起决定这一轮到底碰什么，
    /// 也一起决定门槛读数——尺子和剪刀不能是两把。
    #[serde(default)]
    pub junk_exclude: Vec<String>,
}

fn ten() -> u32 {
    10
}

impl CleanupPlan {
    /// 这条计划对系统占用的授权：范围 + 排除项。
    pub fn junk_grant(&self) -> crate::modules::system_junk::Grant {
        crate::modules::system_junk::Grant::new(self.junk_scope.as_deref(), Some(&self.junk_exclude))
    }
}

/// 一条「等着被确认」的目录清理。
///
/// 固定动作（临时文件、回收站…）照旧到点就做；只有目录目标会进这里。理由是
/// 前者有明确的系统边界，后者是用户随手点的一个文件夹，一次全清过去没有第二次
/// 机会。批次里冻结了年龄切点：确认时间晚于计划时刻，但「够不够老」仍按建立
/// 批次那一刻算——建立之后才写进来的文件，永远不在这一轮里。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PendingBatch {
    pub id: String,
    pub plan_id: String,
    pub plan_name: String,
    /// 建立批次的时间（unix 秒）。
    pub at: i64,
    /// 到这个时刻还没人处理就自动执行（unix 秒）。
    pub due_at: i64,
    /// 建立批次的那一刻（unix ms）。年龄切点 = 这一刻 − 每个目标自己的天数，
    /// 所以确认得再晚，阈值也不会往前滑。
    pub staged_ms: i64,
    pub targets: Vec<PlanTarget>,
    /// 建立时的读数：这一轮会删多少个、多少字节。
    pub files: u64,
    pub bytes: u64,
}

fn yes() -> bool {
    true
}

impl CleanupPlan {
    /// 这条计划有没有活可干。四个固定动作全关、也没点目录时不该被排进日历——
    /// 否则它会每分钟「到期」一次，历史里灌满空跑。
    pub fn has_work(&self) -> bool {
        self.actions.any() || !self.targets.is_empty()
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct PlanFile {
    #[serde(default)]
    plans: Vec<CleanupPlan>,
    #[serde(default)]
    history: Vec<CleanupRun>,
    /// 等确认的目录清理；超时由调度线程执行。
    #[serde(default)]
    pending: Vec<PendingBatch>,
    /// 「改成这样」的账：谁把哪条规则换成了哪条、换之前它放过了多少。
    ///
    /// 只留最近 20 次：这是核对用的短期账，不是历史档案（历史在清理台账里）。
    #[serde(default)]
    narrow_trials: Vec<NarrowTrial>,
    /// 计划配置改动的账：改前那份配置、基线，以及后来认没认。
    ///
    /// 只留最近 20 次：和收窄试验一样，这是核对用的短期账。
    #[serde(default)]
    plan_trials: Vec<PlanTrial>,
}

// ------------------------------------------------------------------ 时间

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LocalTime {
    pub year: u16,
    pub month: u16,
    pub day: u16,
    /// 1 = 周一 … 7 = 周日（SYSTEMTIME 的 `wDayOfWeek` 是 0=周日，这里已换过）。
    pub weekday: u16,
    pub hour: u16,
    pub minute: u16,
}

/// 本机当前时间。用 Win32 的 `GetLocalTime`，避免自己处理时区与夏令时。
pub fn now_local() -> LocalTime {
    // windows 0.61 把它绑在 SystemInformation 下，且直接返回 SYSTEMTIME。
    let st = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    // wDayOfWeek：0=周日 … 6=周六 → 1=周一 … 7=周日
    let weekday = if st.wDayOfWeek == 0 { 7 } else { st.wDayOfWeek as u16 };
    LocalTime {
        year: st.wYear,
        month: st.wMonth,
        day: st.wDay,
        weekday,
        hour: st.wHour,
        minute: st.wMinute,
    }
}

/// 分钟级唯一键：同一天同一分钟只会算出同一个数。
pub fn minute_key(t: &LocalTime) -> i64 {
    ((((t.year as i64) * 13 + t.month as i64) * 32 + t.day as i64) * 1440)
        + (t.hour as i64 * 60 + t.minute as i64)
}

pub fn parse_hhmm(text: &str) -> Option<(u16, u16)> {
    let (h, m) = text.trim().split_once(':')?;
    let hour: u16 = h.trim().parse().ok()?;
    let minute: u16 = m.trim().parse().ok()?;
    if hour > 23 || minute > 59 {
        return None;
    }
    Some((hour, minute))
}

fn day_code(weekday: u16) -> &'static str {
    match weekday {
        1 => "mon",
        2 => "tue",
        3 => "wed",
        4 => "thu",
        5 => "fri",
        6 => "sat",
        _ => "sun",
    }
}

/// 错过的计划还补不补跑，宽限多少分钟。
///
/// 真机 2026-12-21：`--autostart` 启动那一下要先扫一遍临时文件，第一轮采集实测花了
/// 三分钟，正好把 23:31 的计划整分钟睡过去，历史一条都不留、日志也没有痕迹。
/// 只认「整分钟」的判定在这里站不住：调度线程忙一分钟就等于计划静默丢失。
pub const CATCHUP_MINUTES: i64 = 180;

/// 这个计划此刻是否该跑。纯函数，测试直接喂时间。
///
/// 两种情况算到期：正点那一分钟；或者今天该跑的时刻已经过去、当天还没跑过、
/// 且仍在 `CATCHUP_MINUTES` 宽限之内（启动晚、采集慢、机器才唤醒都归这一类）。
pub fn is_due(plan: &CleanupPlan, now: &LocalTime) -> bool {
    if !plan.enabled || !plan.has_work() {
        return false;
    }
    let Some((hour, minute)) = parse_hhmm(&plan.time) else {
        return false;
    };
    if !plan.days.is_empty() {
        let code = day_code(now.weekday);
        if !plan
            .days
            .iter()
            .any(|d| d.eq_ignore_ascii_case(code))
        {
            return false;
        }
    }
    let key = minute_key(now);
    // 同一天同一分钟只跑一次：调度线程每 N 秒走一遍，不能一路删。
    if plan.last_key == key {
        return false;
    }
    let scheduled = hour as i64 * 60 + minute as i64;
    let current = now.hour as i64 * 60 + now.minute as i64;
    if current < scheduled {
        return false;
    }
    // 当天已经跑过（哪怕不是这一分钟）就不再补。
    if plan.last_key / 1440 == key / 1440 {
        return false;
    }
    current - scheduled <= CATCHUP_MINUTES
}

// ------------------------------------------------------------------ 存储

fn load_file(app: &AppHandle) -> PlanFile {
    let Ok(store) = app.store(STORE_PATH) else {
        return PlanFile::default();
    };
    let Some(value) = store.get(STORE_KEY) else {
        return PlanFile::default();
    };
    parse_file(value, app)
}

/// 解析落盘数据，**坏一条不许带塌整份**。
///
/// 真机 2026-12-21：手写计划里把 `last_key` 写成字符串，整份 `PlanFile` 反序列化
/// 失败，`unwrap_or_default` 把计划全清空——文件里计划还在，后台却一条都不触发，
/// 而且下一轮 `save_file` 会把空表盖回去。整份失败时逐条抢救，丢掉的条数写进
/// `sched.log`，原件另存一份 `cleanup-plans.bad.json` 备查。
fn parse_file(value: serde_json::Value, app: &AppHandle) -> PlanFile {
    match serde_json::from_value::<PlanFile>(value.clone()) {
        Ok(file) => file,
        Err(err) => {
            backup_bad_file(app);
            crate::core::scheduler::trace_step(
                &format!("plan-parse-bad\terr={err}"),
                std::time::Duration::ZERO,
            );
            let (file, dropped) = recover_file(value);
            crate::core::scheduler::trace_step(
                &format!(
                    "plan-parse-recovered\tkept={}\tdropped={dropped}",
                    file.plans.len()
                ),
                std::time::Duration::ZERO,
            );
            file
        }
    }
}

/// 逐条解析：留得下的留下，解析不了的丢掉并返回丢了几条。纯函数，便于单测。
fn recover_file(value: serde_json::Value) -> (PlanFile, usize) {
    let mut file = PlanFile::default();
    let mut dropped = 0usize;
    if let Some(plans) = value.get("plans").and_then(|v| v.as_array()) {
        for item in plans {
            match serde_json::from_value::<CleanupPlan>(item.clone()) {
                Ok(plan) => file.plans.push(plan),
                Err(_) => dropped += 1,
            }
        }
    }
    if let Some(history) = value.get("history").and_then(|v| v.as_array()) {
        for item in history {
            if let Ok(run) = serde_json::from_value::<CleanupRun>(item.clone()) {
                file.history.push(run);
            }
        }
    }
    (file, dropped)
}

/// 解析失败时把原件另存一份，别让下一次保存把用户数据盖掉。
fn backup_bad_file(app: &AppHandle) {
    let Ok(dir) = app.path().app_data_dir() else {
        return;
    };
    let src = dir.join(STORE_PATH);
    let dst = dir.join("cleanup-plans.bad.json");
    if let Ok(raw) = std::fs::read(&src) {
        let _ = std::fs::write(&dst, raw);
    }
}

fn save_file(app: &AppHandle, file: &PlanFile) -> Result<(), String> {
    let store = app.store(STORE_PATH).map_err(|e| e.to_string())?;
    let value = serde_json::to_value(file).map_err(|e| e.to_string())?;
    store.set(STORE_KEY, value);
    store.save().map_err(|e| e.to_string())
}

pub fn list(app: &AppHandle) -> Vec<CleanupPlan> {
    let mut plans = load_file(app).plans;
    plans.sort_by(|a, b| a.time.cmp(&b.time).then_with(|| a.name.cmp(&b.name)));
    for plan in plans.iter_mut() {
        plan.runs_as = Some(runs_as_of(plan).to_string());
    }
    plans
}

/// 这条计划到点**实际会怎么动**。
///
/// 四种结论各有各的出口，混成一句「已启用」会让用户以为在清东西：
/// - `off`：停用，到点不跑；
/// - `dry`：试运行，到点只量不删（新计划默认就是这一档）；
/// - `gated`：真删，但回收量低于门槛时整轮跳过；
/// - `live`：真删。
pub fn runs_as_of(plan: &CleanupPlan) -> &'static str {
    if !plan.enabled {
        return "off";
    }
    if plan.dry_run {
        return "dry";
    }
    // 门槛只对「能被快照估算的动作」生效，带目录目标的计划不参与门槛——
    // 与 `gate_run` 的判定同源，界面不能另算一套。
    if plan.min_bytes > 0 && plan.actions.measurable() && plan.targets.is_empty() {
        return "gated";
    }
    "live"
}

pub fn history(app: &AppHandle) -> Vec<CleanupRun> {
    let mut runs = load_file(app).history;
    runs.sort_by(|a, b| b.at.cmp(&a.at));
    runs
}

// ------------------------------------------------------------------ 成效
//
// 计划跑完只在自己的历史里自说自话，用户看不到「到底省了多少」。这一段把历史
// 汇成一份成效口径：真实执行才算回收，试运行与门槛跳过分开计；顺带算出下一次
// 触发还要等多久，仪表盘一张卡就能回答「有没有在跑、省了多少、下次什么时候」。

/// 单个动作在窗口内的回收与失败情况。
#[derive(Debug, Clone, Serialize, Default)]
pub struct ActionStat {
    pub key: String,
    pub freed_bytes: i64,
    pub runs: usize,
    pub failed: usize,
}

/// 下一次触发。用「还有几分钟」表达，前端自己加当前时间格式化——
/// 后端不做日期进位，也就不需要一个日期库。
#[derive(Debug, Clone, Serialize)]
pub struct NextRun {
    pub plan_id: String,
    pub name: String,
    pub in_minutes: i64,
    pub hour: u16,
    pub minute: u16,
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct CleanupStats {
    pub days: u32,
    /// 窗口内真实执行次数（不含试运行与门槛跳过）。
    pub runs: usize,
    pub dry_runs: usize,
    pub gated: usize,
    /// 窗口内真实回收合计。
    pub freed_bytes: i64,
    pub by_action: Vec<ActionStat>,
    /// 最近一次真实执行的时间与回收量。
    pub last_at: Option<i64>,
    pub last_freed: i64,
    pub last_failed: usize,
    pub next_run: Option<NextRun>,
    pub plans_enabled: usize,
}

/// 把历史汇成效。纯函数。
pub fn aggregate(runs: &[CleanupRun], days: u32, now: i64) -> CleanupStats {
    let since = now - (days as i64) * 86_400;
    let mut stats = CleanupStats {
        days,
        ..Default::default()
    };
    let mut by: Vec<ActionStat> = Vec::new();
    for run in runs.iter().filter(|r| r.at >= since) {
        if run.dry_run {
            stats.dry_runs += 1;
            continue;
        }
        if run.gated {
            stats.gated += 1;
            continue;
        }
        stats.runs += 1;
        stats.freed_bytes += run.freed_bytes;
        for outcome in &run.outcomes {
            let pos = match by.iter().position(|s| s.key == outcome.key) {
                Some(i) => i,
                None => {
                    by.push(ActionStat {
                        key: outcome.key.clone(),
                        ..Default::default()
                    });
                    by.len() - 1
                }
            };
            if outcome.skipped {
                continue;
            }
            by[pos].runs += 1;
            by[pos].freed_bytes += outcome.bytes;
            if !outcome.ok {
                by[pos].failed += 1;
            }
        }
        if stats.last_at.map_or(true, |t| run.at >= t) {
            stats.last_at = Some(run.at);
            stats.last_freed = run.freed_bytes;
            stats.last_failed = run.outcomes.iter().filter(|o| !o.ok && !o.skipped).count();
        }
    }
    by.sort_by(|a, b| b.freed_bytes.cmp(&a.freed_bytes).then(a.key.cmp(&b.key)));
    stats.by_action = by;
    stats
}

/// 下一次触发还要几分钟。按分钟向前扫最多 7 天：星期与时刻的进位全靠模运算，
/// 跨月跨年都不用构造日历。纯函数。
pub fn next_occurrence(plans: &[CleanupPlan], now: &LocalTime) -> Option<NextRun> {
    let mut best: Option<NextRun> = None;
    for plan in plans.iter().filter(|p| p.enabled && p.has_work()) {
        let Some((hour, minute)) = parse_hhmm(&plan.time) else {
            continue;
        };
        let start = (now.weekday as i64 - 1) * 1440 + now.hour as i64 * 60 + now.minute as i64;
        for step in 0..=(7 * 1440) {
            let pos = start + step;
            let mins = pos % 1440;
            if mins / 60 != hour as i64 || mins % 60 != minute as i64 {
                continue;
            }
            let code = day_code(((pos / 1440) % 7) as u16 + 1);
            if !plan.days.is_empty() && !plan.days.iter().any(|d| d.eq_ignore_ascii_case(code)) {
                continue;
            }
            let candidate = NextRun {
                plan_id: plan.id.clone(),
                name: plan.name.clone(),
                in_minutes: step,
                hour,
                minute,
            };
            if best.as_ref().map_or(true, |b| candidate.in_minutes < b.in_minutes) {
                best = Some(candidate);
            }
            break;
        }
    }
    best
}

/// 仪表盘与计划页共用的一份成效读数。
pub fn stats(app: &AppHandle, days: u32) -> CleanupStats {
    let now = now_local();
    let epoch = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let file = load_file(app);
    let mut stats = aggregate(&file.history, days.clamp(1, 365), epoch);
    stats.plans_enabled = file
        .plans
        .iter()
        .filter(|p| p.enabled && p.has_work())
        .count();
    stats.next_run = next_occurrence(&file.plans, &now);
    stats
}

/// 把台账按「计划 + 同一时刻」归并成轮次，并记下这条计划最早的一条记录。
///
/// `receipt_of`（过去 N 天的账）与处置回执（上次改完这一轮跑成什么）都从这里取：
/// 「这一轮到底算不算真清」只能有一处判断，否则两个数会各说一套。
/// 这条计划在窗口内「开了头没跑完」的那几轮的时刻（按时间正序，同一时刻只算一次）。
pub fn interrupted_rounds_of(entries: &[LogEntry], plan_id: &str, window_start: i64) -> Vec<i64> {
    let mut ats: Vec<i64> = entries
        .iter()
        .filter(|entry| {
            entry.source == "plan"
                && entry.plan_id == plan_id
                && entry.at >= window_start
                && entry.run_state == cleanup_log::RUN_INTERRUPTED
        })
        .map(|entry| entry.at)
        .collect();
    ats.sort_unstable();
    ats.dedup();
    ats
}

/// 这条计划最近连着断了几轮：把窗口内每一轮按时刻排开（动作轮与整轮占位轮
/// 各算一轮），从最近那轮往前数连续中断的个数。
///
/// 只认 `source == "plan"`：补清（`topup`）是上一轮的续、手动调试是人在试，
/// 都不能把「计划到点总断」这件事说歪。
pub fn interrupt_streak(entries: &[LogEntry], plan_id: &str, window_start: i64) -> usize {
    use std::collections::BTreeMap;

    let mut rounds: BTreeMap<i64, bool> = BTreeMap::new();
    for entry in entries {
        if entry.source != "plan" || entry.plan_id != plan_id || entry.at < window_start {
            continue;
        }
        let slot = rounds.entry(entry.at).or_insert(false);
        if entry.run_state == cleanup_log::RUN_INTERRUPTED {
            *slot = true;
        }
    }
    let flags: Vec<bool> = rounds.into_values().collect();
    crate::core::run_break::streak_of(&flags)
}

fn rounds_of(
    entries: &[LogEntry],
    plan_id: &str,
    window_start: i64,
) -> (std::collections::BTreeMap<i64, RoundAgg>, Option<i64>) {
    use std::collections::BTreeMap;
    let mut rounds: BTreeMap<i64, RoundAgg> = BTreeMap::new();
    let mut earliest: Option<i64> = None;
    for entry in entries {
        // 整轮占位行不是一条动作结果：它 `ok=false`，混进来的话每一轮都会
        // 被记成「有动作失败」——「没跑完」与「跑了但失败」是两件事。
        if crate::core::tally::is_run_marker(&entry.run_state) {
            continue;
        }
        if entry.source != "plan" || entry.plan_id != plan_id {
            continue;
        }
        if earliest.map_or(true, |e| entry.at < e) {
            earliest = Some(entry.at);
        }
        if entry.at < window_start {
            continue;
        }
        let round = rounds.entry(entry.at).or_insert_with(|| RoundAgg {
            dry: entry.dry_run,
            ..Default::default()
        });
        round.gated |= entry.gated;
        if !entry.ok && !entry.skipped {
            round.failed = true;
        }
        if entry.ok && !entry.skipped && !entry.dry_run {
            round.bytes += entry.bytes;
        }
        if round.note.is_empty() && !entry.note.is_empty() {
            round.note = entry.note.clone();
        }
    }
    (rounds, earliest)
}

/// 一条计划的处置回执：从哪天起在等、等到了什么。
#[derive(Debug, Clone, Serialize, Default)]
pub struct PlanWatch {
    pub plan_id: String,
    /// 处置时刻（Unix 秒；0 = 没处置过，界面不显示这一行）。
    pub since: i64,
    /// `tune`（按建议改）/ `save`（手动改）/ `enable`（刚启用）。
    pub action: String,
    /// `waiting` / `fired_ok` / `fired_fail` / `fired_broken` / `expired`，空 = 不显示。
    pub outcome: String,
    /// 第一轮的结论原话（被门槛挡住的原因 / 失败），空 = 没有可用的话。
    pub note: String,
    /// 第一轮的到点时刻（0 = 还没跑过）。
    pub at: i64,
    /// 第一轮真删到的字节数（没删到就是 0）。
    pub freed_bytes: i64,
    /// 这一行能给哪些出口：`run_now` / `edit` / `off` / `go_log`。后端判断，界面只派发。
    pub actions: Vec<String>,
    /// 回执语气，见 `core::receipt_tone`（三页共用一档，别再各配颜色）。
    #[serde(default)]
    pub tone: String,
    /// 这一行要说的话：键 + 原始参数（日期/字节/秒），格式由界面按语言渲染。
    #[serde(default)]
    pub say: Option<crate::core::say::Say>,
}

/// 回执多久算「还没到点」。
///
/// **必须按计划自己的周期算**：每天跑的计划等 30 小时就够了，每两周一次的计划
/// 用 7 天的窗口判「到期没动」会把正常等待说成失效——判据不跟着对象的周期走，
/// 就是自己造出来的一条假故障。
pub fn watch_window_secs(plan: &CleanupPlan) -> i64 {
    // `days` 空 = 每天；配了星期 = 每周那几天。
    let period = if plan.days.is_empty() { 24 } else { 7 * 24 };
    // 留 6 小时余量：休眠、晚点开机、复核窗口都会把实际动手时间往后推。
    (period + 6) * 3600
}

/// 计划行这一族的出口。判定只有一张表（`core::receipt_exit`），这里只报能力：
/// 计划没有一键改门槛，启用的能现在跑一次。
fn plan_watch_actions(outcome: &str, can_run_now: bool) -> Vec<&'static str> {
    crate::core::receipt_exit::exits_for(outcome, crate::core::receipt_exit::Reach::plan(can_run_now))
}

/// 一条计划的处置回执。判定口径与固定目标那张表一致：
/// 动过手就算结案（真删到了给回收量，没删到也算结论），没动过才谈「还在等 / 到期了」。
pub fn watch_of(
    plan: &CleanupPlan,
    since: i64,
    action: &str,
    entries: &[LogEntry],
    now: i64,
) -> PlanWatch {
    let mut watch = PlanWatch {
        plan_id: plan.id.clone(),
        since,
        action: action.to_string(),
        ..Default::default()
    };
    if since <= 0 {
        return watch;
    }
    let (rounds, _) = rounds_of(entries, &plan.id, 0);
    let first = rounds.iter().find(|(at, _)| **at >= since);
    // 中断轮不在 `rounds` 里（那是「跑成没跑成」，断的是「没跑完」）。所以得单独
    // 去问一遍：处置之后最先发生的那一轮，是不是开了头就断。否则一条每次都断的
    // 计划在处置后会一直显示「还在等第一次动手」——它等不到，因为它每次都断。
    let broke_first = match (
        interrupted_rounds_of(entries, &plan.id, 0)
            .into_iter()
            .find(|at| *at >= since),
        first.map(|(at, _)| *at),
    ) {
        (Some(broke), Some(ran)) => Some(broke).filter(|broke| *broke < ran),
        (Some(broke), None) => Some(broke),
        (None, _) => None,
    };
    if let Some(broke) = broke_first {
        watch.at = broke;
        watch.outcome = "fired_broken".to_string();
    } else if let Some((at, round)) = first {
        let real = !round.gated && !round.dry && !round.failed;
        watch.at = *at;
        watch.freed_bytes = if real { round.bytes } else { 0 };
        if real {
            watch.outcome = "fired_ok".to_string();
        } else {
            watch.outcome = "fired_fail".to_string();
            // 只有「被门槛挡住」那一类有原因可讲；试运行与失败由界面按档位自己说。
            if round.gated {
                watch.note = round.note.clone();
            }
        }
    } else if now - since <= watch_window_secs(plan) {
        watch.outcome = "waiting".to_string();
    } else {
        watch.outcome = "expired".to_string();
    }
    let can_run = plan.enabled;
    watch.actions = plan_watch_actions(&watch.outcome, can_run)
        .into_iter()
        .map(str::to_string)
        .collect();
    watch.tone = crate::core::receipt_tone::tone_of(&watch.outcome).to_string();
    watch.say =
        crate::core::say::plan_watch(&watch.outcome, watch.since, watch.at, watch.freed_bytes);
    watch
}

/// 计划页读的处置回执：只给「处置过」的那些计划，各一份。
///
/// 台账取满 365 天：回执要找的是处置之后的第一轮，处置可能发生在一个月前。
pub fn watches(app: &AppHandle) -> Vec<PlanWatch> {
    let now = now_secs();
    let entries = crate::modules::cleanup_log::list(app, 365, Some("plan"), None);
    let watch = crate::modules::cleanup_log::watch_map(app);
    let mut out = Vec::new();
    for plan in list(app) {
        let key = crate::modules::cleanup_log::plan_watch_key(&plan.id);
        let Some(w) = watch.get(&key) else {
            continue;
        };
        out.push(watch_of(&plan, w.at, &w.action, &entries, now));
    }
    out.sort_by(|a, b| b.since.cmp(&a.since));
    out
}

fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// 一条计划过去这些天到底跑成了什么。
///
/// 计划行已经能说「到点会不会删」，但那只是预期。真正要回答的是另一半：
/// **它上个月真的动过几次手**。三种「没删」在旧读数里长得一样——被门槛挡住、
/// 在试运行、以及动作失败——而三种的处理方式完全不同：门槛挡住了要调门槛，
/// 试运行是用户自己的选择，失败则要去修。
///
/// 数据来自清理台账（`source == "plan"` + `plan_id`），不另建仓储。
#[derive(Debug, Clone, Serialize, Default)]
pub struct PlanReceipt {
    pub plan_id: String,
    /// 计划名。仪表盘、通知这类没有计划列表可查的地方，光有 id 等于没说。
    #[serde(default)]
    pub plan_name: String,
    pub days: u32,
    /// 窗口内有动作结果的轮数（含被闸挡住、试运行）。中断轮次单列在 `interrupted`。
    pub rounds: usize,
    /// 真动了手的轮数。
    pub live: usize,
    /// 被门槛挡住的轮数。
    pub gated: usize,
    /// 试运行的轮数。
    pub dry: usize,
    /// 有动作失败的轮数。
    pub failed: usize,
    /// 开始过、没等到收尾的轮数（进程被结束、断电）。与四档并列，不合并。
    pub interrupted: usize,
    /// 最近**连着**断了几轮（末尾连续中断）。中间跑成过一次就归零。
    pub interrupt_streak: usize,
    /// 连续中断的结论档：空 / `once` / `repeat`，词表在 `core::run_break`。
    pub interrupt_verdict: String,
    /// 最近一次中断断在哪儿：打算动几项、动了哪些、还剩哪些没动。
    ///
    /// 只在窗口内有中断轮时有值；老记录没记范围，`left` 会空着——那时只能说「断了」。
    #[serde(default)]
    pub last_break: Option<crate::modules::cleanup_log::BreakScope>,
    /// 真实回收字节。**只算到点那几轮**，补做的那笔在 `topup_bytes`。
    pub freed_bytes: i64,
    /// 窗口内补做（续跑）的轮数与字节。
    ///
    /// 补做不是「到点跑成」：它不进 `rounds`/`live`，否则「过去 30 天到点跑成 5 次」
    /// 会被补做凑数。但它清的字节是真清掉的，成效要认——两件事分开摆。
    pub topup_runs: usize,
    pub topup_bytes: i64,
    pub last_at: Option<i64>,
    /// 最近一轮没动手的原话（多为「可回收约 X，低于门槛 Y」）；没有就空。
    pub last_note: String,
    /// 台账里这条计划最早的一条记录。
    pub since: Option<i64>,
    /// 记录是否真的覆盖满整个窗口。为假时「过去 30 天 0 轮」是假话。
    pub covered: bool,
    /// 连着几轮「到点跑了、但有项没清到」：谁在挡、从哪天起。
    ///
    /// 单看「上一轮有没清到的项」是一句常驻提示：用户早知道自己没提权，提示再响也不动。
    /// 连着第五轮的时候才说明这是每天白跑一趟——把这个数摆出来，才有理由去点一下提权。
    #[serde(default)]
    pub blocked: LeftoverStreak,
    /// 上一次「以管理员补清」认的账：补清前欠的、这次清掉的、还欠的。
    #[serde(default)]
    pub topup_answer: Option<TopupAnswer>,
}

/// 一轮的执行，按 `at` 归并多条动作条目。
#[derive(Default)]
struct RoundAgg {
    dry: bool,
    gated: bool,
    failed: bool,
    bytes: i64,
    note: String,
}

/// 一条计划的回执。`entries` 可以是比窗口更长的一段台账，覆盖判定要用到窗口外的记录。
pub fn receipt_of(
    plan_id: &str,
    entries: &[LogEntry],
    days: u32,
    now: i64,
) -> PlanReceipt {
    let days = days.clamp(1, 365);
    let window_start = now - days as i64 * 24 * 3600;
    let mut receipt = PlanReceipt {
        plan_id: plan_id.to_string(),
        days,
        ..Default::default()
    };

    let (rounds, earliest) = rounds_of(entries, plan_id, window_start);
    // 开始过、没等到收尾的轮次：不进四档（它没有动作结果），但要单列一次。
    // 少了这一格，「每次都跑到一半被结束」的计划在回执上等于「从没跑过」。
    receipt.interrupted = entries
        .iter()
        .filter(|e| {
            e.plan_id == plan_id
                && e.at >= window_start
                && e.run_state == cleanup_log::RUN_INTERRUPTED
        })
        .count();
    receipt.interrupt_streak = interrupt_streak(entries, plan_id, window_start);
    receipt.interrupt_verdict =
        crate::core::run_break::verdict_of(receipt.interrupt_streak).to_string();
    receipt.last_break = crate::modules::cleanup_log::break_scope_of(entries, plan_id)
        .filter(|scope| scope.at >= window_start);

    // 续跑按 `at` 归并成轮：同一次补做会落好几条动作流水。
    let mut topup_ats: Vec<i64> = entries
        .iter()
        .filter(|e| {
            e.plan_id == plan_id
            && e.source == "topup"
            && !crate::core::tally::is_run_marker(&e.run_state)
            && crate::core::tally::counts_as_reclaim(e.ok, e.skipped, e.dry_run)
            && e.at >= window_start
        })
        .map(|e| e.at)
        .collect();
    topup_ats.sort_unstable();
    topup_ats.dedup();
    receipt.topup_runs = topup_ats.len();
    receipt.topup_bytes = entries
        .iter()
        .filter(|e| {
            e.plan_id == plan_id
            && e.source == "topup"
            && !crate::core::tally::is_run_marker(&e.run_state)
            && crate::core::tally::counts_as_reclaim(e.ok, e.skipped, e.dry_run)
            && e.at >= window_start
        })
        .map(|e| e.bytes)
        .sum();

    receipt.since = earliest;
    receipt.covered = earliest.map_or(false, |e| e <= window_start);
    for (at, round) in &rounds {
        receipt.rounds += 1;
        // 四档互斥，加起来正好是总轮数：被闸挡住 → 试运行 → 有失败 → 真清成功。
        // 失败轮不能算进「真清」——它可能一个文件都没删掉，混进去就成了虚报。
        if round.gated {
            receipt.gated += 1;
        } else if round.dry {
            receipt.dry += 1;
        } else if round.failed {
            receipt.failed += 1;
        } else {
            receipt.live += 1;
        }
        receipt.freed_bytes += round.bytes;
        if receipt.last_at.map_or(true, |t| *at > t) {
            receipt.last_at = Some(*at);
            // 最近一轮没动手的原因才值得说；成功那轮没有原因。
            receipt.last_note = if round.gated {
                round.note.clone()
            } else {
                String::new()
            };
        }
    }
    receipt
}

/// 连着几轮「有项没清到」：这些项是被权限挡的，还是谨慎档按下的。
#[derive(Debug, Clone, Default, Serialize)]
pub struct LeftoverStreak {
    /// 末尾连续几轮有没清到的项。中间有一轮全清到了就归零（那一轮证明挡的东西没了）。
    pub rounds: u32,
    /// 这几轮里「提一次权就能清」的动作名（并集，去重）。
    pub admin: Vec<String>,
    /// 这几轮里被谨慎档按下的动作名（并集，去重）。
    pub withheld: Vec<String>,
    /// 这一段连着的头一轮 / 最近一轮（Unix 秒；没挡过都是 0）。
    pub since: i64,
    pub at: i64,
}

/// 从运行痕迹往回数：连着几轮到点跑完还留着没清到的项。
///
/// 只认真跑的轮次：试运行本来就不动手，被门槛挡的轮次一个文件都没碰，
/// 它们出现 leftover 不说明权限有问题。
pub fn leftover_streak_of(plan_id: &str, runs: &[CleanupRun], now: i64) -> LeftoverStreak {
    let mut picked: Vec<&CleanupRun> = runs
        .iter()
        .filter(|r| r.plan_id == plan_id && r.at <= now && !r.dry_run && !r.gated)
        .collect();
    picked.sort_by(|a, b| b.at.cmp(&a.at));
    let mut out = LeftoverStreak::default();
    for run in picked {
        // 补清是账的分界：提权那一下本身就是回应，之前被挡的轮次已经认过了。
        // 不在这里停，补清之后仍欠着的那一项会让「连着 N 轮」继续从旧账上数下去——
        // 用户刚点完提权，界面上却还是「连 6 轮被挡」，等于没提。
        if run.topup || run.leftover.total() == 0 {
            break;
        }
        out.rounds += 1;
        if out.at == 0 {
            out.at = run.at;
        }
        out.since = run.at;
        for key in &run.leftover.skipped_admin {
            if !out.admin.iter().any(|k| k == key) {
                out.admin.push(key.clone());
            }
        }
        for key in &run.leftover.withheld {
            if !out.withheld.iter().any(|k| k == key) {
                out.withheld.push(key.clone());
            }
        }
    }
    out.admin.sort();
    out.withheld.sort();
    out
}

/// 「上次提权补清」到底补上了没有。
///
/// 补清不是新的一轮：它并回上一轮，`at` 换成补清时刻、`outcomes` 保留上一轮那几项。
/// 所以从历史里看不出「清掉了什么」，只能拿补清**前**那一轮欠的项，和补清**后**仍欠的项对差。
#[derive(Debug, Clone, Default, Serialize)]
pub struct TopupAnswer {
    /// 补清发生在什么时候（Unix 秒）。
    pub at: i64,
    /// 补清前那一轮因为没提权整项跳过的项数。
    pub planned: usize,
    /// 这次真清掉的项。
    pub cleared: Vec<String>,
    /// 补清之后仍然要管理员的项。
    pub still: Vec<String>,
    /// 补清之后仍被谨慎档按住的项：提权管不了这些，要说清是另一码事。
    pub held: Vec<String>,
    /// 补清那一轮系统占用那条的原话（「N 项没删掉（被占用或没权限）」之类）。
    ///
    /// 界面不抠这句里的数字，只在悬停时把原话摆出来：原因写在哪条账上很脆，
    /// 但从原文里读出「谁在挡」是用户自己的判断，不该被一段解析替掉。
    pub note: String,
}

/// 找最近一次补清，并把它跟补清前那一轮对上账。
///
/// 补清前没欠东西（没什么可补）、或历史里没有补清轮，都返回 `None`——
/// 没有账可认的时候不要造一句「补清了 0 项」出来。
pub fn topup_answer_of(plan_id: &str, runs: &[CleanupRun], now: i64) -> Option<TopupAnswer> {
    let mut mine: Vec<&CleanupRun> = runs
        .iter()
        .filter(|r| r.plan_id == plan_id && r.at <= now)
        .collect();
    mine.sort_by(|a, b| a.at.cmp(&b.at));
    let idx = mine.iter().rposition(|r| r.topup)?;
    let topup = mine[idx];
    // 补清是上一轮的续：欠什么由上一轮说了算，不看补清那一轮自己。
    let prev = mine[..idx].iter().rev().find(|r| !r.topup)?;
    let planned = &prev.leftover.skipped_admin;
    if planned.is_empty() {
        return None;
    }
    let still: Vec<String> = topup
        .leftover
        .skipped_admin
        .iter()
        .filter(|k| planned.iter().any(|p| p == *k))
        .cloned()
        .collect();
    let cleared: Vec<String> = planned
        .iter()
        .filter(|k| !still.iter().any(|s| s == *k))
        .cloned()
        .collect();
    let note = topup
        .outcomes
        .iter()
        .find(|o| o.key == "system_junk")
        .map(|o| o.note.clone())
        .unwrap_or_default();
    Some(TopupAnswer {
        at: topup.at,
        planned: planned.len(),
        cleared,
        still,
        held: topup.leftover.withheld.clone(),
        note,
    })
}

/// 计划页读的回执：每条计划一份。台账取满 365 天，覆盖判定才不是瞎猜。
pub fn receipts(app: &AppHandle, days: u32) -> Vec<PlanReceipt> {
    let days = days.clamp(1, 365);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let entries = cleanup_log::list(app, 365, Some("plan"), None);
    let history = load_file(app).history;
    list(app)
        .iter()
        .map(|plan| {
            let mut receipt = receipt_of(&plan.id, &entries, days, now);
            receipt.plan_name = plan.name.clone();
            // 回执只读台账；「连着几轮被挡」要的是逐轮 leftover，那东西只在运行痕迹里。
            receipt.blocked = leftover_streak_of(&plan.id, &history, now);
            receipt.topup_answer = topup_answer_of(&plan.id, &history, now);
            receipt
        })
        .collect()
}

/// 新建或整体更新一条计划。`id` 为空时生成新的。
pub fn upsert(app: &AppHandle, mut plan: CleanupPlan) -> Result<CleanupPlan, String> {
    // 派生字段只读：界面回传的旧值不许写回配置。
    plan.runs_as = None;
    if plan.name.trim().is_empty() {
        return Err("计划需要一个名字".into());
    }
    if parse_hhmm(&plan.time).is_none() {
        return Err(format!("时间「{}」不是 HH:MM", plan.time));
    }
    if !plan.actions.any() && plan.targets.is_empty() {
        return Err("至少选一个清理动作".into());
    }
    if plan.targets.len() > 8 {
        return Err("一条计划最多 8 个目录目标".into());
    }
    // 复核窗口上限一天：再长就等于「计划从不执行」，改成关掉复核更诚实。
    if plan.review_minutes > 1440 {
        return Err("复核窗口最多 1440 分钟".into());
    }
    for target in &plan.targets {
        target_guard(&target.path)?;
        if target.older_days > 3650 {
            return Err("年龄上限 3650 天".into());
        }
    }
    // 同一个目录贴两次，真跑时会被删两遍（第二遍全是「不存在」），先去重。
    plan.targets = {
        let mut seen: Vec<String> = Vec::new();
        let mut kept: Vec<PlanTarget> = Vec::new();
        for mut target in plan.targets.drain(..) {
            target.path = target.path.trim().to_string();
            let key = target.path.to_lowercase();
            if seen.contains(&key) {
                continue;
            }
            seen.push(key);
            kept.push(target);
        }
        kept
    };
    for day in &plan.days {
        if !matches!(
            day.to_ascii_lowercase().as_str(),
            "mon" | "tue" | "wed" | "thu" | "fri" | "sat" | "sun"
        ) {
            return Err(format!("不认识的星期：{day}"));
        }
    }

    let mut file = load_file(app);
    if plan.id.trim().is_empty() {
        plan.id = format!("plan-{}", now_local().year as i64 * 100000 + rand_suffix());
        plan.last_run = None;
        plan.last_key = 0;
        file.plans.push(plan.clone());
    } else {
        let slot = file
            .plans
            .iter_mut()
            .find(|p| p.id == plan.id)
            .ok_or_else(|| format!("没有这个计划：{}", plan.id))?;
        // 保留运行痕迹，只改配置。
        plan.last_run = slot.last_run.clone();
        plan.last_key = slot.last_key;
        let before = slot.clone();
        let changed = changed_keys_of(&before, &plan);
        *slot = plan.clone();
        if !changed.is_empty() {
            // 基线取改之前那一刻的流水：写完就再也算不出「改之前什么样」。
            let now = now_secs();
            let (before_runs, before_bytes) = plan_baseline_of(&plan.id, &file.history, 7, now);
            // 还没有基线就没有可比的东西，硬记一条只会长出一堆「无法判定」。
            if before_runs > 0 {
                // 同一条计划还没认账的旧试验作废：留着它，退回时会把更晚的改动一起抹掉。
                file.plan_trials
                    .retain(|t| !(t.plan_id == plan.id && t.rolled_back_at == 0));
                let mut snapshot = before;
                snapshot.last_run = None;
                snapshot.last_key = 0;
                snapshot.runs_as = None;
                file.plan_trials.push(PlanTrial {
                    id: format!("trial-{}", rand_suffix()),
                    plan_id: plan.id.clone(),
                    plan_name: plan.name.clone(),
                    at: now,
                    changed,
                    before: snapshot,
                    before_runs,
                    before_bytes,
                    before_days: 7,
                    rolled_back_at: 0,
                    rollback_runs: 0,
                    rollback_bytes: 0,
                    rollback_by: String::new(),
                });
                if file.plan_trials.len() > 20 {
                    let cut = file.plan_trials.len() - 20;
                    file.plan_trials.drain(..cut);
                }
            }
        }
    }
    save_file(app, &file)?;
    let effect = runs_as_of(&plan).to_string();
    plan.runs_as = Some(effect);
    Ok(plan)
}

fn rand_suffix() -> i64 {
    use std::time::{SystemTime, UNIX_EPOCH};
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.subsec_nanos() as i64 % 100000)
        .unwrap_or(0)
}

pub fn remove(app: &AppHandle, id: &str) -> Result<(), String> {
    let mut file = load_file(app);
    let before = file.plans.len();
    file.plans.retain(|p| p.id != id);
    if file.plans.len() == before {
        return Err(format!("没有这个计划：{id}"));
    }
    save_file(app, &file)
}

pub fn set_enabled(app: &AppHandle, id: &str, enabled: bool) -> Result<CleanupPlan, String> {
    let mut file = load_file(app);
    let plan = file
        .plans
        .iter_mut()
        .find(|p| p.id == id)
        .ok_or_else(|| format!("没有这个计划：{id}"))?;
    plan.enabled = enabled;
    let mut updated = plan.clone();
    updated.runs_as = Some(runs_as_of(&updated).to_string());
    save_file(app, &file)?;
    Ok(updated)
}

// ------------------------------------------------------------------ 计划改动试验
//
// 「改完认没认」在计划这一层原先只到第一轮：处置回执（`watch_of`）说「没生效」，
// 然后呢？用户得自己想起改之前是什么样，再手动改回去。这一段补上后半截：
// 每次改配置留一份改动前的整份配置与基线，跑够几轮算平均对账，连弱几轮就自己退回去。

/// 判定「改完还不如改前」要连弱几轮。与收窄试验同一个数：一轮可能是偶然，
/// 三轮还是这样就是配置改错了。
pub const PLAN_TRIAL_ROUNDS: u32 = 3;

/// 一次计划配置改动：改前是什么、改前每轮清多少、改完跑成什么样。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlanTrial {
    pub id: String,
    pub plan_id: String,
    pub plan_name: String,
    /// 改动时刻（unix 秒）。
    pub at: i64,
    /// 改了哪几项（键，界面按语言包翻）。
    pub changed: Vec<String>,
    /// 改动前的整份配置：判定不认时原样退回去。
    ///
    /// 只留配置，不留 `last_run`：那一轮流水已经在 `history` 里，快照再抄一份
    /// 只会让账本肥两倍，而回退时用的是当前那轮，不是快照里那轮。
    pub before: CleanupPlan,
    /// 改动前 7 天这条计划的真实轮次与回收量（基线）。
    pub before_runs: u32,
    pub before_bytes: i64,
    pub before_days: u32,
    /// 退回的时刻（0 = 没退过）。
    #[serde(default)]
    pub rolled_back_at: i64,
    /// 退回那一刻改后跑成的样子：回执要说得清「退之前它清了多少」。
    #[serde(default)]
    pub rollback_runs: u32,
    #[serde(default)]
    pub rollback_bytes: i64,
    /// 退回是谁干的：`auto`（连弱几轮后台自己退）/ `manual`（用户点时退）。
    ///
    /// 时间轴上这两句必须分开念：一行写着「已经退回」，用户要知道是系统替他动的，
    /// 还是他自己动过、只是忘了。
    #[serde(default)]
    pub rollback_by: String,
}

/// 一次改动的结论：改前每轮多少、改后每轮多少、认不认。
#[derive(Debug, Clone, Serialize)]
pub struct PlanTrialOutcome {
    pub trial_id: String,
    pub plan_id: String,
    pub plan_name: String,
    pub at: i64,
    pub changed: Vec<String>,
    pub before_runs: u32,
    pub before_bytes: i64,
    /// 改前每轮平均；没有基线时为 0（界面只报数、不判）。
    pub before_avg: i64,
    pub new_runs: u32,
    pub new_bytes: i64,
    pub new_avg: i64,
    /// `pending` 还没跑够 / `nobaseline` 改之前也没跑过 / `better` / `steady` / `worse`
    pub verdict: String,
    pub rolled_back_at: i64,
    /// 计划是否还在：删掉的计划不再对账，也不会被「退回」复活。
    pub active: bool,
}

/// 改了哪几项。纯函数：落账与界面共用同一份口径，别一处说「改了门槛」另一处说「没改」。
///
/// 只比「会让这一轮动什么」的字段。时间、星期、名字、启用开关决定**什么时候**跑，
/// 不决定跑成什么样——为它们做试验只会把清单灌满噪声（而启用/停用本来就有自己的记账）。
/// 会改变「清什么、清多少」的那几项。
///
/// **名字、几点跑、星期几跑故意不在这里**：改名字不会让下一轮多清一个字节，
/// 把它们算成改动，改动账就会攒出一堆「改了但看不出差别」的试验，把真改动挤掉。
/// 那三项由 `change_keys_of` 归到 `cosmetic`，界面照实说「只改了名称」。
pub fn changed_keys_of(before: &CleanupPlan, after: &CleanupPlan) -> Vec<String> {
    let mut keys: Vec<String> = Vec::new();
    if before.min_bytes != after.min_bytes {
        keys.push("min_bytes".into());
    }
    if before.dry_run != after.dry_run {
        keys.push("dry_run".into());
    }
    if before.review_minutes != after.review_minutes {
        keys.push("review".into());
    }
    if before.notify != after.notify {
        keys.push("notify".into());
    }
    if before.junk_scope != after.junk_scope || before.junk_exclude != after.junk_exclude {
        keys.push("junk".into());
    }
    if actions_key(&before.actions) != actions_key(&after.actions) {
        keys.push("actions".into());
    }
    let targets = |plan: &CleanupPlan| {
        let mut rows: Vec<String> = plan
            .targets
            .iter()
            .map(|t| format!("{}@{}", t.path.trim_end_matches(['\\', '/']).to_lowercase(), t.days()))
            .collect();
        rows.sort();
        rows.join(";")
    };
    if targets(before) != targets(after) {
        keys.push("targets".into());
    }
    keys
}

/// 一次保存改了什么，分成两组交出去。
///
/// 两组的分界就是排期里定死的那条口径：**改清理行为**才算改动，会建对照试验；
/// **只是换个说法**（名字、几点跑、星期几跑）不建试验——它不影响要清什么、清多少，
/// 建成试验只会让改动账里长出一堆「无法判定」。
///
/// 以前这条口径只体现在「不比较这几个字段」上，界面上什么都不说：用户改个名字保存，
/// 改动账里一条没有，看着像没记上。所以把两组一起算出来，让界面能说出「只改了名称」。
#[derive(Debug, Clone, Serialize)]
pub struct PlanChangeKeys {
    /// 改清理行为：`min_bytes` / `dry_run` / `review` / `notify` / `junk` / `actions` / `targets`。
    pub behavior: Vec<String>,
    /// 只换说法：`name` / `time` / `days`。
    pub cosmetic: Vec<String>,
}

/// 保存前比一比：哪些算改动、哪些只是换说法。
pub fn change_keys_of(before: &CleanupPlan, after: &CleanupPlan) -> PlanChangeKeys {
    let mut cosmetic: Vec<String> = Vec::new();
    if before.name.trim() != after.name.trim() {
        cosmetic.push("name".into());
    }
    if before.time.trim() != after.time.trim() {
        cosmetic.push("time".into());
    }
    // 星期按集合比：界面里勾选的先后顺序不是配置语义，`["mon","fri"]` 与
    // `["fri","mon"]` 是同一个计划，不该因为顺序不同算成一次改动。
    let day_set = |plan: &CleanupPlan| {
        let mut rows: Vec<String> = plan
            .days
            .iter()
            .map(|d| d.trim().to_ascii_lowercase())
            .collect();
        rows.sort();
        rows.dedup();
        rows.join(",")
    };
    if day_set(before) != day_set(after) {
        cosmetic.push("days".into());
    }
    PlanChangeKeys {
        behavior: changed_keys_of(before, after),
        cosmetic,
    }
}

fn actions_key(actions: &CleanupActions) -> String {    format!(
        "{}{}{}{}{}",
        actions.temp_files as u8,
        actions.recycle_bin as u8,
        actions.thumbnail_cache as u8,
        actions.wsl_compact as u8,
        actions.system_junk as u8
    )
}

/// 一条计划在窗口里真跑过几轮、回收多少。
///
/// 试运行和被门槛挡掉的轮次不算：它们证明的是「配置说了什么」，不是「计划在干活」。
fn plan_baseline_of(plan_id: &str, runs: &[CleanupRun], days: u32, now: i64) -> (u32, i64) {
    let since = now - days as i64 * 86_400;
    let mut count = 0u32;
    let mut bytes = 0i64;
    for run in runs {
        if run.plan_id != plan_id || run.at < since || run.at > now {
            continue;
        }
        if run.dry_run || run.gated {
            continue;
        }
        count += 1;
        bytes = bytes.saturating_add(run.freed_bytes);
    }
    (count, bytes)
}

/// 所有改动试验的结论。
pub fn plan_trial_outcomes_of(
    trials: &[PlanTrial],
    runs: &[CleanupRun],
    live: &[String],
    now: i64,
) -> Vec<PlanTrialOutcome> {
    trials
        .iter()
        .map(|trial| {
            let before_avg = if trial.before_runs == 0 {
                0
            } else {
                trial.before_bytes / trial.before_runs as i64
            };
            // 改完之后真跑的轮次：试运行与被门槛挡掉的不算（它们证明不了计划在干活）。
            // 闲置 / 没提权 / 失败的一轮也不算——它们清得少与配置无关，算进均量会把结论拉偏。
            let mut new_runs = 0u32;
            let mut new_bytes = 0i64;
            for run in runs {
                if run.plan_id != trial.plan_id || run.at < trial.at || run.at > now {
                    continue;
                }
                if run.dry_run || run.gated {
                    continue;
                }
                let (blocked, failed) = run_leftovers(run);
                if !run_votes(round_is_idle(run, before_avg), blocked, failed) {
                    continue;
                }
                new_runs += 1;
                new_bytes = new_bytes.saturating_add(run.freed_bytes);
            }
            let new_avg = if new_runs == 0 { 0 } else { new_bytes / new_runs as i64 };
            let verdict = if new_runs == 0 {
                "pending"
            } else if trial.before_runs == 0 || before_avg <= 0 {
                "nobaseline"
            } else if new_avg.saturating_mul(4) >= before_avg.saturating_mul(5) {
                "better"
            } else if new_avg.saturating_mul(2) >= before_avg {
                "steady"
            } else {
                "worse"
            };
            PlanTrialOutcome {
                trial_id: trial.id.clone(),
                plan_id: trial.plan_id.clone(),
                plan_name: trial.plan_name.clone(),
                at: trial.at,
                changed: trial.changed.clone(),
                before_runs: trial.before_runs,
                before_bytes: trial.before_bytes,
                before_avg,
                new_runs,
                new_bytes,
                new_avg,
                verdict: verdict.to_string(),
                rolled_back_at: trial.rolled_back_at,
                active: live.iter().any(|id| id == &trial.plan_id),
            }
        })
        .collect()
}

/// 换完之后末尾连续几轮「不到改前一半」。
///
/// 与收窄试验同一套口径：逐轮判、只数真跑的轮，中间有一轮回到线上就清零。
pub fn plan_weak_streak_of(trial: &PlanTrial, runs: &[CleanupRun]) -> (u32, u32, i64) {
    let before_avg = if trial.before_runs == 0 {
        0
    } else {
        trial.before_bytes / trial.before_runs as i64
    };
    let mut streak = 0u32;
    let mut count = 0u32;
    let mut bytes = 0i64;
    for run in runs {
        if run.plan_id != trial.plan_id || run.at < trial.at {
            continue;
        }
        if run.dry_run || run.gated {
            continue;
        }
        count += 1;
        bytes = bytes.saturating_add(run.freed_bytes);
        let (blocked, failed) = run_leftovers(run);
        if !run_votes(round_is_idle(run, before_avg), blocked, failed) {
            // 不投票的一轮把连弱打断：三次连弱要三次「有活却没干好」，不是三次「没活」。
            streak = 0;
            continue;
        }
        if before_avg > 0 && run.freed_bytes.saturating_mul(2) < before_avg {
            streak += 1;
        } else {
            streak = 0;
        }
    }
    (streak, count, bytes)
}

/// 哪些改动该退回：连弱 N 轮、还没退过、计划还在。
pub fn plan_trial_reverts_of(
    trials: &[PlanTrial],
    runs: &[CleanupRun],
    live: &[String],
    need: u32,
) -> Vec<(PlanTrial, u32, i64)> {
    if need == 0 {
        return Vec::new();
    }
    trials
        .iter()
        .filter(|t| t.rolled_back_at == 0 && t.before_runs > 0)
        .filter(|t| live.iter().any(|id| id == &t.plan_id))
        .filter_map(|trial| {
            let (streak, count, bytes) = plan_weak_streak_of(trial, runs);
            if streak < need {
                return None;
            }
            Some((trial.clone(), count, bytes))
        })
        .collect()
}

/// 所有还没退过的改动试验（含已有结论的）：界面按 `plan_id` 挂到计划行上。
pub fn plan_trials(app: &AppHandle) -> Vec<PlanTrialOutcome> {
    let file = load_file(app);
    let live: Vec<String> = file.plans.iter().map(|p| p.id.clone()).collect();
    let mut rows = plan_trial_outcomes_of(&file.plan_trials, &file.history, &live, now_secs());
    rows.sort_by(|a, b| b.at.cmp(&a.at));
    rows
}

/// 把配置退回到改动前那份，并记下「退的时候改后跑成什么样」。
///
/// 运行痕迹（`last_run` / `last_key`）用**当前**的：退的是配置，不是「那一轮跑过」这件事。
fn restore_before(file: &mut PlanFile, trial: &PlanTrial, runs: u32, bytes: i64, at: i64) -> bool {
    let Some(slot) = file.plans.iter_mut().find(|p| p.id == trial.plan_id) else {
        return false;
    };
    let mut restored = trial.before.clone();
    restored.id = trial.plan_id.clone();
    restored.last_run = slot.last_run.clone();
    restored.last_key = slot.last_key;
    restored.runs_as = None;
    *slot = restored;
    if let Some(row) = file.plan_trials.iter_mut().find(|t| t.id == trial.id) {
        row.rolled_back_at = at;
        row.rollback_runs = runs;
        row.rollback_bytes = bytes;
    }
    true
}

/// 该退的退回去。返回退成了哪些（用来给界面报账）。
pub fn revert_plan_trials(app: &AppHandle) -> Vec<PlanTrialOutcome> {
    let mut file = load_file(app);
    if file.plan_trials.is_empty() {
        return Vec::new();
    }
    let live: Vec<String> = file.plans.iter().map(|p| p.id.clone()).collect();
    let pending = plan_trial_reverts_of(&file.plan_trials, &file.history, &live, PLAN_TRIAL_ROUNDS);
    if pending.is_empty() {
        return Vec::new();
    }
    let now = now_secs();
    let mut done = 0usize;
    for (trial, runs, bytes) in pending {
        if restore_before(&mut file, &trial, runs, bytes, now) {
            done += 1;
        }
    }
    if done == 0 {
        return Vec::new();
    }
    if let Err(err) = save_file(app, &file) {
        crate::core::scheduler::trace_step(
            &format!("plan-trial-revert-save-failed\terr={err}"),
            std::time::Duration::ZERO,
        );
        return Vec::new();
    }
    crate::core::scheduler::trace_step(
        &format!("plan-trial-revert\tdone={done}"),
        std::time::Duration::ZERO,
    );
    plan_trials(app)
}

/// 手动退回一次改动：用户自己看出来不对，先退，不等连弱三轮。
pub fn revert_plan_trial(app: &AppHandle, trial_id: &str) -> Result<bool, String> {
    let mut file = load_file(app);
    let trial = file
        .plan_trials
        .iter()
        .find(|t| t.id == trial_id)
        .cloned()
        .ok_or_else(|| format!("没有这次改动：{trial_id}"))?;
    if trial.rolled_back_at != 0 {
        return Err("这次改动已经退过了".into());
    }
    let (_, runs, bytes) = plan_weak_streak_of(&trial, &file.history);
    if !restore_before(&mut file, &trial, runs, bytes, now_secs()) {
        return Err("这条计划已经删了，配置无处可退".into());
    }
    save_file(app, &file)?;
    Ok(true)
}

// ------------------------------------------------------------------ 改动账
//
// 到 Alpha6 为止，改完认没认散在三处：规则页的收窄试验、计划页的配置试验，
// 各说各的。用户想知道「我最近改过什么、哪一处还不如改前」，得两边翻。
// 这一段把两处压成一张账：一样的字段、一样的结论词、一样一个退回出口。

/// 一次改动在统一账上的样子。
///
/// `scope` 只有两种：`skip`（规则换窄）与 `plan`（计划改配置）。两处的对账口径本来
/// 就一致（只数改后真跑的轮次、结论五档、连弱几轮才退），所以能压成一行；差别只在
/// 「改前是什么」怎么说——规则是一句话（旧规则），计划是一串键（改了几项）。
#[derive(Debug, Clone, Serialize)]
pub struct ChangeRow {
    /// `skip` / `plan`。
    pub scope: String,
    pub id: String,
    /// 改的是谁：规则的新值 / 计划名。
    pub subject: String,
    pub at: i64,
    /// 改了哪几项（只有计划用；规则固定一个 `narrow`）。
    pub changed: Vec<String>,
    /// 改前是什么（只有规则用：`kind value`）。
    pub before_text: String,
    /// `pending` / `nobaseline` / `better` / `steady` / `worse`。
    pub verdict: String,
    pub runs: u32,
    pub bytes: i64,
    /// 改前那一档的量：规则是旧规则放过量，计划是改前每轮平均。
    pub before_bytes: i64,
    pub before_runs: u32,
    pub rolled_back_at: i64,
    pub rollback_runs: u32,
    pub rollback_bytes: i64,
    /// 被改的那个东西还在不在：删掉的规则/计划不再给退回。
    pub live: bool,
    /// 能不能手动退：只有「不如改前」才给。
    pub can_revert: bool,
    /// 改动之后每一轮（最多 `CHANGE_ROUNDS_SHOWN` 轮，新的在后）。
    pub rounds: Vec<ChangeRound>,
    /// 改动之后真跑了几轮（可能比 `rounds` 多，多出来的只看数）。
    pub rounds_total: u32,
    /// 末尾连续几轮算弱——「为什么退」要能一眼看出来。
    pub weak_streak: u32,
    /// 改完之后有几轮没算数（没活 / 没提权 / 失败）：结论还悬着时得说清在等什么。
    pub unvoted: u32,
    /// 退回是谁干的：`auto` / `manual`，空 = 没退过。
    pub rollback_by: String,
}

/// 改动之后的一轮：什么时候、这一轮多少、算不算弱。
///
/// 「弱」是**逐轮**判的，不用累计：累计口径会把「一轮特别差 + 后面几轮还不错」
/// 也算成连弱，退回去就是把后面几轮白丢（DT-1736 就是这么来的）。
#[derive(Debug, Clone, Serialize)]
pub struct ChangeRound {
    pub at: i64,
    /// 这一轮的产出：规则是「新规则这一轮放过了多少」，计划是「这一轮清了多少」。
    pub bytes: i64,
    pub weak: bool,
    /// 这一轮本来就没多少可清（开跑前的预演不到改前一半）：是日子没东西给，不是配置坏了。
    pub idle: bool,
    /// 开跑前预演到的可回收量；没做预演（`forecast_ok` 为假）时是 0。
    pub planned: i64,
    /// 这一轮有几项因为没提权 / 谨慎档没动。
    pub blocked: u32,
    /// 这一轮有几项动作真失败了。
    pub failed: u32,
}

/// 时间轴最多摆几轮。再多就不是「看为什么」，而是翻流水了——那有台账页。
pub const CHANGE_ROUNDS_SHOWN: usize = 8;

/// 这一轮的旁证：有几项被权限挡住、有几项真失败。
fn run_leftovers(run: &CleanupRun) -> (u32, u32) {
    let blocked = run.leftover.total() as u32;
    let failed = run.outcomes.iter().filter(|o| !o.ok && !o.skipped).count() as u32;
    (blocked, failed)
}

/// 这一轮算不算在给配置投票：有活可干、没被挡住、没有失败。
///
/// 只有这种轮次能拿来说「改完之后清得少了」。反过来说，闲置的日子、没提权而
/// 整项跳过的日子、动作报错的日子都不投票——它们清得少是因为条件不齐，
/// 拿它们去攒连弱，退回去就是把好好的配置改坏（DT-1751）。
fn run_votes(idle: bool, blocked: u32, failed: u32) -> bool {
    !idle && blocked == 0 && failed == 0
}

/// 计划：改完之后每一轮。试运行与被门槛挡掉的不算（它们证明不了计划在干活）。
fn plan_rounds_of(trial: &PlanTrial, runs: &[CleanupRun]) -> Vec<ChangeRound> {
    let before_avg = if trial.before_runs == 0 {
        0
    } else {
        trial.before_bytes / trial.before_runs as i64
    };
    let mut rows: Vec<ChangeRound> = Vec::new();
    for run in runs {
        if run.plan_id != trial.plan_id || run.at < trial.at {
            continue;
        }
        if run.dry_run || run.gated {
            continue;
        }
        let (blocked, failed) = run_leftovers(run);
        let idle = round_is_idle(run, before_avg);
        rows.push(ChangeRound {
            at: run.at,
            bytes: run.freed_bytes,
            weak: run_votes(idle, blocked, failed)
                && before_avg > 0
                && run.freed_bytes.saturating_mul(2) < before_avg,
            idle,
            planned: if run.forecast_ok { run.forecast_bytes } else { 0 },
            blocked,
            failed,
        });
    }
    rows.sort_by(|a, b| a.at.cmp(&b.at));
    rows
}

/// 这一轮开跑前就没多少可清：预演（门槛判据同源的那份）不到改前一半。
///
/// 没做预演的轮次一律不判闲置——目录目标不在预演内，硬判会把「量不准」
/// 当成「没活」，那又会把真退化的轮次洗白。
fn round_is_idle(run: &CleanupRun, before_avg: i64) -> bool {
    run.forecast_ok && before_avg > 0 && run.forecast_bytes.saturating_mul(2) < before_avg
}

/// 规则：改完之后每一轮，取新规则这一轮放过的量。
///
/// 弱的判据与结论同源：一轮就放过「旧规则那段累计量」的整份，说明收窄根本没挡住。
fn narrow_rounds_of(trial: &NarrowTrial, runs: &[CleanupRun]) -> Vec<ChangeRound> {
    let mut rows: Vec<ChangeRound> = Vec::new();
    for run in runs {
        if run.at < trial.at {
            continue;
        }
        let mut bytes = 0i64;
        let mut hit = false;
        for skip in &run.skips {
            if skip.rule_id == trial.new_rule_id {
                bytes = bytes.saturating_add(skip.bytes as i64);
                hit = true;
            }
        }
        // 这一轮新规则一次都没命中：不是「弱」，是「没轮到它」——不许记成弱去凑连弱。
        if !hit {
            continue;
        }
        let (blocked, failed) = run_leftovers(run);
        rows.push(ChangeRound {
            at: run.at,
            bytes,
            weak: trial.old_bytes > 0 && bytes >= trial.old_bytes,
            idle: false,
            planned: 0,
            blocked,
            failed,
        });
    }
    rows.sort_by(|a, b| a.at.cmp(&b.at));
    rows
}

/// 末尾连续几轮弱。空列表 = 0。
fn weak_tail(rounds: &[ChangeRound]) -> u32 {
    let mut streak = 0u32;
    for row in rounds.iter().rev() {
        if row.weak {
            streak += 1;
        } else {
            break;
        }
    }
    streak
}

/// 只留最近几轮给界面：更早的改用 `rounds_total` 说数。
fn tail_rounds(rounds: &[ChangeRound]) -> Vec<ChangeRound> {
    let start = rounds.len().saturating_sub(CHANGE_ROUNDS_SHOWN);
    rounds[start..].to_vec()
}

fn change_row_of_narrow(
    trial: &NarrowTrial,
    outcome: &NarrowOutcome,
    runs: &[CleanupRun],
) -> ChangeRow {
    let all = narrow_rounds_of(trial, runs);
    ChangeRow {
        scope: "skip".into(),
        id: trial.id.clone(),
        subject: format!("{} {}", trial.new_kind, trial.new_value),
        at: trial.at,
        changed: vec!["narrow".into()],
        before_text: format!("{} {}", trial.old_kind, trial.old_value),
        verdict: outcome.verdict.clone(),
        runs: outcome.runs,
        bytes: outcome.new_bytes,
        before_bytes: trial.old_bytes,
        before_runs: 0,
        rolled_back_at: trial.rolled_back_at,
        rollback_runs: trial.rollback_runs,
        rollback_bytes: trial.rollback_bytes,
        live: outcome.active,
        can_revert: can_revert_change(&outcome.verdict, outcome.active, trial.rolled_back_at),
        rounds: tail_rounds(&all),
        rounds_total: all.len() as u32,
        weak_streak: weak_tail(&all),
        unvoted: all
            .iter()
            .filter(|r| !run_votes(r.idle, r.blocked, r.failed))
            .count() as u32,
        rollback_by: trial.rollback_by.clone(),
    }
}

fn change_row_of_plan(outcome: &PlanTrialOutcome, trial: &PlanTrial, runs: &[CleanupRun]) -> ChangeRow {
    let all = plan_rounds_of(trial, runs);
    ChangeRow {
        scope: "plan".into(),
        id: outcome.trial_id.clone(),
        subject: outcome.plan_name.clone(),
        at: outcome.at,
        changed: outcome.changed.clone(),
        before_text: String::new(),
        verdict: outcome.verdict.clone(),
        runs: outcome.new_runs,
        bytes: outcome.new_bytes,
        before_bytes: outcome.before_avg,
        before_runs: outcome.before_runs,
        rolled_back_at: outcome.rolled_back_at,
        rollback_runs: 0,
        rollback_bytes: 0,
        live: outcome.active,
        can_revert: can_revert_change(&outcome.verdict, outcome.active, outcome.rolled_back_at),
        rounds: tail_rounds(&all),
        rounds_total: all.len() as u32,
        weak_streak: weak_tail(&all),
        unvoted: all
            .iter()
            .filter(|r| !run_votes(r.idle, r.blocked, r.failed))
            .count() as u32,
        rollback_by: trial.rollback_by.clone(),
    }
}

/// 什么时候给「退回」：只有「不如改前」、对象还在、还没退过。
///
/// 其余三档不给：还没跑够就退等于替用户拍板，更好/持平退了是往回改坏。
fn can_revert_change(verdict: &str, live: bool, rolled_back_at: i64) -> bool {
    verdict == "worse" && live && rolled_back_at == 0
}

/// 三处改动账合成一张，新的在前。
pub fn change_rows(app: &AppHandle) -> Vec<ChangeRow> {
    let file = load_file(app);
    let live_rules: Vec<String> = crate::modules::cleanup_skip::list(app)
        .iter()
        .map(|rule| rule.id.clone())
        .collect();
    let live_plans: Vec<String> = file.plans.iter().map(|plan| plan.id.clone()).collect();
    let mut rows: Vec<ChangeRow> = Vec::new();
    for outcome in narrow_outcomes_of(&file.narrow_trials, &file.history, &live_rules) {
        if let Some(trial) = file.narrow_trials.iter().find(|t| t.id == outcome.trial_id) {
            rows.push(change_row_of_narrow(trial, &outcome, &file.history));
        }
    }
    for outcome in plan_trial_outcomes_of(&file.plan_trials, &file.history, &live_plans, now_secs()) {
        if let Some(trial) = file.plan_trials.iter().find(|t| t.id == outcome.trial_id) {
            rows.push(change_row_of_plan(&outcome, trial, &file.history));
        }
    }
    rows.sort_by(|a, b| b.at.cmp(&a.at));
    rows
}

/// 退回一次改动：按 `scope` 分派到规则或计划那套。
pub fn revert_change(app: &AppHandle, scope: &str, id: &str) -> Result<bool, String> {
    match scope {
        "skip" => rollback_narrow(app, id),
        "plan" => revert_plan_trial(app, id),
        other => Err(format!("不认识的改动类型：{other}")),
    }
}

/// 全部核对一次：两套连弱退回都跑，只回报「这一次真退掉了的」。
///
/// 必须只报这次退的：把历史退回记录一起报出来，用户会以为刚点一下退了七八处。
pub fn sweep_changes(app: &AppHandle) -> Vec<ChangeRow> {
    let before: Vec<String> = change_rows(app)
        .into_iter()
        .filter(|row| row.rolled_back_at > 0)
        .map(|row| format!("{}:{}", row.scope, row.id))
        .collect();
    revert_plan_trials(app);
    auto_rollback(app);
    change_rows(app)
        .into_iter()
        .filter(|row| {
            row.rolled_back_at > 0 && !before.iter().any(|key| *key == format!("{}:{}", row.scope, row.id))
        })
        .collect()
}

// ------------------------------------------------------------------ 按台账调整
//
// 趋势页只能指出「这个动作一直在空跑」，用户还得自己跑到计划页去关它。这一段把
// 结论变成一次点击：空转动作一键去掉，门槛按实测分位数一键设。
//
// 规矩：这里只出「建议」，写回必须由用户在界面上点。数值全部来自台账实测，
// 不拍脑袋给默认值。

/// 计划里某个动作在台账里的表现。
#[derive(Debug, Clone, Serialize, Default)]
pub struct AdvisedAction {
    pub key: String,
    /// 真实执行次数（试运行与门槛跳过都不算）。
    pub runs: usize,
    /// 真的删到东西的次数。
    pub hits: usize,
    pub bytes: i64,
    pub idle_streak: usize,
    /// 执行过 3 次以上、命中不到一半：多数轮次没有东西可清，留着只是占位。
    /// 与趋势页「命中率 < 50%」的口径一致，两处不许各说各话。
    pub drop: bool,
}

/// 一个候选门槛：设成它，窗口内会挡掉几轮。
#[derive(Debug, Clone, Serialize, Default)]
pub struct ThresholdOption {
    pub min_bytes: i64,
    pub blocks: usize,
    pub rounds: usize,
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct PlanAdvice {
    pub plan_id: String,
    pub plan_name: String,
    pub enabled: bool,
    pub dry_run: bool,
    /// 当前门槛。
    pub min_bytes: i64,
    pub rounds: usize,
    pub median_bytes: i64,
    pub options: Vec<ThresholdOption>,
    pub actions: Vec<AdvisedAction>,
    /// 跑过 3 轮以上、轮轮 0 回收。
    pub silent: bool,
}

/// 门槛只按 256 MB 的档走：给用户一个 1.37 GB 这种数没有意义。
const THRESHOLD_STEP: i64 = 256 * 1024 * 1024;

/// 最近秩分位数（输入需已升序）。
fn quantile(sorted: &[i64], pct: u32) -> i64 {
    if sorted.is_empty() {
        return 0;
    }
    let rank = (pct as usize * sorted.len()).div_ceil(100).saturating_sub(1);
    sorted[rank.min(sorted.len() - 1)]
}

/// 门槛候选：把实测轮次的下四分位 / 中位 / 上四分位各往下取到 256 MB 档。
/// 往下取而不是四舍五入——门槛比实测量松一点才挡得住「本来就不值得跑」的轮次。
fn threshold_options(rounds: &[i64]) -> Vec<ThresholdOption> {
    if rounds.is_empty() {
        return Vec::new();
    }
    let mut sorted = rounds.to_vec();
    sorted.sort_unstable();
    let mut picks: Vec<i64> = Vec::new();
    for pct in [25u32, 50, 75] {
        let value = (quantile(&sorted, pct) / THRESHOLD_STEP) * THRESHOLD_STEP;
        if value > 0 && !picks.contains(&value) {
            picks.push(value);
        }
    }
    picks.sort_unstable();
    picks
        .into_iter()
        .map(|min_bytes| ThresholdOption {
            min_bytes,
            blocks: rounds.iter().filter(|bytes| **bytes < min_bytes).count(),
            rounds: rounds.len(),
        })
        .collect()
}

fn advised_actions(entries: &[LogEntry]) -> Vec<AdvisedAction> {
    use std::collections::BTreeMap;

    let mut groups: BTreeMap<&str, Vec<&LogEntry>> = BTreeMap::new();
    for entry in entries {
        // 整轮占位行不是动作：并进分组会多出一个「整轮」动作，runs 永远 0。
        if crate::core::tally::is_run_marker(&entry.run_state) {
            continue;
        }
        groups.entry(entry.key.as_str()).or_default().push(entry);
    }
    groups
        .into_iter()
        .map(|(key, mut rows)| {
            rows.sort_by(|a, b| b.at.cmp(&a.at));
            let mut action = AdvisedAction {
                key: key.to_string(),
                ..Default::default()
            };
            for row in &rows {
                if row.skipped || row.dry_run || !row.ok {
                    continue;
                }
                action.runs += 1;
                action.bytes += row.bytes;
                if row.bytes > 0 {
                    action.hits += 1;
                }
            }
            for row in &rows {
                if row.dry_run {
                    continue;
                }
                if row.ok && !row.skipped && row.bytes > 0 {
                    break;
                }
                action.idle_streak += 1;
            }
            // 执行过 3 次以上、一半以上轮次什么都没删到：与趋势页的口径一致。
            action.drop = action.runs >= 3 && action.hits * 2 < action.runs;
            action
        })
        .collect()
}

/// 单条计划的建议。`entries` 是台账里属于它的流水（可以混着别的计划，这里自己筛）。
pub fn advice_for(plan: &CleanupPlan, entries: &[LogEntry]) -> PlanAdvice {
    use std::collections::BTreeMap;

    let plan_entries: Vec<LogEntry> = entries
        .iter()
        .filter(|e| e.source == "plan" && e.plan_id == plan.id)
        .cloned()
        .collect();

    // 一轮 = 同一 at 的一次执行，各动作的回收先加起来。
    let mut rounds: BTreeMap<i64, i64> = BTreeMap::new();
    for entry in &plan_entries {
        if entry.dry_run || entry.skipped || !entry.ok {
            continue;
        }
        *rounds.entry(entry.at).or_insert(0) += entry.bytes;
    }
    let round_bytes: Vec<i64> = rounds.into_values().collect();
    let mut sorted = round_bytes.clone();
    sorted.sort_unstable();

    let mut advice = PlanAdvice {
        plan_id: plan.id.clone(),
        plan_name: plan.name.clone(),
        enabled: plan.enabled,
        dry_run: plan.dry_run,
        min_bytes: plan.min_bytes,
        rounds: round_bytes.len(),
        median_bytes: quantile(&sorted, 50),
        options: threshold_options(&round_bytes),
        actions: advised_actions(&plan_entries),
        silent: false,
    };
    advice.silent = advice.rounds >= 3 && sorted.last().copied().unwrap_or(0) == 0;
    advice
}

/// 台账页读的调整建议：每条计划一份，窗口与趋势页一致。
pub fn advice(app: &AppHandle, weeks: u32) -> Vec<PlanAdvice> {
    let weeks = weeks.clamp(4, 52);
    let entries = cleanup_log::list(app, (weeks * 7 + 7).min(365), Some("plan"), None);
    list(app)
        .into_iter()
        .map(|plan| advice_for(&plan, &entries))
        .collect()
}

/// 按建议改一条计划。先校验再动手：参数不合法时一个字段都不许改。
fn apply_tune(
    plan: &mut CleanupPlan,
    drop_actions: &[String],
    min_bytes: Option<i64>,
) -> Result<(), String> {
    const KNOWN: [&str; 4] = ["temp_files", "recycle_bin", "thumbnail_cache", "wsl_compact"];
    for key in drop_actions {
        if !KNOWN.contains(&key.as_str()) {
            return Err(format!("不认识的动作：{key}"));
        }
    }
    if let Some(value) = min_bytes {
        if value < 0 {
            return Err("门槛不能是负数".into());
        }
    }
    for key in drop_actions {
        match key.as_str() {
            "temp_files" => plan.actions.temp_files = false,
            "recycle_bin" => plan.actions.recycle_bin = false,
            "thumbnail_cache" => plan.actions.thumbnail_cache = false,
            _ => plan.actions.wsl_compact = false,
        }
    }
    if let Some(value) = min_bytes {
        plan.min_bytes = value;
    }
    // 四个开关被删空不等于计划没活干：它还可能有目录目标。停用只看 has_work()，
    // 否则「建议去掉一个从不回收的动作」会把一条还在清目录的计划顺手关掉。
    if !plan.has_work() {
        plan.enabled = false;
    }
    Ok(())
}

/// 按建议写回计划：去掉若干动作、设一个新门槛。
///
/// 动作被去空时顺手把计划停用——留一条什么都不做的计划，只会在下次触发时白跑一趟。
pub fn tune(
    app: &AppHandle,
    id: &str,
    drop_actions: &[String],
    min_bytes: Option<i64>,
) -> Result<CleanupPlan, String> {
    let mut file = load_file(app);
    let plan = file
        .plans
        .iter_mut()
        .find(|p| p.id == id)
        .ok_or_else(|| format!("没有这个计划：{id}"))?;
    apply_tune(plan, drop_actions, min_bytes)?;
    let updated = plan.clone();
    save_file(app, &file)?;
    Ok(updated)
}

// ------------------------------------------------------------------ 按目录调整
//
// 目录体检查出「配了却白配」，处方在这里：要么把年龄线收紧到真能命中，要么干脆
// 把这处目录从计划里摘掉。只动目标，不碰计划的时间、动作和开关——除非摘完之后
// 这份计划既没有动作也没有目标，那它只剩空跑，顺手停用。

/// 把一个目录在所有计划里的年龄线改成 `older_days`；`None` 表示摘掉这处目标。
/// 返回改动条数。目录按 `resolve_folder` 归一（长名 + 大小写 + 斜杠），
/// `D:\Apps` 与 `d:/apps/` 算同一处，8.3 短名与长名也算同一处。
pub fn tune_folder_targets(
    plans: &mut [CleanupPlan],
    path: &str,
    older_days: Option<u32>,
) -> usize {
    let want = crate::core::config::resolve_folder(path);
    let mut touched = 0usize;
    for plan in plans.iter_mut() {
        match older_days {
            Some(days) => {
                let days = days.max(1);
                for target in plan.targets.iter_mut() {
                    if crate::core::config::resolve_folder(&target.path) == want
                        && target.older_days != days
                    {
                        target.older_days = days;
                        touched += 1;
                    }
                }
            }
            None => {
                let before = plan.targets.len();
                plan.targets
                    .retain(|t| crate::core::config::resolve_folder(&t.path) != want);
                touched += before - plan.targets.len();
                if plan.targets.is_empty() && !plan.actions.any() {
                    plan.enabled = false;
                }
            }
        }
    }
    touched
}

/// 改盘前留一份原件：这是用户手写的计划文件，改错了要能翻回去。
fn backup_before_tune(app: &AppHandle) {
    let Ok(dir) = app.path().app_data_dir() else {
        return;
    };
    let src = dir.join(STORE_PATH);
    if src.exists() {
        let _ = std::fs::copy(&src, dir.join("cleanup-plans.before-folder-tune.json"));
    }
}

pub fn tune_folder(app: &AppHandle, path: &str, older_days: Option<u32>) -> Result<usize, String> {
    if path.trim().is_empty() {
        return Err("目录不能为空".into());
    }
    if let Some(days) = older_days {
        if days < 1 {
            return Err("年龄线至少 1 天".into());
        }
    }
    let mut file = load_file(app);
    let touched = tune_folder_targets(&mut file.plans, path, older_days);
    if touched == 0 {
        return Ok(0);
    }
    backup_before_tune(app);
    save_file(app, &file)?;
    Ok(touched)
}

// ------------------------------------------------------------------ 执行

fn outcome(key: &str, bytes: i64, ok: bool, note: impl Into<String>) -> ActionOutcome {
    ActionOutcome {
        key: key.to_string(),
        bytes,
        ok,
        note: note.into(),
        skipped: false,
        careful: None,
    }
}

fn skipped_outcome(key: &str, note: impl Into<String>) -> ActionOutcome {
    ActionOutcome {
        key: key.to_string(),
        bytes: 0,
        ok: true,
        note: note.into(),
        skipped: true,
        careful: None,
    }
}

/// 系统占用：按计划给的范围与排除项清。
///
/// 试运行只报「可清多少」不动手；真跑时逐项删、跳过没权限的。没提权时整条
/// 记成「跳过」而不是失败——需要管理员是前提不满足，不是清理出错。
///
/// `withheld` 是无人值守时被按下没动的谨慎项数：流水里必须写明这一轮只清了安全档，
/// 否则用户下个月看台账会以为宽范围一直在生效。
fn run_system_junk(
    dry: bool,
    elevated: bool,
    grant: &crate::modules::system_junk::Grant,
    held: &JunkLeftover,
) -> (ActionOutcome, JunkLeftover) {
    let withheld = held.withheld.len();
    let held_note = if withheld > 0 {
        format!("；无人值守只清安全档，谨慎档 {withheld} 项未动")
    } else {
        String::new()
    };
    if grant.is_empty() {
        return (
            skipped_outcome(
                "system_junk",
                format!("范围 {} 下没有可清的项（都被排除了）{held_note}", grant.describe()),
            ),
            held.clone(),
        );
    }
    let scan = crate::modules::system_junk::scan_cached(elevated);
    let (estimate, unknown) = grant.estimate(&scan);
    if dry {
        let mut note = format!(
            "范围 {}：可清 {}（试运行，未删）",
            grant.describe(),
            human_bytes(estimate as i64)
        );
        if unknown > 0 {
            note.push_str(&format!("；{unknown} 项需管理员，没提权估不准"));
        }
        note.push_str(&held_note);
        // 试运行什么都没动，不产生「没清到」——不然界面上会挂着一批根本没打算清的东西。
        return (outcome("system_junk", estimate as i64, true, note), held.clone());
    }
    let done = grant.clean(elevated);
    let mut leftover = held.clone();
    leftover.skipped_admin = done.skipped_admin.clone();
    if done.touched.is_empty() {
        return (
            skipped_outcome(
                "system_junk",
                format!(
                    "范围 {} 的 {} 项都需要管理员，未提权这一轮整条跳过{held_note}",
                    grant.describe(),
                    done.skipped_admin.len()
                ),
            ),
            leftover,
        );
    }
    let mut note = format!(
        "范围 {}：删除 {} 项、{} 个条目",
        grant.describe(),
        done.touched.len(),
        done.removed
    );
    if done.failed > 0 {
        note.push_str(&format!("；{} 项没删掉（被占用或没权限）", done.failed));
    }
    if !done.skipped_admin.is_empty() {
        note.push_str(&format!(
            "；{} 项需管理员，跳过",
            done.skipped_admin.len()
        ));
    }
    note.push_str(&held_note);
    // 手动确认过的宽范围真把谨慎档动了：这一笔要跟着流水走，否则「谨慎档清过没有」
    // 只能靠界面自己猜（或去 note 里抠字符串）。
    let mut out = outcome("system_junk", done.freed as i64, true, note);
    if !done.careful.is_empty() {
        out.note.push_str(&format!(
            "；其中谨慎档 {} 项 {}",
            done.careful.len(),
            human_bytes(done.careful_bytes as i64)
        ));
        out.careful = Some(crate::modules::cleanup_log::CarefulClear {
            bytes: done.careful_bytes as i64,
            items: done.careful.len(),
            ids: done.careful,
        });
    }
    (out, leftover)
}

fn run_temp(dry: bool) -> ActionOutcome {
    // refresh() 会真走一遍 %TEMP%；这个动作被选中时这一步无法避免，因为要先
    // 知道有多少可删。走盘线程本身已降优先级（temp_files 内部处理）。
    let info = crate::modules::temp_files::refresh();
    if dry {
        return outcome(
            "temp_files",
            info.size_bytes,
            true,
            format!("{} 个文件可删（试运行，未删）", info.file_count),
        );
    }
    let result = crate::modules::temp_files::cleanup();
    outcome(
        "temp_files",
        result.freed_bytes,
        true,
        format!(
            "删除 {} 个，占用中 {} 个，太新跳过 {} 个",
            result.removed_count, result.locked_count, result.skipped_age
        ),
    )
}

fn run_recycle_bin(dry: bool) -> ActionOutcome {
    let before = match crate::modules::recycle_bin::query(true) {
        Ok(info) => info.size_bytes,
        Err(err) => {
            return outcome("recycle_bin", 0, false, format!("读取回收站失败：{err}"));
        }
    };
    if dry {
        return outcome("recycle_bin", before, true, "可清空（试运行，未删）");
    }
    match crate::modules::recycle_bin::empty() {
        // 释放量认清前清后的差；有卷被拦时如实说「没清掉」，不报成功。
        Ok(out) if out.partial => outcome(
            "recycle_bin",
            out.freed_bytes,
            false,
            format!("清掉 {} 字节，{} 没清成", out.freed_bytes, out.blocked_drives.join(" ")),
        ),
        Ok(out) => outcome(
            "recycle_bin",
            out.freed_bytes,
            true,
            format!("清空 {} 项", out.freed_items),
        ),
        Err(err) => outcome("recycle_bin", 0, false, format!("清空失败：{err}")),
    }
}

fn run_thumbnail(dry: bool) -> ActionOutcome {
    let info = match crate::modules::thumbnail_cache::scan() {
        Ok(info) => info,
        Err(err) => {
            return outcome(
                "thumbnail_cache",
                0,
                false,
                format!("扫描缩略图缓存失败：{err}"),
            );
        }
    };
    if dry {
        return outcome(
            "thumbnail_cache",
            info.size_bytes,
            true,
            format!("{} 个文件可删（试运行，未删）", info.file_count),
        );
    }
    match crate::modules::thumbnail_cache::cleanup() {
        Ok(result) => outcome(
            "thumbnail_cache",
            result.freed_bytes,
            true,
            format!(
                "删除 {} 个，占用中 {} 个",
                result.removed_count,
                result.locked_names.len()
            ),
        ),
        Err(err) => outcome("thumbnail_cache", 0, false, format!("清理失败：{err}")),
    }
}

/// 压缩所有 WSL2 发行版的 vhdx。
///
/// 压缩要先 `wsl --shutdown`，所以只要有发行版在运行就整条不做——半夜把跑着
/// 容器或构建的发行版踢掉，不是「清理」是事故。停着的发行版不唤醒去估量：
/// 真实回收量只有压缩完才知道，试运行这里只能如实说 0。
fn run_wsl_compact(dry: bool) -> ActionOutcome {
    let snapshot = crate::modules::wsl::list(false);
    if !snapshot.available {
        return outcome("wsl_compact", 0, false, "本机没有可用的 wsl.exe");
    }
    let running: Vec<&str> = snapshot
        .distros
        .iter()
        .filter(|d| d.state.eq_ignore_ascii_case("running"))
        .map(|d| d.name.as_str())
        .collect();
    if !running.is_empty() {
        return skipped_outcome(
            "wsl_compact",
            format!(
                "{} 个发行版在运行（{}），跳过：压缩要先关掉 WSL",
                running.len(),
                running.join("、")
            ),
        );
    }
    let targets: Vec<&str> = snapshot
        .distros
        .iter()
        .filter(|d| d.version >= 2)
        .map(|d| d.name.as_str())
        .collect();
    if targets.is_empty() {
        return skipped_outcome("wsl_compact", "没有 WSL2 发行版");
    }
    if dry {
        return outcome(
            "wsl_compact",
            0,
            true,
            format!(
                "{} 个发行版可压缩（试运行：停着的发行版无法预估回收量，压缩后才知）",
                targets.len()
            ),
        );
    }
    let mut freed = 0i64;
    let mut done = Vec::new();
    let mut failed = Vec::new();
    for name in targets {
        match crate::modules::wsl::compact(name) {
            Ok(result) => {
                freed += result.freed_bytes;
                done.push(format!("{name} {}", human_bytes(result.freed_bytes)));
            }
            Err(err) => failed.push(format!("{name}: {err}")),
        }
    }
    let mut note = format!("已压缩 {}", done.join("、"));
    if !failed.is_empty() {
        note.push_str(&format!("；失败 {}", failed.join("；")));
    }
    outcome("wsl_compact", freed, failed.is_empty(), note)
}

/// 规则引擎触发时用的入口：把一次「目录超阈值」备成待确认批次。
///
/// 和清理计划走完全相同的一套：量一遍、冻切点、进 pending、等窗口。
/// 差别只有来源——不是某条计划到点，而是某条规则命中了阈值。`plan_id`
/// 用 `rule:<id>` 的形式，历史与台账都能追到是哪条规则。
pub fn stage_folder(
    app: &AppHandle,
    path: &str,
    older_days: u32,
    plan_id: &str,
    label: &str,
    review_minutes: u32,
) -> Result<PendingBatch, String> {
    target_guard(path)?;
    let days = older_days.clamp(1, 3650);
    let wanted = path.trim().to_string();
    // 同一来源还在等的批次直接沿用——**在走目录之前**判断。反过来的写法（先
    // stage_targets 再看有没有在等）会让每次规则巡检都把整个目录重走一遍：
    // 真机 `D:\Apps` 一次 2.4 秒、8.7 万文件，每 5 分钟白跑一次。
    {
        let file = load_file(app);
        let current = now_ms() / 1000;
        if let Some(existing) = file
            .pending
            .iter()
            .find(|b| {
                b.plan_id == plan_id
                    && b.due_at > current
                    && b.targets.iter().any(|t| t.path == wanted)
            })
            .cloned()
        {
            return Ok(existing);
        }
    }
    let plan = CleanupPlan {
        id: plan_id.to_string(),
        name: label.to_string(),
        days: Vec::new(),
        time: "00:00".into(),
        actions: CleanupActions::default(),
        enabled: true,
        last_run: None,
        last_key: 0,
        min_bytes: 0,
        notify: true,
        dry_run: false,
        targets: vec![PlanTarget {
            path: path.trim().to_string(),
            older_days: days,
        }],
        review_minutes,
        runs_as: None,
        junk_scope: None,
        junk_exclude: Vec::new(),
    };
    let ms = now_ms();
    let junk = plan.junk_grant();
    let (batch, _) = stage_targets(
        &plan,
        ms,
        review_minutes as i64 * 60,
        &junk,
        &JunkLeftover::default(),
    );
    let mut file = load_file(app);
    // 同一来源重复触发不要堆成两批：窗口里已经在等的，直接沿用。
    if let Some(existing) = file
        .pending
        .iter()
        .find(|b| b.plan_id == plan_id && b.targets.iter().any(|t| t.path == path.trim()))
        .cloned()
    {
        return Ok(existing);
    }
    file.pending.push(batch.clone());
    save_file(app, &file)?;
    Ok(batch)
}

/// 一次「如果按这条年龄线收，现在能收到什么」的读数。
#[derive(Debug, Clone, Serialize)]
pub struct FolderPreview {
    pub path: String,
    pub older_days: u32,
    /// 这条年龄线眼下能覆盖的文件数与字节数（试运行口径，什么都不删）。
    pub files: u64,
    pub bytes: i64,
    /// 面向用户的一句话，含目录尾名与天龄口径。
    pub note: String,
    /// 目录本身能不能读；不可读时 note 里写原因。
    pub ok: bool,
    /// 这一趟被排除规则挡住的东西（按规则聚好）。
    pub skips: Vec<SkipHit>,
}

/// 按年龄线预演一个目录：**不写盘、不建批次、不删任何文件**。
///
/// 处置区要回答的是「把年龄线改成 7 天，到底能收到东西吗」。没有这一步，用户改完
/// 只能等下一轮调度，第二天才发现仍然空跑。这里走的是真正执行时用的那次遍历
/// （`run_target_at` 的干跑分支），所以预览数与真正备批的数同源，不是另算一套。
pub fn preview_target_at(
    path: &str,
    older_days: u32,
    now_ms: i64,
) -> Result<FolderPreview, String> {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return Err("目录路径为空".into());
    }
    let days = older_days.clamp(1, 3650);
    target_guard(trimmed)?;
    let target = PlanTarget {
        path: trimmed.to_string(),
        older_days: days,
    };
    // 走「完整那一趟」：可删量与「放过了谁」必须是同一次遍历的读数，
    // 否则单子上的两个数说的是两个时刻的盘面。
    let pass = run_target_cutoff_full(&target, true, now_ms - days as i64 * 24 * 60 * 60 * 1000);
    let out = pass.outcome;
    Ok(FolderPreview {
        path: trimmed.to_string(),
        older_days: days,
        files: files_in_note(&out.note),
        bytes: out.bytes.max(0),
        ok: out.ok,
        skips: pass.skips,
        note: out.note,
    })
}

/// 同上，按当前时刻。谁都不写盘，调用它没有副作用。
pub fn preview_target(path: &str, older_days: u32) -> Result<FolderPreview, String> {
    preview_target_at(path, older_days, now_ms())
}

/// 校验一个目录目标。写入计划、执行计划两处都调它——用户能改 JSON，
/// 守卫不能只活在前端或只在写入那一刻。
pub fn target_guard(path: &str) -> Result<(), String> {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return Err("目录路径为空".into());
    }
    let dir = std::path::Path::new(trimmed);
    if !dir.is_absolute() {
        return Err("目录必须是绝对路径".into());
    }
    if crate::modules::large_files::is_volume_root(dir) {
        return Err("不能把整个盘符设为清理目标".into());
    }
    if let Some(name) = crate::modules::large_files::protected_dir_name(dir) {
        return Err(format!("{name} 是系统目录，不能设为清理目标"));
    }
    match std::fs::metadata(dir) {
        Ok(meta) if meta.is_dir() => Ok(()),
        Ok(_) => Err("这不是一个文件夹".into()),
        Err(_) => Err("文件夹已经不存在了".into()),
    }
}

struct TargetWalk {
    files: u64,
    bytes: u64,
    truncated: bool,
    /// 因为排除规则而没进删除清单的文件数。必须报出来：不报，用户只会看到
    /// 「这一轮怎么少删了」。
    skipped: u64,
    /// 放过的东西按规则归好：谁挡的、挡了几个、多少字节、前几条路径。
    ///
    /// 只有总数等于第二处「只能信不能查」——规则万一设宽了，用户看着「放过 11 个」
    /// 也认不出那是 `.iso` 还是自己三年前建的备份目录。
    skip_hits: Vec<SkipHit>,
}

/// 走一遍目录，收「够老」的文件。符号链接不跟随、只收文件；返回的路径按
/// 发现顺序，删除阶段仍会逐个复查。
fn collect_old_files(
    dir: &std::path::Path,
    cutoff_ms: i64,
    out: &mut Vec<(std::path::PathBuf, u64)>,
    walk: &mut TargetWalk,
    skips: &crate::modules::cleanup_skip::SkipSet,
) {
    let Ok(read) = std::fs::read_dir(dir) else {
        return;
    };
    for item in read.flatten() {
        if walk.truncated {
            return;
        }
        let path = item.path();
        let Ok(kind) = item.file_type() else {
            continue;
        };
        if kind.is_symlink() {
            continue;
        }
        if kind.is_dir() {
            collect_old_files(&path, cutoff_ms, out, walk, skips);
            continue;
        }
        if !kind.is_file() {
            continue;
        }
        let Ok(meta) = item.metadata() else {
            continue;
        };
        walk.files += 1;
        if walk.files > TARGET_MAX_FILES {
            walk.truncated = true;
            return;
        }
        if let Some(matched) = skips.hit(&path) {
            walk.skipped += 1;
            remember_skip(&mut walk.skip_hits, &matched, &path, meta.len());
            continue;
        }
        let modified = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0);
        if modified > cutoff_ms {
            continue;
        }
        walk.bytes = walk.bytes.saturating_add(meta.len());
        out.push((path, meta.len()));
    }
}

/// 一条排除规则在这一趟里挡下了什么。
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct SkipHit {
    pub rule_id: String,
    /// `folder` / `ext` / `name`。
    pub kind: String,
    pub value: String,
    pub files: u64,
    pub bytes: u64,
    /// 前几条具体路径：用户得认出「是不是我要留的那些」。
    pub samples: Vec<String>,
}

/// 一条规则最多记几条样例路径。够认出是什么，也不至于把流水撑大。
const SKIP_SAMPLES: usize = 3;

fn remember_skip(
    hits: &mut Vec<SkipHit>,
    matched: &crate::modules::cleanup_skip::SkipMatch,
    path: &std::path::Path,
    size: u64,
) {
    if let Some(row) = hits.iter_mut().find(|row| row.rule_id == matched.rule_id) {
        row.files += 1;
        row.bytes = row.bytes.saturating_add(size);
        if row.samples.len() < SKIP_SAMPLES {
            row.samples.push(path.to_string_lossy().to_string());
        }
        return;
    }
    hits.push(SkipHit {
        rule_id: matched.rule_id.clone(),
        kind: matched.kind.clone(),
        value: matched.value.clone(),
        files: 1,
        bytes: size,
        samples: vec![path.to_string_lossy().to_string()],
    });
}

/// 按「挡住了多少字节」排：用户先要看的是那条把大头挡住的规则。
fn ranked_skips(mut hits: Vec<SkipHit>) -> Vec<SkipHit> {
    hits.sort_by(|a, b| {
        b.bytes
            .cmp(&a.bytes)
            .then(b.files.cmp(&a.files))
            .then(a.value.cmp(&b.value))
    });
    hits
}

/// 一条规则在窗口里实际放过了多少。规则不会自己说话，得从流水里把它捞出来。
#[derive(Debug, Clone, Serialize)]
pub struct SkipAuditRow {
    pub rule_id: String,
    pub kind: String,
    pub value: String,
    pub files: u64,
    pub bytes: i64,
    /// 窗口里命中过它的轮数。
    pub runs: u32,
    /// 最后一次命中的时刻（unix 秒）；没命中为 0。
    pub last_at: i64,
    /// `stale` 放过的量已经大到该问一句「是不是写宽了」/ `active` 在用 /
    /// `idle` 窗口里一次都没命中。
    pub verdict: String,
    /// 窗口里捞到的几条具体路径（去重、最多 5 条）：收窄建议只能从实物长出来。
    pub samples: Vec<String>,
    /// 能说出「收窄成哪一条」时给一条具体建议；说不出来就是 `None`，别硬凑。
    pub narrow: Option<SkipNarrow>,
}

/// 一条更窄的规则：`kind` / `value` 直接能喂给 `cleanup_skip::add`。
///
/// `why` 是理由键（`ext` 样例多数是同一个扩展名 / `parent` 样例都在同一个子目录），
/// 界面按语言包翻译，不要在结构里塞中文句子。
#[derive(Debug, Clone, Serialize)]
pub struct SkipNarrow {
    pub kind: String,
    pub value: String,
    pub why: String,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct SkipAudit {
    pub days: u32,
    pub rows: Vec<SkipAuditRow>,
    pub files: u64,
    pub bytes: i64,
    /// 其中判成 `stale` 的条数。
    pub stale: usize,
    /// 判 `stale` 的量线（字节）：界面直接引用，别自己再写一个数。
    pub limit_bytes: i64,
}

/// 「放过这么多还没清过，就该问一句」。1 GB 刻意选低：排除规则通常用来保住几份备份
/// 或几个镜像，一条规则一个月放掉 1 GB 以上，要么它盖住了一个正在长的地方，要么
/// 它盖住的东西早就不需要留了——两种都该让人看一眼。
pub const SKIP_STALE_BYTES: i64 = 1 << 30;

/// 一次「改成这样」：旧规则换成新规则的那一刻，以及旧规则当时放过了多少。
///
/// 为什么不只记时间戳：换窄之后要能回答「有没有变好」，必须有基线；基线只能在换的
/// 那一刻取——事后旧规则已经删了，读数再也拿不到。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NarrowTrial {
    pub id: String,
    pub at: i64,
    pub old_kind: String,
    pub old_value: String,
    pub new_kind: String,
    pub new_value: String,
    pub new_rule_id: String,
    pub old_files: u64,
    pub old_bytes: i64,
    pub old_days: u32,
    /// 自动退回的时刻（unix 秒）：0 表示还在追、没退过。
    ///
    /// 退了也不删这一笔：回执要回答「曾经换过什么、为什么退回来」。删掉就又变成
    /// 「规则自己变了，没人知道为什么」。
    #[serde(default)]
    pub rolled_back_at: i64,
    /// 退回后旧规则是否已被别的现行规则盖住（有就不再重复添加一条）。
    #[serde(default)]
    pub rollback_handover: Option<String>,
    /// 退回那一刻新规则累计放过的量：回执要说清「退之前它挡了多少」。
    #[serde(default)]
    pub rollback_bytes: i64,
    /// 退回那一刻新规则命中过的轮数。
    #[serde(default)]
    pub rollback_runs: u32,
    /// 退回是谁干的：`auto` 还是 `manual`（时间轴上要分得清）。
    #[serde(default)]
    pub rollback_by: String,
}

/// 换规则之后的回执：新规则在接下来的轮次里放过了多少，这几轮一共清掉了多少。
#[derive(Debug, Clone, Serialize)]
pub struct NarrowOutcome {
    pub trial_id: String,
    pub new_rule_id: String,
    pub old_kind: String,
    pub old_value: String,
    pub new_kind: String,
    pub new_value: String,
    pub old_files: u64,
    pub old_bytes: i64,
    pub new_files: u64,
    pub new_bytes: i64,
    /// 换过之后跑过的轮数（新规则实际命中过的轮数）。
    pub runs: u32,
    /// 这几轮执行一共回收了多少（整轮的数，不是单条规则的）。
    pub freed_bytes: i64,
    /// `pending` 还没跑过 / `better` 放过量降到四分之一以下 /
    /// `steady` 有降但不多 / `worse` 反而放过更多。
    pub verdict: String,
    /// 新规则是否还在：被删掉的试验不再给回滚（回滚会把旧规则凭空加回来）。
    pub active: bool,
}

/// 换规则之后的结论：只看「换完之后」的轮次，且只认那条新规则自己的命中。
///
/// 纯函数，`live` 是当前还存在的规则 id：结论必须能在测试里用固定数据复现，
/// 否则「换窄有没有用」就只能靠用户自己盯着看几轮。
pub fn narrow_outcomes_of(
    trials: &[NarrowTrial],
    runs: &[CleanupRun],
    live: &[String],
) -> Vec<NarrowOutcome> {
    trials
        .iter()
        .map(|trial| {
            let mut new_files = 0u64;
            let mut new_bytes = 0i64;
            let mut hit_runs = 0u32;
            let mut freed = 0i64;
            for run in runs {
                if run.at < trial.at {
                    continue;
                }
                freed = freed.saturating_add(run.freed_bytes);
                for hit in &run.skips {
                    if hit.rule_id == trial.new_rule_id {
                        new_files = new_files.saturating_add(hit.files);
                        new_bytes = new_bytes.saturating_add(hit.bytes as i64);
                        hit_runs += 1;
                    }
                }
            }
            let verdict = if hit_runs == 0 {
                "pending"
            } else if trial.old_bytes > 0 && new_bytes > trial.old_bytes {
                "worse"
            } else if trial.old_bytes > 0 && new_bytes.saturating_mul(4) <= trial.old_bytes {
                "better"
            } else {
                "steady"
            };
            NarrowOutcome {
                trial_id: trial.id.clone(),
                new_rule_id: trial.new_rule_id.clone(),
                old_kind: trial.old_kind.clone(),
                old_value: trial.old_value.clone(),
                new_kind: trial.new_kind.clone(),
                new_value: trial.new_value.clone(),
                old_files: trial.old_files,
                old_bytes: trial.old_bytes,
                new_files,
                new_bytes,
                runs: hit_runs,
                freed_bytes: freed,
                verdict: verdict.to_string(),
                active: live.iter().any(|id| id == &trial.new_rule_id),
            }
        })
        .collect()
}

/// 连跑几轮都更糟才算「换窄失败」。3 轮：一轮可能只是那天下来了几个大包，
/// 两轮还可能是同一个包被算两次，第三轮仍然更宽就该退回去——再拖下去，挡住的
/// 东西一直在长，而用户以为规则已经收窄了。
pub const NARROW_WORSE_ROUNDS: u32 = 3;

/// 一次自动退回的判定：谁该退、退到哪一条、凭什么退。
#[derive(Debug, Clone, Serialize)]
pub struct AutoRollback {
    pub trial_id: String,
    pub new_rule_id: String,
    pub old_kind: String,
    pub old_value: String,
    pub new_kind: String,
    pub new_value: String,
    /// 旧规则换掉之前 7 天放过的量（基线）。
    pub old_bytes: i64,
    /// 判定那一刻新规则累计放过的量。
    pub new_bytes: i64,
    /// 判定那一刻新规则命中过的轮数。
    pub runs: u32,
    /// 末尾连续几轮都超过基线。
    pub streak: u32,
}

/// 换完之后末尾连续几轮「这一轮自己放过的量就超过旧规则 7 天的基线」。
///
/// 逐轮判、不累计：某一轮新规则单独放过的量已经超过旧规则一整周放过的东西，这一轮
/// 就是实打实的「更宽」；累计口径永远只增不减，涨上去就再也回不来，「连续」也就没意义了。
/// 只数命中的轮（没命中说明那一刻没有东西可挡，不能当变宽的证据），中间有一轮回到
/// 线下就清零——要看的是「越来越宽」的趋势，不是「一共宽过几次」。
pub fn worse_streak_of(trial: &NarrowTrial, runs: &[CleanupRun]) -> (u32, i64, u32) {
    let mut cum = 0i64;
    let mut streak = 0u32;
    let mut hit_runs = 0u32;
    for run in runs {
        if run.at < trial.at {
            continue;
        }
        let mut hit = 0i64;
        for h in &run.skips {
            if h.rule_id == trial.new_rule_id {
                hit = hit.saturating_add(h.bytes as i64);
            }
        }
        if hit == 0 {
            continue;
        }
        hit_runs += 1;
        cum = cum.saturating_add(hit);
        if trial.old_bytes > 0 && hit > trial.old_bytes {
            streak += 1;
        } else {
            streak = 0;
        }
    }
    (streak, cum, hit_runs)
}

/// 哪些换窄值得自动退回。纯函数：判定必须能用固定流水在测试里复现。
pub fn auto_rollback_of(
    trials: &[NarrowTrial],
    runs: &[CleanupRun],
    live: &[String],
    need: u32,
) -> Vec<AutoRollback> {
    if need == 0 {
        return Vec::new();
    }
    trials
        .iter()
        .filter(|t| t.rolled_back_at == 0)
        // 新规则已经被用户删了：没有可退的东西，也不该把旧规则凭空加回来。
        .filter(|t| live.iter().any(|id| id == &t.new_rule_id))
        .filter_map(|trial| {
            let (streak, new_bytes, hits) = worse_streak_of(trial, runs);
            if streak < need {
                return None;
            }
            Some(AutoRollback {
                trial_id: trial.id.clone(),
                new_rule_id: trial.new_rule_id.clone(),
                old_kind: trial.old_kind.clone(),
                old_value: trial.old_value.clone(),
                new_kind: trial.new_kind.clone(),
                new_value: trial.new_value.clone(),
                old_bytes: trial.old_bytes,
                new_bytes,
                runs: hits,
                streak,
            })
        })
        .collect()
}

/// 自动退回的回执：仪表盘和规则页要说得出「它自己退回来了、凭什么」。
#[derive(Debug, Clone, Serialize)]
pub struct NarrowReceipt {
    pub trial_id: String,
    /// 退回时刻（unix 秒）。
    pub at: i64,
    pub old_kind: String,
    pub old_value: String,
    pub new_kind: String,
    pub new_value: String,
    pub old_bytes: i64,
    pub new_bytes: i64,
    pub runs: u32,
    /// 旧规则已被哪条现行规则盖住（有就不重复添加）。
    pub handover: Option<String>,
}

/// 已经退过的那些换窄，新的在前。
pub fn narrow_receipts(app: &AppHandle) -> Vec<NarrowReceipt> {
    let file = load_file(app);
    let mut rows: Vec<NarrowReceipt> = file
        .narrow_trials
        .iter()
        .filter(|t| t.rolled_back_at > 0)
        .map(|t| NarrowReceipt {
            trial_id: t.id.clone(),
            at: t.rolled_back_at,
            old_kind: t.old_kind.clone(),
            old_value: t.old_value.clone(),
            new_kind: t.new_kind.clone(),
            new_value: t.new_value.clone(),
            old_bytes: t.old_bytes,
            new_bytes: t.rollback_bytes,
            runs: t.rollback_runs,
            handover: t.rollback_handover.clone(),
        })
        .collect();
    rows.sort_by(|a, b| b.at.cmp(&a.at));
    rows
}

/// 把该退的收窄退回去：撤新规则、按需把旧规则加回来、账本上写清「为什么退」。
///
/// 旧规则已经被同一条现行规则盖住就不再重复加——规则清单里冒出两条一模一样的，
/// 用户第一反应是「怎么又多了这条」，而不是「它替我接管了」。
pub fn auto_rollback(app: &AppHandle) -> Vec<NarrowReceipt> {
    let mut file = load_file(app);
    if file.narrow_trials.is_empty() {
        return Vec::new();
    }
    let live: Vec<String> = crate::modules::cleanup_skip::list(app)
        .into_iter()
        .map(|r| r.id)
        .collect();
    let pending = auto_rollback_of(&file.narrow_trials, &file.history, &live, NARROW_WORSE_ROUNDS);
    if pending.is_empty() {
        return Vec::new();
    }
    let now = now_secs();
    let mut done: Vec<NarrowReceipt> = Vec::new();
    for row in pending {
        if let Err(err) = crate::modules::cleanup_skip::remove(app, &row.new_rule_id) {
            crate::core::scheduler::trace_step(
                &format!("narrow-rollback-failed\trule={}\terr={err}", row.new_rule_id),
                std::time::Duration::ZERO,
            );
            continue;
        }
        let handover = crate::modules::cleanup_skip::list(app)
            .into_iter()
            .find(|r| r.kind == row.old_kind && r.value.eq_ignore_ascii_case(&row.old_value))
            .map(|r| r.id);
        if handover.is_none() {
            if let Err(err) =
                crate::modules::cleanup_skip::add(app, &row.old_kind, &row.old_value, "")
            {
                // 旧规则加不回来就把新的加回去：宁可维持原样，也不留一块「什么都不挡」的真空。
                let _ = crate::modules::cleanup_skip::add(app, &row.new_kind, &row.new_value, "");
                crate::core::scheduler::trace_step(
                    &format!("narrow-rollback-add-failed\tvalue={}\terr={err}", row.old_value),
                    std::time::Duration::ZERO,
                );
                continue;
            }
        }
        let receipt = NarrowReceipt {
            trial_id: row.trial_id.clone(),
            at: now,
            old_kind: row.old_kind.clone(),
            old_value: row.old_value.clone(),
            new_kind: row.new_kind.clone(),
            new_value: row.new_value.clone(),
            old_bytes: row.old_bytes,
            new_bytes: row.new_bytes,
            runs: row.runs,
            handover,
        };
        if let Some(t) = file.narrow_trials.iter_mut().find(|t| t.id == row.trial_id) {
            t.rolled_back_at = now;
            t.rollback_by = "auto".into();
            t.rollback_handover = receipt.handover.clone();
            t.rollback_bytes = row.new_bytes;
            t.rollback_runs = row.runs;
        }
        done.push(receipt);
    }
    if !done.is_empty() {
        match save_file(app, &file) {
            Ok(()) => {
                crate::core::scheduler::trace_step(
                    &format!("narrow-rollback\tdone={}", done.len()),
                    std::time::Duration::ZERO,
                );
            }
            Err(err) => {
                crate::core::scheduler::trace_step(
                    &format!("narrow-rollback-save-failed\terr={err}"),
                    std::time::Duration::ZERO,
                );
                return Vec::new();
            }
        }
    }
    done
}

/// 换等价于「删旧的 + 加新的 + 记一笔账」的一次事务。
///
/// 顺序是**先加新的、再删旧的**：反过来的话，新规则要是加不进去（值不合法、磁盘满），
/// 用户原来的规则就白白丢了。删旧失败时把新的撤回，绝不留两条同时生效。
pub fn begin_narrow(
    app: &AppHandle,
    rule_id: &str,
    kind: &str,
    value: &str,
) -> Result<NarrowOutcome, String> {
    let rules = crate::modules::cleanup_skip::list(app);
    let old = rules
        .iter()
        .find(|r| r.id == rule_id)
        .cloned()
        .ok_or_else(|| format!("没有这条规则：{rule_id}"))?;
    if old.kind == kind && old.value.eq_ignore_ascii_case(value) {
        return Err("新旧规则一样宽，那就不算收窄了".into());
    }
    // 基线在换的这一刻取：旧规则一删，它的放过量就再也查不到了。
    let audit = skip_audit(app, 7);
    let (old_files, old_bytes) = audit
        .rows
        .iter()
        .find(|r| r.rule_id == rule_id)
        .map(|r| (r.files, r.bytes))
        .unwrap_or((0, 0));
    let old_days = audit.days;

    let fresh = crate::modules::cleanup_skip::add(app, kind, value, "")?;
    if let Err(err) = crate::modules::cleanup_skip::remove(app, rule_id) {
        let _ = crate::modules::cleanup_skip::remove(app, &fresh.id);
        return Err(err);
    }

    let trial = NarrowTrial {
        id: format!("narrow-{}", rand_suffix()),
        at: now_secs(),
        old_kind: old.kind,
        old_value: old.value,
        new_kind: fresh.kind.clone(),
        new_value: fresh.value.clone(),
        new_rule_id: fresh.id.clone(),
        old_files,
        old_bytes,
        old_days,
        rolled_back_at: 0,
        rollback_handover: None,
        rollback_bytes: 0,
        rollback_runs: 0,
        rollback_by: String::new(),
    };
    let mut file = load_file(app);
    file.narrow_trials.push(trial.clone());
    if file.narrow_trials.len() > 20 {
        let cut = file.narrow_trials.len() - 20;
        file.narrow_trials.drain(..cut);
    }
    save_file(app, &file)?;

    let live: Vec<String> = crate::modules::cleanup_skip::list(app)
        .into_iter()
        .map(|r| r.id)
        .collect();
    narrow_outcomes_of(&[trial], &file.history, &live)
        .into_iter()
        .next()
        .ok_or_else(|| "换规则后没能算出结论".to_string())
}

/// 所有还没有结论的换规则记录（含已经有结论的）：界面按 `new_rule_id` 挂到规则行上。
pub fn narrow_outcomes(app: &AppHandle) -> Vec<NarrowOutcome> {
    let file = load_file(app);
    let live: Vec<String> = crate::modules::cleanup_skip::list(app)
        .into_iter()
        .map(|r| r.id)
        .collect();
    narrow_outcomes_of(&file.narrow_trials, &file.history, &live)
}

/// 回滚：撤掉新规则、把旧规则加回来、账本里删掉这一笔。
///
/// 任一步失败都不动账本，留着记录下次还能再试——半途失败还抹掉记录，用户就再也不知道
/// 自己换过什么了。
pub fn rollback_narrow(app: &AppHandle, trial_id: &str) -> Result<bool, String> {
    let mut file = load_file(app);
    let trial = file
        .narrow_trials
        .iter()
        .find(|t| t.id == trial_id)
        .cloned()
        .ok_or_else(|| format!("没有这次换规则：{trial_id}"))?;
    let live = crate::modules::cleanup_skip::list(app);
    if live.iter().any(|r| r.id == trial.new_rule_id) {
        crate::modules::cleanup_skip::remove(app, &trial.new_rule_id)?;
    }
    // 旧规则可能已经被别的现行规则盖住：那就沿用那一条，不再加一条一模一样的。
    let handover = live
        .iter()
        .find(|r| r.kind == trial.old_kind && r.value.eq_ignore_ascii_case(&trial.old_value))
        .map(|r| r.id.clone());
    if handover.is_none() {
        crate::modules::cleanup_skip::add(app, &trial.old_kind, &trial.old_value, "")?;
    }
    let live_ids: Vec<String> = live.iter().map(|r| r.id.clone()).collect();
    let spent = narrow_outcomes_of(std::slice::from_ref(&trial), &file.history, &live_ids)
        .into_iter()
        .next();
    // 账不删、只写「退过」：删了这笔，规则清单里就看不到「换过又退回来」的来路。
    if let Some(row) = file.narrow_trials.iter_mut().find(|t| t.id == trial_id) {
        row.rolled_back_at = now_secs();
        row.rollback_by = "manual".into();
        row.rollback_handover = handover;
        row.rollback_bytes = spent.as_ref().map(|o| o.new_bytes).unwrap_or(0);
        row.rollback_runs = spent.as_ref().map(|o| o.runs).unwrap_or(0);
    }
    save_file(app, &file)?;
    Ok(true)
}

/// 从样例里找出「更窄的一条」。
///
/// 两条判据，按优先级：先看扩展名（样例三分之二以上是同一个扩展名 → 换成 ext 规则），
/// 再看共同的父目录（样例都在同一个子目录里 → 把规则收到那个子目录）。都不成立就返回
/// `None`——说不出比原规则更窄的一条时，宁可不说，也不要给一条其实一样宽的规则。
pub fn narrow_of(kind: &str, value: &str, samples: &[String]) -> Option<SkipNarrow> {
    // 扩展名 / 名字片段本来就窄；只有整目录规则会宽。
    if kind != "folder" || samples.len() < 2 {
        return None;
    }
    let trim = |s: &str| s.trim_end_matches(['\\', '/']).to_string();
    let rule_dir = trim(value).to_lowercase();

    // 一、扩展名占多数。
    let mut exts: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    for sample in samples {
        if let Some(ext) = std::path::Path::new(sample).extension() {
            let key = format!(".{}", ext.to_string_lossy().to_lowercase());
            *exts.entry(key).or_insert(0) += 1;
        }
    }
    if let Some((ext, count)) = exts.into_iter().max_by_key(|(_, n)| *n) {
        // 2/3 以上算「多数」：3 条里 2 条、5 条里 4 条都过，2 条里 1 条不过。
        if count >= 2 && count * 3 >= samples.len() * 2 {
            return Some(SkipNarrow {
                kind: "ext".into(),
                value: ext,
                why: "ext".into(),
            });
        }
    }

    // 二、共同的父目录。
    let mut parents: Vec<String> = Vec::new();
    for sample in samples {
        let parent = std::path::Path::new(sample)
            .parent()
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_default();
        if parent.is_empty() {
            return None;
        }
        let lower = trim(&parent).to_lowercase();
        if !parents.iter().any(|p| p == &lower) {
            parents.push(lower);
        }
    }
    if parents.len() == 1 {
        let only = &parents[0];
        // 父目录就是规则本身 → 没有更窄，别把「同一条」包装成建议。
        if only != &rule_dir {
            // 用原样大小写的那一条（样例里的写法），不要回吐全小写路径。
            let shown = samples
                .iter()
                .filter_map(|s| std::path::Path::new(s).parent())
                .map(|p| p.to_string_lossy().to_string())
                .find(|p| trim(p).to_lowercase() == *only)?;
            return Some(SkipNarrow {
                kind: "folder".into(),
                value: shown,
                why: "parent".into(),
            });
        }
    }
    None
}

/// 从流水里统计每条规则实际放过了多少。
///
/// 纯函数：规则、流水、窗口、`now` 全部由调用方给。审计结论必须能在测试里用固定
/// 数据复现，否则「这条规则是不是写宽了」就只能靠真机跑一个月才知道。
pub fn audit_of(
    rules: &[crate::modules::cleanup_skip::SkipRule],
    runs: &[CleanupRun],
    days: u32,
    now: i64,
) -> SkipAudit {
    let days = days.clamp(1, 90);
    let since = now - days as i64 * 24 * 60 * 60;
    #[derive(Default, Clone)]
    struct Acc {
        files: u64,
        bytes: i64,
        runs: u32,
        last_at: i64,
        samples: Vec<String>,
    }
    /// 收窄建议最多看几条样例：再多也只是重复同一件事，还会把界面撑宽。
    const AUDIT_SAMPLES: usize = 5;
    let mut acc: std::collections::HashMap<&str, Acc> = std::collections::HashMap::new();
    for run in runs {
        if run.at < since {
            continue;
        }
        for hit in &run.skips {
            let slot = acc.entry(hit.rule_id.as_str()).or_insert_with(Acc::default);
            slot.files = slot.files.saturating_add(hit.files);
            slot.bytes = slot.bytes.saturating_add(hit.bytes as i64);
            slot.runs += 1;
            slot.last_at = slot.last_at.max(run.at);
            for sample in &hit.samples {
                if slot.samples.len() < AUDIT_SAMPLES && !slot.samples.contains(sample) {
                    slot.samples.push(sample.clone());
                }
            }
        }
    }
    let mut rows: Vec<SkipAuditRow> = rules
        .iter()
        .map(|rule| {
            let got = acc.get(rule.id.as_str()).cloned().unwrap_or_default();
            let verdict = if got.bytes >= SKIP_STALE_BYTES {
                "stale"
            } else if got.files > 0 {
                "active"
            } else {
                "idle"
            };
            // 只在「该被问一句」的那几条上给建议：在用 / 没命中的规则收窄没有意义。
            let narrow = if verdict == "stale" {
                narrow_of(&rule.kind, &rule.value, &got.samples)
            } else {
                None
            };
            SkipAuditRow {
                rule_id: rule.id.clone(),
                kind: rule.kind.clone(),
                value: rule.value.clone(),
                files: got.files,
                bytes: got.bytes,
                runs: got.runs,
                last_at: got.last_at,
                verdict: verdict.to_string(),
                samples: got.samples,
                narrow,
            }
        })
        .collect();
    // 先按「该被问一句」排前，再按放过量：用户先看到的应该是那条盖住大头的。
    rows.sort_by(|a, b| {
        (b.verdict == "stale")
            .cmp(&(a.verdict == "stale"))
            .then(b.bytes.cmp(&a.bytes))
            .then(b.files.cmp(&a.files))
            .then(a.value.cmp(&b.value))
    });
    SkipAudit {
        days,
        files: rows.iter().map(|r| r.files).sum(),
        bytes: rows.iter().map(|r| r.bytes).sum(),
        stale: rows.iter().filter(|r| r.verdict == "stale").count(),
        limit_bytes: SKIP_STALE_BYTES,
        rows,
    }
}

/// 当前规则集合 × 最近这些天的计划流水。
///
/// 规则删掉以后不再出现在审计里：审计的对象是「现在还生效的规则」，不是历史清单。
pub fn skip_audit(app: &AppHandle, days: u32) -> SkipAudit {
    let rules = crate::modules::cleanup_skip::list(app);
    let runs = history(app);
    audit_of(&rules, &runs, days, now_secs())
}

/// 清空一个目录里「够老」的文件。目录本身不删：它的存在就是用户的意图，
/// 删掉目录下次执行会报「文件夹已经不存在了」。
/// `now_ms` 由外部传进来，测试才能把「现在」挪到文件后面去，不必去改文件
/// 时间戳（本机没有 filetime 依赖，改 mtime 要走 Win32）。
fn run_target_at(target: &PlanTarget, dry: bool, now_ms: i64) -> ActionOutcome {
    let cutoff = now_ms - target.days() as i64 * 24 * 60 * 60 * 1000;
    run_target_cutoff(target, dry, cutoff)
}

/// 一轮里所有目录目标的预演合计。
#[derive(Default)]
struct TargetForecast {
    /// 动手前数到的字节数。
    planned_bytes: i64,
    /// 数不出来的目标数（目录不存在 / 不可读）：这一轮的量只是下限。
    blind: usize,
    /// 这一轮所有目录目标放过的东西（跨目标合并）。
    skips: Vec<SkipHit>,
}

/// 一个目录目标这一趟的读数：动手前数到多少（预演）、真删掉多少（实收）。
///
/// 两个数出自**同一趟遍历**：`collect_old_files` 数出来的那份清单既是要删的清单，
/// 也是动手前的预估。所以给目录目标补预演不必为对账再扫第二遍——以前「含目录的
/// 轮次不做对账」省的是重复扫描，但那等于把最需要看的一类轮次整块留白。
struct TargetPass {
    outcome: ActionOutcome,
    /// 遍历时数到的「够老」字节数。
    planned_bytes: i64,
    /// 数不出来（守卫没过）：这一轮的量不能拿去对账。
    blind: bool,
    /// 这一趟被排除规则挡住的东西（按规则聚好）。
    skips: Vec<SkipHit>,
}

/// 清空一个目录里「够老」的文件。目录本身不删：它的存在就是用户的意图，
/// 删掉目录下次执行会报「文件夹已经不存在了」。
fn run_target_cutoff(target: &PlanTarget, dry: bool, cutoff: i64) -> ActionOutcome {
    run_target_cutoff_full(target, dry, cutoff).outcome
}

fn run_target_cutoff_full(target: &PlanTarget, dry: bool, cutoff: i64) -> TargetPass {
    let note_prefix = std::path::Path::new(&target.path)
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| target.path.clone());
    if let Err(err) = target_guard(&target.path) {
        return TargetPass {
            outcome: outcome(
                &folder_log_key(&target.path),
                0,
                false,
                format!("{note_prefix}：{err}"),
            ),
            planned_bytes: 0,
            blind: true,
            skips: Vec::new(),
        };
    }
    let dir = std::path::PathBuf::from(&target.path);
    let days = target.days();

    let mut files: Vec<(std::path::PathBuf, u64)> = Vec::new();
    let mut walk = TargetWalk {
        files: 0,
        bytes: 0,
        truncated: false,
        skipped: 0,
        skip_hits: Vec::new(),
    };
    // 整趟用同一份快照：中途改规则不该让同一趟判两套规则。
    let skips = crate::modules::cleanup_skip::current();
    collect_old_files(&dir, cutoff, &mut files, &mut walk, &skips);

    if dry {
        let mut tail = if walk.truncated {
            format!("，超过 {TARGET_MAX_FILES} 个先只算到这里")
        } else {
            String::new()
        };
        if walk.skipped > 0 {
            tail.push_str(&format!("；排除规则放过 {} 个", walk.skipped));
        }
        return TargetPass {
            outcome: outcome(
                &folder_log_key(&target.path),
                walk.bytes as i64,
                true,
                format!(
                    "{note_prefix}：{} 个文件可删（{days} 天以上没动过，试运行未删{tail}）",
                    files.len()
                ),
            ),
            planned_bytes: walk.bytes as i64,
            blind: false,
            skips: ranked_skips(walk.skip_hits),
        };
    }

    let mut removed = 0u64;
    let mut freed = 0u64;
    let mut failed = 0u64;
    let mut first_error = String::new();
    for (path, size) in &files {
        // 删除前再查一次：目标目录本身可能被替换，文件可能是刚建的链接。
        if let Some(name) = crate::modules::large_files::protected_dir_name(path) {
            failed += 1;
            if first_error.is_empty() {
                first_error = format!("{name} 是系统目录");
            }
            continue;
        }
        match std::fs::symlink_metadata(path) {
            Ok(meta) if meta.is_file() && !meta.file_type().is_symlink() => {}
            _ => {
                failed += 1;
                continue;
            }
        }
        match std::fs::remove_file(path) {
            Ok(()) => {
                removed += 1;
                freed = freed.saturating_add(*size);
            }
            Err(err) => {
                failed += 1;
                if first_error.is_empty() {
                    first_error = err.to_string();
                }
            }
        }
    }
    let mut note = format!("{note_prefix}：删除 {removed} 个 / {}", human_bytes(freed as i64));
    if walk.skipped > 0 {
        note.push_str(&format!("；排除规则放过 {} 个", walk.skipped));
    }
    if failed > 0 {
        note.push_str(&format!("；{failed} 个没删掉（{first_error}）"));
    }
    if walk.truncated {
        note.push_str(&format!("；超过 {TARGET_MAX_FILES} 个，余下的下一轮再走"));
    }
    TargetPass {
        outcome: outcome(&folder_log_key(&target.path), freed as i64, failed == 0, note),
        // 这份量是动手前数的那一份，就是这一轮的预演。
        planned_bytes: walk.bytes as i64,
        blind: false,
        skips: ranked_skips(walk.skip_hits),
    }
}

/// 目录目标在流水里的键：`folder:<路径>`。
///
/// 只写 `folder` 会让台账里所有目录糊成一行——用户没法回答「这个目录清过几次」，
/// 也没法在台账里按目录筛。路径原样保留（不归一化），台账要能读；
/// 比较时用 `config::resolve_folder`（会展开 8.3 短名）。
/// 一项「重做」走哪条路。`None` 表示这个 key 不是能单独重做的一项。
///
/// 台账的 key 是闭集：五个固定动作加 `folder:<路径>`。重做必须按同一套 key 派发，
/// 否则界面上按下的「重试这一项」和台账里记的那一项会对不上，重试成功了榜单也不消失。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RetryKind {
    TempFiles,
    RecycleBin,
    ThumbnailCache,
    WslCompact,
    SystemJunk,
    Folder,
}

pub fn retry_kind_of(key: &str) -> Option<RetryKind> {
    match key {
        "temp_files" => Some(RetryKind::TempFiles),
        "recycle_bin" => Some(RetryKind::RecycleBin),
        "thumbnail_cache" => Some(RetryKind::ThumbnailCache),
        "wsl_compact" => Some(RetryKind::WslCompact),
        "system_junk" => Some(RetryKind::SystemJunk),
        _ if key.starts_with("folder:") => Some(RetryKind::Folder),
        _ => None,
    }
}

/// 这一项落在磁盘上的哪个位置——查占用者用。固定动作里只有临时目录说得出一个
/// 具体路径；回收站、缩略图缓存、WSL 压缩都不是「一个被别人打开着的文件」。
pub fn key_path(key: &str) -> Option<String> {
    match retry_kind_of(key)? {
        RetryKind::TempFiles => Some(std::env::temp_dir().to_string_lossy().to_string()),
        RetryKind::Folder => Some(key.trim_start_matches("folder:").to_string()),
        _ => None,
    }
}

/// 重做一项的结果。
#[derive(Debug, Clone, Serialize)]
pub struct RetryOutcome {
    pub key: String,
    pub freed_bytes: i64,
    pub ok: bool,
    pub note: String,
}

/// 只跑这一项，不记账。留出这一层的理由：结束占用以后要用**同一份**结果写一条
/// 带「先结束了谁」的流水，不能记两条各说一半。
fn run_key(key: &str) -> Result<ActionOutcome, String> {
    let kind = retry_kind_of(key).ok_or_else(|| format!("这一项不能单独重做：{key}"))?;
    match kind {
        RetryKind::TempFiles => Ok(run_temp(false)),
        RetryKind::RecycleBin => Ok(run_recycle_bin(false)),
        RetryKind::ThumbnailCache => Ok(run_thumbnail(false)),
        RetryKind::WslCompact => Ok(run_wsl_compact(false)),
        RetryKind::SystemJunk => {
            // 重试只按安全档走：谨慎项要有人看着逐条点名，不能借「重试」绕过那道确认。
            let grant = crate::modules::system_junk::Grant::safe();
            Ok(run_system_junk(
                false,
                crate::bridge::is_elevated(),
                &grant,
                &JunkLeftover::default(),
            )
            .0)
        }
        // 目录目标按原条件再来一次：年龄线取配置里那一条，重试不是「换条件」。
        RetryKind::Folder => retry_folder(key),
    }
}

/// 目录项重试：年龄线沿用配置，配置里已经没有这个目录时按默认 30 天。
fn retry_folder(key: &str) -> Result<ActionOutcome, String> {
    let path = key.trim_start_matches("folder:").to_string();
    target_guard(&path)?;
    let days = folder_days(&path).unwrap_or_else(month);
    Ok(run_target_at(
        &PlanTarget { path, older_days: days },
        false,
        now_ms(),
    ))
}

/// 这个目录在配置里的年龄线。`run_key` 拿不到 `AppHandle`，所以由调用方先查好塞进
/// 一份小缓存——见 [`retry_key`] 与 [`release_and_retry`]。
fn folder_days(path: &str) -> Option<u32> {
    PLAN_TARGETS
        .lock()
        .ok()
        .and_then(|slot| slot.iter().find(|(p, _)| p == path).map(|(_, days)| *days))
}

fn remember_targets(app: &AppHandle) {
    let targets: Vec<(String, u32)> = list(app)
        .iter()
        .flat_map(|plan| plan.targets.iter())
        .map(|target| (target.path.clone(), target.older_days))
        .collect();
    if let Ok(mut slot) = PLAN_TARGETS.lock() {
        *slot = targets;
    }
}

static PLAN_TARGETS: std::sync::Mutex<Vec<(String, u32)>> = std::sync::Mutex::new(Vec::new());

/// 只重做这一项，并把结果记进台账。
///
/// 重试不改配置、不动计划状态：它就是「再试一次这一件」。成功那次作为一次正常记录
/// 落账，于是「从没成功过」的标记自然消失——不需要另找一处专门去清标。
pub fn retry_key(app: &AppHandle, key: &str) -> Result<RetryOutcome, String> {
    remember_targets(app);
    let outcome = run_key(key)?;
    crate::modules::cleanup_log::record_with(
        app,
        crate::core::entry_word::Source::Manual,
        &outcome.key,
        outcome.bytes,
        outcome.ok,
        &outcome.note,
    );
    Ok(RetryOutcome {
        key: outcome.key,
        freed_bytes: outcome.bytes,
        ok: outcome.ok,
        note: outcome.note,
    })
}

/// 「结束占用并重试」的结果：先把谁被结束了说清楚，再说这一项最后成没成。
#[derive(Debug, Clone, Serialize)]
pub struct ReleaseOutcome {
    pub key: String,
    pub freed_bytes: i64,
    pub ok: bool,
    pub note: String,
    /// 真结束掉的进程：`chrome.exe(1234)`。
    pub ended: Vec<String>,
    /// 请求发出去了、但预算内没退的：`chrome.exe(1234)`。既不是「结束了」，也不是「没动」。
    pub stuck: Vec<String>,
    /// 想结束但没动的（系统进程、结束失败），带原因。
    pub left: Vec<String>,
}

/// 先结束占着这一项的进程，再重试，并把「结束了谁」写进同一条流水。
///
/// 分成两步会让账上出现两行各说一半：一行说「结束了 3 个进程」、一行说「还是删不掉」，
/// 用户对不上是哪一个动作的结果。所以：一条结果、一句原因。
pub fn release_and_retry(app: &AppHandle, key: &str) -> Result<ReleaseOutcome, String> {
    let path = key_path(key)
        .ok_or_else(|| "这一项没有可查的具体路径，结束占用帮不上忙（回收站、缓存类不适用）".to_string())?;
    let holders = crate::modules::file_holders::holders_of(&path);
    let mut ended: Vec<String> = Vec::new();
    let mut stuck: Vec<String> = Vec::new();
    let mut left: Vec<String> = Vec::new();
    for holder in &holders {
        if !holder.may_end {
            left.push(format!("{}({})", holder.name, holder.pid));
            continue;
        }
        // 结束是异步的：不等它真退出就重试，等于什么都没做；而等了之后还说「结束了」，
        // 就是这条流水在骗人。所以按回执分三栏：退了 / 请求了没退 / 没动。
        match crate::core::kill::end_and_confirm(holder.pid, &holder.name, 1500, 150) {
            Ok(report) => match report.state {
                crate::core::kill::EndState::Gone => {
                    ended.push(format!("{}({})", report.name, report.pid))
                }
                crate::core::kill::EndState::Running => {
                    stuck.push(format!("{}({})", report.name, report.pid))
                }
            },
            Err(err) => left.push(format!("{}({})：{err}", holder.name, holder.pid)),
        }
    }
    remember_targets(app);
    let outcome = run_key(key)?;
    let mut note = String::new();
    if !ended.is_empty() {
        note.push_str(&format!("先结束 {} 个占用进程（{}）；", ended.len(), ended.join("、")));
    }
    if !stuck.is_empty() {
        note.push_str(&format!(
            "{} 个收到了结束请求但没退（{}）；",
            stuck.len(),
            stuck.join("、")
        ));
    }
    if !left.is_empty() {
        note.push_str(&format!("{} 个没动（{}）；", left.len(), left.join("、")));
    }
    note.push_str(&outcome.note);
    crate::modules::cleanup_log::record_with(
        app,
        crate::core::entry_word::Source::Manual,
        &outcome.key,
        outcome.bytes,
        outcome.ok,
        &note,
    );
    Ok(ReleaseOutcome {
        key: outcome.key,
        freed_bytes: outcome.bytes,
        ok: outcome.ok,
        note,
        ended,
        stuck,
        left,
    })
}

pub fn folder_log_key(path: &str) -> String {
    format!("folder:{}", path.trim())
}

pub fn human_bytes(bytes: i64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit + 1 < UNITS.len() {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

/// 用缓存快照估算可回收量，给门槛判定用。
///
/// 不重新扫盘：临时文件那一遍要两分多钟，为了判断「要不要跑」再扫一次，等于
/// 把计划的执行时间翻倍。返回 `(估算字节, 取不到快照的动作数)`——有任何一项
/// 取不到就不拿门槛做决定，否则会把「不知道」当成「没有」。
/// 一轮**还没跑**之前的账单：会动哪几项、各自多少、哪几项量不准。
///
/// 与「试运行」不是一回事。试运行是真跑一遍、只是不删，会写台账、会占掉一轮、
/// 也会把「到点」用掉；这份单子只读现有读数，不动盘、不记账，用户点下去之前
/// 就能核对。所以它必须开得很快——临时文件、回收站、系统占用全走缓存读数，
/// 只有目录目标要真走一遍树，而那正是「试运行」之前给的那份预演。
#[derive(Debug, Clone, Default, Serialize)]
pub struct PreflightLine {
    /// `temp_files` / `recycle_bin` / `thumbnail_cache` / `wsl_compact` /
    /// `junk:<id>` / `folder:<path>`。界面按前缀分别出词。
    pub key: String,
    pub bytes: i64,
    /// 只有目录目标有确数；固定动作只报量。
    pub files: Option<u64>,
    /// `ready` 这一轮会动 / `unknown` 量不出来 / `held` 要管理员、这一轮会跳过 /
    /// `review` 先变成一批等确认。
    pub state: String,
    /// 面向用户的一句话；空串表示不用解释。
    pub note: String,
    /// 这一项最近 [`STUCK_DAYS`] 天里一次都没成功过。
    ///
    /// 单子上写着「会动 8 GB」，可这一项连续两周每次都失败——照样列成 ready 就是
    /// 骗人。标签不改结论档（结论还是按门槛 / 试运行 / 量不准说），只把「这一项历史
    /// 上没成过」提前摆出来，让人在动手前就知道该先去解决什么。
    pub stuck: bool,
    /// 这段窗口里这一项失败了几次（`stuck` 为真时有意义）。
    pub stuck_runs: u32,
    /// 这一项被排除规则挡住的东西（只有目录目标会有，按规则聚好）。
    pub skips: Vec<SkipHit>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Preflight {
    pub plan_id: String,
    pub plan_name: String,
    pub at: i64,
    pub dry_run: bool,
    pub lines: Vec<PreflightLine>,
    /// 这一轮量得到的总量；量不准的项不算进来，不拿假数安慰人。
    pub total_bytes: i64,
    /// 计划上配的回收量门槛；0 表示不设门槛。
    pub gate_bytes: i64,
    /// 这一轮会被门槛挡下。
    pub gated: bool,
    /// 结论键：`run` 照单子能动 / `gated` 会被门槛挡 / `dry` 只测算 /
    /// `blind` 有项量不准（单子不全，别当它全）。
    pub verdict: String,
}

/// 结论那一格：门槛挡下优先说，其次试运行，再次「有项量不准」。
///
/// 顺序不能换：门槛挡住时这一轮什么都发生不了，说「量不准」会让人以为还有
/// 别的出口；试运行本来就不动，说「量不准」更是多余。
fn verdict_of(gated: bool, dry_run: bool, blind: bool) -> &'static str {
    if gated {
        "gated"
    } else if dry_run {
        "dry"
    } else if blind {
        "blind"
    } else {
        "run"
    }
}

/// 「从没成功过」看多长的窗口。一个月足够让周计划跑上四次，也不至于把半年前
/// 修好的问题永远挂在单子上。
pub const STUCK_DAYS: u32 = 30;

/// 出一份预演单。只读读数：不写盘、不建批次、不记账、不动任何文件。
pub fn preflight(app: &AppHandle, id: &str) -> Result<Preflight, String> {
    let plan = list(app)
        .into_iter()
        .find(|plan| plan.id == id)
        .ok_or_else(|| format!("没有这个计划：{id}"))?;
    let grant = plan.junk_grant();
    let elevated = crate::bridge::is_elevated();
    let mut lines: Vec<PreflightLine> = Vec::new();

    if plan.actions.temp_files {
        match crate::modules::temp_files::cached() {
            Some(info) => lines.push(PreflightLine {
                key: "temp_files".into(),
                bytes: info.size_bytes,
                files: None,
                state: "ready".into(),
                note: String::new(),
                ..Default::default()
            }),
            None => lines.push(PreflightLine {
                key: "temp_files".into(),
                bytes: 0,
                files: None,
                state: "unknown".into(),
                note: "还没量过这一项，真跑时现量".into(),
                ..Default::default()
            }),
        }
    }
    if plan.actions.recycle_bin {
        match crate::modules::recycle_bin::query_cached(false) {
            Ok(info) => lines.push(PreflightLine {
                key: "recycle_bin".into(),
                bytes: info.size_bytes,
                files: Some(info.item_count.max(0) as u64),
                state: "ready".into(),
                note: String::new(),
                ..Default::default()
            }),
            Err(_) => lines.push(PreflightLine {
                key: "recycle_bin".into(),
                bytes: 0,
                files: None,
                state: "unknown".into(),
                note: "回收站现在读不到".into(),
                ..Default::default()
            }),
        }
    }
    if plan.actions.thumbnail_cache {
        match crate::modules::thumbnail_cache::scan() {
            Ok(info) => lines.push(PreflightLine {
                key: "thumbnail_cache".into(),
                bytes: info.size_bytes,
                files: None,
                state: "ready".into(),
                note: String::new(),
                ..Default::default()
            }),
            Err(_) => lines.push(PreflightLine {
                key: "thumbnail_cache".into(),
                bytes: 0,
                files: None,
                state: "unknown".into(),
                note: "缩略图缓存现在读不到".into(),
                ..Default::default()
            }),
        }
    }
    if plan.actions.wsl_compact {
        lines.push(PreflightLine {
            key: "wsl_compact".into(),
            bytes: 0,
            files: None,
            state: "unknown".into(),
            note: "压缩之后才知道省多少；有发行版在跑时这一条会整条跳过".into(),
            ..Default::default()
        });
    }
    if plan.actions.system_junk {
        // 走缓存：调度每 5 分钟刷一次，出一张单子不该重扫 WER 目录。
        let scan = crate::modules::system_junk::scan_cached(elevated);
        let ids = grant.ids();
        for row in &scan.rows {
            if !row.present || !ids.iter().any(|id| *id == row.id) {
                continue;
            }
            // 「要管理员」与「量不全」是两件事：前者这一轮注定跳过，后者会动，
            // 但只会动到读得见的那些，读数只能当下限看。
            let held = row.needs_admin && !elevated;
            let blind = !held && (row.truncated || row.denied > 0);
            lines.push(PreflightLine {
                key: format!("junk:{}", row.id),
                bytes: row.bytes as i64,
                files: Some(row.files),
                state: if held {
                    "held"
                } else if blind {
                    "unknown"
                } else {
                    "ready"
                }
                .into(),
                note: if held {
                    "要管理员，这一轮会跳过".into()
                } else if blind {
                    "有读不了的子目录，读数只是下限".into()
                } else {
                    String::new()
                },
                ..Default::default()
            });
        }
    }
    for target in &plan.targets {
        // 目录目标要真走一遍树：可能几万文件，但这是「会动什么」唯一说得准的来源。
        match preview_target(&target.path, target.days()) {
            Ok(preview) => lines.push(PreflightLine {
                key: format!("folder:{}", preview.path),
                bytes: preview.bytes,
                files: Some(preview.files),
                state: if !preview.ok {
                    "unknown"
                } else if plan.review_minutes > 0 && !plan.dry_run {
                    "review"
                } else {
                    "ready"
                }
                .into(),
                note: preview.note,
                skips: preview.skips,
                ..Default::default()
            }),
            Err(_) => lines.push(PreflightLine {
                key: format!("folder:{}", target.path),
                bytes: 0,
                files: None,
                state: "unknown".into(),
                note: "这个目录现在读不到".into(),
                ..Default::default()
            }),
        }
    }

    let (estimated, unknown) = gauge_cached(&plan.actions, &grant);
    // 门槛只判「固定动作」那一轮；带目录目标的计划门槛不参与（和 gate_run 一致）。
    let gated = plan.actions.measurable()
        && plan.targets.is_empty()
        && gate_blocks(plan.min_bytes, estimated, unknown);
    let total_bytes: i64 = lines
        .iter()
        .filter(|line| line.state == "ready" || line.state == "review" || line.state == "unknown")
        .map(|line| line.bytes)
        .sum();
    // 预演单要说「会动什么」，也欠一句「哪一项注定动不了」。key 与台账对不上的
    // 只有系统占用：台账按 `system_junk` 整条记，单子上是逐项 `junk:<id>`。
    let stuck = crate::modules::cleanup_log::never_ok_keys_of(
        &crate::modules::cleanup_log::list(app, STUCK_DAYS, None, None),
        STUCK_DAYS,
    );
    for line in &mut lines {
        let lookup = if line.key.starts_with("junk:") {
            "system_junk"
        } else {
            line.key.as_str()
        };
        if let Some(runs) = stuck.get(lookup) {
            line.stuck = true;
            line.stuck_runs = *runs;
        }
    }
    let blind = lines.iter().any(|line| line.state == "unknown");
    Ok(Preflight {
        plan_id: plan.id.clone(),
        plan_name: plan.name.clone(),
        at: now_ms(),
        dry_run: plan.dry_run,
        lines,
        total_bytes,
        gate_bytes: plan.min_bytes,
        gated,
        verdict: verdict_of(gated, plan.dry_run, blind).to_string(),
    })
}

fn gauge_cached(actions: &CleanupActions, junk: &crate::modules::system_junk::Grant) -> (i64, usize) {
    let mut total = 0i64;
    let mut unknown = 0usize;
    if actions.temp_files {
        match crate::modules::temp_files::cached() {
            Some(info) => total += info.size_bytes,
            None => unknown += 1,
        }
    }
    if actions.recycle_bin {
        match crate::modules::recycle_bin::query_cached(false) {
            Ok(info) => total += info.size_bytes,
            Err(_) => unknown += 1,
        }
    }
    if actions.thumbnail_cache {
        match crate::modules::thumbnail_cache::scan() {
            Ok(info) => total += info.size_bytes,
            Err(_) => unknown += 1,
        }
    }
    if actions.system_junk {
        // 走缓存：调度每 5 分钟问一次，不该每次都重走一遍 WER 目录。
        let scan = crate::modules::system_junk::scan_cached(crate::bridge::is_elevated());
        let (bytes, blind) = junk.estimate(&scan);
        total += bytes as i64;
        // 没提权时「需管理员」的项读出来是 0，但 0 不是「没有」。拿不准就不能
        // 拿门槛下结论，否则整轮会以「不到门槛」被挡掉。
        unknown += blind;
    }
    (total, unknown)
}

/// 门槛判定：只有「设了门槛、全部动作都拿到快照、且估算低于门槛」才挡。
/// 纯函数，测试直接喂数。WSL 动作不参与——它的回收量压缩前不可知。
fn gate_blocks(min_bytes: i64, estimated: i64, unknown: usize) -> bool {
    min_bytes > 0 && unknown == 0 && estimated < min_bytes
}

fn execute(actions: &CleanupActions, dry_run: bool) -> CleanupRun {
    execute_with(
        actions,
        &[],
        dry_run,
        &crate::modules::system_junk::Grant::safe(),
        &JunkLeftover::default(),
    )
}

/// 这一轮**打算**动哪几项，按 [`execute_with`] 的执行顺序给 key，目录目标在最后。
///
/// 开场时算一次、落到占位行上：断了以后靠它与已落账的行对差集，「剩哪几项没动」
/// 才有得说。排最后的目录恰恰是最慢、最容易被打断的那几处。
fn run_scope(actions: &CleanupActions, targets: &[PlanTarget]) -> Vec<String> {
    let mut keys: Vec<String> = Vec::new();
    for (on, key) in [
        (actions.temp_files, "temp_files"),
        (actions.recycle_bin, "recycle_bin"),
        (actions.thumbnail_cache, "thumbnail_cache"),
        (actions.wsl_compact, "wsl_compact"),
        (actions.system_junk, "system_junk"),
    ] {
        if on {
            keys.push(key.to_string());
        }
    }
    for target in targets {
        keys.push(folder_log_key(&target.path));
    }
    keys
}

/// 一批待确认的目录目标，这一轮打算动哪几项。
fn batch_scope(targets: &[PlanTarget]) -> Vec<String> {
    targets
        .iter()
        .map(|target| folder_log_key(&target.path))
        .collect()
}

fn execute_with(
    actions: &CleanupActions,
    targets: &[PlanTarget],
    dry_run: bool,
    junk: &crate::modules::system_junk::Grant,
    held: &JunkLeftover,
) -> CleanupRun {
    execute_with_plan(actions, targets, dry_run, junk, held, now_ms()).0
}

/// 同上，并把目录目标动手前的读数一起带回来（对账要用）。
///
/// `now` 由调用方给：到点那一轮用它算年龄切点，也让预演与记账落在同一个时刻上
/// （`CleanupRun.at` 就是它），不会出现「预演按这一刻、记录写下一刻」的错位。
fn execute_with_plan(
    actions: &CleanupActions,
    targets: &[PlanTarget],
    dry_run: bool,
    junk: &crate::modules::system_junk::Grant,
    held: &JunkLeftover,
    now: i64,
) -> (CleanupRun, TargetForecast) {
    let mut forecast = TargetForecast::default();
    let mut outcomes = Vec::new();
    let mut leftover = JunkLeftover::default();
    if actions.temp_files {
        outcomes.push(run_temp(dry_run));
    }
    if actions.recycle_bin {
        outcomes.push(run_recycle_bin(dry_run));
    }
    if actions.thumbnail_cache {
        outcomes.push(run_thumbnail(dry_run));
    }
    if actions.wsl_compact {
        outcomes.push(run_wsl_compact(dry_run));
    }
    if actions.system_junk {
        let (outcome, left) = run_system_junk(dry_run, crate::bridge::is_elevated(), junk, held);
        outcomes.push(outcome);
        leftover = left;
    }
    // 目录目标放在最后：固定动作都是有界的，用户点的目录可能是最慢的那一个，
    // 把它排在后面，前面的结果不会因为后面卡住而丢掉。
    for target in targets {
        let cutoff = now - target.days() as i64 * 24 * 60 * 60 * 1000;
        let pass = run_target_cutoff_full(target, dry_run, cutoff);
        if pass.blind {
            forecast.blind += 1;
        }
        forecast.planned_bytes = forecast.planned_bytes.saturating_add(pass.planned_bytes);
        forecast.skips.extend(pass.skips);
        outcomes.push(pass.outcome);
    }
    let freed_bytes = outcomes.iter().map(|o| o.bytes).sum();
    let run = CleanupRun {
        at: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0),
        // 归口由调用方补：这条路上手里只有动作与目标，没有计划。
        plan_id: String::new(),
        dry_run,
        freed_bytes,
        outcomes,
        gated: false,
        reason: String::new(),
        leftover,
        // 预演由 run_plan_full 统一盖：只有它同时握着「授权」与「门槛读数」。
        forecast_bytes: 0,
        forecast_blind: 0,
        forecast_ok: false,
        skips: Vec::new(),
topup: false,
    };
    (run, forecast)
}

/// 这条计划这一轮到底按哪份授权清，以及有多少谨慎项被按下没动。
///
/// 无人值守（调度线程到点跑）只清安全档：谨慎项删了找不回来，不能交给半夜。
/// 手动执行（用户在计划页亲手按下）按配置的完整范围走——那条路上界面会先把
/// 谨慎项逐条点名，用户点头才动。

/// 这条计划到点（无人值守）会清的那一份授权：体检行的读数从这里取。
///
/// 体检行报的「系统占用占多少」必须与**后台真正会清的那份**同源。过去它只看
/// 规则：只配了计划、没配规则的用户，会看到「量不到占用」，而计划明明每晚都在跑。
pub fn unattended_junk_grant(plan: &CleanupPlan) -> crate::modules::system_junk::Grant {
    plan_junk_job(plan, true).0
}

/// 这条计划配置的完整范围（含谨慎档）：体检行摆「谨慎档占多少」时用。
pub fn configured_junk_grant(plan: &CleanupPlan) -> crate::modules::system_junk::Grant {
    plan.junk_grant()
}
pub(crate) fn plan_junk_job(plan: &CleanupPlan, unattended: bool) -> (crate::modules::system_junk::Grant, JunkLeftover) {
    let configured = plan.junk_grant();
    if !unattended {
        return (configured, JunkLeftover::default());
    }
    let held = configured
        .cautious_ids()
        .into_iter()
        .map(str::to_string)
        .collect();
    (
        configured.safe_only(),
        JunkLeftover {
            skipped_admin: Vec::new(),
            withheld: held,
        },
    )
}

/// 真跑一条计划：先按门槛判断，必要时整轮跳过。
///
/// 带目录目标的计划不参与门槛：门槛靠缓存快照估算，目录的量只能走一遍才知道，
/// 为了「判断要不要跑」先去扫一遍用户点的大目录，等于把最贵的一步提前做了。
/// 门槛判定。`estimated` / `unknown` 由调用方用**同一份授权**算好传进来：
/// 判门槛与写预演各算一遍，两次读数之间用户可能刚清过临时文件，账就对不上了。
fn gate_run(plan: &CleanupPlan, estimated: i64, unknown: usize) -> Option<CleanupRun> {
    if plan.actions.measurable() && plan.min_bytes > 0 && plan.targets.is_empty() {
        if gate_blocks(plan.min_bytes, estimated, unknown) {
            let reason = format!(
                "可回收约 {}，低于门槛 {}，本轮未执行",
                human_bytes(estimated),
                human_bytes(plan.min_bytes)
            );
            let mut run = execute(&CleanupActions::default(), plan.dry_run);
            run.outcomes = plan
                .actions
                .selected_keys()
                .into_iter()
                .map(|key| skipped_outcome(key, reason.clone()))
                .collect();
            for _ in &plan.targets {
                run.outcomes.push(skipped_outcome("folder", reason.clone()));
            }
            run.gated = true;
            run.reason = reason;
            return Some(run);
        }
    }
    None
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// 真跑一条计划，并在需要时把目录目标压成「待确认批次」。
///
/// 固定动作照旧立刻做；目录目标如果开了复核窗口，就只测算、进 pending，
/// 由用户在窗口内撤销或立刻执行，超时由调度线程替用户按下确认。
fn run_plan_full(plan: &CleanupPlan, now_ms: i64, unattended: bool) -> (CleanupRun, Option<PendingBatch>) {
    let (junk, held) = plan_junk_job(plan, unattended);
    // 预演与门槛共用这一份读数，也共用这一把授权。
    let (estimated, unknown) = gauge_cached(&plan.actions, &junk);
    // 有预演 = 至少有一项量得出来。目录目标现在也算：删目录那趟遍历本来就要数
    // 文件，数出来的就是动手前的量，不必为对账再扫第二遍。
    let countable = plan.actions.measurable() || !plan.targets.is_empty();
    let stamped = |mut run: CleanupRun, target: TargetForecast| {
        run.at = now_ms / 1000;
        run.plan_id = plan.id.clone();
        run.forecast_ok = countable;
        if countable {
            run.forecast_bytes = estimated.saturating_add(target.planned_bytes);
            run.forecast_blind = unknown + target.blind;
        }
        run.skips = target.skips;
        run
    };
    if let Some(run) = gate_run(plan, estimated, unknown) {
        // 门槛只在没有目录目标时生效，这一轮没有目录读数。
        return (stamped(run, TargetForecast::default()), None);
    }
    let review = plan.review_minutes as i64 * 60;
    if plan.dry_run || plan.targets.is_empty() || review <= 0 {
        // 试运行、没有目录目标、或用户明确关掉复核：走原来那条一次做完的路。
        let (run, target) = execute_with_plan(
            &plan.actions,
            &plan.targets,
            plan.dry_run,
            &junk,
            &held,
            now_ms,
        );
        return (stamped(run, target), None);
    }
    let (batch, mut run) = stage_targets(plan, now_ms, review, &junk, &held);
    // 这一轮目录一个都没删（在等确认），预演留给确认那一轮：现在标成有预演，
    // 会把「等待确认」算成「预演说得动、实收 0」的待解释轮。
    run.at = now_ms / 1000;
    run.plan_id = plan.id.clone();
    run.forecast_ok = false;
    (run, Some(batch))
}

/// 建立批次：把「会删多少」量出来，切点冻结在这一刻。
fn stage_targets(
    plan: &CleanupPlan,
    now_ms: i64,
    review_secs: i64,
    junk: &crate::modules::system_junk::Grant,
    held: &JunkLeftover,
) -> (PendingBatch, CleanupRun) {
    // 固定动作照常执行（它们有自己的系统边界，且早已被反复验证）。
    let mut run = execute_with(&plan.actions, &[], plan.dry_run, junk, held);
    let mut files = 0u64;
    let mut bytes = 0u64;
    for target in &plan.targets {
        let cutoff = now_ms - target.days() as i64 * 24 * 60 * 60 * 1000;
        let outcome = run_target_cutoff(target, true, cutoff);
        bytes = bytes.saturating_add(outcome.bytes.max(0) as u64);
        files = files.saturating_add(files_in_note(&outcome.note));
        run.outcomes.push(skipped_outcome(
            "folder",
            format!("等待确认：{}", outcome.note),
        ));
    }
    run.freed_bytes = run.outcomes.iter().map(|o| o.bytes).sum();
    let batch = PendingBatch {
        id: format!("batch-{}", now_ms),
        plan_id: plan.id.clone(),
        plan_name: plan.name.clone(),
        at: now_ms / 1000,
        due_at: now_ms / 1000 + review_secs,
        staged_ms: now_ms,
        targets: plan
            .targets
            .iter()
            .map(|target| PlanTarget {
                path: target.path.clone(),
                older_days: target.days(),
            })
            .collect(),
        files,
        bytes,
    };
    (batch, run)
}

/// 从试运行的结果句里把「N 个文件」读回来。句子在本模块里生成，格式固定；
/// 读不到就当 0——批次的读数只是给用户看个量级，不让它成为新的失败点。
/// 用「个文件」定位而不是按冒号切：目录名里可能自带全角冒号。
fn files_in_note(note: &str) -> u64 {
    let Some(cut) = note.find(" 个文件") else {
        return 0;
    };
    // 从「个文件」往前取那串连续数字。目录名里带全角冒号、带空格都不影响：
    // 我们只认紧贴着「个文件」的那段。
    let mut digits: Vec<char> = Vec::new();
    for ch in note[..cut].chars().rev() {
        if ch.is_ascii_digit() {
            digits.push(ch);
        } else {
            break;
        }
    }
    digits.into_iter().rev().collect::<String>().parse().unwrap_or(0)
}


impl CleanupActions {
    /// 选了哪些动作，按执行顺序。给「整轮跳过」时逐条留痕用。
    pub fn selected_keys(&self) -> Vec<&'static str> {
        let mut keys = Vec::new();
        if self.temp_files {
            keys.push("temp_files");
        }
        if self.recycle_bin {
            keys.push("recycle_bin");
        }
        if self.thumbnail_cache {
            keys.push("thumbnail_cache");
        }
        if self.wsl_compact {
            keys.push("wsl_compact");
        }
        if self.system_junk {
            keys.push("system_junk");
        }
        keys
    }
}

/// 通知里「没清到」那句：只报「还有 N 项」听着像刚发生，报「连着第 N 轮」
/// 才知道这个计划每天到点都在白跑。
fn leftover_note(total: usize, streak: u32) -> String {
    if streak > 1 {
        format!("，还有 {total} 项没清到（连着第 {streak} 轮，见计划页）")
    } else {
        format!("，还有 {total} 项没清到（见计划页）")
    }
}

fn notify_plan(app: &AppHandle, plan: &CleanupPlan, run: &CleanupRun) {
    if !plan.notify || run.dry_run {
        return;
    }
    use tauri_plugin_notification::NotificationExt;
    let staged = run
        .outcomes
        .iter()
        .find(|o| o.note.starts_with("等待确认："))
        .map(|o| o.note.clone());
    let body = if let Some(note) = staged {
        // 备好一批、还没删：通知要让人知道现在按撤销还来得及。
        let count = note
            .trim_start_matches("等待确认：")
            .split(" 个文件")
            .next()
            .and_then(|head| head.rsplit(' ').next())
            .and_then(|n| n.parse::<u64>().ok())
            .unwrap_or(0);
        format!(
            "{}：{} 个以上文件待确认，{} 分钟内可撤销",
            plan.name,
            count,
            plan.review_minutes
        )
    } else if run.gated {
        format!("{}：{}", plan.name, run.reason)
    } else {
        let skipped = run.outcomes.iter().filter(|o| o.skipped).count();
        let tail = if skipped > 0 {
            format!("，{skipped} 项跳过")
        } else {
            String::new()
        };
        // 没清到的部分不能只在应用里躺着：通知是最可能被看到的那一屏。
        let left = if run.leftover.is_empty() {
            String::new()
        } else {
            // 通知这一屏没有计划页的上下文，连续轮数要自己算出来带过去。
            let streak =
                leftover_streak_of(&plan.id, &load_file(app).history, now_ms() / 1000).rounds;
            leftover_note(run.leftover.total(), streak)
        };
        format!("{}：回收 {}{}{}", plan.name, human_bytes(run.freed_bytes), tail, left)
    };
    let _ = app
        .notification()
        .builder()
        .title("Dockio 清理计划")
        .body(body)
        .show();
}

/// 从命令行里认出「替哪条计划补清」。
///
/// 提权后的进程和普通启动是同一个可执行文件，唯一能带过来的就是参数；认错前缀
/// 就等于给错计划补一刀，所以只认完整的 `--topup-plan=<id>`，且 id 不能为空。
pub fn topup_plan_arg<I: IntoIterator<Item = String>>(args: I) -> Option<String> {
    args.into_iter().find_map(|arg| {
        arg.strip_prefix("--topup-plan=")
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .map(str::to_string)
    })
}

/// 从命令行里认出「提权进来重做哪几项」：`--retry-key=` 可以重复，一次提权带多项。
///
/// 这里必须认真解析：上一版只把 `--retry-key=` 拼进命令行、提权后的进程根本没读它，
/// 于是「以管理员重试」按下去只是重启了一次 Dockio，那一项一步没动。参数不解析，
/// 提权链路就是一条假出口。
pub fn retry_keys_arg<I: IntoIterator<Item = String>>(args: I) -> Vec<String> {
    let mut keys: Vec<String> = Vec::new();
    for arg in args {
        let Some(key) = arg.strip_prefix("--retry-key=") else {
            continue;
        };
        let key = key.trim();
        if key.is_empty() {
            continue;
        }
        if !keys.iter().any(|k| k == key) {
            keys.push(key.to_string());
        }
    }
    keys
}

/// 提权进来的那一份进程：逐项重做，每一项各自入账。
pub fn retry_keys(app: &AppHandle, keys: &[String]) -> Vec<RetryOutcome> {
    let mut out = Vec::new();
    for key in keys {
        match retry_key(app, key) {
            Ok(o) => out.push(o),
            Err(err) => out.push(RetryOutcome {
                key: key.clone(),
                freed_bytes: 0,
                ok: false,
                note: err,
            }),
        }
    }
    out
}

/// 提权那一份进程干完活没法回话：原来那份已经 `exit(0)` 退了，它是另一个进程。
/// 结果只能落盘，等下一次普通启动读回来——不然界面永远停在「已交给管理员那一份」，
/// 那几项到底成没成，谁也不知道。
const ELEVATE_RECEIPT: &str = "elevate-retry.json";

/// 回执放太久就作废：一周前的「刚处理完」在今天弹出来，比不弹更糟。
const ELEVATE_RECEIPT_TTL_MS: i64 = 7 * 24 * 60 * 60 * 1000;

/// 「再试」也得有个头：同一项同一种办法试到这么多次还没成，就不该再按第四遍。
/// 到线以后改口——把这一件在哪、谁占着摊给用户看，让人去看一眼。
pub const ELEVATE_MANUAL_AFTER: u32 = 2;

/// 每项试过几次。回执读完就删（同一件事不反复报），次数不能跟着回执一起消失：
/// 否则「再试」永远从第一次算起，用户按多久都在原地转。
const ELEVATE_ATTEMPTS: &str = "elevate-attempts.json";
/// 回执里的一行：哪一项、成没成、原话。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ElevateReceiptRow {
    pub key: String,
    pub ok: bool,
    #[serde(default)]
    pub freed_bytes: i64,
    #[serde(default)]
    pub note: String,
    /// 到这一次为止一共试过几次（管理员那一份也算）。
    #[serde(default)]
    pub attempts: u32,
}

/// 管理员那一份处理完留下的凭证。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ElevateReceipt {
    /// 处理完的时刻（毫秒）：界面要说「刚处理完」，就得有这个时间。
    #[serde(default)]
    pub at: i64,
    pub tried: usize,
    pub ok: usize,
    pub failed: usize,
    #[serde(default)]
    pub freed_bytes: i64,
    #[serde(default)]
    pub rows: Vec<ElevateReceiptRow>,
    /// 已经试满次数、该由人看一眼的项：这些不再给「再试」。
    #[serde(default)]
    pub manual: Vec<ManualItem>,
}

/// 把逐项结果折成一份回执：成几项、没成几项、回收多少，都由行说话。
pub fn elevate_receipt_of(outcomes: &[RetryOutcome], at: i64) -> ElevateReceipt {
    let rows: Vec<ElevateReceiptRow> = outcomes
        .iter()
        .map(|o| ElevateReceiptRow {
            key: o.key.clone(),
            ok: o.ok,
            freed_bytes: o.freed_bytes,
            note: o.note.clone(),
            attempts: 0,
        })
        .collect();
    let ok = outcomes.iter().filter(|o| o.ok).count();
    ElevateReceipt {
        at,
        tried: outcomes.len(),
        ok,
        failed: outcomes.len() - ok,
        freed_bytes: outcomes.iter().filter(|o| o.ok).map(|o| o.freed_bytes).sum(),
        rows,
        manual: Vec::new(),
    }
}

/// 反复失败以后要摊给用户看的一条：是哪一件、在哪、谁占着、试过几次。
///
/// 留给界面的不该只是「失败」两个字——用户按了两次都失败，下一步要么关掉占用它的
/// 进程，要么把这个目录挪出计划，得先看得见这两样东西才能决定。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ManualItem {
    pub key: String,
    pub path: String,
    pub holders: Vec<String>,
    pub note: String,
    pub attempts: u32,
    /// 有没有能结束的占用者：一个都不能结束时，界面不许给「结束占用」的按钮。
    pub can_release: bool,
}

/// 一项试过几次、最后一次是什么时候。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ElevateAttempt {
    #[serde(default)]
    pub count: u32,
    #[serde(default)]
    pub at: i64,
}

/// 次数账：键 → 试过几次。放太久的不再算数（与回执同一套 TTL）。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ElevateAttempts {
    #[serde(default)]
    pub at: i64,
    #[serde(default)]
    pub entries: std::collections::BTreeMap<String, ElevateAttempt>,
}

/// 把这一次的结果记进次数账：成了就把这一项划掉，没成就加一次。
///
/// 成功要划掉，是因为「这次成了」之后这一项的失败史不再有意义——留着它，下次
/// 同一键再失败一次就被算成第二次，用户还没按过第二遍就被判去人工看。
fn note_attempts(book: &mut ElevateAttempts, outcomes: &[(String, bool)], now: i64) {
    for (key, ok) in outcomes {
        if *ok {
            book.entries.remove(key);
            continue;
        }
        let entry = book.entries.entry(key.clone()).or_default();
        entry.count = entry.count.saturating_add(1);
        entry.at = now;
    }
    book.at = now;
}

/// 掉过期的条目：一周前的失败不该让今天的第一次重试就变成「第三次」。
fn prune_attempts(book: &mut ElevateAttempts, now: i64) {
    book.entries.retain(|_, e| receipt_is_fresh(e.at, now));
}

/// 这一批里哪些还能再试、哪些该交给人：够次数的原地不动。
fn split_manual(
    keys: &[String],
    counts: &std::collections::BTreeMap<String, u32>,
) -> (Vec<String>, Vec<(String, u32)>) {
    let mut go = Vec::new();
    let mut held = Vec::new();
    for key in keys {
        let n = counts.get(key).copied().unwrap_or(0);
        if n >= ELEVATE_MANUAL_AFTER {
            held.push((key.clone(), n));
        } else {
            go.push(key.clone());
        }
    }
    (go, held)
}

/// 摊成一条人看的东西：路径与占着它的进程名。
fn manual_item(key: &str, attempts: u32, note: &str) -> ManualItem {
    let path = key_path(key).unwrap_or_default();
    let found = if path.is_empty() {
        Vec::new()
    } else {
        crate::modules::file_holders::holders_of(&path)
    };
    ManualItem {
        key: key.to_string(),
        path,
        holders: found
            .iter()
            .map(|h| format!("{}({})", h.name, h.pid))
            .collect(),
        note: note.to_string(),
        attempts,
        // 一个能结束的都没有（系统进程、结束被拒），就别在界面摆一个按了也没用的按钮。
        can_release: found.iter().any(|h| h.may_end),
    }
}

/// 这一项的失败史作废：真的把占用者结束了才算「换了办法」，从头给两次机会。
fn reset_elevate_attempt(app: &AppHandle, key: &str) {
    let mut book = read_elevate_attempts(app);
    if book.entries.remove(key).is_none() {
        return;
    }
    let _ = write_elevate_attempts(app, &book);
}

/// 「结束占用并再试一次」之前先摊开：会结束谁、谁结束不掉、哪些要人点头。
///
/// 只读，不动手。界面拿它决定「直接就做」还是「先问一句」——问的不是「要不要清理」，
/// 而是「这会把你的浏览器关掉，还有没保存的东西吗」。
#[derive(Debug, Clone, Default, Serialize)]
pub struct ManualReleasePlan {
    pub key: String,
    pub path: String,
    /// 会被结束的进程：`chrome.exe(1234)`。
    pub endable: Vec<String>,
    /// 想结束但动不了的（系统关键进程、Dockio 自己）。
    pub kept: Vec<String>,
    /// 上面那些里属于编辑器 / 浏览器 / Office 类、可能还有未保存内容的。
    pub risky: Vec<String>,
}

pub fn manual_release_plan(key: &str) -> Result<ManualReleasePlan, String> {
    let path = key_path(key)
        .ok_or_else(|| "这一项没有可查的具体路径，结束占用帮不上忙".to_string())?;
    let mut plan = ManualReleasePlan {
        key: key.to_string(),
        path: path.clone(),
        ..Default::default()
    };
    for holder in crate::modules::file_holders::holders_of(&path) {
        let label = format!("{}({})", holder.name, holder.pid);
        if !holder.may_end {
            plan.kept.push(label);
            continue;
        }
        if crate::core::risky::is_risky_process(&holder.name) {
            plan.risky.push(label.clone());
        }
        plan.endable.push(label);
    }
    Ok(plan)
}

/// 人看清单上的「结束占用并再试一次」。
///
/// 与 `release_and_retry` 的差别只有一处：次数账跟着这件事走。真结束掉了占用者，
/// 说明这一项换了办法，失败史作废、重新给两次机会；一个都没结束掉，那就还是老办法
/// 又试了一遍，次数照加——不然这个按钮会成为「试满改口」之外的新无限循环。
pub fn release_manual(app: &AppHandle, key: &str) -> Result<ReleaseOutcome, String> {
    let out = release_and_retry(app, key)?;
    if out.ended.is_empty() {
        let _ = record_elevate_attempts(app, &[(key.to_string(), out.ok)]);
    } else {
        reset_elevate_attempt(app, key);
        if !out.ok {
            // 换过办法仍然没成：算这一条新路上的第一次，还留一次余地。
            let _ = record_elevate_attempts(app, &[(key.to_string(), false)]);
        }
    }
    Ok(out)
}

fn manual_items(rows: &[ElevateReceiptRow]) -> Vec<ManualItem> {
    rows.iter()
        .filter(|r| !r.ok && r.attempts >= ELEVATE_MANUAL_AFTER)
        .map(|r| manual_item(&r.key, r.attempts, &r.note))
        .collect()
}

/// 回执还值不值得念：没有时间戳的、放太久的都不算。
fn receipt_is_fresh(at_ms: i64, now_ms: i64) -> bool {
    if at_ms <= 0 {
        return false;
    }
    now_ms.saturating_sub(at_ms) <= ELEVATE_RECEIPT_TTL_MS
}

fn elevate_attempts_path(app: &AppHandle) -> Option<std::path::PathBuf> {
    app.path()
        .app_data_dir()
        .ok()
        .map(|dir| dir.join(ELEVATE_ATTEMPTS))
}

fn read_elevate_attempts(app: &AppHandle) -> ElevateAttempts {
    let Some(path) = elevate_attempts_path(app) else {
        return ElevateAttempts::default();
    };
    let Ok(text) = std::fs::read_to_string(&path) else {
        return ElevateAttempts::default();
    };
    let Ok(mut book) = serde_json::from_str::<ElevateAttempts>(&text) else {
        return ElevateAttempts::default();
    };
    prune_attempts(&mut book, now_ms());
    book
}

fn write_elevate_attempts(app: &AppHandle, book: &ElevateAttempts) -> Result<(), String> {
    let path = elevate_attempts_path(app).ok_or_else(|| "拿不到数据目录，次数没地方放".to_string())?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let text = serde_json::to_string(book).map_err(|e| e.to_string())?;
    std::fs::write(&path, text).map_err(|e| e.to_string())
}

/// 记这一次的结果。管理员的、就地做的，都从这一个口进——两处各写一份，迟早不同步。
pub fn record_elevate_attempts(app: &AppHandle, outcomes: &[(String, bool)]) -> Result<(), String> {
    if outcomes.is_empty() {
        return Ok(());
    }
    let mut book = read_elevate_attempts(app);
    note_attempts(&mut book, outcomes, now_ms());
    write_elevate_attempts(app, &book)
}

fn attempt_counts(app: &AppHandle) -> std::collections::BTreeMap<String, u32> {
    read_elevate_attempts(app)
        .entries
        .into_iter()
        .map(|(k, v)| (k, v.count))
        .collect()
}

/// 回执行按次数账补齐「试过几次」，并把满次数的项另摊一份。
fn apply_attempts(receipt: &mut ElevateReceipt, counts: &std::collections::BTreeMap<String, u32>) {
    for row in &mut receipt.rows {
        row.attempts = counts.get(&row.key).copied().unwrap_or(0);
    }
    receipt.manual = manual_items(&receipt.rows);
}

/// 「再试」之前先问一句：这一批里还有几项值得试、几项该交给人。
///
/// 界面与管理员那一份都先过这道闸：没有值得试的项就不该再弹一次 UAC——用户按了
/// 也是白按，还要多输一次密码。
pub fn retry_gate(app: &AppHandle, keys: &[String]) -> (Vec<String>, Vec<ManualItem>, usize) {
    let (taken, more) = retry_batch_scope(keys);
    let counts = attempt_counts(app);
    let (go, held) = split_manual(&taken, &counts);
    let manual = held
        .into_iter()
        .map(|(key, n)| manual_item(&key, n, ""))
        .collect();
    (go, manual, more)
}

fn elevate_receipt_path(app: &AppHandle) -> Option<std::path::PathBuf> {
    app.path()
        .app_data_dir()
        .ok()
        .map(|dir| dir.join(ELEVATE_RECEIPT))
}

/// 管理员那一份干完活，把结果留在数据目录里。
pub fn save_elevate_receipt(app: &AppHandle, outcomes: &[RetryOutcome]) -> Result<(), String> {
    let path = elevate_receipt_path(app).ok_or_else(|| "拿不到数据目录，回执没地方放".to_string())?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let pairs: Vec<(String, bool)> = outcomes.iter().map(|o| (o.key.clone(), o.ok)).collect();
    // 先记账再落回执：回执里要写「这一项试过几次」，读的正是刚记下的这本账。
    let _ = record_elevate_attempts(app, &pairs);
    let mut receipt = elevate_receipt_of(outcomes, now_ms());
    apply_attempts(&mut receipt, &attempt_counts(app));
    let text = serde_json::to_string(&receipt).map_err(|e| e.to_string())?;
    std::fs::write(&path, text).map_err(|e| e.to_string())
}

/// 「再试」要动的范围：去空、去重、按单次上限截断，多出来的报项数。
///
/// 与 `batch_take` 是同一套口径（一次最多 [`BATCH_LIMIT`] 项）：界面点的是「再试这
/// 2 项」，就不能悄悄扩成整档，也不能因为超限把后面几项吞掉不说。
fn retry_batch_scope(keys: &[String]) -> (Vec<String>, usize) {
    let mut taken: Vec<String> = Vec::new();
    for key in keys {
        let key = key.trim();
        if key.is_empty() || taken.iter().any(|k| k == key) {
            continue;
        }
        taken.push(key.to_string());
    }
    let more = taken.len().saturating_sub(BATCH_LIMIT);
    taken.truncate(BATCH_LIMIT);
    (taken, more)
}

/// 回执上「再试这 N 项」：只重做用户点的那几项，不重新归类整档。
///
/// 与 `blocked_batch` 的区别在入口：那边按病根取项（这一档现在都有谁），这边按回执
/// 里没成的那几条取项——用户看到的是「这 2 项没成」，按下去就必须正好是这 2 项。
pub fn retry_batch(app: &AppHandle, keys: &[String]) -> BlockedBatch {
    let (taken, more) = retry_batch_scope(keys);
    let counts = attempt_counts(app);
    let (go, held) = split_manual(&taken, &counts);
    let mut out = BlockedBatch {
        cause: "elevate".into(),
        more,
        ..Default::default()
    };
    // 试满次数的项不进这一轮：同一种办法再按一遍不会有别的结果，只会把同一句
    // 「没成」再报一次。它们改走 manual，由用户去看路径和占用者。
    for (key, n) in &held {
        out.manual.push(manual_item(key, *n, ""));
    }
    out.tried = go.len();
    let mut pairs: Vec<(String, bool)> = Vec::with_capacity(go.len());
    for key in &go {
        let one = match retry_key(app, key) {
            Ok(o) => o,
            Err(err) => RetryOutcome {
                key: key.clone(),
                freed_bytes: 0,
                ok: false,
                note: err,
            },
        };
        if one.ok {
            out.ok += 1;
            out.freed_bytes += one.freed_bytes;
        } else {
            out.failed += 1;
        }
        pairs.push((one.key.clone(), one.ok));
        out.rows.push(BlockedBatchRow {
            key: one.key,
            ok: one.ok,
            note: one.note,
        });
    }
    let _ = record_elevate_attempts(app, &pairs);
    out
}

/// 取走回执：**读一次就删**。同一件事反复报，用户会以为又发生了一次。
pub fn take_elevate_receipt(app: &AppHandle) -> Option<ElevateReceipt> {
    let path = elevate_receipt_path(app)?;
    let text = std::fs::read_to_string(&path).ok()?;
    let _ = std::fs::remove_file(&path);
    let mut receipt: ElevateReceipt = serde_json::from_str(&text).ok()?;
    if !receipt_is_fresh(receipt.at, now_ms()) {
        return None;
    }
    apply_attempts(&mut receipt, &attempt_counts(app));
    Some(receipt)
}

/// 把补清的结果并回上一轮：只换系统占用那一条，别的动作不重跑。
///
/// 补清不是「再跑一轮计划」：临时文件、回收站上一轮已经清过了，重跑一遍会让
/// 里面「这一轮删了多少」变成两轮之和，成效就重复计了。所以这里保留旧结果，
/// 只把 system_junk 换成新的，并重算总量。
fn merge_topup(
    prev: Option<CleanupRun>,
    fresh: ActionOutcome,
    left: JunkLeftover,
    withheld: Vec<String>,
    at: i64,
) -> CleanupRun {
    let mut run = prev.unwrap_or(CleanupRun {
        at,
        // 归口由调用方补（补清这条路带着计划进来）。
        plan_id: String::new(),
        dry_run: false,
        freed_bytes: 0,
        outcomes: Vec::new(),
        gated: false,
        reason: String::new(),
        leftover: JunkLeftover::default(),
        forecast_bytes: 0,
        forecast_blind: 0,
        forecast_ok: false,
        skips: Vec::new(),
topup: false,
    });
    run.outcomes.retain(|o| o.key != "system_junk");
    run.outcomes.push(fresh);
    run.leftover.skipped_admin = left.skipped_admin;
    run.leftover.withheld = withheld;
    run.dry_run = false;
    run.gated = false;
    run.at = at;
    run.freed_bytes = run.outcomes.iter().map(|o| o.bytes).sum();
    run
}

/// 提权之后补清「缺管理员」那一类，别的都不动。
///
/// 这条通道是给「上一轮因为没权限整项跳过」准备的：用户点了「以管理员补清」，
/// 新进程带着计划 id 起来，只把安全档里刚才跳过的那几项清掉。谨慎档一律不碰——
/// 那些项必须有人看着、逐条确认，不能因为「这次有管理员」就顺手一起删掉。
///
/// 结果并回上一轮：临时文件、回收站那些上次已经清过的动作不重跑，只替换
/// system_junk 这一条，计划和历史里看到的是「补齐之后的那一轮」。
pub fn topup_admin(app: &AppHandle, id: &str) -> Result<CleanupRun, String> {
    let mut file = load_file(app);
    let idx = file
        .plans
        .iter()
        .position(|p| p.id == id)
        .ok_or_else(|| format!("没有这个计划：{id}"))?;
    let plan = file.plans[idx].clone();
    if !plan.actions.system_junk {
        return Err("这条计划没勾系统占用，没有需要补清的项".into());
    }
    if !crate::bridge::is_elevated() {
        return Err("这次启动没有管理员权限，补清没有意义".into());
    }
    let configured = plan.junk_grant();
    let grant = configured.safe_only();
    let held = JunkLeftover {
        skipped_admin: Vec::new(),
        withheld: configured
            .cautious_ids()
            .into_iter()
            .map(str::to_string)
            .collect(),
    };
    // 补清是这一轮的续，但它是另一次进程在跑：重活之前同样先落占位。
    // 补清这一轮只动系统占用安全档：范围就是那一项。
    let mark = crate::modules::cleanup_log::begin_run(
        app,
        Source::Topup,
        &plan.id,
        &plan.name,
        &["system_junk".to_string()],
    );
    let (fresh, left) = run_system_junk(false, true, &grant, &held);
    let mut run = merge_topup(plan.last_run.clone(), fresh, left, held.withheld, now_ms() / 1000);
    run.plan_id = plan.id.clone();
    // 补清的轮次在历史里长得和普通轮次一样（它并回了上一轮的结果），必须自己说出来，
    // 否则「这次提权到底补上了什么」永远答不了。
    run.topup = true;

    file.plans[idx].last_run = Some(run.clone());
    file.history.push(run.clone());
    if file.history.len() > HISTORY_CAP {
        let drop = file.history.len() - HISTORY_CAP;
        file.history.drain(0..drop);
    }
    save_file(app, &file)?;
    crate::modules::cleanup_log::record_run(
        app,
        Source::Topup,
        &plan.id,
        &plan.name,
        &run,
        Some(mark),
    );
    notify_plan(app, &plan, &run);
    Ok(run)
}

/// 手动执行一条计划（试运行也走这里）。试运行不受门槛影响：它本来就是量尺。
pub fn run_now(
    app: &AppHandle,
    id: &str,
    dry_run: bool,
    confirm: Option<(String, Vec<String>)>,
) -> Result<CleanupRun, String> {
    let mut file = load_file(app);
    let idx = file
        .plans
        .iter()
        .position(|p| p.id == id)
        .ok_or_else(|| format!("没有这个计划：{id}"))?;
    let mut source = file.plans[idx].clone();
    // 手动执行时界面把「看过的范围」带回来：按那一份清，而不是按此刻文件里的配置。
    // 授权是否被放大由 bridge 先验过，这里只负责用它。
    if let Some((scope, exclude)) = confirm {
        source.junk_scope = Some(scope);
        source.junk_exclude = exclude;
    }
    // 重活之前先落一条「这一轮开始了」的占位：这一步之后进程要是没了，
    // 台账上至少留得下「开始过、没跑完」，下次启动会把它标成「已中断」。
    let mark = crate::modules::cleanup_log::begin_run(
        app,
        Source::Manual,
        &source.id,
        &source.name,
        &run_scope(&source.actions, &source.targets),
    );
    let (mut run, batch) = if dry_run {
        (
            execute_with(&source.actions, &source.targets, true, &source.junk_grant(), &JunkLeftover::default()),
            None,
        )
    } else {
        // 手动执行：人在场，按配置的完整范围走（界面会先点名谨慎项）。
        run_plan_full(&source, now_ms(), false)
    };
    // 试运行那条路不经过 `run_plan_full`，这里统一补上归属：
    // 归不上账的轮次在对账里会被整条忽略，静默漏掉比报错更难查。
    run.plan_id = source.id.clone();
    if let Some(batch) = batch {
        file.pending.push(batch);
    }
    let now = now_local();
    {
        let plan = &mut file.plans[idx];
        plan.last_run = Some(run.clone());
        if !dry_run {
            plan.last_key = minute_key(&now);
        }
    }
    let notified = file.plans[idx].clone();
    file.history.push(run.clone());
    if file.history.len() > HISTORY_CAP {
        let drop = file.history.len() - HISTORY_CAP;
        file.history.drain(0..drop);
    }
    save_file(app, &file)?;
    // 台账把手动执行也算进总账：成效卡上的回收量不能只算计划。
    crate::modules::cleanup_log::record_run(
        app,
        Source::Manual,
        &notified.id,
        &notified.name,
        &run,
        Some(mark),
    );
    notify_plan(app, &notified, &run);
    Ok(run)
}

/// 只补做断掉那一轮剩下的固定动作。
///
/// 「还剩 2 项没动」不该只是一句只能读的话：按最近一次中断轮的 `planned - done` 重算一份
/// 范围，**只在计划自己配的授权里**跑（无人值守那一档：谨慎项照旧按下来，要动它们得走
/// 「立即执行」那条点名确认的路），记成 `topup` 续跑流水。不覆盖 `last_run`：那是一整轮的
/// 结果，补做只是它的尾巴。
///
/// 目录目标不从这个入口走：删用户点的目录先进复核窗口，绕过去等于把最危险的一步变成
/// 一次点击。剩下的只有目录时直接说清楚，让用户走「立即执行」。
pub fn run_left(app: &AppHandle, id: &str) -> Result<CleanupRun, String> {
    let plan = list(app)
        .into_iter()
        .find(|plan| plan.id == id)
        .ok_or_else(|| format!("没有这个计划：{id}"))?;
    let entries = cleanup_log::list(app, 365, Some("plan"), None);
    let scope = cleanup_log::break_scope_of(&entries, &plan.id)
        .ok_or_else(|| "这条计划没有断在半路的轮次".to_string())?;
    if scope.left.is_empty() {
        return Err("最近那次中断没留下没做完的项".into());
    }
    // 已经补过的那几项不再算数：否则连点两下就变成又清一遍。
    let pending = scope.pending();
    if pending.is_empty() {
        return Err("上次没动的那几项已经补完了".into());
    }
    let (actions, targets, folder_left) = left_scope(&plan, &pending);
    if !actions.any() {
        return Err(if folder_left.is_empty() {
            "剩下的项已经不在计划里了，没有可补做的".to_string()
        } else {
            "剩下的是目录目标：走「立即执行」，它会先进复核窗口".to_string()
        });
    }
    let (grant, held) = plan_junk_job(&plan, true);
    let planned = run_scope(&actions, &targets);
    let mark = cleanup_log::begin_run(app, Source::Topup, &plan.id, &plan.name, &planned);
    let run = execute_with(&actions, &targets, false, &grant, &held);
    cleanup_log::record_run(
        app,
        Source::Topup,
        &plan.id,
        &plan.name,
        &run,
        Some(mark),
    );
    Ok(run)
}

/// 守卫换手时的候选清单：每条启用的计划「现在能清出多少」。
///
/// 量取自缓存快照（与门槛用的是同一把尺子），带目录目标的计划量不准——
/// 那种标成 `guess`，排在确知量之后，只在没有别的选择时才试一次。
pub fn guard_hands(app: &AppHandle) -> Vec<crate::modules::disk_guard::Hand> {
    let mut hands = Vec::new();
    for plan in list(app) {
        if !plan.enabled {
            continue;
        }
        let (junk, _) = plan_junk_job(&plan, true);
        let (estimated, unknown) = gauge_cached(&plan.actions, &junk);
        hands.push(crate::modules::disk_guard::Hand {
            id: plan.id.clone(),
            name: plan.name.clone(),
            bytes: if unknown == 0 { estimated.max(0) } else { 0 },
            guess: unknown > 0 || !plan.targets.is_empty(),
        });
    }
    hands
}

/// 水位守卫见底时跑的那一轮：只跑用户点名的那条计划。
///
/// 与「立即执行」的差别只有三处：没人点头（谨慎项照旧按下来）、不覆盖 `last_key`
/// （那是「按点触发」的记账，守卫不是按点）、记成 `guard` 来源（台账上分得清是
/// 守卫动的还是时间到了）。其余全部交给 `run_plan_full`：试运行、回收量门槛、
/// 目录复核窗口一项都不跳过——守卫只决定「什么时候跑」，不许扩大「跑什么」。
///
/// 还有一批目录在等确认时直接拒掉：再跑一遍只会把同一个目录堆成两个批次。
pub fn run_guard(app: &AppHandle, id: &str) -> Result<CleanupRun, String> {
    let mut file = load_file(app);
    let idx = file
        .plans
        .iter()
        .position(|plan| plan.id == id)
        .ok_or_else(|| format!("没有这个计划：{id}"))?;
    if !file.plans[idx].enabled {
        return Err("这条计划是停用的".into());
    }
    if file.pending.iter().any(|batch| batch.plan_id == id) {
        return Err("这条计划还有一批目录在等确认".into());
    }
    let source = file.plans[idx].clone();
    let mark = cleanup_log::begin_run(
        app,
        Source::Guard,
        &source.id,
        &source.name,
        &run_scope(&source.actions, &source.targets),
    );
    let (run, batch) = run_plan_full(&source, now_ms(), true);
    if let Some(batch) = batch {
        file.pending.push(batch);
    }
    file.plans[idx].last_run = Some(run.clone());
    file.history.push(run.clone());
    if file.history.len() > HISTORY_CAP {
        let drop = file.history.len() - HISTORY_CAP;
        file.history.drain(0..drop);
    }
    save_file(app, &file)?;
    cleanup_log::record_run(
        app,
        Source::Guard,
        &source.id,
        &source.name,
        &run,
        Some(mark),
    );
    notify_plan(app, &source, &run);
    Ok(run)
}

/// 把「剩下哪几项」翻成本轮真要跑的那份范围。
///
/// 固定动作按 key 对上；目录目标只能从计划自己配的那几处里找——找不到就单列进第三项，
/// 由调用方拒掉（绝不按 key 造路径）。返回的目录目标已经校验过同源，可以直接跑。
fn left_scope(
    plan: &CleanupPlan,
    left: &[String],
) -> (CleanupActions, Vec<PlanTarget>, Vec<String>) {
    let mut actions = CleanupActions::default();
    let mut targets: Vec<PlanTarget> = Vec::new();
    let mut folder_left: Vec<String> = Vec::new();
    for key in left {
        match key.as_str() {
            "temp_files" => actions.temp_files = true,
            "recycle_bin" => actions.recycle_bin = true,
            "thumbnail_cache" => actions.thumbnail_cache = true,
            "wsl_compact" => actions.wsl_compact = true,
            "system_junk" => actions.system_junk = true,
            other => match plan
                .targets
                .iter()
                .find(|target| folder_log_key(&target.path) == *other)
            {
                Some(target) => targets.push(target.clone()),
                None => folder_left.push(other.to_string()),
            },
        }
    }
    // 中断那份清单是**当时**的范围：这中间用户可能已经把某一项关掉了。关掉是「不再做」，
    // 补做不能把它偷偷打开，所以还要和计划现在的配置取一次交集。
    let actions = CleanupActions {
        temp_files: actions.temp_files && plan.actions.temp_files,
        recycle_bin: actions.recycle_bin && plan.actions.recycle_bin,
        thumbnail_cache: actions.thumbnail_cache && plan.actions.thumbnail_cache,
        wsl_compact: actions.wsl_compact && plan.actions.wsl_compact,
        system_junk: actions.system_junk && plan.actions.system_junk,
    };
    (actions, targets, folder_left)
}

/// 调度线程每轮调一次：先处理到点的待确认批次，再让到点的计划就地执行。
/// 返回本轮真跑了几条（含被门槛跳过、记了历史的），供日志使用。
pub fn tick(app: &AppHandle) -> usize {
    let now = now_local();
    let mut file = load_file(app);
    let mut ran = 0usize;
    // 每条都是一轮：`Option<i64>` 是这一轮的占位时刻，收尾时凭它撤占位。
    let mut notices: Vec<(CleanupPlan, CleanupRun, Option<i64>)> = Vec::new();

    // 复核窗口是按秒算的，先按秒把超时的那几批结掉，再按分钟判计划到点。
    let ms = now_ms();
    let mut expired: Vec<PendingBatch> = Vec::new();
    file.pending.retain(|batch| {
        if batch.due_at * 1000 <= ms {
            expired.push(batch.clone());
            false
        } else {
            true
        }
    });
    for batch in expired {
        let mark = crate::modules::cleanup_log::begin_run(
            app,
            Source::Plan,
            &batch.plan_id,
            &batch.plan_name,
            &batch_scope(&batch.targets),
        );
        let run = execute_batch(&batch);
        let plan = file.plans.iter_mut().find(|p| p.id == batch.plan_id);
        if let Some(plan) = plan {
            plan.last_run = Some(run.clone());
            notices.push((plan.clone(), run.clone(), Some(mark)));
        } else {
            // 计划已经被删了，这一轮没有可归主的结果：撤掉占位，
            // 免得下次启动把它误判成「已中断」。
            crate::modules::cleanup_log::clear_run(app, mark, &batch.plan_id);
        }
        file.history.push(run);
        ran += 1;
    }

    for i in 0..file.plans.len() {
        if !is_due(&file.plans[i], &now) {
            continue;
        }
        let source = file.plans[i].clone();
        // 调度线程到点跑：没人点头，谨慎档一律按下来不动。
        let mark = crate::modules::cleanup_log::begin_run(
            app,
            Source::Plan,
            &source.id,
            &source.name,
            &run_scope(&source.actions, &source.targets),
        );
        let (run, batch) = run_plan_full(&source, ms, true);
        if let Some(batch) = batch {
            file.pending.push(batch);
        }
        {
            let plan = &mut file.plans[i];
            plan.last_run = Some(run.clone());
            plan.last_key = minute_key(&now);
        }
        notices.push((file.plans[i].clone(), run.clone(), Some(mark)));
        file.history.push(run);
        ran += 1;
    }
    if ran > 0 {
        if file.history.len() > HISTORY_CAP {
            let drop = file.history.len() - HISTORY_CAP;
            file.history.drain(0..drop);
        }
        let _ = save_file(app, &file);
        for (plan, run, mark) in notices {
            crate::modules::cleanup_log::record_run(
                app,
                Source::Plan,
                &plan.id,
                &plan.name,
                &run,
                mark,
            );
            notify_plan(app, &plan, &run);
        }
    }
    ran
}

/// 按批次里冻结的时间点清一遍目录。批次已经进过用户视线，这里不再问。
fn execute_batch(batch: &PendingBatch) -> CleanupRun {
    let mut outcomes = Vec::new();
    let mut skips: Vec<SkipHit> = Vec::new();
    for target in &batch.targets {
        let cutoff = batch.staged_ms - target.days() as i64 * 24 * 60 * 60 * 1000;
        let pass = run_target_cutoff_full(target, false, cutoff);
        skips.extend(pass.skips);
        outcomes.push(pass.outcome);
    }
    let freed_bytes = outcomes.iter().map(|o| o.bytes).sum();
    // 批次里一个目录都没有时不摆对账（没有量可对）。
    let forecast_ok = !batch.targets.is_empty();
    CleanupRun {
        at: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0),
        plan_id: batch.plan_id.clone(),
        dry_run: false,
        freed_bytes,
        outcomes,
        gated: false,
        reason: String::new(),
        leftover: JunkLeftover::default(),
        // 预演就是建批次那一刻量下来的那份：确认发生在之后，但「够不够老」按
        // 冻结的切点算，两次读的是同一批文件，差额只可能是这中间文件变了或删不掉。
        forecast_bytes: if forecast_ok { batch.bytes as i64 } else { 0 },
        forecast_blind: 0,
        forecast_ok,
        skips,
topup: false,
    }
}

/// 等确认的批次，按建立时间正序。
pub fn pending_list(app: &AppHandle) -> Vec<PendingBatch> {
    load_file(app).pending
}

/// 撤销：把这一批丢掉，并留一条「已撤销」的历史痕迹。
pub fn pending_cancel(app: &AppHandle, id: &str) -> Result<(), String> {
    let mut file = load_file(app);
    let idx = file
        .pending
        .iter()
        .position(|b| b.id == id)
        .ok_or_else(|| format!("没有这个批次：{id}"))?;
    let batch = file.pending.remove(idx);
    let run = CleanupRun {
        at: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0),
        plan_id: batch.plan_id.clone(),
        dry_run: true,
        freed_bytes: 0,
        outcomes: batch
            .targets
            .iter()
            .map(|t| {
                skipped_outcome(
                    "folder",
                    format!("{}：已在复核窗口内撤销，一个文件都没删", short_name(&t.path)),
                )
            })
            .collect(),
        gated: false,
        reason: String::new(),
        leftover: JunkLeftover::default(),
        forecast_bytes: 0,
        forecast_blind: 0,
        forecast_ok: false,
        skips: Vec::new(),
topup: false,
    };
    if let Some(plan) = file.plans.iter_mut().find(|p| p.id == batch.plan_id) {
        plan.last_run = Some(run.clone());
    }
    file.history.push(run.clone());
    if file.history.len() > HISTORY_CAP {
        let drop = file.history.len() - HISTORY_CAP;
        file.history.drain(0..drop);
    }
    save_file(app, &file)?;
    // 复核窗口内撤销：一个文件都没删，但它确实是一轮，得进流水，
    // 否则「这一轮到点到底跑没跑」在台账上就断了。
    crate::modules::cleanup_log::record_run(
        app,
        Source::Cancelled,
        &batch.plan_id,
        &batch.plan_name,
        &run,
        None,
    );
    Ok(())
}

/// 立即执行：不用等窗口走完。
pub fn pending_run(app: &AppHandle, id: &str) -> Result<CleanupRun, String> {
    let mut file = load_file(app);
    let idx = file
        .pending
        .iter()
        .position(|b| b.id == id)
        .ok_or_else(|| format!("没有这个批次：{id}"))?;
    let batch = file.pending.remove(idx);
    let mark = crate::modules::cleanup_log::begin_run(
        app,
        Source::Plan,
        &batch.plan_id,
        &batch.plan_name,
        &batch_scope(&batch.targets),
    );
    let run = execute_batch(&batch);
    let notified = if let Some(plan) = file.plans.iter_mut().find(|p| p.id == batch.plan_id) {
        plan.last_run = Some(run.clone());
        Some(plan.clone())
    } else {
        None
    };
    file.history.push(run.clone());
    if file.history.len() > HISTORY_CAP {
        let drop = file.history.len() - HISTORY_CAP;
        file.history.drain(0..drop);
    }
    save_file(app, &file)?;
    crate::modules::cleanup_log::record_run(
        app,
        Source::Plan,
        &batch.plan_id,
        &batch.plan_name,
        &run,
        Some(mark),
    );
    if let Some(plan) = &notified {
        notify_plan(app, plan, &run);
    }
    Ok(run)
}

fn short_name(path: &str) -> String {
    std::path::Path::new(path)
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| path.to_string())
}


#[cfg(test)]
mod tests {
    #[test]
    fn retry_dispatch_covers_every_log_key() {
        use super::{key_path, retry_kind_of, RetryKind};
        assert_eq!(retry_kind_of("temp_files"), Some(RetryKind::TempFiles));
        assert_eq!(retry_kind_of("system_junk"), Some(RetryKind::SystemJunk));
        assert_eq!(retry_kind_of("folder:C:\\Data"), Some(RetryKind::Folder));
        // 未知 key 不猜：猜错了会拿错的动作去真删东西。
        assert_eq!(retry_kind_of("junk:wer"), None);
        assert_eq!(retry_kind_of(""), None);
        assert_eq!(key_path("folder:C:\\Data").as_deref(), Some("C:\\Data"));
        assert_eq!(key_path("recycle_bin"), None);
    }

    use super::*;

    #[test]
    fn verdict_puts_the_gate_first() {
        // 门槛挡住时这一轮什么都发生不了：不能被「量不准」或「试运行」盖掉。
        assert_eq!(verdict_of(true, false, false), "gated");
        assert_eq!(verdict_of(true, true, true), "gated");
        assert_eq!(verdict_of(false, true, true), "dry");
        assert_eq!(verdict_of(false, false, true), "blind");
        assert_eq!(verdict_of(false, false, false), "run");
    }

    fn plan_from(v: serde_json::Value) -> CleanupPlan {
        serde_json::from_value(v).expect("plan json")
    }

    /// 「到点到底会不会删」四种结论各自成立，且门槛只对可测量的动作生效。
    ///
    /// 这一行是计划页唯一的结论句：dry_run 缺字段时后端兜底为 true，界面若自己
    /// 再算一遍，最容易出的错就是把「只测算」显示成「真删」。
    #[test]
    fn runs_as_tells_the_truth_for_every_switch_combo() {
        let base = serde_json::json!({
            "id": "p",
            "name": "p",
            "time": "03:30",
            "actions": { "temp_files": true }
        });
        // 缺字段：后端兜底 dry_run=true、enabled=true → 只测算。
        assert_eq!(runs_as_of(&plan_from(base.clone())), "dry");

        let mut v = base.clone();
        v["dry_run"] = serde_json::json!(false);
        assert_eq!(runs_as_of(&plan_from(v.clone())), "live");

        // 停用优先于一切：停着的计划说「只测算」会让人以为它还在跑。
        let mut off = base.clone();
        off["enabled"] = serde_json::json!(false);
        assert_eq!(runs_as_of(&plan_from(off)), "off");

        let mut gated = v.clone();
        gated["min_bytes"] = serde_json::json!(2_000_000_000i64);
        assert_eq!(runs_as_of(&plan_from(gated)), "gated");

        // 带目录目标的计划不参与门槛：门槛靠快照估算，目录的量只能走一遍才知道。
        let mut with_target = {
            let mut x = v.clone();
            x["min_bytes"] = serde_json::json!(2_000_000_000i64);
            x
        };
        with_target["targets"] = serde_json::json!([{ "path": "D:\\\\Temp", "older_days": 30 }]);
        assert_eq!(
            runs_as_of(&plan_from(with_target)),
            "live",
            "带目录目标的计划门槛不参与，不能说成「低于门槛就跳过」"
        );

        // 只选 WSL 压缩（不可测量）时门槛同样不参与。
        let mut wsl = base.clone();
        wsl["dry_run"] = serde_json::json!(false);
        wsl["actions"] = serde_json::json!({ "wsl_compact": true });
        wsl["min_bytes"] = serde_json::json!(2_000_000_000i64);
        assert_eq!(runs_as_of(&plan_from(wsl)), "live");
    }

    /// 计划的两份授权：到点那份只含安全档，完整范围那份才含谨慎项。
    ///
    /// 体检行要摆两个数（自动轮会清多少 / 谨慎档占了多少），两个数必须各取自己那份
    /// 授权。取错一份就是「读到 447 MB、实际只清 13 MB」那种自相矛盾。
    #[test]
    fn plan_grants_split_safe_from_careful() {
        let plan: CleanupPlan = serde_json::from_value(serde_json::json!({
            "id": "p1",
            "name": "夜清",
            "time": "03:30",
            "actions": { "system_junk": true },
            "junk_scope": "safe_careful"
        }))
        .expect("plan json");
        let auto = unattended_junk_grant(&plan);
        let configured = configured_junk_grant(&plan);
        assert!(
            auto.cautious_ids().is_empty(),
            "到点那份授权不许含谨慎项——半夜删掉就找不回来"
        );
        assert!(
            !configured.cautious_ids().is_empty(),
            "完整范围那份必须含谨慎项，否则体检行的「谨慎档」永远报 0"
        );
        assert!(
            auto.ids().iter().all(|id| configured.ids().contains(id)),
            "安全档必须是完整范围的子集"
        );
    }

    /// 诊断：把真实落盘文件按本模块结构解析并判触发。
    #[test]
    #[ignore]
    fn probe_real_plan_file() {
        let appdata = std::env::var("APPDATA").expect("APPDATA");
        let path = std::path::PathBuf::from(appdata)
            .join("com.dockio.desktop")
            .join("cleanup-plans.json");
        let raw = std::fs::read_to_string(&path).expect("read plan file");
        let top: serde_json::Value = serde_json::from_str(&raw).expect("top json");
        let inner = top.get("plans").expect("plans key").clone();
        match serde_json::from_value::<PlanFile>(inner) {
            Ok(file) => {
                println!("plans={} history={}", file.plans.len(), file.history.len());
                for p in &file.plans {
                    let (h, m) = parse_hhmm(&p.time).expect("hhmm");
                    println!(
                        "id={} time={} days={:?} enabled={} min={} notify={} any={} last_key={}",
                        p.id, p.time, p.days, p.enabled, p.min_bytes, p.notify, p.actions.any(),
                        p.last_key
                    );
                    let now = LocalTime {
                        year: 2026,
                        month: 12,
                        day: 21,
                        hour: h,
                        minute: m,
                        weekday: 1,
                    };
                    println!("  is_due@mon={}", is_due(p, &now));
                }
            }
            Err(e) => println!("PARSE FAIL: {e}"),
        }
    }

    fn plan(time: &str, days: Vec<&str>, enabled: bool) -> CleanupPlan {
        CleanupPlan {
            id: "p1".into(),
            name: "测试".into(),
            days: days.into_iter().map(str::to_string).collect(),
            time: time.into(),
            actions: CleanupActions {
                temp_files: true,
                recycle_bin: false,
                thumbnail_cache: false,
                wsl_compact: false,
                system_junk: false,
            },
            enabled,
            last_run: None,
            last_key: 0,
            min_bytes: 0,
            notify: false,
            dry_run: false,
            targets: Vec::new(),
            review_minutes: 10,
            runs_as: None,
            junk_scope: None,
            junk_exclude: Vec::new(),
        }
    }

    /// 名字 / 时间 / 星期不建试验，清理行为才算改动。
    ///
    /// 三种情况各对应一次真实的疑惑：只改名保存后改动账一条没有（以为没记上）、
    /// 只改星期被当成改动（试验里全是「无法判定」）、真改了门槛却没建试验（没法往回退）。
    #[test]
    fn cosmetic_edits_do_not_count_as_behaviour_change() {
        let base = plan("03:30", vec!["mon", "fri"], true);

        // 只改名字 + 时间：不算改动，但要说得出改了什么。
        let mut renamed = base.clone();
        renamed.name = "换个名字".into();
        renamed.time = "04:10".into();
        let keys = change_keys_of(&base, &renamed);
        assert!(keys.behavior.is_empty(), "改名改时间不该建对照试验");
        assert_eq!(keys.cosmetic, vec!["name".to_string(), "time".to_string()]);

        // 星期只是换顺序：同一个计划，不算改动。
        let mut reordered = base.clone();
        reordered.days = vec!["fri".into(), "mon".into()];
        let keys = change_keys_of(&base, &reordered);
        assert!(keys.behavior.is_empty());
        assert!(keys.cosmetic.is_empty(), "勾选顺序不同不是配置改动");

        // 星期真的变了：仍不算行为改动，但要报出来。
        let mut rescheduled = base.clone();
        rescheduled.days = vec!["sun".into()];
        let keys = change_keys_of(&base, &rescheduled);
        assert!(keys.behavior.is_empty());
        assert_eq!(keys.cosmetic, vec!["days".to_string()]);

        // 改门槛：这是行为改动，必须建试验。
        let mut tighter = base.clone();
        tighter.min_bytes = 512 * 1024 * 1024;
        let keys = change_keys_of(&base, &tighter);
        assert_eq!(keys.behavior, vec!["min_bytes".to_string()]);
        assert!(keys.cosmetic.is_empty());
    }

    /// 到点自己跑的那一轮不许碰谨慎项：连排除项都没配的宽范围，也必须降到安全档，
    /// 并且如实报出被按下哪几项。手动执行则按配置的完整范围走——那条路上有人在看。
    #[test]
    fn unattended_run_downgrades_to_safe_and_names_what_it_held() {
        let mut p = plan("03:30", vec!["mon"], true);
        p.actions.system_junk = true;
        p.junk_scope = Some(crate::modules::system_junk::SCOPE_SAFE_CAREFUL.into());

        let (unattended, held) = plan_junk_job(&p, true);
        assert_eq!(
            unattended.scope,
            crate::modules::system_junk::SCOPE_SAFE,
            "无人值守必须降到安全档"
        );
        assert!(held.total() > 0, "宽范围里一定有谨慎项，要报出被按下几项");
        assert_eq!(
            held.total(),
            held.withheld.len(),
            "无人值守按下的一定是谨慎档，不会混进需管理员那一类"
        );
        assert!(
            !held.withheld.contains(&"wer_user".to_string()),
            "安全档的项不该出现在「按下的」名单里"
        );
        assert!(unattended.cautious_ids().is_empty());

        let (manual, held_manual) = plan_junk_job(&p, false);
        assert_eq!(
            manual.scope,
            crate::modules::system_junk::SCOPE_SAFE_CAREFUL,
            "手动执行按配置的范围走"
        );
        assert!(held_manual.is_empty());

        // 本来就是安全档的计划：原样执行，不用报「按下了几项」。
        p.junk_scope = None;
        let (safe, held_safe) = plan_junk_job(&p, true);
        assert_eq!(safe.scope, crate::modules::system_junk::SCOPE_SAFE);
        assert!(held_safe.is_empty());
    }

    /// 提权进程只认完整的 `--topup-plan=<id>`：认错就等于给别的计划补一刀。
    #[test]
    fn topup_arg_only_takes_its_own_prefix() {
        let a = |v: Vec<&str>| topup_plan_arg(v.into_iter().map(str::to_string));
        assert_eq!(a(vec!["--topup-plan=p1"]), Some("p1".to_string()));
        assert_eq!(
            a(vec!["--autostart", "--topup-plan=p2"]),
            Some("p2".to_string()),
            "别的开关混在一起也要认出来"
        );
        assert_eq!(a(vec!["--topup-plan="]), None, "空 id 不许当成有效参数");
        assert_eq!(a(vec!["--topup-plan=  "]), None);
        assert_eq!(a(vec!["--topup-plan"]), None, "缺等号的是另一个参数");
        assert_eq!(a(vec!["--autostart"]), None);
        assert_eq!(a(Vec::new()), None);
    }

    /// 补清只换系统占用那一条：上一轮清过的临时文件不能被算第二遍，
    /// 谨慎项也不能因为「这次有管理员」就从「按下的」名单里消失。
    #[test]
    fn topup_replaces_only_the_junk_outcome() {
        let prev = run_at(
            1_700_000_000,
            false,
            false,
            vec![
                outcome("temp_files", 20_000_000, true, "删除 1200 个"),
                outcome("system_junk", 0, true, "整条跳过"),
            ],
        );
        let merged = merge_topup(
            Some(prev),
            outcome("system_junk", 13_000_000, true, "删除 1 项"),
            JunkLeftover {
                skipped_admin: Vec::new(),
                withheld: Vec::new(),
            },
            vec!["cbs_logs".into(), "windows_old".into()],
            1_800_000_000,
        );
        assert_eq!(
            merged.outcomes.len(),
            2,
            "系统占用那条是被替换，不是追加：同一轮里不能有两条 system_junk"
        );
        assert_eq!(
            merged.outcomes.iter().filter(|o| o.key == "system_junk").count(),
            1
        );
        assert_eq!(merged.outcomes[0].key, "temp_files", "别的动作不能被重跑或丢掉");
        assert_eq!(merged.outcomes[0].bytes, 20_000_000);
        assert_eq!(
            merged.freed_bytes,
            33_000_000,
            "总量要按合并后的清单重算，不是两轮相加"
        );
        assert!(merged.leftover.skipped_admin.is_empty(), "提权补完之后不该还剩缺管理员");
        assert_eq!(
            merged.leftover.withheld,
            vec!["cbs_logs".to_string(), "windows_old".to_string()],
            "谨慎项仍然被按着，要留在名单里"
        );
        assert_eq!(merged.at, 1_800_000_000);

        // 没有上一轮（计划刚建就被补清）：也要能成一条完整记录。
        let lone = merge_topup(
            None,
            outcome("system_junk", 10, true, "删除 1 项"),
            JunkLeftover::default(),
            Vec::new(),
            1_800_000_000,
        );
        assert_eq!(lone.freed_bytes, 10);
        assert_eq!(lone.outcomes.len(), 1);
    }

    /// 老执行记录里没有 `leftover` 字段：读回来必须当成「都清到了」，
    /// 不能让一条历史记录把整份计划文件读废。
    #[test]
    fn old_run_records_without_leftover_still_parse() {
        let json = r#"{"at":1766300000,"dry_run":false,"freed_bytes":1024,
            "outcomes":[],"gated":false,"reason":""}"#;
        let run: CleanupRun = serde_json::from_str(json).expect("老记录要能读");
        assert!(run.leftover.is_empty());
        let again = serde_json::to_string(&run).expect("要能写回");
        assert!(again.contains("leftover"), "写回后要带上这个字段");
    }

    /// 有效期只认计划里那个目录：别的目录、别的计划都不许被顺手改掉。
    #[test]
    fn folder_tune_changes_only_the_named_directory() {        let mut a = plan("03:30", vec!["mon"], true);
        a.id = "a".into();
        a.targets = vec![
            PlanTarget { path: "D:\\Apps".into(), older_days: 30 },
            PlanTarget { path: "D:\\Logs".into(), older_days: 30 },
        ];
        let mut b = plan("04:00", vec!["tue"], true);
        b.id = "b".into();
        b.targets = vec![PlanTarget { path: "d:/apps/".into(), older_days: 90 }];
        let mut plans = vec![a, b];

        let touched = tune_folder_targets(&mut plans, "D:\\Apps", Some(7));
        assert_eq!(touched, 2, "同一目录换种写法也算命中，两条都要改");
        assert_eq!(plans[0].targets[0].older_days, 7);
        assert_eq!(plans[0].targets[1].older_days, 30, "别的目录不许动");
        assert_eq!(plans[1].targets[0].older_days, 7);
        assert_eq!(plans[1].targets[0].path, "d:/apps/", "只改年龄线，不改用户写的路径");

        let again = tune_folder_targets(&mut plans, "D:\\Apps", Some(7));
        assert_eq!(again, 0, "已经是 7 天，不该重复计数");
    }

    /// 摘掉最后一个目标、又没有任何固定动作，这条计划只会白跑：顺手停用。
    #[test]
    fn folder_tune_removal_disables_a_plan_left_with_nothing_to_do() {
        let mut empty = plan("03:30", vec!["mon"], true);
        empty.id = "empty".into();
        empty.actions = CleanupActions {
            temp_files: false,
            recycle_bin: false,
            thumbnail_cache: false,
            wsl_compact: false,
            system_junk: false,
        };
        empty.targets = vec![PlanTarget { path: "D:\\Apps".into(), older_days: 30 }];

        let mut keep = plan("04:00", vec!["tue"], true);
        keep.id = "keep".into();
        keep.targets = vec![
            PlanTarget { path: "D:\\Apps".into(), older_days: 30 },
            PlanTarget { path: "D:\\Logs".into(), older_days: 60 },
        ];

        let mut plans = vec![empty, keep];
        let touched = tune_folder_targets(&mut plans, "D:\\Apps", None);
        assert_eq!(touched, 2);
        assert!(plans[0].targets.is_empty());
        assert!(!plans[0].enabled, "没有动作也没有目标，必须停用，不能留着空跑");
        assert_eq!(plans[1].targets.len(), 1);
        assert_eq!(plans[1].targets[0].path, "D:\\Logs");
        assert!(plans[1].enabled, "还留着别的目标，计划照旧启用");

        let none = tune_folder_targets(&mut plans, "E:\\Nowhere", None);
        assert_eq!(none, 0, "没配过这处目录就该报 0，让调用方别写盘");
    }

    /// 会毁数据的开关，缺字段时必须倒向「不动」：真机丢过 24 GB。
    #[test]
    fn missing_dry_run_field_defaults_to_dry() {
        let value = serde_json::json!({
            "id": "p1",
            "name": "老配置",
            "time": "03:30",
            "days": ["mon"],
            "actions": {
                "temp_files": true,
                "recycle_bin": false,
                "thumbnail_cache": false,
                "wsl_compact": false
            }
        });
        let p: CleanupPlan = serde_json::from_value(value).expect("老配置要能读");
        assert!(p.dry_run, "缺 dry_run 必须按试运行处理，不许真删");
        // 显式关掉试运行才真删，且写出去再读回来不能翻面。
        let real = plan("03:30", vec!["mon"], true);
        let back: CleanupPlan =
            serde_json::from_value(serde_json::to_value(&real).unwrap()).expect("roundtrip");
        assert!(!back.dry_run);
    }

    fn at(weekday: u16, hour: u16, minute: u16) -> LocalTime {
        LocalTime {
            year: 2026,
            month: 12,
            day: 21,
            weekday,
            hour,
            minute,
        }
    }

    /// 一条坏数据不许把其它计划一起废掉：真机就是这么丢的计划。
    #[test]
    fn recover_keeps_good_plans_when_one_is_bad() {
        let good = plan("03:30", vec!["mon"], true);
        let mut bad = serde_json::to_value(plan("04:30", vec!["tue"], true)).unwrap();
        bad["last_key"] = serde_json::json!("不是整数");
        let value = serde_json::json!({
            "plans": [serde_json::to_value(&good).unwrap(), bad],
            "history": [],
        });
        assert!(serde_json::from_value::<PlanFile>(value.clone()).is_err());
        let (file, dropped) = recover_file(value);
        assert_eq!(file.plans.len(), 1);
        assert_eq!(file.plans[0].id, "p1");
        assert_eq!(dropped, 1);
    }

    /// 正常落盘的文件走快路径，一条不丢。
    #[test]
    fn recover_keeps_every_plan_in_a_clean_file() {
        let value = serde_json::json!({
            "plans": [
                serde_json::to_value(plan("03:30", vec!["mon"], true)).unwrap(),
                serde_json::to_value(plan("04:30", vec![], false)).unwrap(),
            ],
            "history": [],
        });
        assert!(serde_json::from_value::<PlanFile>(value.clone()).is_ok());
        let (file, dropped) = recover_file(value);
        assert_eq!(file.plans.len(), 2);
        assert_eq!(dropped, 0);
    }

    /// 门槛只认调用方交进来的那份读数。
    ///
    /// 判门槛与写预演必须同源：两处各量一次，用户刚清过临时文件就会得到
    /// 「预演说能收 8 GB、门槛说不到 1 GB」的两套结论。所以 gate 自己不再量。
    #[test]
    fn gate_reads_the_numbers_it_was_handed() {
        let plan = plan_from(serde_json::json!({
            "id": "p1",
            "name": "夜间",
            "time": "03:00",
            "actions": { "temp_files": true },
            "min_bytes": 1024,
        }));
        assert!(gate_run(&plan, 4096, 0).is_none(), "过门槛不该挡");
        let hit = gate_run(&plan, 512, 0).expect("低于门槛要挡");
        assert!(hit.gated);
        assert!(gate_run(&plan, 0, 1).is_none(), "有项量不准就不下结论");
    }

    fn run_at(at: i64, dry: bool, gated: bool, outcomes: Vec<ActionOutcome>) -> CleanupRun {
        CleanupRun {
            at,
            plan_id: String::new(),
            dry_run: dry,
            freed_bytes: outcomes.iter().map(|o| o.bytes).sum(),
            outcomes,
            gated,
            reason: String::new(),
            leftover: Default::default(),
            forecast_bytes: 0,
            forecast_blind: 0,
            forecast_ok: false,
            skips: Vec::new(),
topup: false,
        }
    }

    /// 把几轮执行按真实路径转成台账条目：`entries_of_run` 是产品里唯一的手，
    /// 测试也走它，免得把 `gated` 这类字段在两边各写一遍。
    fn plan_entries(
        plan_id: &str,
        runs: Vec<(i64, bool, bool, Vec<ActionOutcome>)>,
    ) -> Vec<cleanup_log::LogEntry> {
        runs.into_iter()
            .flat_map(|(at, dry, gated, outcomes)| {
                cleanup_log::entries_of_run(Source::Plan, plan_id, "p", &run_at(at, dry, gated, outcomes))
            })
            .collect()
    }

    /// 有 leftover 的一轮：`admin` 是没提权跳过的，`held` 是谨慎档按下的。
    fn blocked_run(at: i64, plan_id: &str, admin: &[&str], held: &[&str]) -> CleanupRun {
        let mut run = run_at(at, false, false, Vec::new());
        run.plan_id = plan_id.into();
        run.leftover = JunkLeftover {
            skipped_admin: admin.iter().map(|k| k.to_string()).collect(),
            withheld: held.iter().map(|k| k.to_string()).collect(),
        };
        run
    }

    /// 「连着几轮被挡」要从最近一轮往回数，数到第一轮全清到为止——那一轮证明挡的东西没了。
    #[test]
    fn leftover_streak_counts_back_until_a_clean_round() {
        let mut clean = run_at(300, false, false, Vec::new());
        clean.plan_id = "p1".into();
        let runs = vec![
            blocked_run(100, "p1", &["temp_files"], &[]),
            blocked_run(200, "p1", &["temp_files", "recycle_bin"], &["system_logs"]),
            clean,
            blocked_run(400, "p1", &["recycle_bin"], &[]),
            blocked_run(500, "p1", &["temp_files"], &[]),
        ];
        let streak = leftover_streak_of("p1", &runs, 600);
        assert_eq!(streak.rounds, 2, "300 那轮全清到了，再往前不算");
        assert_eq!(
            streak.admin,
            vec!["recycle_bin".to_string(), "temp_files".to_string()]
        );
        assert!(streak.withheld.is_empty(), "300 之前的谨慎档不该带进来");
        assert_eq!(streak.since, 400);
        assert_eq!(streak.at, 500);
    }

    /// 试运行、被门槛挡住的轮次一个文件都没碰，它们留着 leftover 不代表权限有问题。
    #[test]
    fn dry_and_gated_rounds_do_not_count_as_blocked() {
        let mut dry = blocked_run(200, "p1", &["temp_files"], &[]);
        dry.dry_run = true;
        let mut gated = blocked_run(300, "p1", &["temp_files"], &[]);
        gated.gated = true;
        let runs = vec![
            blocked_run(100, "p1", &["temp_files"], &[]),
            dry,
            gated,
            blocked_run(400, "p1", &["temp_files"], &[]),
        ];
        let streak = leftover_streak_of("p1", &runs, 500);
        assert_eq!(streak.rounds, 2, "中间那两轮不算一起，连着的是 400 和 100");
        assert_eq!(streak.since, 100);
        assert_eq!(streak.at, 400);
        // 别的计划借同一份历史，不能串味。
        assert_eq!(leftover_streak_of("p2", &runs, 500).rounds, 0);
    }

    /// 一条台账流水：默认「真清掉了」。
    fn log_at(at: i64, key: &str, ok: bool) -> LogEntry {
        serde_json::from_value(serde_json::json!({
            "at": at,
            "key": key,
            "ok": ok,
            "source": "manual"
        }))
        .expect("log json")
    }

    /// 已经补清过的项要认账：不能拿一张过期的欠条一遍遍催。
    #[test]
    fn a_settled_item_stops_being_urged() {
        let run = blocked_run(
            100,
            "p1",
            &["temp_files", "recycle_bin"],
            &["system_logs"],
        );
        // 台账：120 秒那一条真把临时文件清掉了；回收站那条失败不算。
        let entries = vec![
            log_at(80, "temp_files", true),  // 轮次之前，不算
            log_at(120, "temp_files", true),
            log_at(150, "recycle_bin", false),
        ];
        let items = blocked_of_run(&run, |key| cleared_after(&entries, run.at, key));
        let by = |k: &str| items.iter().find(|i| i.key == k).expect("项在");
        assert_eq!(by("temp_files").cleared_at, 120, "之后清掉了，要认");
        assert_eq!(by("recycle_bin").cleared_at, 0, "失败那条不能当清掉");
        assert_eq!(by("system_logs").cleared_at, 0, "从没清过的还卡着");
        assert_eq!(items.len(), 3, "两侧都要出来，不能因为一项清掉就少一行");
    }

    /// 基准轮是最近一轮真跑的：后面那轮全清了，就不该还指着旧账。
    #[test]
    fn a_clean_latest_round_clears_the_list() {
        let mut clean = run_at(300, false, false, Vec::new());
        clean.plan_id = "p1".into();
        let drama = blocked_run(200, "p1", &["temp_files"], &[]);
        let mut dry = blocked_run(400, "p1", &["temp_files"], &[]);
        dry.dry_run = true;
        let mut gated = blocked_run(500, "p1", &["temp_files"], &[]);
        gated.gated = true;
        // 300 那一轮真跑、什么也没欠；后面的试运行与门槛轮不能把它挤掉。
        let runs = vec![drama, clean, dry, gated];
        assert!(
            blocked_items_in(&runs, &[], "p1").is_empty(),
            "最近一轮真跑全清了，清单就该空"
        );
    }

    /// 逐档计数要把已清掉的排除在外，否则汇总数会一直虚高。
    #[test]
    fn the_summary_separates_settled_from_open() {
        let run = blocked_run(100, "p1", &["temp_files", "recycle_bin"], &[]);
        let entries = vec![log_at(200, "temp_files", true)];
        let items = blocked_of_run(&run, |key| cleared_after(&entries, run.at, key));
        let settled = items.iter().filter(|i| i.cleared_at > 0).count();
        assert_eq!(settled, 1);
        assert_eq!(items.iter().filter(|i| i.cleared_at == 0).count(), 1);
        // 病根只能是这六档：界面按枚举取键，多一档就是一个显示键名的坑。
        assert_eq!(CAUSES.len(), 6);
        for item in &items {
            assert!(CAUSES.contains(&item.cause.as_str()), "未知病根 {}", item.cause);
        }
    }

    /// 批量处置去重保序、截到上限：同一项被两条计划欠着只清一遍，超出的要明说还有。
    #[test]
    fn a_batch_takes_each_key_once_and_stops_at_the_limit() {
        let row = |plan: &str, key: &str, cause: &str| BlockedRow {
            plan_id: plan.to_string(),
            plan_name: plan.to_string(),
            key: key.to_string(),
            cause: cause.to_string(),
        };
        let rows = vec![
            row("p1", "recycle_bin", "locked"),
            row("p2", "recycle_bin", "locked"),
            row("p1", "temp_files", "locked"),
            row("p1", "windows_old", "denied"),
            row("p1", "thumbnail", "locked"),
        ];
        let (keys, more) = batch_take(&rows, "locked", 10);
        assert_eq!(
            keys,
            vec![
                "recycle_bin".to_string(),
                "temp_files".to_string(),
                "thumbnail".to_string()
            ],
            "同一项被两条计划欠着，只应清一遍"
        );
        assert_eq!(more, 0);
        let (keys, more) = batch_take(&rows, "locked", 2);
        assert_eq!(keys.len(), 2);
        assert_eq!(more, 1, "超上限的项要报「还有几项」，不能被吞掉");
        assert!(batch_take(&rows, "denied", 10)
            .0
            .iter()
            .all(|k| k == "windows_old"));
    }

    /// 没有批量出口的档必须拒：按下十个「没成」比没有按钮更费时间。
    #[test]
    fn only_causes_with_a_real_exit_are_batched() {
        // 被占用一次结束完、没权限一次提权带多项，这两档有真出口。
        assert!(batch_allowed("locked"));
        assert!(batch_allowed("denied"));
        for cause in ["missing", "other", "held", "unknown"] {
            assert!(!batch_allowed(cause), "{cause} 不该有批量出口");
        }
        assert_eq!(BATCH_LIMIT, 10);
        // 六档里只有两档能批量：界面必须说得出这个差别，不能给一律一样的按钮。
        assert_eq!(BATCH_CAUSES.len(), 2);
        assert!(CAUSES.len() > BATCH_CAUSES.len());
    }

    /// 提权那一份进程的命令行要认得出「重做哪几项」：重复参数、去重、空值都要对。
    ///
    /// 上一版把 `--retry-key=` 拼进命令行却没在这里解析，提权后一步没动——
    /// 这条用例就是钉住那件事不再发生。
    #[test]
    fn retry_keys_arg_reads_every_repeated_flag_once() {
        let args: Vec<String> = [
            "--autostart",
            "--retry-key=temp_files",
            "--retry-key=windows_old",
            "--retry-key=temp_files",
            "--retry-key=",
            "--retry-key=  ",
            "--topup-plan=p1",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        let keys = retry_keys_arg(args);
        assert_eq!(
            keys,
            vec!["temp_files".to_string(), "windows_old".to_string()],
            "重复的项只该做一次，空参数不许进单"
        );
        assert!(retry_keys_arg(Vec::<String>::new()).is_empty());
        // 前缀必须完整：`--retry-keys=` 这种近似写法不能混进来当成一项。
        assert!(retry_keys_arg(vec!["--retry-keys=temp_files".to_string()]).is_empty());
    }

    /// 回执的数只由行说话：没成的不许算进「回收了多少」。
    #[test]
    fn elevate_receipt_counts_only_real_wins() {
        let outcomes = vec![
            RetryOutcome {
                key: "temp_files".into(),
                freed_bytes: 2048,
                ok: true,
                note: "清完".into(),
            },
            RetryOutcome {
                key: "recycle_bin".into(),
                freed_bytes: 0,
                ok: false,
                note: "还是没权限".into(),
            },
        ];
        let r = elevate_receipt_of(&outcomes, 1_700_000_000_000);
        assert_eq!(r.tried, 2);
        assert_eq!(r.ok, 1);
        assert_eq!(r.failed, 1);
        assert_eq!(r.freed_bytes, 2048);
        assert_eq!(r.rows.len(), 2);
        assert!(!r.rows[1].ok);
        // 一项都没动也要留得下：那同样是一件必须说清的事。
        let empty = elevate_receipt_of(&[], 1);
        assert_eq!((empty.tried, empty.ok, empty.failed), (0, 0, 0));
    }

    /// 「再试」的范围只认回执里没成的那几条：去空、去重、超限报项数。
    #[test]
    fn retry_batch_scope_keeps_only_what_was_asked() {
        let asked: Vec<String> = ["temp_files", " temp_files ", "", "recycle_bin"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let (taken, more) = retry_batch_scope(&asked);
        assert_eq!(taken, vec!["temp_files".to_string(), "recycle_bin".to_string()]);
        assert_eq!(more, 0);
        // 超过单次上限的必须报「还有几项」，不许悄悄吞掉。
        let many: Vec<String> = (0..BATCH_LIMIT + 3).map(|i| format!("k{i}")).collect();
        let (taken, more) = retry_batch_scope(&many);
        assert_eq!(taken.len(), BATCH_LIMIT);
        assert_eq!(more, 3);
        assert!(retry_batch_scope(&[]).0.is_empty());
    }

    /// 试满次数的项不再进「再试」：同一种办法按第三遍不会有别的结果。
    #[test]
    fn split_manual_holds_what_was_tried_enough() {
        let mut counts = std::collections::BTreeMap::new();
        counts.insert("folder:C:/a".to_string(), ELEVATE_MANUAL_AFTER);
        counts.insert("folder:C:/b".to_string(), 1);
        let keys: Vec<String> = ["folder:C:/a", "folder:C:/b", "folder:C:/c"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let (go, held) = split_manual(&keys, &counts);
        assert_eq!(go, vec!["folder:C:/b".to_string(), "folder:C:/c".to_string()]);
        assert_eq!(held, vec![("folder:C:/a".to_string(), ELEVATE_MANUAL_AFTER)]);
        // 一次都没试过的项必须能试：次数账没有它时不等于「试满了」。
        assert!(go.contains(&"folder:C:/c".to_string()));
    }

    /// 成了就划掉失败史、一周前的失败过期：不能让人还没按就被判去人工看。
    #[test]
    fn a_win_clears_the_history_and_stale_failures_expire() {
        let now = 1_700_000_000_000;
        let week = ELEVATE_RECEIPT_TTL_MS + 1;
        let mut book = ElevateAttempts::default();
        note_attempts(&mut book, &[("folder:C:/old".to_string(), false)], now - week);
        note_attempts(&mut book, &[("folder:C:/new".to_string(), false)], now - 60_000);
        assert_eq!(book.entries.len(), 2);
        prune_attempts(&mut book, now);
        assert!(
            !book.entries.contains_key("folder:C:/old"),
            "一周前的失败不该让今天的第一次重试就被当成试满"
        );
        assert_eq!(book.entries.get("folder:C:/new").map(|e| e.count), Some(1));
        note_attempts(&mut book, &[("folder:C:/new".to_string(), true)], now);
        assert!(book.entries.is_empty(), "成了就该把这一项的失败史划掉");
    }

    /// 没有能结束的占用者时不许给按钮：一个结束不掉的项，多一个按钮也不会变得能结束。
    #[test]
    fn a_manual_item_without_a_holder_is_not_releasable() {
        // 不存在的路径：查不到占用者，也就没有能结束的东西。
        let item = manual_item("folder:C:/__dockio_no_such_dir__", 2, "被占用");
        assert!(item.holders.is_empty());
        assert!(!item.can_release, "没有能结束的占用者就不该给「结束占用」");
        assert_eq!(item.attempts, 2);
        assert_eq!(item.note, "被占用");
    }

    /// 回执有保鲜期：没有时间戳、或放了一周以上，就不该在今天弹出来。
    #[test]
    fn stale_receipt_is_not_shown() {
        let now = 1_700_000_000_000;
        assert!(receipt_is_fresh(now - 60_000, now));
        assert!(!receipt_is_fresh(now - ELEVATE_RECEIPT_TTL_MS - 1, now));
        assert!(!receipt_is_fresh(0, now));
    }

    /// 提权补清认账：拿补清前欠的项，和补清后仍欠的项对差。
    #[test]
    fn a_topup_answers_what_it_actually_cleared() {
        let mut topup = blocked_run(500, "p1", &["windows_old"], &["system_logs"]);
        topup.topup = true;
        let runs = vec![
            blocked_run(
                100,
                "p1",
                &["windows_old", "system_logs", "temp_files"],
                &[],
            ),
            topup,
        ];
        let ans = topup_answer_of("p1", &runs, 600).expect("有补清轮");
        assert_eq!(ans.planned, 3);
        assert_eq!(
            ans.cleared,
            vec!["system_logs".to_string(), "temp_files".to_string()]
        );
        assert_eq!(ans.still, vec!["windows_old".to_string()]);
        assert_eq!(ans.held, vec!["system_logs".to_string()]);
        assert_eq!(ans.at, 500);
    }

    /// 补清一项没清掉要照实说；补清前没欠东西、或根本没有补清轮，都不出这句话。
    #[test]
    fn a_topup_that_cleared_nothing_says_so() {
        let mut topup = blocked_run(500, "p1", &["windows_old"], &[]);
        topup.topup = true;
        let runs = vec![blocked_run(100, "p1", &["windows_old"], &[]), topup.clone()];
        let ans = topup_answer_of("p1", &runs, 600).expect("有补清轮");
        assert_eq!(ans.planned, 1);
        assert!(ans.cleared.is_empty(), "一项没清掉不许写成清了");
        assert_eq!(ans.still, vec!["windows_old".to_string()]);
        // 补清前那一轮全清到了：没有该补的，就不该造一句「补清了 0 项」。
        let mut clean = run_at(100, false, false, Vec::new());
        clean.plan_id = "p1".into();
        assert!(topup_answer_of("p1", &[clean, topup.clone()], 600).is_none());
        // 没有补清轮也一样。
        assert!(topup_answer_of("p1", &runs[..1], 600).is_none());
    }

    /// 补清是连续计数的分界：刚提权补清过，不许再从旧账上数「连着 N 轮被挡」。
    #[test]
    fn a_topup_run_resets_the_blocked_streak() {
        let mut top = blocked_run(500, "p1", &["temp_files"], &[]);
        top.topup = true;
        let runs = vec![
            blocked_run(100, "p1", &["temp_files"], &[]),
            blocked_run(300, "p1", &["temp_files"], &[]),
            top,
        ];
        assert_eq!(
            leftover_streak_of("p1", &runs, 600).rounds,
            0,
            "提权之后要重新起算，不能把补清前的两轮接着数"
        );
        // 补清之后又跑了两轮还是被挡：那才是新的连续，从补清之后算。
        let runs = vec![
            blocked_run(100, "p1", &["temp_files"], &[]),
            {
                let mut t2 = blocked_run(500, "p1", &["temp_files"], &[]);
                t2.topup = true;
                t2
            },
            blocked_run(700, "p1", &["temp_files"], &[]),
            blocked_run(800, "p1", &["temp_files"], &[]),
        ];
        assert_eq!(leftover_streak_of("p1", &runs, 900).rounds, 2);
    }

    /// 补清没清掉时要带得出那一轮的原话：界面只悬停展示，不解析里面的数字。
    #[test]
    fn a_topup_answer_carries_the_round_note() {
        let mut top = blocked_run(500, "p1", &["windows_old"], &[]);
        top.topup = true;
        top.outcomes.push(outcome(
            "system_junk",
            0,
            true,
            "范围 安全档：删除 3 项、9 个条目；1 项没删掉（被占用或没权限）",
        ));
        let runs = vec![blocked_run(100, "p1", &["windows_old"], &[]), top];
        let ans = topup_answer_of("p1", &runs, 600).expect("有补清轮");
        assert!(
            ans.note.contains("被占用或没权限"),
            "原话要跟着账走：{}",
            ans.note
        );
        assert_eq!(ans.still, vec!["windows_old".to_string()]);
    }

    /// 被挡的项要说得清差什么：谨慎档不问原话，没原话不猜「占用」。
    #[test]
    fn a_blocked_item_says_what_it_is_waiting_for() {
        assert_eq!(blocked_cause("held", ""), "held", "谨慎档是有意没动，不是失败");
        assert_eq!(
            blocked_cause("admin", "   "),
            "unknown",
            "连原话都没有就别替它猜一个病根"
        );
        assert_eq!(blocked_cause("admin", "占用中 2 个"), "locked");
        assert_eq!(blocked_cause("admin", "拒绝访问。"), "denied");
    }

    /// 通知里「没清到」那句：连着第几轮要带出来，第一轮不许说「连着」。
    #[test]
    fn the_notification_says_which_round_in_a_row() {
        assert_eq!(
            leftover_note(3, 1),
            "，还有 3 项没清到（见计划页）",
            "第一轮就说「连着第 1 轮」是句废话"
        );
        let once = leftover_note(3, 5);
        assert!(once.contains("连着第 5 轮"), "{}", once);
        assert!(once.contains("3 项"), "{}", once);
    }

    /// 处置前跑的那几轮不算回执：回执只认「改完之后」的第一轮。
    #[test]
    fn watch_takes_the_first_round_after_tune() {
        let plan = plan_from(serde_json::json!({ "id": "p1", "name": "每天", "time": "03:00", "actions": {} }));
        let entries = plan_entries(
            "p1",
            vec![
                (500, false, false, vec![outcome("temp_files", 999, true, "旧")]),
                (2000, false, false, vec![outcome("temp_files", 100, true, "删了")]),
                (3000, false, false, vec![outcome("temp_files", 50, true, "删了")]),
            ],
        );
        let w = watch_of(&plan, 1000, "tune", &entries, 4000);
        assert_eq!(w.outcome, "fired_ok");
        assert_eq!(w.at, 2000);
        assert_eq!(w.freed_bytes, 100);
        assert!(w.actions.is_empty());
    }

    /// 一条「开了头没跑完」的占位行：真实写法由 `begin_run` 落，测试里只造同形状。
    fn break_entry(at: i64, plan_id: &str) -> cleanup_log::LogEntry {
        let mut entries = cleanup_log::entries_of_run(
            Source::Plan,
            plan_id,
            "p",
            &run_at(at, false, false, vec![outcome("temp_files", 0, true, "断了")]),
        );
        let mut entry = entries.pop().expect("一轮至少一条");
        entry.run_state = cleanup_log::RUN_INTERRUPTED.to_string();
        entry.planned = vec!["temp_files".to_string(), "recycle_bin".to_string()];
        entry
    }

    /// 连着断两次：计数是 2、结论是 repeat，处置后的回执不许再说「还在等」。
    #[test]
    fn a_plan_that_always_gets_cut_off_says_so() {
        let plan = plan_from(
            serde_json::json!({ "id": "p1", "name": "每天", "time": "03:00", "actions": {} }),
        );
        let mut entries = plan_entries(
            "p1",
            vec![(500, false, false, vec![outcome("temp_files", 100, true, "删了")])],
        );
        entries.push(break_entry(1500, "p1"));
        entries.push(break_entry(2500, "p1"));
        assert_eq!(interrupt_streak(&entries, "p1", 0), 2);

        let receipt = receipt_of("p1", &entries, 30, 3000);
        assert_eq!(receipt.interrupted, 2);
        assert_eq!(receipt.interrupt_streak, 2);
        assert_eq!(receipt.interrupt_verdict, "repeat");
        // 断的那一轮打算动两项，一项都没来得及落账：剩余清单就是这两项。
        let scope = receipt.last_break.expect("有中断轮");
        assert_eq!(scope.at, 2500);
        assert_eq!(scope.planned, 2);
        assert_eq!(scope.left.len(), 2);
        assert!(scope.done.is_empty());

        // 处置发生在两次断之前：处置后第一轮就是断，回执不能再报「在等」。
        let w = watch_of(&plan, 1000, "tune", &entries, 3000);
        assert_eq!(w.outcome, "fired_broken");
        assert_eq!(w.at, 1500);
        assert!(w.freed_bytes == 0);
    }

    /// 补做不清零「到点跑成几轮」，但它清的字节要认——两件事分开摆。
    #[test]
    fn a_topup_finishes_the_tail_without_faking_the_nightly_round() {
        // 续跑那几条流水按 `at` 归并：同一时刻两条动作只算一轮。
        let topup = |key: &str, bytes: i64| LogEntry {
            at: 2000,
            source: "topup".into(),
            plan_id: "p1".into(),
            key: key.into(),
            bytes,
            ok: true,
            ..Default::default()
        };
        let mut entries = plan_entries(
            "p1",
            vec![(1000, false, false, vec![outcome("temp_files", 4096, true, "")])],
        );
        entries.push(topup("recycle_bin", 2048));
        entries.push(topup("temp_files", 1024));
        let receipt = receipt_of("p1", &entries, 30, 3000);
        assert_eq!(receipt.rounds, 1, "续跑不是到点那一轮");
        assert_eq!(receipt.live, 1);
        assert_eq!(receipt.freed_bytes, 4096, "到点那轮的字节只算它自己的");
        assert_eq!(receipt.topup_runs, 1, "同一时刻的几条流水归成一轮");
        assert_eq!(receipt.topup_bytes, 3072);
    }

    /// 「剩哪几项」翻成范围：固定动作按 key 对上，目录只认计划里真配着的那几处。
    #[test]
    fn the_leftover_scope_only_takes_what_the_plan_owns() {
        let plan = plan_from(serde_json::json!({
            "id": "p1",
            "name": "每天",
            "time": "03:00",
            "actions": { "temp_files": true },
            "targets": [{ "path": "D:\\cache", "older_days": 7 }],
        }));
        let (actions, targets, unknown) = left_scope(
            &plan,
            &[
                "temp_files".to_string(),
                "recycle_bin".to_string(),
                "folder:D:\\cache".to_string(),
                "folder:D:\\gone".to_string(),
            ],
        );
        assert!(actions.temp_files, "剩下的固定动作要补做");
        assert!(!actions.recycle_bin, "计划没配的动作不因为剩余清单里有就打开");
        assert_eq!(targets.len(), 1);
        assert_eq!(targets[0].path, "D:\\cache");
        // 计划里已经没有那处目录：单列出来，由调用方拒掉，不按 key 造路径。
        assert_eq!(unknown, vec!["folder:D:\\gone".to_string()]);
    }

    /// 断之前已经落账的项算做完了：剩余清单只列没动的，字节只算真清掉的。
    #[test]
    fn a_break_scope_keeps_what_already_landed() {
        let mut entries = plan_entries(
            "p1",
            vec![(1500, false, false, vec![outcome("temp_files", 700, true, "删了")])],
        );
        entries.push(break_entry(1500, "p1"));
        let scope = cleanup_log::break_scope_of(&entries, "p1").expect("有中断轮");
        assert_eq!(scope.done, vec!["temp_files".to_string()]);
        assert_eq!(scope.left, vec!["recycle_bin".to_string()]);
        assert_eq!(scope.bytes, 700);

        let receipt = receipt_of("p1", &entries, 30, 3000);
        assert_eq!(receipt.last_break.map(|scope| scope.left.len()), Some(1));
    }

    /// 中间跑成过一次，「连着断」就归零——那是一次意外，不是每次都断。
    #[test]
    fn a_round_that_finished_resets_the_streak() {
        let mut entries = plan_entries(
            "p1",
            vec![
                (1500, false, false, vec![outcome("temp_files", 10, true, "删了")]),
                (2500, false, false, vec![outcome("temp_files", 10, true, "删了")]),
            ],
        );
        entries.push(break_entry(2000, "p1"));
        assert_eq!(interrupt_streak(&entries, "p1", 0), 0);

        // 窗口只盖到那次断：就只剩一次，结论退回 once 而不是 repeat。
        let only_break: Vec<cleanup_log::LogEntry> =
            entries.into_iter().filter(|e| e.at <= 2000).collect();
        assert_eq!(interrupt_streak(&only_break, "p1", 0), 1);
        assert_eq!(
            crate::core::run_break::verdict_of(interrupt_streak(&only_break, "p1", 0)),
            crate::core::run_break::VERDICT_ONCE
        );
    }

    /// 回执的等待窗口必须跟着计划自己的周期走：每天跑的计划 30 小时内不算失效，
    /// 每周一次的计划在同一个时刻**仍然**只是「还没到点」。用固定 7 天判会把
    /// 正常等待说成「到期没动」。
    #[test]
    fn watch_window_follows_the_plan_period() {
        let daily = plan_from(serde_json::json!({ "id": "p1", "name": "每天", "time": "03:00", "actions": {} }));
        let weekly = plan_from(serde_json::json!({
            "id": "p2",
            "name": "每周",
            "time": "03:00",
            "actions": {},
            "days": ["mon"]
        }));
        let now = 1000 + 40 * 3600;
        let entries: Vec<cleanup_log::LogEntry> = Vec::new();
        assert_eq!(watch_of(&daily, 1000, "tune", &entries, now).outcome, "expired");
        assert_eq!(watch_of(&weekly, 1000, "tune", &entries, now).outcome, "waiting");
    }

    /// 被门槛挡下要给原因，不能只说「没删到」——原因写在台账里，直接带上来。
    #[test]
    fn watch_reports_gated_reason() {
        let plan = plan_from(serde_json::json!({ "id": "p1", "name": "每天", "time": "03:00", "actions": {} }));
        let entries = plan_entries(
            "p1",
            vec![(2000, false, true, vec![skipped_outcome("temp_files", "低于门槛 2 GB")])],
        );
        let w = watch_of(&plan, 1000, "tune", &entries, 3000);
        assert_eq!(w.outcome, "fired_fail");
        assert!(w.note.contains("门槛"));
        assert_eq!(w.freed_bytes, 0);
        assert_eq!(w.actions, vec!["edit".to_string(), "go_log".to_string()]);
    }

    /// 到期没动必须给出口：手动跑一次能分清是配置坏了还是没到点。
    #[test]
    fn watch_expired_offers_a_manual_run() {
        let plan = plan_from(serde_json::json!({ "id": "p1", "name": "每天", "time": "03:00", "actions": {} }));
        let entries: Vec<cleanup_log::LogEntry> = Vec::new();
        let w = watch_of(&plan, 1000, "save", &entries, 1000 + 40 * 3600);
        assert_eq!(w.outcome, "expired");
        assert!(w.actions.contains(&"run_now".to_string()));
        assert!(w.actions.contains(&"off".to_string()));
    }

    /// 试运行与门槛跳过都不能算进回收量，否则「成效」是吹出来的。
    #[test]
    fn aggregate_counts_only_real_runs() {
        let runs = vec![
            run_at(1000, true, false, vec![outcome("temp_files", 500, true, "试运行")]),
            run_at(2000, false, true, vec![skipped_outcome("temp_files", "低于门槛")]),
            run_at(3000, false, false, vec![
                outcome("temp_files", 100, true, "删了"),
                outcome("thumbnail_cache", 40, true, "删了"),
                skipped_outcome("wsl_compact", "在运行"),
            ]),
            run_at(4000, false, false, vec![outcome("temp_files", 60, true, "删了")]),
        ];
        let s = aggregate(&runs, 7, 5000);
        assert_eq!(s.runs, 2);
        assert_eq!(s.dry_runs, 1);
        assert_eq!(s.gated, 1);
        assert_eq!(s.freed_bytes, 200);
        assert_eq!(s.last_at, Some(4000));
        assert_eq!(s.last_freed, 60);
        assert_eq!(s.last_failed, 0);
        let temp = s.by_action.iter().find(|a| a.key == "temp_files").unwrap();
        assert_eq!(temp.freed_bytes, 160);
        assert_eq!(temp.runs, 2);
    }

    /// 窗口外的旧记录不参与统计，免得「近 7 天」变成「有史以来」。
    #[test]
    fn aggregate_respects_the_window() {
        let runs = vec![
            run_at(0, false, false, vec![outcome("temp_files", 999, true, "旧")]),
            run_at(10 * 86_400, false, false, vec![outcome("temp_files", 10, true, "新")]),
        ];
        let s = aggregate(&runs, 7, 10 * 86_400);
        assert_eq!(s.runs, 1);
        assert_eq!(s.freed_bytes, 10);
    }

    /// 失败要单独计，别混进回收量里。
    #[test]
    fn aggregate_counts_failures_separately() {
        let runs = vec![run_at(100, false, false, vec![
            outcome("recycle_bin", 0, false, "拒绝访问"),
        ])];
        let s = aggregate(&runs, 7, 200);
        assert_eq!(s.runs, 1);
        assert_eq!(s.last_failed, 1);
        assert_eq!(s.by_action[0].failed, 1);
    }

    /// 计划回执：四种「没删」必须分开数完，加起来就是总轮数。
    #[test]
    fn receipt_splits_every_kind_of_no_delete() {
        let now = 100 * 86_400i64;
        let day = 86_400i64;
        let entries = plan_entries(
            "p1",
            vec![
                // 真清：两个动作同一轮，回收要合并成 150。
                (
                    now - 3 * day,
                    false,
                    false,
                    vec![
                        outcome("temp_files", 100, true, "删了"),
                        outcome("recycle_bin", 50, true, "删了"),
                    ],
                ),
                // 被门槛挡住：整轮跳过。
                (
                    now - 2 * day,
                    false,
                    true,
                    vec![skipped_outcome("temp_files", "可回收约 1 MB，低于门槛 1 GB，本轮未执行")],
                ),
                // 试运行。
                (
                    now - day,
                    true,
                    false,
                    vec![outcome("temp_files", 80, true, "试运行")],
                ),
                // 有动作失败的轮：不许被算进「真清」。
                (
                    now - 3600,
                    false,
                    false,
                    vec![outcome("recycle_bin", 0, false, "拒绝访问")],
                ),
            ],
        );
        let r = receipt_of("p1", &entries, 30, now);
        assert_eq!(r.rounds, 4);
        assert_eq!(r.live, 1);
        assert_eq!(r.gated, 1);
        assert_eq!(r.dry, 1);
        assert_eq!(r.failed, 1);
        assert_eq!(r.live + r.gated + r.dry + r.failed, r.rounds);
        assert_eq!(r.freed_bytes, 150);
        assert_eq!(r.last_at, Some(now - 3600));
        // 最近一轮是失败不是被闸挡住，所以没有「为什么没动手」的原因句。
        assert!(r.last_note.is_empty());
    }

    /// 记录没覆盖满窗口时不许念「过去 30 天」：`covered` 必须为假。
    #[test]
    fn receipt_knows_when_the_window_is_not_covered() {
        let now = 100 * 86_400i64;
        let entries = plan_entries(
            "p2",
            vec![(now - 86_400, false, false, vec![outcome("temp_files", 10, true, "删了")])],
        );
        let r = receipt_of("p2", &entries, 30, now);
        assert_eq!(r.rounds, 1);
        assert!(!r.covered, "只有一天记录，不能说覆盖了 30 天");
        assert_eq!(r.since, Some(now - 86_400));

        // 窗口外的旧记录不进轮数，但能把 since 推老、让 covered 成立。
        let mut longer = entries.clone();
        let mut old = plan_entries(
            "p2",
            vec![(now - 40 * 86_400, false, false, vec![outcome("temp_files", 5, true, "删了")])],
        );
        longer.append(&mut old);
        let r = receipt_of("p2", &longer, 30, now);
        assert_eq!(r.rounds, 1, "窗口外那轮不该算进来");
        assert!(r.covered, "记录已覆盖满 30 天");
        assert_eq!(r.freed_bytes, 10);
    }

    /// 别的计划的流水一条都不许串进来。
    #[test]
    fn receipt_ignores_other_plans_and_other_sources() {
        let now = 100 * 86_400i64;
        let mine = plan_entries(
            "p3",
            vec![(now - 100, false, false, vec![outcome("temp_files", 7, true, "删了")])],
        );
        let mut other = plan_entries(
            "p4",
            vec![(now - 100, false, false, vec![outcome("temp_files", 900, true, "删了")])],
        );
        let mut manual = cleanup_log::entries_of_run(
            Source::Manual,
            "p3",
            "p3",
            &run_at(now - 100, false, false, vec![outcome("temp_files", 500, true, "手动")]),
        );
        let mut entries = mine;
        entries.append(&mut other);
        entries.append(&mut manual);
        let r = receipt_of("p3", &entries, 30, now);
        assert_eq!(r.rounds, 1);
        assert_eq!(r.freed_bytes, 7);
    }

    /// 真机探针：拿这台机器上真实的清理台账，按计划逐条算回执。
    ///
    /// 只读：不写设置、不动台账。它验的是「聚合在真数据上跑得通、数得对」，
    /// 而不是「设计上应该如此」——同时把本机当前没有计划这件事如实打出来。
    #[test]
    #[ignore]
    fn probe_real_plan_receipts() {
        let appdata = std::env::var("APPDATA").unwrap_or_default();
        let path = std::path::Path::new(&appdata)
            .join("com.dockio.desktop")
            .join("cleanup-log.json");
        let raw = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(err) => {
                println!("台账文件读不到（{}）：{err}", path.display());
                return;
            }
        };
        let json: serde_json::Value = match serde_json::from_str(&raw) {
            Ok(value) => value,
            Err(err) => {
                println!("台账不是 JSON：{err}");
                return;
            }
        };
        let items = json
            .get("log")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();
        let entries: Vec<cleanup_log::LogEntry> = items
            .iter()
            .filter_map(|item| serde_json::from_value(item.clone()).ok())
            .collect();
        let plan_entries: Vec<_> = entries.iter().filter(|e| e.source == "plan").collect();
        println!(
            "台账共 {} 条，其中计划来源 {} 条；配置里 {} 条计划",
            entries.len(),
            plan_entries.len(),
            list_plans_stub()
        );

        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        let mut ids: Vec<String> = plan_entries.iter().map(|e| e.plan_id.clone()).collect();
        ids.sort();
        ids.dedup();
        if ids.is_empty() {
            println!("台账里没有计划来源的流水 —— 本机也就没有可回执的计划（尚未建过计划或从未到点）");
            return;
        }
        for id in ids {
            let r = receipt_of(&id, &entries, 30, now);
            println!(
                "计划 {id}：30 天内 {} 轮 = 真清 {} / 被门槛挡 {} / 试运行 {} / 失败 {}，回收 {} bytes，完全覆盖={} since={:?}",
                r.rounds, r.live, r.gated, r.dry, r.failed, r.freed_bytes, r.covered, r.since
            );
            if r.rounds != r.live + r.gated + r.dry + r.failed {
                println!("  !! 四档之和与总轮数不等，分类漏了");
            }
        }
    }

    /// 真机探针：这台机器上真实的处置回执。
    ///
    /// 只读：不写设置、不动台账、不建计划。验两件事：真的按过处置按钮时，结论与
    /// 台账自洽（处置时刻早于结论时刻、成功必带回字节）；一次都没按过时，拿台账里
    /// 每条计划最早的一条记录当处置时刻走一遍判定，确认它在真数据上判得出来。
    #[test]
    #[ignore]
    fn probe_real_plan_watch() {
        let appdata = std::env::var("APPDATA").unwrap_or_default();
        let dir = std::path::Path::new(&appdata).join("com.dockio.desktop");
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);

        let watch: cleanup_log::WatchMap = std::fs::read_to_string(dir.join("cleanup-watch.json"))
            .ok()
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_default();
        let plan_keys: Vec<(&String, &cleanup_log::Watch)> = watch
            .iter()
            .filter(|(k, _)| k.starts_with("plan:"))
            .collect();
        println!(
            "守候记录 {} 条，其中计划 {} 条；固定目标/目录 {} 条",
            watch.len(),
            plan_keys.len(),
            watch.len() - plan_keys.len()
        );

        let plans: Vec<CleanupPlan> = std::fs::read_to_string(dir.join("cleanup-plans.json"))
            .ok()
            .and_then(|raw| serde_json::from_str::<PlanFile>(&raw).ok())
            .map(|file| file.plans)
            .unwrap_or_default();
        let entries: Vec<cleanup_log::LogEntry> =
            std::fs::read_to_string(dir.join("cleanup-log.json"))
                .ok()
                .and_then(|raw| serde_json::from_str::<serde_json::Value>(&raw).ok())
                .and_then(|json| {
                    json.get("log").and_then(|v| v.as_array()).map(|items| {
                        items
                            .iter()
                            .filter_map(|item| serde_json::from_value(item.clone()).ok())
                            .collect()
                    })
                })
                .unwrap_or_default();
        println!(
            "本机计划 {} 条，台账 {} 条（其中计划来源 {} 条）",
            plans.len(),
            entries.len(),
            entries.iter().filter(|e| e.source == "plan").count()
        );

        if plan_keys.is_empty() {
            println!("没有计划侧的处置记录 —— 计划页的「按建议改 / 保存 / 启用」一次都没按过");
            for plan in &plans {
                let earliest = entries
                    .iter()
                    .filter(|e| e.source == "plan" && e.plan_id == plan.id)
                    .map(|e| e.at)
                    .min();
                let Some(since) = earliest else {
                    println!("  计划 {}「{}」：台账里还没有它的流水，无从试判", plan.id, plan.name);
                    continue;
                };
                let pw = watch_of(plan, since, "tune", &entries, now);
                println!(
                    "  [模拟] 计划 {}：since={} 窗口 {}h → {} at={} 回收 {} bytes 出口 {:?}",
                    plan.id,
                    since,
                    watch_window_secs(plan) / 3600,
                    pw.outcome,
                    pw.at,
                    pw.freed_bytes,
                    pw.actions
                );
                assert!(pw.outcome.starts_with("fired"), "台账里有记录却判成没跑过");
            }
            return;
        }

        for (key, w) in plan_keys {
            let id = key.trim_start_matches("plan:");
            let Some(plan) = plans.iter().find(|p| p.id == id) else {
                println!("  !! 回执 {key} 对应不到任何计划（计划已被删，应当清掉守候）");
                continue;
            };
            let pw = watch_of(plan, w.at, &w.action, &entries, now);
            println!(
                "计划 {id}「{}」：at={} 处置（{}），窗口 {}h → {}，第一轮 at={} 回收 {} bytes，出口 {:?}，note={}",
                plan.name,
                w.at,
                w.action,
                watch_window_secs(plan) / 3600,
                pw.outcome,
                pw.at,
                pw.freed_bytes,
                pw.actions,
                pw.note
            );
            assert!(w.at > 0, "守候时刻不可能是 0");
            if pw.outcome.starts_with("fired") {
                assert!(pw.at >= w.at, "结论时刻早于处置时刻：判据取错了窗口");
            } else {
                assert_eq!(pw.at, 0, "没跑过的回执不该带 at");
            }
            if pw.outcome == "fired_ok" {
                assert!(pw.freed_bytes > 0, "真清成功却没回收到字节");
            }
        }
    }

    /// 探针里只想知道「配置里有几条计划」，但 `list` 要 AppHandle；
    /// 直接读盘上的计划文件，不经设置层。
    fn list_plans_stub() -> usize {
        let appdata = std::env::var("APPDATA").unwrap_or_default();
        let path = std::path::Path::new(&appdata)
            .join("com.dockio.desktop")
            .join("cleanup-plans.json");
        let Ok(raw) = std::fs::read_to_string(&path) else {
            return 0;
        };
        let Ok(json) = serde_json::from_str::<serde_json::Value>(&raw) else {
            return 0;
        };
        json.get("plans")
            .and_then(|v| v.as_array())
            .map(|a| a.len())
            .unwrap_or(0)
    }

    /// 每天同一时刻的计划：当天还没到就是今天，过了就是明天。
    #[test]
    fn next_occurrence_handles_same_day_and_tomorrow() {
        let mut p = plan("03:30", vec![], true);
        p.days.clear();
        assert_eq!(next_occurrence(&[p.clone()], &at(1, 2, 0)).unwrap().in_minutes, 90);
        assert_eq!(next_occurrence(&[p.clone()], &at(1, 4, 0)).unwrap().in_minutes, 1410);
    }

    /// 指定星期：周一 03:30 的计划，在周一 04:00 时应等到下周一的同一时刻。
    #[test]
    fn next_occurrence_wraps_to_the_next_week() {
        let p = plan("03:30", vec!["mon"], true);
        let next = next_occurrence(&[p], &at(1, 4, 0)).unwrap();
        assert_eq!(next.in_minutes, 7 * 1440 - 30);
    }

    /// 停用或没选动作的计划不参与「下次触发」。
    #[test]
    fn next_occurrence_ignores_idle_plans() {
        let off = plan("03:30", vec!["mon"], false);
        assert!(next_occurrence(&[off], &at(1, 2, 0)).is_none());
        let mut empty = plan("03:30", vec!["mon"], true);
        empty.actions = CleanupActions::default();
        assert!(next_occurrence(&[empty], &at(1, 2, 0)).is_none());
    }

    #[test]
    fn parses_hhmm_strictly() {
        assert_eq!(parse_hhmm("03:30"), Some((3, 30)));
        assert_eq!(parse_hhmm(" 7:05 "), Some((7, 5)));
        assert_eq!(parse_hhmm("24:00"), None);
        assert_eq!(parse_hhmm("3:70"), None);
        assert_eq!(parse_hhmm("330"), None);
        assert_eq!(parse_hhmm(""), None);
    }

    #[test]
    fn due_matches_minute_and_weekday() {
        let p = plan("03:30", vec!["mon"], true);
        assert!(is_due(&p, &at(1, 3, 30)));
        // 还没到点：不跑。
        assert!(!is_due(&p, &at(1, 3, 29)));
        // 周二同一时刻不跑。
        assert!(!is_due(&p, &at(2, 3, 30)));
        // 关掉就不跑。
        assert!(!is_due(&plan("03:30", vec!["mon"], false), &at(1, 3, 30)));
    }

    /// 调度线程被长采集占住时，计划不能整分钟丢掉：宽限内补跑一次，只补一次。
    #[test]
    fn missed_minute_catches_up_once_within_the_grace() {
        let mut p = plan("23:31", vec!["mon"], true);
        // 真机现场：23:31 被三分钟的临时文件扫描吃掉，23:34 才发现。
        assert!(is_due(&p, &at(1, 23, 34)));
        // 补跑完成后当天就不再补。
        p.last_key = minute_key(&at(1, 23, 34));
        assert!(!is_due(&p, &at(1, 23, 35)));
        assert!(!is_due(&p, &at(1, 23, 40)));
        // 宽限之外不补（默认 3 小时）。
        let fresh = plan("09:00", vec!["mon"], true);
        assert!(is_due(&fresh, &at(1, 12, 0)));
        assert!(!is_due(&fresh, &at(1, 12, 1)));
    }

    #[test]
    fn empty_days_means_every_day() {
        let p = plan("00:00", vec![], true);
        assert!(is_due(&p, &at(1, 0, 0)));
        assert!(is_due(&p, &at(7, 0, 0)));
    }

    #[test]
    fn same_minute_never_fires_twice() {
        let mut p = plan("03:30", vec!["mon"], true);
        let now = at(1, 3, 30);
        assert!(is_due(&p, &now));
        p.last_key = minute_key(&now);
        assert!(!is_due(&p, &now));
        // 下一分钟的同一时刻已经过点，本分钟不再触发。
        assert!(!is_due(&p, &at(1, 3, 31)));
    }

    #[test]
    fn plan_without_actions_never_fires() {
        let mut p = plan("03:30", vec![], true);
        p.actions = CleanupActions::default();
        assert!(!is_due(&p, &at(1, 3, 30)));
    }

    #[test]
    fn minute_key_is_stable_within_the_minute() {
        assert_eq!(minute_key(&at(1, 3, 30)), minute_key(&at(1, 3, 30)));
        assert_ne!(minute_key(&at(1, 3, 30)), minute_key(&at(1, 3, 31)));
    }

    #[test]
    fn now_local_is_sane() {
        let now = now_local();
        assert!(now.year >= 2024, "year {}", now.year);
        assert!((1..=12).contains(&now.month));
        assert!((1..=7).contains(&now.weekday));
    }

    #[test]
    fn gate_only_blocks_when_everything_is_known() {
        // 没设门槛：永远不挡。
        assert!(!gate_blocks(0, 0, 0));
        // 估算低于门槛：挡。
        assert!(gate_blocks(1_000, 999, 0));
        // 估算够：放行。
        assert!(!gate_blocks(1_000, 1_000, 0));
        // 有动作拿不到快照：不拿「不知道」当「没有」，放行。
        assert!(!gate_blocks(1_000, 0, 1));
    }

    #[test]
    fn wsl_action_is_not_gated() {
        let actions = CleanupActions {
            temp_files: false,
            recycle_bin: false,
            thumbnail_cache: false,
            wsl_compact: true,
            system_junk: false,
        };
        assert!(actions.any());
        // WSL 压缩的回收量压缩前不可知，所以它不参加门槛判定。
        assert!(!actions.measurable());
        assert_eq!(actions.selected_keys(), vec!["wsl_compact"]);
    }

    #[test]
    fn selected_keys_follow_execution_order() {
        let actions = CleanupActions {
            temp_files: true,
            recycle_bin: true,
            thumbnail_cache: true,
            wsl_compact: true,
            system_junk: true,
        };
        assert_eq!(
            actions.selected_keys(),
            vec![
                "temp_files",
                "recycle_bin",
                "thumbnail_cache",
                "wsl_compact",
                "system_junk"
            ]
        );
    }

    /// 系统占用参加门槛：它的量能在扫的时候算出来，跟临时文件一样可估。
    #[test]
    fn junk_action_is_measurable() {
        let actions = CleanupActions {
            system_junk: true,
            ..Default::default()
        };
        assert!(actions.any());
        assert!(actions.measurable(), "系统占用必须能被门槛判定");
    }

    /// 系统占用只做安全档：试运行那句必须说「可清多少」而不是「已清」。
    #[test]
    fn junk_dry_run_never_deletes() {
        let actions = CleanupActions {
            system_junk: true,
            ..Default::default()
        };
        let run = execute(&actions, true);
        let row = run
            .outcomes
            .iter()
            .find(|o| o.key == "system_junk")
            .expect("系统占用这一条必须出现在结果里");
        assert!(row.note.contains("试运行"), "试运行要说清楚没删：{}", row.note);
        assert!(run.dry_run);
    }

    /// 本机探针：系统占用接进计划后的真实读数与估算（只读，不删）。
    ///
    /// 三份授权各走一遍：安全档、宽范围、宽范围但排除 Windows.old。读数与试运行
    /// 说明必须跟着授权变——这正是「尺子和剪刀同源」的现场证据。
    #[test]
    #[ignore]
    fn probe_real_junk_plan() {
        use crate::modules::system_junk::{
            Grant, SCOPE_SAFE, SCOPE_SAFE_CAREFUL,
        };
        let exclude = vec!["windows_old".to_string()];
        let grants = [
            Grant::safe(),
            Grant::new(Some(SCOPE_SAFE_CAREFUL), None),
            Grant::new(Some(SCOPE_SAFE_CAREFUL), Some(&exclude)),
        ];
        let actions = CleanupActions {
            system_junk: true,
            ..Default::default()
        };
        for grant in grants {
            let (estimate, unknown) = gauge_cached(&actions, &grant);
            println!(
                "授权 {} → 门槛估算 {} 字节（{:.1} MB），拿不准 {unknown} 项，清单 {:?}",
                grant.describe(),
                estimate,
                estimate as f64 / 1024.0 / 1024.0,
                grant.ids()
            );
            let run = execute_with(&actions, &[], true, &grant, &JunkLeftover::default());
            for row in &run.outcomes {
                println!("  {}: {}", row.key, row.note);
            }
        }
        println!(
            "提权={}，安全档清单={:?}",
            crate::bridge::is_elevated(),
            crate::modules::system_junk::auto_ids_in(SCOPE_SAFE)
        );
    }

    /// 真机只读探针：一条宽范围计划在无人值守下会留下哪几项，和「未提权时安全档里
    /// 还会被整项跳过哪几项」。全程不删任何东西——补清出口要验的是「有没有把话说清」，
    /// 不是「又删了几个 G」。
    #[test]
    #[ignore]
    fn probe_real_plan_leftover() {
        use crate::modules::system_junk::{items, Grant, SCOPE_SAFE, SCOPE_SAFE_CAREFUL};
        let elevated = crate::bridge::is_elevated();
        let mut p = plan("03:30", vec!["mon"], true);
        p.actions.system_junk = true;
        p.junk_scope = Some(SCOPE_SAFE_CAREFUL.into());

        let (unattended, held) = plan_junk_job(&p, true);
        println!(
            "无人值守：清 {}（{:?}），按下谨慎项 {} 项 {:?}",
            unattended.describe(),
            unattended.ids(),
            held.withheld.len(),
            held.withheld
        );
        let expect: Vec<String> = Grant::new(Some(SCOPE_SAFE_CAREFUL), None)
            .cautious_ids()
            .into_iter()
            .map(str::to_string)
            .collect();
        assert_eq!(held.withheld, expect, "按下的必须正好是谨慎档那几项");

        // 未提权时安全档里还有几项会整项跳过：这就是补清出口要说清的那一类。
        let admin: Vec<&str> = items()
            .iter()
            .filter(|i| i.needs_admin && i.deletable)
            .filter(|i| unattended.ids().contains(&i.id))
            .map(|i| i.id)
            .collect();
        println!(
            "提权={elevated}；安全档里需管理员 {} 项 {:?}{}",
            admin.len(),
            admin,
            if elevated || admin.is_empty() {
                "（这一轮不会有需管理员而跳过的）"
            } else {
                "（未提权这一轮会整项跳过，计划页要给出补清出口）"
            }
        );
        let safe = Grant::new(Some(SCOPE_SAFE), None);
        assert!(
            safe.cautious_ids().is_empty(),
            "安全档不该含谨慎项，否则「无人值守只清安全档」是句空话"
        );
    }

    #[test]
    fn skipped_outcomes_are_not_failures() {        let s = skipped_outcome("wsl_compact", "有发行版在运行");
        assert!(s.skipped);
        assert!(s.ok);
        assert_eq!(s.bytes, 0);
        let n = outcome("temp_files", 10, true, "删除 1 个");
        assert!(!n.skipped);
    }

    #[test]
    fn human_bytes_keeps_units_readable() {
        assert_eq!(human_bytes(0), "0 B");
        assert_eq!(human_bytes(1023), "1023 B");
        assert_eq!(human_bytes(1024), "1.0 KiB");
        assert_eq!(human_bytes(38_921_680), "37.1 MiB");
        assert_eq!(human_bytes(47_007_788_686), "43.8 GiB");
    }

    // ------------------------------------------------------- 目录目标（Alpha5）

    fn sandbox(tag: &str) -> std::path::PathBuf {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!("dockio-cp-{tag}-{stamp}"));
        std::fs::create_dir_all(&dir).expect("建测试目录");
        dir
    }

    fn write_file(dir: &std::path::Path, name: &str, bytes: usize) -> std::path::PathBuf {
        let path = dir.join(name);
        std::fs::write(&path, vec![b'x'; bytes]).expect("写测试文件");
        path
    }

    fn now_ms() -> i64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0)
    }

    /// 年龄门槛：刚建的文件在「30 天前」这条线之后，一个都不该算。
    #[test]
    fn target_counts_only_files_past_the_age_line() {
        let dir = sandbox("age");
        write_file(&dir, "a.bin", 1000);
        write_file(&dir, "b.bin", 2000);
        let target = PlanTarget {
            path: dir.to_string_lossy().to_string(),
            older_days: 30,
        };

        // 现在这个时刻：刚写的文件只有 0 天，全部在门槛之内。
        let fresh = run_target_at(&target, true, now_ms());
        assert!(fresh.ok, "{}", fresh.note);
        assert_eq!(fresh.bytes, 0, "刚写的文件不该被算成可删：{}", fresh.note);
        assert!(fresh.note.contains("0 个文件可删"), "{}", fresh.note);

        // 把「现在」往后挪 31 天，同一批文件就都够老了。
        let later = run_target_at(&target, true, now_ms() + 31 * 86_400_000);
        assert_eq!(later.bytes, 3000, "{}", later.note);
        assert!(later.note.contains("2 个文件可删"), "{}", later.note);
        assert!(later.note.contains("试运行"), "试运行要写在结果里");

        std::fs::remove_dir_all(&dir).ok();
    }

    /// 含目录目标的一轮也要有预演：用的就是删除那趟遍历数出来的量。
    ///
    /// 以前这种轮次整块不进对账——因为「预演」被当成必须另扫一遍。其实遍历本来
    /// 就要数一遍文件，数出来的既是删除清单也是动手前的量，省下的不是这一步。
    /// 放过谁，必须说得出是「哪条规则」挡的。只报总数，用户没法判断规则是不是设宽了。
    #[test]
    fn skip_hits_name_the_rule_and_what_it_saved() {
        let root = std::env::temp_dir().join(format!("dockio-skip-hits-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("keep")).unwrap();
        std::fs::write(root.join("a.log"), b"12345").unwrap();
        std::fs::write(root.join("b.iso"), b"1234567890").unwrap();
        std::fs::write(root.join("keep").join("c.tmp"), b"1").unwrap();

        let rule = |id: &str, kind: &str, value: &str| crate::modules::cleanup_skip::SkipRule {
            id: id.into(),
            kind: kind.into(),
            value: value.into(),
            note: String::new(),
            at: 0,
        };
        let set = crate::modules::cleanup_skip::SkipSet::from_rules(&[
            rule("skip-ext", "ext", ".iso"),
            rule("skip-folder", "folder", &root.join("keep").to_string_lossy()),
        ]);
        let mut out = Vec::new();
        let mut walk = TargetWalk {
            files: 0,
            bytes: 0,
            truncated: false,
            skipped: 0,
            skip_hits: Vec::new(),
        };
        collect_old_files(&root, now_ms() + 60_000, &mut out, &mut walk, &set);

        assert_eq!(out.len(), 1, "只有 a.log 该进删除清单");
        assert_eq!(walk.skipped, 2, "另外两个都被规则挡住");
        assert_eq!(walk.skip_hits.len(), 2, "两条规则各记一行");
        let ext = walk
            .skip_hits
            .iter()
            .find(|h| h.rule_id == "skip-ext")
            .expect("扩展名那条");
        assert_eq!((ext.files, ext.bytes), (1, 10), "挡了多少要说准");
        assert!(ext.samples[0].ends_with("b.iso"), "样例路径要认得出是谁");
        let folder = walk
            .skip_hits
            .iter()
            .find(|h| h.rule_id == "skip-folder")
            .expect("目录那条");
        assert_eq!(folder.files, 1, "目录规则只按目录边界算");
        assert_eq!(
            ranked_skips(walk.skip_hits)[0].rule_id,
            "skip-ext",
            "按挡住的字节排：用户先看到挡住大头的那条"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn target_rounds_carry_a_forecast_from_the_same_walk() {
        let dir = sandbox("target-forecast");
        write_file(&dir, "a.bin", 1000);
        write_file(&dir, "b.bin", 2000);
        let mut plan = plan("03:00", vec![], true);
        plan.actions = CleanupActions::default();
        plan.dry_run = true;
        plan.targets = vec![PlanTarget {
            path: dir.to_string_lossy().to_string(),
            older_days: 30,
        }];

        // 把「现在」挪到 31 天之后：刚写的文件才够老。
        let later = now_ms() + 31 * 86_400_000;
        let (run, batch) = run_plan_full(&plan, later, true);
        assert!(batch.is_none(), "试运行不建批次");
        assert!(run.forecast_ok, "含目录的一轮也要有预演");
        assert_eq!(run.forecast_bytes, 3000, "预演 = 那趟遍历数出来的量");
        assert_eq!(run.forecast_blind, 0);
        assert_eq!(run.freed_bytes, 3000);

        std::fs::remove_dir_all(&dir).ok();
    }

    /// 确认那一轮拿建批次时量下的数当预演：两次读同一批文件，差额只可能是这中间变了。
    #[test]
    fn batch_confirmation_reconciles_against_the_staged_bytes() {
        let dir = sandbox("batch-forecast");
        write_file(&dir, "a.bin", 4000);
        let staged = now_ms() + 2 * 86_400_000;
        let batch = PendingBatch {
            id: "batch-test".into(),
            plan_id: "p1".into(),
            plan_name: "测试".into(),
            at: staged / 1000,
            due_at: staged / 1000 + 600,
            staged_ms: staged,
            targets: vec![PlanTarget {
                path: dir.to_string_lossy().to_string(),
                older_days: 1,
            }],
            files: 1,
            bytes: 4000,
        };

        let run = execute_batch(&batch);
        assert!(run.forecast_ok, "确认那一轮用批次量当预演");
        assert_eq!(run.forecast_bytes, 4000);
        assert_eq!(run.freed_bytes, 4000, "文件真删了，实收应当等于预演");

        std::fs::remove_dir_all(&dir).ok();
    }

    /// 预演只读：不改设置、不建批次、不删文件，只回答「这条年龄线能收到多少」，
    /// 且读数必须与真正执行时那次遍历同源。
    #[test]
    fn preview_reports_the_same_numbers_without_touching_anything() {
        let dir = sandbox("preview");
        write_file(&dir, "a.bin", 1000);
        write_file(&dir, "b.bin", 2000);
        let path = dir.to_string_lossy().to_string();
        let now = now_ms();

        // 刚写的文件：30 天线一个都不算，目录本身仍然是可读的。
        let fresh = preview_target_at(&path, 30, now).expect("预演");
        assert!(fresh.ok, "{}", fresh.note);
        assert_eq!(fresh.files, 0, "{}", fresh.note);
        assert_eq!(fresh.bytes, 0);

        // 把「现在」往后挪 31 天：同一批文件都够老。
        let later = now + 31 * 86_400_000;
        let old = preview_target_at(&path, 30, later).expect("预演");
        assert_eq!(old.files, 2, "{}", old.note);
        assert_eq!(old.bytes, 3000, "{}", old.note);

        // 与真正干跑同源：两个数都得对得上，否则界面上的「能收」是另算的一套。
        let real = run_target_at(
            &PlanTarget {
                path: path.clone(),
                older_days: 30,
            },
            true,
            later,
        );
        assert_eq!(old.bytes, real.bytes, "预演字节数与干跑不一致");
        assert_eq!(old.files, files_in_note(&real.note), "预演文件数与干跑不一致");

        // 预演不删东西：两个文件都还在。
        assert_eq!(
            std::fs::read_dir(&dir).expect("读目录").count(),
            2,
            "预演不该动任何一个文件"
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    /// 目录不可读要报错，不能回 0——回 0 会被读成「这条年龄线没有可删的」。
    #[test]
    fn preview_rejects_a_folder_that_is_gone() {
        let path = std::env::temp_dir().join("dockio-cp-gone-preview");
        let err = preview_target_at(&path.to_string_lossy(), 7, now_ms()).expect_err("该报错");
        assert!(err.contains("不存在") || err.contains("文件夹"), "{err}");
    }

    /// 真删：够老的文件走，太新的留下，目录本身不许被删掉——它的存在就是
    /// 用户的意图，删了下一轮会报「文件夹已经不存在了」。
    #[test]
    fn target_deletes_old_files_and_keeps_the_folder() {
        let dir = sandbox("del");
        write_file(&dir, "old1.bin", 400);
        write_file(&dir, "old2.bin", 600);
        let nested = dir.join("sub");
        std::fs::create_dir_all(&nested).expect("建子目录");
        write_file(&nested, "deep.bin", 500);

        let target = PlanTarget {
            path: dir.to_string_lossy().to_string(),
            older_days: 1,
        };
        let run = run_target_at(&target, false, now_ms() + 40 * 86_400_000);
        assert!(run.ok, "{}", run.note);
        assert_eq!(run.bytes, 1500, "{}", run.note);
        assert!(run.note.contains("删除 3 个"), "{}", run.note);

        assert!(dir.exists(), "目录本身必须留着");
        assert!(!dir.join("old1.bin").exists());
        assert!(!nested.join("deep.bin").exists());
        assert!(nested.exists(), "子目录也留着，只清文件");

        // 同一时刻再跑一遍：已经没有够老的文件，结果必须说 0 而不是报错。
        let again = run_target_at(&target, false, now_ms() + 40 * 86_400_000);
        assert!(again.ok, "{}", again.note);
        assert_eq!(again.bytes, 0);
        std::fs::remove_dir_all(&dir).ok();
    }

    /// 守卫：盘符根、系统目录、相对路径、不存在的路径全部拒绝。
    #[test]
    fn target_guard_refuses_what_it_must() {
        assert!(target_guard("").is_err());
        assert!(target_guard("Documents\\tmp").is_err(), "相对路径要拒");
        assert!(target_guard("C:\\").is_err(), "盘符根要拒");
        assert!(target_guard("C:\\Windows").is_err(), "系统目录要拒");
        assert!(
            target_guard("C:\\Users\\Public\\AppData\\ProgramData\\x").is_err(),
            "路径中任一层系统目录都要拒"
        );
        assert!(
            target_guard("C:\\definitely-not-here-dockio\\sub").is_err(),
            "不存在的目录要拒"
        );
        let dir = sandbox("guard");
        assert!(target_guard(&dir.to_string_lossy()).is_ok());
        std::fs::remove_dir_all(&dir).ok();
    }

    /// 只有目录目标、四个固定动作全关的计划也必须能被排进日历。
    #[test]
    fn plan_fires_on_targets_alone() {
        let mut p = plan("03:30", vec!["mon"], true);
        p.actions = CleanupActions::default();
        assert!(!p.has_work());
        assert!(!is_due(&p, &at(1, 3, 30)));

        let dir = sandbox("fire");
        p.targets.push(PlanTarget {
            path: dir.to_string_lossy().to_string(),
            older_days: 7,
        });
        assert!(p.has_work());
        assert!(is_due(&p, &at(1, 3, 30)), "有目录目标就该到期");
        assert!(next_occurrence(&[p.clone()], &at(1, 3, 31)).is_some());

        // 缺 targets 字段的老配置读出来是空表，不能顺带变成「随时到期」。
        let old: CleanupPlan = serde_json::from_value(serde_json::json!({
            "id": "p9",
            "name": "老",
            "time": "03:30",
            "actions": { "temp_files": false }
        }))
        .expect("老配置要能读");
        assert!(old.targets.is_empty());
        assert!(!old.has_work());

        std::fs::remove_dir_all(&dir).ok();
    }

    /// 真机只读探针：对一个真实目录跑目录目标（默认只量不删）。
    // --------------------------------------------- 复核窗口与待确认批次（Alpha7）

    /// 真跑带目录目标的计划：不许直接删，只能备一批出来；固定动作另算。
    #[test]
    fn real_run_with_targets_only_stages_a_batch() {
        let dir = sandbox("stage");
        write_file(&dir, "a.bin", 1200);
        write_file(&dir, "b.bin", 800);

        let mut p = plan("03:30", vec!["mon"], true);
        p.actions = CleanupActions::default();
        p.dry_run = false;
        p.review_minutes = 10;
        p.targets.push(PlanTarget {
            path: dir.to_string_lossy().to_string(),
            older_days: 1,
        });

        // 把「现在」放到文件后面两天，这一批确实有东西可删。
        let staged_at = now_ms() + 2 * 86_400_000;
        let (run, batch) = run_plan_full(&p, staged_at, false);
        let batch = batch.expect("带目录目标的真跑必须压成批次");
        assert!(batch.files >= 2, "{} 个文件", batch.files);
        assert_eq!(batch.bytes, 2000, "批次读数要等于试运行读数");
        assert_eq!(batch.due_at, staged_at / 1000 + 600, "10 分钟窗口");
        assert_eq!(batch.staged_ms, staged_at, "切点冻结在建立那一刻");
        assert!(
            run.outcomes.iter().any(|o| o.note.starts_with("等待确认：")),
            "结果里要写明还在等确认：{:?}",
            run.outcomes.iter().map(|o| &o.note).collect::<Vec<_>>()
        );
        // 建立批次本身不许删东西。
        assert!(dir.join("a.bin").exists(), "备批阶段不许动文件");
        std::fs::remove_dir_all(&dir).ok();
    }

    /// 复核窗口设成 0：到点就做，不备批。
    #[test]
    fn zero_window_runs_without_staging() {
        let dir = sandbox("nowin");
        write_file(&dir, "a.bin", 100);
        let mut p = plan("03:30", vec!["mon"], true);
        p.actions = CleanupActions::default();
        p.dry_run = false;
        p.review_minutes = 0;
        p.targets.push(PlanTarget {
            path: dir.to_string_lossy().to_string(),
            older_days: 1,
        });
        let (_, batch) = run_plan_full(&p, now_ms() + 2 * 86_400_000, false);
        assert!(batch.is_none(), "关掉复核就不该有批次");
        std::fs::remove_dir_all(&dir).ok();
    }

    /// 冻结切点：确认得再晚，也不许把「建立之后才写进来」的东西算进去。
    /// 这里直接给切点，绕过系统时钟——本机没有 filetime 依赖，改不了 mtime。
    #[test]
    fn frozen_cutoff_ignores_files_newer_than_the_batch() {
        let dir = sandbox("frozen");
        write_file(&dir, "a.bin", 500);
        let target = PlanTarget {
            path: dir.to_string_lossy().to_string(),
            older_days: 1,
        };

        // 切点比文件还早 1 天：这批文件「不够老」，一个都不许删。
        let too_new = run_target_cutoff(&target, false, now_ms() - 86_400_000);
        assert!(too_new.ok, "{}", too_new.note);
        assert_eq!(too_new.bytes, 0);
        assert!(dir.join("a.bin").exists(), "切点之外的文件必须留着");

        // 切点放到文件之后：这一次才删掉。
        let old_enough = run_target_cutoff(&target, false, now_ms() + 1000);
        assert_eq!(old_enough.bytes, 500, "{}", old_enough.note);
        assert!(!dir.join("a.bin").exists());
        std::fs::remove_dir_all(&dir).ok();
    }

    /// 从试运行句子读文件数：目录名里带全角冒号也不许读错。
    #[test]
    fn files_in_note_survives_a_colon_in_the_folder_name() {
        assert_eq!(files_in_note("Apps：71868 个文件可删（30 天以上没动过）"), 71868);
        assert_eq!(
            files_in_note("我的：备份：12 个文件可删（7 天以上没动过，试运行未删）"),
            12
        );
        assert_eq!(files_in_note("没有数字的句子"), 0);
        assert_eq!(files_in_note(""), 0);
    }

    /// `DOCKIO_TARGET_DIR=D:\Apps DOCKIO_TARGET_DAYS=30 cargo test --offline
    ///  probe_real_target -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn probe_real_target() {
        let dir = std::env::var("DOCKIO_TARGET_DIR").expect("DOCKIO_TARGET_DIR");
        let days: u32 = std::env::var("DOCKIO_TARGET_DAYS")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(30);
        let target = PlanTarget {
            path: dir,
            older_days: days,
        };
        let started = std::time::Instant::now();
        let run = run_target_at(&target, true, now_ms());
        println!(
            "dir={} days={} ok={} bytes={} ms={}",
            target.path,
            days,
            run.ok,
            run.bytes,
            started.elapsed().as_millis()
        );
        println!("note={}", run.note);
    }

    /// 真机预演：走一遍真实目录，确认读数与那句话在真机上站得住。
    ///
    /// `DOCKIO_TARGET_DIR=D:\Apps DOCKIO_TARGET_DAYS=7 cargo test --offline
    ///  probe_real_preview -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn probe_real_preview() {
        let dir = std::env::var("DOCKIO_TARGET_DIR").expect("DOCKIO_TARGET_DIR");
        let days: u32 = std::env::var("DOCKIO_TARGET_DAYS")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(7);
        let started = std::time::Instant::now();
        match preview_target(&dir, days) {
            Ok(p) => {
                println!(
                    "path={} days={} ok={} files={} bytes={} ms={}",
                    p.path,
                    p.older_days,
                    p.ok,
                    p.files,
                    p.bytes,
                    started.elapsed().as_millis()
                );
                println!("note={}", p.note);
            }
            Err(err) => println!("预演失败：{err}"),
        }
    }

    /// 真机只跑试运行：四个动作各走一遍真实盘点，一个文件都不删、不动 WSL。
    /// `cargo test --offline cleanup_plan::tests::real_machine -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn real_machine_dry_run() {
        let actions = CleanupActions {
            temp_files: true,
            recycle_bin: true,
            thumbnail_cache: true,
            wsl_compact: true,
            system_junk: false,
        };
        let run = execute(&actions, true);
        for outcome in &run.outcomes {
            println!(
                "{}: ok={} skipped={} bytes={} ({})",
                outcome.key, outcome.ok, outcome.skipped, outcome.bytes, outcome.note
            );
        }
        println!("total reclaimable: {} bytes", run.freed_bytes);
        assert_eq!(run.outcomes.len(), 4, "每个动作都要出一行结果");
        assert!(run.dry_run);
        // 试运行不许产生任何删除：WSL 那条要么跳过要么只报可压缩数量。
        let wsl = run
            .outcomes
            .iter()
            .find(|o| o.key == "wsl_compact")
            .expect("WSL 动作应有结果");
        assert_eq!(wsl.bytes, 0, "试运行不得虚报 WSL 回收量");
    }

    /// 拿本机真实落盘的 `cleanup-plans.json` 跑一遍成效聚合与「下一次触发」，
    /// 只读不改，用来确认统计口径在真实数据上没有跑空。
    /// `cargo test --offline cleanup_plan::tests::real_machine_stats -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn real_machine_stats() {
        let Ok(appdata) = std::env::var("APPDATA") else {
            println!("没有 APPDATA，跳过");
            return;
        };
        let path = std::path::Path::new(&appdata)
            .join("com.dockio.desktop")
            .join("cleanup-plans.json");
        if !path.exists() {
            println!("本机没有 {} ，跳过", path.display());
            return;
        }
        let raw = std::fs::read_to_string(&path).expect("读计划文件");
        let value: serde_json::Value = serde_json::from_str(&raw).expect("解析外层");
        let inner = value.get("plans").cloned().unwrap_or(value);
        let file: PlanFile = serde_json::from_value(inner).expect("解析计划体");
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        println!("真实历史 {} 条 / 计划 {} 条", file.history.len(), file.plans.len());
        for run in &file.history {
            println!(
                "  at={} dry={} gated={} freed={} outcomes={}",
                run.at,
                run.dry_run,
                run.gated,
                run.freed_bytes,
                run.outcomes.len()
            );
        }
        let s = aggregate(&file.history, 7, now);
        println!(
            "7 天：真实 {} 次 / 试运行 {} / 门槛跳过 {} / 回收 {} / 最近 {:?} / 失败 {}",
            s.runs, s.dry_runs, s.gated, s.freed_bytes, s.last_at, s.last_failed
        );
        for a in &s.by_action {
            println!("  {}：{} 次 / {} / 失败 {}", a.key, a.runs, a.freed_bytes, a.failed);
        }
        let n = next_occurrence(&file.plans, &now_local());
        println!("下次触发：{:?}", n.as_ref().map(|x| (x.name.clone(), x.in_minutes)));
        // 同一份历史，窗口越小条数不会变多。
        let s30 = aggregate(&file.history, 30, now);
        assert!(s30.runs + s30.dry_runs + s30.gated >= s.runs + s.dry_runs + s.gated);
    }

    // ------------------------------------------------ 按台账调整

    fn log_row(at: i64, key: &str, bytes: i64) -> LogEntry {
        LogEntry {
            at,
            source: "plan".into(),
            plan_id: "p1".into(),
            key: key.into(),
            bytes,
            ok: true,
            ..Default::default()
        }
    }

    #[test]
    fn quantile_uses_nearest_rank() {
        let sorted = [10, 20, 30, 40];
        assert_eq!(quantile(&sorted, 25), 10);
        assert_eq!(quantile(&sorted, 50), 20);
        assert_eq!(quantile(&sorted, 75), 30);
        assert_eq!(quantile(&[], 50), 0, "空样本不编一个数出来");
    }

    #[test]
    fn threshold_options_round_down_and_dedupe() {
        let mib = 1024 * 1024;
        let rounds = [300 * mib, 700 * mib, 2048 * mib, 8192 * mib];
        let options = threshold_options(&rounds);
        assert_eq!(options.len(), 3, "{options:?}");
        assert_eq!(options[0].min_bytes, 256 * mib, "300MB 往下取到 256MB 档");
        assert_eq!(options[0].blocks, 0);
        assert_eq!(options[2].min_bytes, 2048 * mib);
        assert_eq!(options[2].blocks, 2);
        assert!(options.iter().all(|o| o.rounds == 4));
    }

    #[test]
    fn an_action_that_never_freed_anything_is_suggested_for_drop() {
        let entries = vec![
            log_row(100, "temp_files", 0),
            log_row(200, "temp_files", 0),
            log_row(300, "temp_files", 0),
            log_row(100, "recycle_bin", 500),
            LogEntry { skipped: true, ..log_row(400, "thumbnail_cache", 0) },
        ];
        let actions = advised_actions(&entries);
        let temp = actions.iter().find(|a| a.key == "temp_files").unwrap();
        assert!(temp.drop, "三次执行一次没删到，就该建议去掉");
        assert_eq!(temp.idle_streak, 3);
        assert!(!actions.iter().find(|a| a.key == "recycle_bin").unwrap().drop);
        assert_eq!(
            actions.iter().find(|a| a.key == "thumbnail_cache").unwrap().runs,
            0,
            "门槛跳过不算执行"
        );
    }

    /// 跑到一半被结束的轮次：回执上要单列，不许并进失败、也不许当成没跑过。
    #[test]
    fn an_interrupted_round_is_counted_apart_from_failed_rounds() {
        let now = 1_800_000_000i64;
        let mut entries = plan_entries(
            "p1",
            vec![(
                now - 100,
                false,
                false,
                vec![outcome("temp_files", 700, true, "删了")],
            )],
        );
        // 启动清算后的样子：开始过、没等到收尾。
        entries.push(cleanup_log::LogEntry {
            at: now - 50,
            source: "plan".into(),
            plan_id: "p1".into(),
            plan_name: "p".into(),
            key: cleanup_log::RUN_MARKER_KEY.into(),
            run_state: cleanup_log::RUN_INTERRUPTED.into(),
            ..Default::default()
        });

        let receipt = receipt_of("p1", &entries, 30, now);
        assert_eq!(receipt.rounds, 1, "中断轮没有动作结果，不算一轮动作");
        assert_eq!(receipt.failed, 0, "中断不是失败");
        assert_eq!(receipt.live, 1);
        assert_eq!(receipt.interrupted, 1, "中断要单列一格，不能悄悄消失");
        assert_eq!(receipt.freed_bytes, 700, "中断轮不该摊走任何回收量");

        // 还没被清算的占位行（进程正跑着）什么都不算：既不是失败，也还没中断。
        entries.pop();
        entries.push(cleanup_log::LogEntry {
            at: now - 50,
            source: "plan".into(),
            plan_id: "p1".into(),
            key: cleanup_log::RUN_MARKER_KEY.into(),
            run_state: cleanup_log::RUN_RUNNING.into(),
            ..Default::default()
        });
        let running = receipt_of("p1", &entries, 30, now);
        assert_eq!(running.failed, 0);
        assert_eq!(running.rounds, 1);
        assert_eq!(running.interrupted, 0);
    }

    #[test]
    fn drop_needs_three_real_runs() {
        let entries = vec![log_row(100, "temp_files", 0), log_row(200, "temp_files", 0)];
        assert!(!advised_actions(&entries)[0].drop, "只跑过两次不下结论");
    }

    #[test]
    fn drop_follows_the_same_half_line_as_the_trend_card() {
        // 1/3 与 2/6 都是「多数轮次没东西可清」；2/3 不算。
        let weak = vec![
            log_row(100, "thumbnail_cache", 0),
            log_row(200, "thumbnail_cache", 0),
            log_row(300, "thumbnail_cache", 5),
        ];
        assert!(advised_actions(&weak)[0].drop);
        let six: Vec<LogEntry> = (0..6)
            .map(|i| log_row(100 + i, "thumbnail_cache", if i < 2 { 5 } else { 0 }))
            .collect();
        assert!(advised_actions(&six)[0].drop, "2/6 命中率 33%");
        let half = vec![
            log_row(100, "temp_files", 0),
            log_row(200, "temp_files", 7),
            log_row(300, "temp_files", 0),
            log_row(400, "temp_files", 7),
        ];
        assert!(!advised_actions(&half)[0].drop, "正好一半不动它");
    }

    #[test]
    fn advice_sums_a_round_across_actions_and_flags_silence() {
        let plan = plan("03:30", vec!["mon"], true);
        let entries = vec![
            log_row(100, "temp_files", 0),
            log_row(100, "recycle_bin", 0),
            log_row(200, "temp_files", 0),
            log_row(200, "recycle_bin", 0),
            log_row(300, "temp_files", 0),
            log_row(300, "recycle_bin", 0),
            LogEntry { plan_id: "p9".into(), ..log_row(400, "temp_files", 9) },
        ];
        let advice = advice_for(&plan, &entries);
        assert_eq!(advice.rounds, 3, "同一 at 的动作合成一轮");
        assert_eq!(advice.median_bytes, 0);
        assert!(advice.silent, "三轮全 0 回收");
        assert!(advice.options.is_empty(), "全 0 的轮次给不出门槛建议");
        assert_eq!(advice.plan_id, "p1");
    }

    #[test]
    fn apply_tune_drops_actions_and_disables_an_emptied_plan() {
        let mut plan = plan("03:30", vec!["mon"], true);
        let gib = 1024 * 1024 * 1024;
        assert!(apply_tune(&mut plan, &["temp_files".into()], Some(gib)).is_ok());
        assert!(!plan.actions.temp_files);
        assert_eq!(plan.min_bytes, gib);
        assert!(!plan.enabled, "动作被去空，计划顺手停用");
    }

    /// 去掉最后一个固定动作时，如果这条计划还带着目录目标，就不能被停用：
    /// 建议面板说「temp_files 从来不回收」，不等于这条计划没活干。
    #[test]
    fn apply_tune_keeps_a_plan_that_still_has_folder_targets() {
        let mut plan = plan("03:30", vec!["mon"], true);
        plan.targets.push(PlanTarget {
            path: std::env::temp_dir().to_string_lossy().to_string(),
            older_days: 30,
        });
        assert!(apply_tune(&mut plan, &["temp_files".into()], None).is_ok());
        assert!(!plan.actions.temp_files);
        assert!(plan.enabled, "还有目录目标在，计划必须继续启用");
        assert!(plan.has_work());
    }

    #[test]
    fn apply_tune_validates_before_touching_anything() {
        let mut plan = plan("03:30", vec!["mon"], true);
        let before = plan.min_bytes;
        assert!(apply_tune(&mut plan, &["temp_files".into(), "清空硬盘".into()], Some(-1)).is_err());
        assert!(plan.actions.temp_files, "报错不许已经改掉一半");
        assert_eq!(plan.min_bytes, before);
        assert!(apply_tune(&mut plan, &[], Some(-1)).is_err(), "负门槛要拒");
    }

    /// 真机探针：读本机计划与台账，打印每条计划的调整建议。只读，不改任何文件。
    #[test]
    #[ignore]
    fn probe_real_advice() {
        let Ok(appdata) = std::env::var("APPDATA") else {
            println!("没有 APPDATA，跳过");
            return;
        };
        let dir = std::path::PathBuf::from(appdata).join("com.dockio.desktop");
        let Ok(raw) = std::fs::read_to_string(dir.join("cleanup-plans.json")) else {
            println!("没有计划文件：{}", dir.display());
            return;
        };
        let Ok(top) = serde_json::from_str::<serde_json::Value>(&raw) else {
            println!("计划文件不是 JSON");
            return;
        };
        let Some(inner) = top.get("plans") else {
            println!("没有 plans 键");
            return;
        };
        let Ok(file) = serde_json::from_value::<PlanFile>(inner.clone()) else {
            println!("计划解析失败");
            return;
        };

        let entries: Vec<LogEntry> = std::fs::read_to_string(dir.join("cleanup-log.json"))
            .ok()
            .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
            .and_then(|value| value.get("log").cloned())
            .and_then(|value| value.as_array().cloned())
            .map(|items| {
                items
                    .iter()
                    .filter_map(|item| serde_json::from_value::<LogEntry>(item.clone()).ok())
                    .collect()
            })
            .unwrap_or_default();

        println!("计划 {} 条 / 台账 {} 条", file.plans.len(), entries.len());
        for plan in &file.plans {
            let advice = advice_for(plan, &entries);
            println!(
                "计划 {}  门槛 {}  轮次 {}  中位 {}  静默 {}  候选 {:?}",
                advice.plan_name,
                advice.min_bytes,
                advice.rounds,
                advice.median_bytes,
                advice.silent,
                advice
                    .options
                    .iter()
                    .map(|o| (o.min_bytes, o.blocks, o.rounds))
                    .collect::<Vec<_>>()
            );
            for action in &advice.actions {
                println!(
                    "  {}  执行 {}  命中 {}  回收 {}  空转 {}  建议去掉 {}",
                    action.key, action.runs, action.hits, action.bytes, action.idle_streak, action.drop
                );
            }
        }
    }

    fn skip_hit_of(rule: &str, kind: &str, value: &str, files: u64, bytes: u64) -> SkipHit {
        SkipHit {
            rule_id: rule.into(),
            kind: kind.into(),
            value: value.into(),
            files,
            bytes,
            samples: Vec::new(),
        }
    }

    fn skip_rule(id: &str, kind: &str, value: &str) -> crate::modules::cleanup_skip::SkipRule {
        crate::modules::cleanup_skip::SkipRule {
            id: id.into(),
            kind: kind.into(),
            value: value.into(),
            note: String::new(),
            at: 0,
        }
    }

    /// 规则写宽了不会自己喊：把流水按规则聚合，「放过 1 GB 以上」的那条排最前。
    #[test]
    fn skip_audit_names_the_rule_that_lets_too_much_through() {
        let now = 10_000_000i64;
        let day = 24 * 60 * 60i64;
        let rules = vec![
            skip_rule("wide", "folder", r"C:\Users\Tyler Zhang\Downloads"),
            skip_rule("small", "ext", ".iso"),
            skip_rule("idle", "name", "backup"),
        ];

        let mut newest = run_at(now - 3600, false, false, Vec::new());
        let mut wide_hit = skip_hit_of("wide", "folder", "Downloads", 40, 2 * SKIP_STALE_BYTES as u64);
        wide_hit.samples = vec![
            r"C:\Users\Tyler Zhang\Downloads\a.iso".into(),
            r"C:\Users\Tyler Zhang\Downloads\b.iso".into(),
            r"C:\Users\Tyler Zhang\Downloads\note.txt".into(),
        ];
        newest.skips = vec![wide_hit];
        let mut older = run_at(now - 7200, false, false, Vec::new());
        older.skips = vec![
            skip_hit_of("wide", "folder", "Downloads", 10, 512),
            skip_hit_of("small", "ext", ".iso", 3, 100),
        ];
        // 窗口外的一轮不算账：否则「最近 7 天」的名头就是假的。
        let mut stale = run_at(now - 40 * day, false, false, Vec::new());
        stale.skips = vec![
            skip_hit_of("wide", "folder", "Downloads", 900, 40 * SKIP_STALE_BYTES as u64),
            // 规则已删掉的那条不进结论：审计对象是「现在还生效的规则」。
            skip_hit_of("gone", "ext", ".bak", 700, 7 * SKIP_STALE_BYTES as u64),
        ];

        let audit = audit_of(&rules, &[newest, older, stale], 7, now);

        assert_eq!(audit.days, 7);
        assert_eq!(audit.rows.len(), 3, "只剩三条还生效的规则");
        assert!(!audit.rows.iter().any(|r| r.rule_id == "gone"), "删掉的规则不回溯");

        let wide = &audit.rows[0];
        assert_eq!(wide.rule_id, "wide", "放得最多的排最前");
        assert_eq!(wide.verdict, "stale");
        assert_eq!(wide.samples.len(), 3, "样例要跟着进审计行");
        let narrow = wide.narrow.as_ref().expect("三条里两条 .iso，该给出更窄的一条");
        assert_eq!((narrow.kind.as_str(), narrow.value.as_str(), narrow.why.as_str()), ("ext", ".iso", "ext"));
        assert_eq!((wide.files, wide.bytes), (50, 2 * SKIP_STALE_BYTES + 512), "两轮相加，窗口外那轮不算");
        assert_eq!(wide.runs, 2, "命中过两轮");
        assert_eq!(wide.last_at, now - 3600, "最后一次命中时刻");

        let small = audit.rows.iter().find(|r| r.rule_id == "small").unwrap();
        assert_eq!(small.verdict, "active", "放得不多不算问题");
        let idle = audit.rows.iter().find(|r| r.rule_id == "idle").unwrap();
        assert_eq!(idle.verdict, "idle", "一次没命中：可能早就没用了");
        assert_eq!((idle.files, idle.bytes, idle.last_at), (0, 0, 0));

        assert_eq!(audit.stale, 1);
        assert_eq!(audit.files, 53);
        assert_eq!(audit.bytes, 2 * SKIP_STALE_BYTES + 612);
        assert_eq!(audit.limit_bytes, SKIP_STALE_BYTES, "量线由后端给，界面不自己写数");

        // 规则全删光时不该 panic，也不该报出任何一条。
        let empty = audit_of(&[], &[], 7, now);
        assert!(empty.rows.is_empty() && empty.stale == 0);
    }

    /// 收窄建议只能从样例长出来：扩展名占多数就换 ext，同子目录就收目录，说不准就不说。
    #[test]
    fn narrow_comes_from_the_samples_not_from_a_guess() {
        let folder = r"C:\Users\Tyler Zhang\Downloads";
        let mixed_ext = vec![
            format!(r"{}\a.iso", folder),
            format!(r"{}\setup.iso", folder),
            format!(r"{}\note.txt", folder),
        ];
        let got = narrow_of("folder", folder, &mixed_ext).expect("三条里两条 iso，该给 ext 建议");
        assert_eq!((got.kind.as_str(), got.value.as_str(), got.why.as_str()), ("ext", ".iso", "ext"));

        let same_dir = vec![
            format!(r"{}\backup\a.bin", folder),
            format!(r"{}\backup\b.dat", folder),
        ];
        let got = narrow_of("folder", folder, &same_dir).expect("都在 backup 里，该收目录");
        assert_eq!((got.kind.as_str(), got.why.as_str()), ("folder", "parent"));
        assert!(got.value.ends_with("backup"), "收到更窄的子目录：{}", got.value);

        // 样例就在规则本身那一层、扩展名还杂：没有更窄的一条，不许硬凑。
        let flat = vec![format!(r"{}\a.txt", folder), format!(r"{}\b.bin", folder)];
        assert!(narrow_of("folder", folder, &flat).is_none());
        // ext / name 规则本来就窄。
        assert!(narrow_of("ext", ".iso", &mixed_ext).is_none());
        // 一条样例不够下结论。
        assert!(narrow_of("folder", folder, &mixed_ext[..1]).is_none());
    }

    fn narrow_trial(old_bytes: i64) -> NarrowTrial {
        NarrowTrial {
            id: "narrow-1".into(),
            at: 1000,
            old_kind: "folder".into(),
            old_value: r"C:\Users\Tyler Zhang\Downloads".into(),
            new_kind: "ext".into(),
            new_value: ".iso".into(),
            new_rule_id: "skip-narrow".into(),
            old_files: 40,
            old_bytes,
            old_days: 7,
            rolled_back_at: 0,
            rollback_handover: None,
            rollback_bytes: 0,
            rollback_runs: 0,
            rollback_by: String::new(),
        }
    }

    /// 换窄之后有没有用，只看「换完之后」的轮次，且只认那条新规则自己的命中。
    #[test]
    fn narrow_outcome_judges_by_the_rounds_after_the_switch() {
        let trial = narrow_trial(SKIP_STALE_BYTES * 4);
        let mut before = run_at(500, false, false, vec![]);
        before.freed_bytes = 9_999;
        before.skips = vec![skip_hit_of("skip-narrow", "ext", ".iso", 9, 9 * SKIP_STALE_BYTES as u64)];

        let mut after = run_at(2000, false, false, vec![]);
        after.freed_bytes = 1234;
        after.skips = vec![skip_hit_of("skip-narrow", "ext", ".iso", 2, 512)];

        let live = vec!["skip-narrow".to_string()];
        let got = narrow_outcomes_of(&[trial.clone()], &[before.clone(), after.clone()], &live);
        let row = &got[0];
        assert_eq!(row.verdict, "better", "放过量降到四分之一以下算变好");
        assert_eq!((row.new_files, row.new_bytes), (2, 512), "换之前那轮不算账");
        assert_eq!(row.runs, 1);
        assert_eq!(row.freed_bytes, 1234, "只加换完之后那几轮回收的量");
        assert!(row.active);

        // 没跑过：不给结论，也不许把旧账当新账。
        let pending = narrow_outcomes_of(&[trial.clone()], &[before.clone()], &live);
        assert_eq!(pending[0].verdict, "pending");

        // 反而放过更多：必须说 worse，否则用户不知道要回滚。
        let mut worse_run = run_at(3000, false, false, vec![]);
        worse_run.skips = vec![skip_hit_of("skip-narrow", "ext", ".iso", 90, 6 * SKIP_STALE_BYTES as u64)];
        let worse = narrow_outcomes_of(&[trial.clone()], &[worse_run], &live);
        assert_eq!(worse[0].verdict, "worse");

        // 有降但不多：steady，不吹成变好。
        let mut mid_run = run_at(3000, false, false, vec![]);
        mid_run.skips = vec![skip_hit_of("skip-narrow", "ext", ".iso", 30, 2 * SKIP_STALE_BYTES as u64)];
        let steady = narrow_outcomes_of(&[trial.clone()], &[mid_run], &live);
        assert_eq!(steady[0].verdict, "steady");

        // 新规则已经被人删掉：不再算「在追」，界面不该给它回滚。
        let gone = narrow_outcomes_of(&[trial], &[after], &[]);
        assert!(!gone[0].active);
    }

    /// 自动退回只在「连续几轮都更糟」时发生：一次更宽可能是偶然，连宽三轮就是规则写错了。
    #[test]
    fn auto_rollback_needs_worse_rounds_in_a_row() {
        let trial = narrow_trial(SKIP_STALE_BYTES);
        let live = vec!["skip-narrow".to_string()];
        let wide = |at: i64, bytes: i64| {
            let mut run = run_at(at, false, false, vec![]);
            run.skips = vec![skip_hit_of("skip-narrow", "ext", ".iso", 3, bytes as u64)];
            run
        };
        // 每轮 1.2 GB：单轮就超过旧规则一周的 1 GB，三轮都算「更宽」。
        let two = vec![wide(2000, 1229 * (1 << 20)), wide(3000, 1229 * (1 << 20))];
        assert!(
            auto_rollback_of(&[trial.clone()], &two, &live, NARROW_WORSE_ROUNDS).is_empty(),
            "只宽了两轮还不够：偶然一次不算，得连宽三轮"
        );
        let three = vec![
            wide(2000, 1229 * (1 << 20)),
            wide(3000, 1229 * (1 << 20)),
            wide(4000, 1229 * (1 << 20)),
        ];
        let got = auto_rollback_of(&[trial.clone()], &three, &live, NARROW_WORSE_ROUNDS);
        assert_eq!(got.len(), 1, "连宽三轮该退");
        assert_eq!(got[0].streak, 3);
        assert_eq!(got[0].runs, 3);
        assert!(got[0].new_bytes > trial.old_bytes);

        // 中间有一轮回到线下 → 连续断了，重新数。
        let mixed = vec![
            wide(2000, 1229 * (1 << 20)),
            wide(3000, 1229 * (1 << 20)),
            wide(3500, 10 * (1 << 20)),
            wide(4000, 1229 * (1 << 20)),
        ];
        assert!(
            auto_rollback_of(&[trial.clone()], &mixed, &live, NARROW_WORSE_ROUNDS).is_empty(),
            "中间有一轮没超线就不算连宽"
        );

        // 换之前那几轮再宽也不算：基线是那时取的。
        let mut before = wide(500, 9 * SKIP_STALE_BYTES);
        before.at = 500;
        let flat = vec![before, wide(2000, 10 * (1 << 20)), wide(3000, 10 * (1 << 20))];
        assert!(auto_rollback_of(&[trial.clone()], &flat, &live, NARROW_WORSE_ROUNDS).is_empty());

        // 新规则已被删：没有可退的东西。
        assert!(auto_rollback_of(&[trial.clone()], &three, &[], NARROW_WORSE_ROUNDS).is_empty());

        // 已经退过的不再退第二次。
        let mut done = trial.clone();
        done.rolled_back_at = 5000;
        assert!(auto_rollback_of(&[done], &three, &live, NARROW_WORSE_ROUNDS).is_empty());
    }

    fn blank_plan(id: &str) -> CleanupPlan {
        CleanupPlan {
            id: id.into(),
            name: "夜间清理".into(),
            days: Vec::new(),
            time: "03:30".into(),
            actions: CleanupActions {
                temp_files: true,
                ..Default::default()
            },
            enabled: true,
            last_run: None,
            last_key: 0,
            min_bytes: 1024,
            notify: true,
            dry_run: false,
            targets: Vec::new(),
            review_minutes: 10,
            junk_scope: None,
            runs_as: None,
            junk_exclude: Vec::new(),
        }
    }

    fn plan_trial_fixture(before_runs: u32, before_bytes: i64) -> PlanTrial {
        PlanTrial {
            id: "trial-1".into(),
            plan_id: "plan-1".into(),
            plan_name: "夜间清理".into(),
            at: 1000,
            changed: vec!["min_bytes".into()],
            before: blank_plan("plan-1"),
            before_runs,
            before_bytes,
            before_days: 7,
            rolled_back_at: 0,
            rollback_runs: 0,
            rollback_bytes: 0,
            rollback_by: String::new(),
        }
    }

    /// 只有「会让这一轮动什么」的字段才算改动；改名字、改时间不是改动。
    #[test]
    fn only_behaviour_changes_start_a_trial() {
        let before = blank_plan("plan-1");
        assert!(changed_keys_of(&before, &before).is_empty(), "同一份配置不算改动");

        let mut renamed = before.clone();
        renamed.name = "换个名字".into();
        renamed.time = "05:00".into();
        renamed.days = vec!["mon".into()];
        assert!(
            changed_keys_of(&before, &renamed).is_empty(),
            "名字与时间决定什么时候跑，不决定跑成什么样"
        );

        let mut gated = before.clone();
        gated.min_bytes = 8 << 30;
        assert_eq!(changed_keys_of(&before, &gated), vec!["min_bytes".to_string()]);

        let mut targeted = before.clone();
        targeted.targets = vec![PlanTarget {
            path: r"D:\Downloads".into(),
            older_days: 7,
        }];
        assert_eq!(changed_keys_of(&before, &targeted), vec!["targets".to_string()]);

        // 目录路径大小写与结尾斜杠不算改动：Windows 上是一回事。
        let mut same = targeted.clone();
        same.targets[0].path = r"d:\downloads\".into();
        assert!(changed_keys_of(&targeted, &same).is_empty());
    }

    /// 对账只认这条计划真跑的轮次：试运行、被门槛挡掉的、别的计划的，都不许混进来。
    #[test]
    fn plan_trial_counts_only_real_rounds_of_that_plan() {
        let trial = plan_trial_fixture(4, 4 * (1 << 30));
        let mut dry = run_at(2000, true, false, vec![]);
        dry.plan_id = "plan-1".into();
        dry.freed_bytes = 9 * (1 << 30);
        let mut gated = run_at(2100, false, true, vec![]);
        gated.plan_id = "plan-1".into();
        gated.freed_bytes = 9 * (1 << 30);
        let mut other = run_at(2200, false, false, vec![]);
        other.plan_id = "plan-2".into();
        other.freed_bytes = 9 * (1 << 30);
        let mut real = run_at(2300, false, false, vec![]);
        real.plan_id = "plan-1".into();
        real.freed_bytes = 300 * (1 << 20);
        let mut before = run_at(500, false, false, vec![]);
        before.plan_id = "plan-1".into();
        before.freed_bytes = 9 * (1 << 30);

        let live = vec!["plan-1".to_string()];
        let rows = plan_trial_outcomes_of(
            &[trial.clone()],
            &[before, dry, gated, other, real],
            &live,
            3000,
        );
        let row = &rows[0];
        assert_eq!(row.new_runs, 1, "只有那一轮真跑、真归这条计划");
        assert_eq!(row.new_bytes, 300 * (1 << 20));
        assert_eq!(row.before_avg, 1 << 30, "改前四轮共 4 GB，平均 1 GB");
        assert_eq!(row.verdict, "worse", "只清到改前的三成，算不如改前");
        assert!(row.active);
    }

    /// 连弱三轮才退回：一轮不好可能是偶然，中间回到线上就重新数。
    #[test]
    fn plan_trial_reverts_after_three_weak_rounds() {
        let trial = plan_trial_fixture(4, 4 * (1 << 30));
        let live = vec!["plan-1".to_string()];
        let weak = |at: i64| {
            let mut run = run_at(at, false, false, vec![]);
            run.plan_id = "plan-1".into();
            run.freed_bytes = 100 * (1 << 20);
            run
        };
        let two = vec![weak(2000), weak(3000)];
        assert!(plan_trial_reverts_of(&[trial.clone()], &two, &live, PLAN_TRIAL_ROUNDS).is_empty());

        let three = vec![weak(2000), weak(3000), weak(4000)];
        let got = plan_trial_reverts_of(&[trial.clone()], &three, &live, PLAN_TRIAL_ROUNDS);
        assert_eq!(got.len(), 1, "连弱三轮该退回");
        assert_eq!(got[0].1, 3);
        assert_eq!(got[0].2, 300 * (1 << 20));

        // 中间有一轮回到线上：连续断了，重新数。
        let mut fine = run_at(3500, false, false, vec![]);
        fine.plan_id = "plan-1".into();
        fine.freed_bytes = 2 * (1 << 30);
        let mixed = vec![weak(2000), weak(3000), fine, weak(4000)];
        assert!(plan_trial_reverts_of(&[trial.clone()], &mixed, &live, PLAN_TRIAL_ROUNDS).is_empty());

        // 改之前没跑过：没有基线，退不回去也不该判。
        let nobase = plan_trial_fixture(0, 0);
        assert!(plan_trial_reverts_of(&[nobase], &three, &live, PLAN_TRIAL_ROUNDS).is_empty());

        // 计划已经删了：配置无处可退，也不许把它复活。
        assert!(plan_trial_reverts_of(&[trial.clone()], &three, &[], PLAN_TRIAL_ROUNDS).is_empty());

        // 已经退过的不再退第二次。
        let mut done = trial;
        done.rolled_back_at = 5000;
        assert!(plan_trial_reverts_of(&[done], &three, &live, PLAN_TRIAL_ROUNDS).is_empty());
    }

    /// 一次换窄与一次计划改动在同一张账上长得一样：同样的结论词、同样的退回口径。
    #[test]
    fn two_kinds_of_change_read_the_same_on_one_ledger() {
        let trial = NarrowTrial {
            id: "narrow-1".into(),
            at: 1000,
            old_kind: "folder".into(),
            old_value: r"D:\Downloads".into(),
            new_kind: "ext".into(),
            new_value: ".zip".into(),
            new_rule_id: "rule-new".into(),
            old_files: 40,
            old_bytes: 8 * (1 << 30),
            old_days: 30,
            rolled_back_at: 0,
            rollback_handover: None,
            rollback_bytes: 0,
            rollback_runs: 0,
            rollback_by: String::new(),
        };
        let mut plan = plan_trial_fixture(4, 4 * (1 << 30));
        plan.changed = vec!["min_bytes".into()];

        let skip_outcome = NarrowOutcome {
            trial_id: trial.id.clone(),
            new_rule_id: trial.new_rule_id.clone(),
            old_kind: trial.old_kind.clone(),
            old_value: trial.old_value.clone(),
            new_kind: trial.new_kind.clone(),
            new_value: trial.new_value.clone(),
            old_files: trial.old_files,
            old_bytes: trial.old_bytes,
            new_files: 900,
            new_bytes: 9 * (1 << 30),
            runs: 2,
            freed_bytes: 1 << 20,
            verdict: "worse".into(),
            active: true,
        };
        let plan_outcome = PlanTrialOutcome {
            trial_id: plan.id.clone(),
            plan_id: plan.plan_id.clone(),
            plan_name: plan.plan_name.clone(),
            at: plan.at,
            changed: plan.changed.clone(),
            before_runs: plan.before_runs,
            before_bytes: plan.before_bytes,
            before_avg: plan.before_bytes / plan.before_runs as i64,
            new_runs: 3,
            new_bytes: 300 * (1 << 20),
            new_avg: 100 * (1 << 20),
            verdict: "worse".into(),
            rolled_back_at: 0,
            active: true,
        };

        let a = change_row_of_narrow(&trial, &skip_outcome, &[]);
        let b = change_row_of_plan(&plan_outcome, &plan, &[]);
        assert_eq!(a.scope, "skip");
        assert_eq!(b.scope, "plan");
        assert_eq!(a.verdict, b.verdict, "两套结论词必须同一种");
        assert!(a.can_revert && b.can_revert, "都是「不如改前」，都该给退回");
        assert_eq!(a.before_text, r"folder D:\Downloads", "规则那行要说是从哪条换过来的");
        assert_eq!(b.changed, vec!["min_bytes".to_string()]);

        // 还没跑够 / 持平 / 更好 都不给退回：替用户拍板不是这一层的活。
        for (verdict, live, rolled) in [
            ("pending", true, 0),
            ("steady", true, 0),
            ("better", true, 0),
            ("nobaseline", true, 0),
            ("worse", false, 0),
            ("worse", true, 1234),
        ] {
            assert!(
                !can_revert_change(verdict, live, rolled),
                "{verdict} live={live} rolled={rolled} 不该给退回"
            );
        }
    }

    /// 换窄之后每一轮都留一行：哪天、放过多少、算不算弱。没轮到它的一轮不记。
    #[test]
    fn every_round_after_a_narrowing_leaves_one_row() {
        let mut trial = narrow_trial(8 * (1 << 30));
        trial.new_rule_id = "rule-new".into();

        // 改之前那一轮：不是「改完之后」的读数。
        let mut before = run_at(900, false, false, Vec::new());
        before.skips = vec![skip_hit_of("rule-new", "ext", ".zip", 10, 4 * (1 << 30))];
        let mut thin = run_at(2000, false, false, Vec::new());
        thin.skips = vec![skip_hit_of("rule-new", "ext", ".zip", 10, 1 << 30)];
        // 这一轮命中的是别的规则：新规则一次没放过东西，是「没轮到它」，不是弱。
        let mut other = run_at(3000, false, false, Vec::new());
        other.skips = vec![skip_hit_of("rule-old", "folder", "Downloads", 5, 9 * (1 << 30))];
        let mut fat = run_at(4000, false, false, Vec::new());
        fat.skips = vec![skip_hit_of("rule-new", "ext", ".zip", 10, 9 * (1 << 30))];
        let mut fatter = run_at(5000, false, false, Vec::new());
        fatter.skips = vec![skip_hit_of("rule-new", "ext", ".zip", 10, 12 * (1 << 30))];

        let rows = narrow_rounds_of(&trial, &[before, thin, other, fat, fatter]);
        assert_eq!(rows.len(), 3, "改前那轮不算、没命中的那轮不记");
        assert_eq!(rows[0].at, 2000);
        assert_eq!(rows[0].bytes, 1 << 30);
        assert!(!rows[0].weak, "放过 1 GB 远没到旧规则那 8 GB，算正常");
        assert!(rows[1].weak && rows[2].weak, "一轮就放过旧规则整份：这轮是弱的");
        assert_eq!(weak_tail(&rows), 2, "末尾连弱两轮");
    }

    /// 计划的时间轴只算「真跑过」的轮次，只摆最近几轮，更早的用总数说。
    #[test]
    fn plan_timeline_skips_dry_and_gated_rounds() {
        let trial = plan_trial_fixture(4, 4 * (1 << 30)); // 改前每轮 1 GB
        let mut dry = run_at(1100, true, false, Vec::new());
        dry.plan_id = "plan-1".into();
        dry.freed_bytes = 5 * (1 << 30);
        let mut gated = run_at(1200, false, true, Vec::new());
        gated.plan_id = "plan-1".into();
        gated.freed_bytes = 5 * (1 << 30);
        let mut elsewhere = run_at(1300, false, false, Vec::new());
        elsewhere.plan_id = "plan-2".into();
        elsewhere.freed_bytes = 5 * (1 << 30);
        let mut thin = run_at(1500, false, false, Vec::new());
        thin.plan_id = "plan-1".into();
        thin.freed_bytes = 100 * (1 << 20);
        let mut fine = run_at(1600, false, false, Vec::new());
        fine.plan_id = "plan-1".into();
        fine.freed_bytes = 2 * (1 << 30);
        let mut thin_again = run_at(1700, false, false, Vec::new());
        thin_again.plan_id = "plan-1".into();
        thin_again.freed_bytes = 10 * (1 << 20);

        let all = plan_rounds_of(&trial, &[dry, gated, elsewhere, thin, fine, thin_again]);
        assert_eq!(all.len(), 3, "试运行、被挡、别的计划都不证明这条计划在干活");
        assert!(all[0].weak, "不到改前一半：这轮弱");
        assert!(!all[1].weak);
        assert!(all[2].weak);
        assert_eq!(weak_tail(&all), 1, "末尾只连一轮弱，不该退");

        let outcome = PlanTrialOutcome {
            trial_id: trial.id.clone(),
            plan_id: trial.plan_id.clone(),
            plan_name: trial.plan_name.clone(),
            at: trial.at,
            changed: trial.changed.clone(),
            before_runs: trial.before_runs,
            before_bytes: trial.before_bytes,
            before_avg: trial.before_bytes / trial.before_runs as i64,
            new_runs: 3,
            new_bytes: all.iter().map(|r| r.bytes).sum(),
            new_avg: 0,
            verdict: "worse".into(),
            rolled_back_at: 0,
            active: true,
        };
        let row = change_row_of_plan(&outcome, &trial, &[dry_again(1100), gated_again(1200)]);
        assert_eq!(row.rounds_total, 0, "只有试运行与被挡的轮次：时间轴得是空的");

        // 多跑几轮：界面只摆最近 CHANGE_ROUNDS_SHOWN 轮，少掉的折算进总数。
        let mut many: Vec<CleanupRun> = Vec::new();
        for i in 0..10i64 {
            let mut run = run_at(2000 + i, false, false, Vec::new());
            run.plan_id = "plan-1".into();
            run.freed_bytes = 2 * (1 << 30);
            many.push(run);
        }
        let all = plan_rounds_of(&trial, &many);
        let tail = tail_rounds(&all);
        assert_eq!(tail.len(), CHANGE_ROUNDS_SHOWN, "只摆最近 8 轮");
        assert_eq!(tail[0].at, 2002, "摆的是最近那段，不是最早那段");
        assert_eq!(all.len(), 10, "总数照实留着");
    }

    /// 开跑前预演就说没多少可清的一轮不算在给配置投票：清得少是日子的事。
    #[test]
    fn an_idle_round_does_not_count_as_weak() {
        let trial = plan_trial_fixture(4, 4 * (1 << 30)); // 改前每轮 1 GB
        let mut runs: Vec<CleanupRun> = Vec::new();
        for i in 0..3i64 {
            let mut run = run_at(1100 + i, false, false, Vec::new());
            run.plan_id = "plan-1".into();
            run.forecast_ok = true;
            run.forecast_bytes = 50 * (1 << 20); // 预演说只有 50 MB 可清
            run.freed_bytes = 50 * (1 << 20);
            runs.push(run);
        }

        let rows = plan_rounds_of(&trial, &runs);
        assert_eq!(rows.len(), 3, "闲置的轮次要留在时间轴上，只是不投票");
        assert!(rows.iter().all(|r| r.idle && !r.weak), "怎么就三连弱了：这三天本来没东西可清");
        assert_eq!(rows[0].planned, 50 * (1 << 20), "预演量要摆出来，人才看得懂为什么不算弱");
        assert_eq!(weak_tail(&rows), 0);

        // 连弱门禁与时间轴同源：同样不攒。
        assert_eq!(plan_weak_streak_of(&trial, &runs).0, 0);

        // 结论也不能拿闲置日算均量：三轮都没算数 = 还没轮到有活的日子。
        let live = vec!["plan-1".to_string()];
        let outs = plan_trial_outcomes_of(std::slice::from_ref(&trial), &runs, &live, 9999);
        assert_eq!(outs[0].new_runs, 0, "闲置的轮次不进均量");
        assert_eq!(outs[0].verdict, "pending", "等有活的日子，不是判它不如改前");

        let row = change_row_of_plan(&outs[0], &trial, &runs);
        assert_eq!(row.unvoted, 3, "界面要说清这 3 轮为什么没结论");
        assert_eq!(row.rounds_total, 3);
    }

    /// 没提权整项跳过、动作报错的轮次也不投票：清得少与配置无关。
    #[test]
    fn blocked_or_failed_rounds_do_not_vote() {
        let trial = plan_trial_fixture(4, 4 * (1 << 30));

        // 有活（预演 2 GB）、但整项因没提权跳过：不判弱。
        let mut blocked = run_at(1100, false, false, Vec::new());
        blocked.plan_id = "plan-1".into();
        blocked.forecast_ok = true;
        blocked.forecast_bytes = 2 * (1 << 30);
        blocked.freed_bytes = 100 * (1 << 20);
        blocked.leftover.skipped_admin = vec!["temp_files".into()];

        // 有活、但这一轮的动作真失败了：也不判弱。
        let mut failed = run_at(1200, false, false, vec![failure("recycle_bin")]);
        failed.plan_id = "plan-1".into();
        failed.forecast_ok = true;
        failed.forecast_bytes = 2 * (1 << 30);
        failed.freed_bytes = 100 * (1 << 20);

        // 该清的清到了、条件也齐，就是清得少：这一轮才真算弱。
        let mut thin = run_at(1300, false, false, Vec::new());
        thin.plan_id = "plan-1".into();
        thin.forecast_ok = true;
        thin.forecast_bytes = 2 * (1 << 30);
        thin.freed_bytes = 100 * (1 << 20);

        let rows = plan_rounds_of(&trial, &[blocked, failed, thin]);
        assert_eq!(rows.len(), 3);
        assert!(!rows[0].weak && rows[0].blocked == 1, "没提权的那轮不算弱");
        assert!(!rows[1].weak && rows[1].failed == 1, "动作失败的那轮不算弱");
        assert!(rows[2].weak, "条件齐、有活、清得少：这轮才是真的弱");
        assert_eq!(weak_tail(&rows), 1);
    }

    fn failure(key: &str) -> ActionOutcome {
        ActionOutcome {
            key: key.into(),
            bytes: 0,
            ok: false,
            note: "被占用".into(),
            skipped: false,
            careful: None,
        }
    }

    fn dry_again(at: i64) -> CleanupRun {
        let mut run = run_at(at, true, false, Vec::new());
        run.plan_id = "plan-1".into();
        run
    }

    fn gated_again(at: i64) -> CleanupRun {
        let mut run = run_at(at, false, true, Vec::new());
        run.plan_id = "plan-1".into();
        run
    }
}



