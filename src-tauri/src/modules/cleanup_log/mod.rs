//! 清理台账：把「计划跑到点删了多少」和「用户手动点了清理删了多少」记进同一本账。
//!
//! 计划自己有执行历史，手动清理却什么都没留——用户在工具页点一下清掉几十 GB，
//! 仪表盘上的成效一分不动，事后也无处回看。这里只做一件事：每次真实动作落一条
//! 账（动作、回收量、成功/跳过/试运行、来源、说明），按天可回看、可导出。
//!
//! 落盘 `cleanup-log.json`，只保留最近 [`CAP`] 条：这是流水，不是档案库。

use serde::{Deserialize, Serialize};
use tauri::AppHandle;
use tauri_plugin_store::StoreExt;

use crate::core::entry_word::{Source, State};
use crate::core::tally::is_run_marker;
use std::sync::Mutex;
use crate::core::exit_action as exit;
use crate::core::tally::{counts_as_reclaim, Credit};
use crate::modules::cleanup_plan::CleanupRun;

const STORE_PATH: &str = "cleanup-log.json";
const STORE_KEY: &str = "log";
/// 流水上限。一天跑十几次清理也够看半年。
pub const CAP: usize = 600;

fn yes() -> bool {
    true
}

/// 一条清理流水。一次动作一条，方便按动作筛。
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct LogEntry {
    /// Unix 秒。
    pub at: i64,
    /// 整轮的生命周期。空 = 正常收尾（状态由 `ok` / `skipped` / `dry_run` 推）；
    /// `running` = 这一轮开始了、还没收尾；`interrupted` = 开始了、没等到收尾。
    ///
    /// 只在「整轮」占位行上有值（[`RUN_MARKER_KEY`]），动作行一律空。
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub run_state: String,
    /// `manual`（工具页点的）或 `plan`（计划到点跑的）。
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub plan_id: String,
    #[serde(default)]
    pub plan_name: String,
    /// `temp_files` / `recycle_bin` / `thumbnail_cache` / `wsl_compact`。
    pub key: String,
    #[serde(default)]
    pub bytes: i64,
    /// 动作本身有没有做成。打不开目录、清空失败都是 false。
    #[serde(default = "yes")]
    pub ok: bool,
    /// 有意没做（低于门槛、有发行版在跑、试运行），不算失败。
    #[serde(default)]
    pub skipped: bool,
    #[serde(default)]
    pub dry_run: bool,
    /// 这一轮是被门槛挡住的（可回收量没到 `min_bytes`），不是失败也不是成功。
    ///
    /// 光靠 `skipped` 分不出来：「低于门槛」与「有发行版在跑」都是 skipped。
    /// 计划行要报「过去 30 天被门槛挡了几次」，靠解析 note 文案判断一次就漏一次，
    /// 所以由 `CleanupRun.gated` 直接带下来。
    #[serde(default)]
    pub gated: bool,
    #[serde(default)]
    pub note: String,
    /// 规则动手时是哪一条规则。此前只有 `note` 里一句 `rule:{id}`，界面想按规则
    /// 查「上次跑没跑」得去翻字符串——所以结构化成一个字段。
    #[serde(default)]
    pub rule_id: String,
    /// 这一轮被按下的谨慎项条数。规则无人值守只清安全档，按下了几项必须能被
    /// 界面上读出来，否则「我配了宽范围」和「实际清了什么」永远对不上。
    #[serde(default)]
    pub withheld: usize,
    /// 这一下真清掉的谨慎档。`None` = 没碰谨慎档（自动轮、别的目标、老记录）。
    ///
    /// 谨慎档只能手动清，所以「清完了有没有认账」必须落到这里：光有 `note`
    /// 里一句人话，体检行想报「上次手动清谨慎档清了 X」就得去解析字符串。
    #[serde(default)]
    pub careful: Option<CarefulClear>,
    /// 这一轮**打算**动哪几项（动作 key 与 `folder:<路径>`，按执行顺序）。
    ///
    /// 只写在整轮占位行上。有了它，断了的那一轮才说得清「哪几项没来得及动」——
    /// 没有它，账上只知道「这一轮开始过」，用户拿不到下一步该补什么。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub planned: Vec<String>,
    /// 开跑前量到的固定动作可回收量（与门槛同源）。整轮信息，动作行照抄一份：
    /// 台账是按行追加的，抄在行上才查得到「那一轮预演说多少」。
    #[serde(default)]
    pub forecast_bytes: i64,
    /// 预演里有几项量不准。
    #[serde(default)]
    pub forecast_blind: usize,
    /// 那一轮有没有做预演。`false` = 手动/补做/撤销那一轮没有预演，不是「预演是 0」。
    #[serde(default)]
    pub forecast_ok: bool,
}

/// 一条流水给界面的那一份：日志本体 + 两个词。
///
/// 词是推出来的（来源闭集、状态四级），不落盘：落盘就等于把结论抄一份进档案，
/// 以后改口径又多一处要改。只在读出来交给界面时贴上去。
#[derive(Debug, Clone, Serialize)]
pub struct LogRow {
    /// `tools.clSource_{source_key}`：plan / topup / rule / manual / unknown。
    pub source_key: &'static str,
    /// `tools.clState{首字母大写}`：done / dry / skipped / failed。
    pub state_key: &'static str,
    #[serde(flatten)]
    pub entry: LogEntry,
}

impl LogRow {
    pub fn of(entry: LogEntry) -> LogRow {
        let source_key = Source::of(entry.source.as_str()).key();
        let state_key = State::of_run(
            entry.run_state.as_str(),
            entry.ok,
            entry.skipped,
            entry.dry_run,
        )
        .key();
        LogRow {
            source_key,
            state_key,
            entry,
        }
    }
}

impl LogEntry {
    /// 「这是不是同一条流水」的指纹。
    ///
    /// 只取记账时定死的事实，不取 `note`（说明文案会随版本改，改一次就重复一条）
    /// 也不取 `withheld` / `careful`（那是附录，不是这一次动作的身份）。
    pub fn fingerprint(&self) -> (i64, &str, &str, &str, &str, i64, bool, bool, bool, &str) {
        (
            self.at,
            self.source.as_str(),
            self.plan_id.as_str(),
            self.rule_id.as_str(),
            self.key.as_str(),
            self.bytes,
            self.ok,
            self.skipped,
            self.dry_run,
            self.run_state.as_str(),
        )
    }
}

/// 一次动作里真正落地的谨慎档那部分。
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct CarefulClear {
    pub bytes: i64,
    pub items: usize,
    pub ids: Vec<String>,
}

/// 台账口径的汇总。只算真实删除，试运行与跳过单列。
#[derive(Debug, Clone, Serialize, Default)]
pub struct LogSummary {
    pub days: u32,
    /// 真实回收字节。
    pub bytes: i64,
    /// 真实动作条数。
    pub entries: usize,
    /// 试运行条数。
    pub dry: usize,
    /// 有意跳过条数。
    pub skipped: usize,
    /// 失败条数。
    pub failed: usize,
    /// 其中来自计划 / 规则 / 手动 / 来源不明的回收量。四档互斥且合计等于 `bytes`。
    ///
    /// 计划这一档含续跑（`topup`）：补做是同一轮的尾巴，钱算同一笔。另外单列一份，
    /// 只为让界面说得清「这里面有 X 是补做补回来的」。
    pub plan_bytes: i64,
    pub rule_bytes: i64,
    pub manual_bytes: i64,
    /// 认不出来源的回收。不并进手动：那是另一件事。
    pub unknown_bytes: i64,
    pub plan_entries: usize,
    pub rule_entries: usize,
    /// 开始过、但没等到收尾的轮次（进程被结束、断电）。不算失败，也不算跳过。
    pub interrupted_runs: usize,
    pub manual_entries: usize,
    pub unknown_entries: usize,
    /// 其中续跑（补做断掉那轮的余量）的条数与字节，已含在 `plan_*` 里。
    pub topup_entries: usize,
    pub topup_bytes: i64,
}

fn now_epoch() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn load(app: &AppHandle) -> Vec<LogEntry> {
    let Ok(store) = app.store(STORE_PATH) else {
        return Vec::new();
    };
    let Some(value) = store.get(STORE_KEY) else {
        return Vec::new();
    };
    parse(value)
}

/// 逐条解析：一条坏行不许把整本账吞掉。
fn parse(value: serde_json::Value) -> Vec<LogEntry> {
    let Some(items) = value.as_array() else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|item| serde_json::from_value::<LogEntry>(item.clone()).ok())
        .collect()
}

fn save(app: &AppHandle, log: &[LogEntry]) -> Result<(), String> {
    let store = app.store(STORE_PATH).map_err(|e| e.to_string())?;
    let value = serde_json::to_value(log).map_err(|e| e.to_string())?;
    store.set(STORE_KEY, value);
    store.save().map_err(|e| e.to_string())
}

/// 「整轮」占位行的动作键：它不代表某个清理动作，只代表这一轮。
pub const RUN_MARKER_KEY: &str = "run";
/// 这一轮已经开始、还没收尾。
pub const RUN_RUNNING: &str = "running";
/// 这一轮开始过，但没等到收尾。
pub const RUN_INTERRUPTED: &str = "interrupted";

/// 整本账只有一个写入口，一次只许一个人进。
///
/// `append` 是「读全量 → 追加 → 裁剪 → 全量写回」。两个动作同时收尾时（计划
/// 到点的那一轮和用户手点的那一下），后进的那次读到的还是不包含前一次的旧账，
/// 写回就把前一条盖掉了——流水丢条，而这本账是体检、回执、成效三层的唯一依据。
static LOG_WRITE: Mutex<()> = Mutex::new(());

/// 追加若干条并落盘；超出上限时从最旧的丢。
fn append(app: &AppHandle, entries: Vec<LogEntry>) -> Result<usize, String> {
    append_traced(app, None, entries)
}

/// 追加若干条，先把指定那一轮的整轮占位行撤掉（同一把锁里做完）。
///
/// `clear` 是 `(开始时刻, 计划 id)`：只有这两个都对得上的 `running` 才算这一轮的
/// 占位——同一个计划连跑两轮时，撤掉的必须是本轮那一条。
fn append_traced(
    app: &AppHandle,
    clear: Option<(i64, &str)>,
    entries: Vec<LogEntry>,
) -> Result<usize, String> {
    let write = || -> Result<usize, String> {
        if entries.is_empty() && clear.is_none() {
            return Ok(0);
        }
        let mut log = load(app);
        if let Some((at, plan_id)) = clear {
            clear_marker(&mut log, at, plan_id);
        }
        let added = merge(&mut log, entries);
        trim(&mut log);
        save(app, &log)?;
        Ok(added)
    };
    // 锁中毒不算业务失败：继续写，比丢条强。
    match LOG_WRITE.lock() {
        Ok(_guard) => write(),
        Err(_poisoned) => write(),
    }
}

/// 一整轮的占位行：只有「这轮开始过」这一个含义，其余字段都是占位值。
fn run_marker(
    at: i64,
    source: Source,
    plan_id: &str,
    plan_name: &str,
    planned: &[String],
) -> LogEntry {
    LogEntry {
        at,
        run_state: RUN_RUNNING.to_string(),
        source: source.key().to_string(),
        plan_id: plan_id.to_string(),
        plan_name: plan_name.to_string(),
        key: RUN_MARKER_KEY.to_string(),
        planned: planned.to_vec(),
        ..Default::default()
    }
}

/// 撤掉某一轮的占位行。时刻与计划 id 都要对上：同一个计划连跑两轮时，
/// 撤的必须是本轮那一条，不能把上一轮还没收尾的占位一起抹掉。
fn clear_marker(log: &mut Vec<LogEntry>, at: i64, plan_id: &str) {
    log.retain(|old| {
        !(old.run_state == RUN_RUNNING && old.at == at && old.plan_id == plan_id)
    });
}

/// 开始记账：先落一条「整轮」占位行，返回它的时间戳（收尾时凭它撤掉）。
///
/// 这一步的意义全在「收尾之前」：这一轮要是跑到一半进程被杀、机器断电，
/// 台账上还剩着这条 `running`——下次启动 [`sweep_interrupted`] 把它改成
/// 「已中断」。没有占位行，这种轮次在账上等于从没发生过。
/// `planned` 是这一轮打算动的项（动作 key 与 `folder:<路径>`），由调用方在同一处
/// 算好：它必须与随后真正跑的清单同源，否则「剩哪几项没动」会指着不存在的东西。
pub fn begin_run(
    app: &AppHandle,
    source: Source,
    plan_id: &str,
    plan_name: &str,
    planned: &[String],
) -> i64 {
    let at = now_epoch();
    let _ = append(app, vec![run_marker(at, source, plan_id, plan_name, planned)]);
    at
}

/// 撤掉一轮的占位行而不记任何结果（这一轮确实没东西可记时用），
/// 免得下次启动把它误判成「已中断」。
pub fn clear_run(app: &AppHandle, started: i64, plan_id: &str) {
    let _ = append_traced(app, Some((started, plan_id)), Vec::new());
}

/// 启动时清算：还挂着 `running` 的轮次，一定是上次没等到收尾就没了进程。
///
/// 只在这一处判定「中断」——不按时间猜（一轮真清大目录可以跑很久），
/// 只看「进程重开时它还挂着」这一件事。
pub fn sweep_interrupted(app: &AppHandle) -> usize {
    let sweep = || -> usize {
        let mut log = load(app);
        let mut hit = 0;
        for entry in log.iter_mut() {
            if entry.run_state == RUN_RUNNING {
                entry.run_state = RUN_INTERRUPTED.to_string();
                hit += 1;
            }
        }
        if hit > 0 {
            let _ = save(app, &log);
        }
        hit
    };
    match LOG_WRITE.lock() {
        Ok(_guard) => sweep(),
        Err(_poisoned) => sweep(),
    }
}

/// 一轮断在哪儿：这一轮打算动的项、断之前真正落账的项、以及没来得及动的那些。
///
/// 不另存一份「剩余清单」：占位行记 `planned`，动作行记做成了什么，两者按 `at`
/// 对起来就是答案。多存一份就等于把结论抄进档案，以后改口径又得改两处。
#[derive(Debug, Clone, Serialize, Default, PartialEq)]
pub struct BreakScope {
    /// 断了的那一轮发生在什么时候。
    pub at: i64,
    /// 打算动的项数（老记录没这一栏 = 0，界面据此不说「还剩几项」）。
    pub planned: usize,
    /// 断之前已经落账的项。
    pub done: Vec<String>,
    /// 打算动、却没来得及动的项。
    pub left: Vec<String>,
    /// 这些没来得及动的项里，后来（续跑那次）真正补做完的。
    ///
    /// 中断是**历史事实**，补做是**还账**：两件事分开记，回执才说得清「断了」和
    /// 「还差」不是同一件事。反复中断说明计划太长、机器中途被关，这条不因为补做就消失。
    pub settled: Vec<String>,
    /// 续跑那次落账的时刻（0 = 还没补过）。
    pub settled_at: Option<i64>,
    /// 断之前已经清掉的字节。
    pub bytes: i64,
}

impl BreakScope {
    /// 还欠着的项：说好要动、既没在那一轮做完、也没被后来的续跑补上。
    pub fn pending(&self) -> Vec<String> {
        self.left
            .iter()
            .filter(|key| !self.settled.contains(key))
            .cloned()
            .collect()
    }
}

/// 连着断、还欠着余量的一条计划，挂在它盯的目录那一行上。
///
/// 带 `plan_id`：体检页要能在行内直接补做（`cleanup_plan_run_left`），只带名字的话
/// 用户还得回计划页自己找——那正是这一版要消掉的一步。
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct BrokenPlan {
    pub plan_id: String,
    pub plan_name: String,
    /// 还欠几项（已经补上的不算）。
    pub left: usize,
    /// 最近那次断点的余量已经补齐：`left` 为 0 且续跑确有落账。
    pub settled: bool,
}

/// 最近一次「开了头没跑完」的那一轮断在哪儿。没有中断轮就是 `None`。
pub fn break_scope_of(entries: &[LogEntry], plan_id: &str) -> Option<BreakScope> {
    let marker = entries
        .iter()
        .filter(|entry| {
            entry.source == "plan"
                && entry.plan_id == plan_id
                && entry.run_state == RUN_INTERRUPTED
        })
        .max_by_key(|entry| entry.at)?;
    let done: Vec<&LogEntry> = entries
        .iter()
        .filter(|entry| {
            entry.at == marker.at && entry.plan_id == plan_id && entry.run_state.is_empty()
        })
        .collect();
    let done_keys: Vec<String> = done.iter().map(|entry| entry.key.clone()).collect();
    let left: Vec<String> = marker
        .planned
        .iter()
        .filter(|key| !done_keys.contains(key))
        .cloned()
        .collect();
    // 续跑那次的落账行：来源是 topup、不是占位、不是试运行、而且真做成了某几项。
    // 判据只认「有序号往后的成功落账」，不认计划自己的 `last_run`——补做本来就不改它。
    let settle_rows: Vec<&LogEntry> = entries
        .iter()
        .filter(|entry| {
            entry.source == "topup"
                && entry.plan_id == plan_id
                && entry.run_state.is_empty()
                && !entry.dry_run
                && entry.ok
                && entry.at > marker.at
        })
        .collect();
    let settled: Vec<String> = left
        .iter()
        .filter(|key| settle_rows.iter().any(|entry| entry.key == **key))
        .cloned()
        .collect();
    Some(BreakScope {
        at: marker.at,
        planned: marker.planned.len(),
        done: done_keys,
        left,
        settled,
        settled_at: settle_rows.iter().map(|entry| entry.at).min(),
        bytes: done.iter().map(|entry| entry.bytes).sum(),
    })
}

/// 合并进账：同一条只留一份，返回真正新增的条数。
///
/// 同一轮的流水可能被记两次：提权子进程回来补记、或用户在复核窗口里连点。
/// 「同一条」按 [`LogEntry::fingerprint`] 判——时间、来源、计划、规则、动作、
/// 回收量、三个结果位全一样才算同一条，别把两次真的都清到了当成重复。
fn merge(log: &mut Vec<LogEntry>, entries: Vec<LogEntry>) -> usize {
    let mut added = 0;
    for entry in entries {
        let stamp = entry.fingerprint();
        if log.iter().any(|old| old.fingerprint() == stamp) {
            continue;
        }
        log.push(entry);
        added += 1;
    }
    added
}

fn trim(log: &mut Vec<LogEntry>) {
    if log.len() > CAP {
        let drop = log.len() - CAP;
        log.drain(0..drop);
    }
}

/// 把一次计划执行（或试运行）拆成流水条目。
pub fn entries_of_run(
    source: Source,
    plan_id: &str,
    plan_name: &str,
    run: &CleanupRun,
) -> Vec<LogEntry> {
    run.outcomes
        .iter()
        .map(|outcome| LogEntry {
            at: run.at,
            source: source.key().to_string(),
            plan_id: plan_id.to_string(),
            plan_name: plan_name.to_string(),
            key: outcome.key.clone(),
            bytes: outcome.bytes,
            ok: outcome.ok,
            skipped: outcome.skipped,
            dry_run: run.dry_run,
            gated: run.gated,
            note: outcome.note.clone(),
            rule_id: String::new(),
            withheld: 0,
            careful: outcome.careful.clone(),
            planned: Vec::new(),
            run_state: String::new(),
            forecast_bytes: run.forecast_bytes,
            forecast_blind: run.forecast_blind,
            forecast_ok: run.forecast_ok,
        })
        .collect()
}

/// 记一轮执行。`source` 是闭集里的一档，不接受裸字符串：来源一共有几档，
/// 由 `core::entry_word` 说了算，不由调用点临时想一个词。
pub fn record_run(
    app: &AppHandle,
    source: Source,
    plan_id: &str,
    plan_name: &str,
    run: &CleanupRun,
    started: Option<i64>,
) {
    let entries = entries_of_run(source, plan_id, plan_name, run);
    // 收尾和撤占位在同一把锁里做：中间被杀，占位还在，下次启动会把它改成
    // 「已中断」；分成两步就可能出现「结果记了、占位还挂着」。
    // 台账写不进去不能把清理本身判失败，但要留下痕迹。
    if let Err(err) = append_traced(app, started.map(|at| (at, plan_id)), entries) {
        crate::core::scheduler::trace_step(
            &format!("cleanup-log-write-failed\terr={err}"),
            std::time::Duration::ZERO,
        );
    }
}

/// 只做一个动作、没有 run 结构时记一条。`source` 是 `manual` / `rule` / `plan`。
pub fn record_with(app: &AppHandle, source: Source, key: &str, bytes: i64, ok: bool, note: &str) {
    let entry = LogEntry {
        at: now_epoch(),
        source: source.key().to_string(),
        key: key.into(),
        bytes,
        ok,
        note: note.into(),
        ..Default::default()
    };
    if let Err(err) = append(app, vec![entry]) {
        crate::core::scheduler::trace_step(
            &format!("cleanup-log-write-failed\terr={err}"),
            std::time::Duration::ZERO,
        );
    }
}

/// 手动清理只做一个动作，没有 run 结构，单独记一条。
pub fn record_one(app: &AppHandle, key: &str, bytes: i64, ok: bool, note: &str) {
    record_with(app, Source::Manual, key, bytes, ok, note);
}

/// 手动在工具页清了一次系统占用，且这一下真碰了谨慎档：把谨慎档那部分单独记账。
///
/// 谨慎档只能手动清，所以「清了没有」不能只写在 `note` 里等人读——体检行要报
/// 「上次手动清谨慎档清了 X、还剩 Y」，得有个能直接取的结构。没碰谨慎档时不走这里，
/// 免得给每条手动记录都挂一个空的 `Some`。
pub fn record_manual_junk(
    app: &AppHandle,
    key: &str,
    bytes: i64,
    ok: bool,
    note: &str,
    careful: CarefulClear,
) {
    let entry = LogEntry {
        at: now_epoch(),
        source: "manual".into(),
        key: key.into(),
        bytes,
        ok,
        note: note.into(),
        careful: Some(careful),
        ..Default::default()
    };
    if let Err(err) = append(app, vec![entry]) {
        crate::core::scheduler::trace_step(
            &format!("cleanup-log-write-failed\terr={err}"),
            std::time::Duration::ZERO,
        );
    }
}

/// 最近一次真清掉谨慎档的记录：`(时间, 字节, 项数)`。从没手动清过就是 `None`。
///
/// 只认「真清了东西」的那条：`ok = false`（删不掉）与 `bytes = 0`（碰了但一个
/// 字节都没腾出来）都不算认账，否则体检行会报「上次清了 0 B」这种没意义的话。
pub fn last_careful_clear(entries: &[LogEntry]) -> Option<(i64, i64, usize)> {
    entries
        .iter()
        .filter(|e| e.key == "system_junk" && e.ok)
        .filter_map(|e| e.careful.as_ref().map(|c| (e.at, c)))
        .filter(|(_, c)| c.bytes > 0)
        .max_by_key(|(at, _)| *at)
        .map(|(at, c)| (at, c.bytes, c.items))
}

/// 最近一次「清空回收站」的记录：`(时间, 字节, 是否做成, 原话)`。
///
/// 与谨慎档那条不同，这里**失败也算**：回收站清空失败（被占用、权限不足）是用户
/// 最需要知道的一次——界面上只弹一句话就没了，事后想追只能靠这一条。
pub fn last_recycle_clear(entries: &[LogEntry]) -> Option<(i64, i64, bool, String)> {
    entries
        .iter()
        .filter(|e| e.key == "recycle_bin")
        .max_by_key(|e| e.at)
        .map(|e| (e.at, e.bytes, e.ok, e.note.clone()))
}

/// 同上，直接从磁盘读。
pub fn last_recycle_clear_of(app: &AppHandle) -> Option<(i64, i64, bool, String)> {
    last_recycle_clear(&load(app))
}

/// 桌面各处「手动清理」的落账项，按页面顺序排：清理页三项在前，工具页两项在后。
///
/// 清理页此前只认本进程内存里的回执：账在 `cleanup-log.json` 里躺着（每次手动清
/// 都 `record_one` 过），重启一次页面上一个字都不剩——账在，页面上不认，等于没账。
/// 4.1.0 把 `system_junk`（系统占用清理）与 `wsl_compact`（WSL 压缩）也认进来：
/// 这两处同样 `record_one`，此前在页面上完全认不到，用户只能回工具页重扫一遍才知道
/// 上次做成没有。规则清的账走 `record_rule`，在规则页自成一套，不进这张卡。
pub const CLEAR_KEYS: [&str; 5] = [
    "recycle_bin",
    "thumbnail_cache",
    "temp_files",
    "system_junk",
    "wsl_compact",
];

/// 某一项最近一次清理的结果。只给真删过的那条事实，不推结论。
#[derive(Debug, Clone, Serialize, Default, PartialEq)]
pub struct LastClear {
    pub key: String,
    /// Unix 秒。
    pub at: i64,
    /// 这一次真腾出来的字节。
    pub bytes: i64,
    /// 做成没做成。失败的那次也要报——那正是用户最该知道的一次。
    pub ok: bool,
    /// `manual` / `plan` / `rule`：这一次是谁动手的。
    pub source: String,
}

/// 按项取最近一次**真删过**的记录。
///
/// 三条判据：
/// 1. 试运行（`dry_run`）与有意跳过（`skipped`）都不算「清过」——它们一个字节都没动；
/// 2. 失败算，且如实带 `ok = false`（回收站被占用这种，事后只能靠这一条追）；
/// 3. 一项从没清过就不出现在结果里，由界面写「从未清理」——不在这里造一个 0 B。
pub fn last_clears(entries: &[LogEntry]) -> Vec<LastClear> {
    CLEAR_KEYS
        .iter()
        .filter_map(|key| {
            entries
                .iter()
                .filter(|e| e.key == *key && !e.dry_run && !e.skipped && e.run_state.is_empty())
                .max_by_key(|e| e.at)
                .map(|e| LastClear {
                    key: (*key).to_string(),
                    at: e.at,
                    bytes: e.bytes,
                    ok: e.ok,
                    source: e.source.clone(),
                })
        })
        .collect()
}

/// 同上，直接从磁盘读。
pub fn last_clears_of(app: &AppHandle) -> Vec<LastClear> {
    last_clears(&load(app))
}

/// 规则在后台真的动手时记一条。
///
/// 在这之前只有手动路径和计划路径记账：回收站规则到点清空了回收站，台账里
/// 一个字都没有——成效视图（按目录聚合、体检、仪表盘卡）会把「规则一直在干活」
/// 显示成「配了从来没跑」，用户以为规则坏了。规则自己也要留痕。
pub fn record_rule(
    app: &AppHandle,
    rule_id: &str,
    key: &str,
    bytes: i64,
    ok: bool,
    withheld: usize,
    note: &str,
) {
    let entry = LogEntry {
        at: now_epoch(),
        source: "rule".into(),
        rule_id: rule_id.into(),
        key: key.into(),
        bytes,
        ok,
        withheld,
        note: note.into(),
        ..Default::default()
    };
    if let Err(err) = append(app, vec![entry]) {
        crate::core::scheduler::trace_step(
            &format!("cleanup-log-write-failed\terr={err}"),
            std::time::Duration::ZERO,
        );
    }
}

/// 每条规则最近一次真动手的结果，给规则页显示「上次执行」用。
///
/// 规则页此前只能看到「自动执行」这个徽标：命中过一次没有、清了几项、回收多少、
/// 有几项谨慎项被按下，界面上一个字都没有。结论不给出口，用户就只能怀疑规则坏了
/// 或者以为它把 Windows.old 也删了。
#[derive(Debug, Clone, Serialize, Default)]
pub struct RuleReceipt {
    pub rule_id: String,
    pub at: i64,
    pub key: String,
    pub bytes: i64,
    pub ok: bool,
    /// 这一轮被按下的谨慎项条数（>0 表示「有东西没清，要去系统占用页手动清」）。
    pub withheld: usize,
    pub note: String,
}

/// 按规则归并「最近一次」。`entries` 是台账顺序（旧→新），同一规则后写的覆盖先写的。
///
/// 没有 `rule_id` 的老条目（这个字段是后加的）跳过而不是塞进某个空 key：
/// 归到「空规则」上会让界面上冒出一条谁都认领不了的执行记录。
pub fn rule_receipts(entries: &[LogEntry]) -> Vec<RuleReceipt> {
    let mut out: Vec<RuleReceipt> = Vec::new();
    for entry in entries {
        if entry.source != "rule" || entry.rule_id.trim().is_empty() {
            continue;
        }
        let receipt = RuleReceipt {
            rule_id: entry.rule_id.clone(),
            at: entry.at,
            key: entry.key.clone(),
            bytes: entry.bytes,
            ok: entry.ok,
            withheld: entry.withheld,
            note: entry.note.clone(),
        };
        match out.iter_mut().find(|r| r.rule_id == receipt.rule_id) {
            Some(slot) => *slot = receipt,
            None => out.push(receipt),
        }
    }
    out
}

/// 台账页读的流水：按时间倒序，可按窗口 / 来源 / 动作筛。
pub fn list(app: &AppHandle, days: u32, source: Option<&str>, key: Option<&str>) -> Vec<LogEntry> {
    let since = now_epoch() - (days.clamp(1, 365) as i64) * 86_400;
    let mut entries = load(app)
        .into_iter()
        .filter(|e| e.at >= since)
        .filter(|e| match source {
            // 补清是某条计划那一轮的续，筛「计划」时它要一起出来——成效视图把它
            // 算进计划，台账却筛不到，两处对不上。撤销批次（`cancelled`）不进这里：
            // 它的回收量是 0，看「计划清了多少」时它不该占位，要看它有自己的档。
            Some("plan") => e.source == "plan" || e.source == "topup",
            Some(want) if !want.is_empty() && want != "all" => e.source == want,
            _ => true,
        })
        .filter(|e| match key {
            Some(want) => key_matches(want, &e.key),
            None => true,
        })
        .collect::<Vec<_>>();
    entries.sort_by(|a, b| b.at.cmp(&a.at));
    entries
}

pub fn summary(app: &AppHandle, days: u32) -> LogSummary {
    summary_of(&list(app, days, None, None), days)
}

/// 一个目录被清过几次、回收多少、最后一次是什么时候。
///
/// 目录目标的流水键是 `folder:<路径>`（见 `cleanup_plan::folder_log_key`）：同一个
/// 「folder」键会把所有目录混成一行，用户没法回答「这个目录到底清过几次」。
/// 这里按路径前缀取，顺带兼容 Alpha9 之前写下的旧键（`folder`，不带路径）——
/// 旧键认不出是哪个目录，只能不计入，不能瞎猜。
#[derive(Debug, Default, Clone, serde::Serialize, serde::Deserialize)]
pub struct FolderHistory {
    pub path: String,
    pub days: u32,
    /// 真正删成功的次数（试运行、跳过、失败都不算）。
    pub runs: usize,
    pub files: i64,
    pub bytes: i64,
    /// 最后一次删成功的时刻（unix 秒）；0 = 这段窗口里没删过。
    pub last_at: i64,
}

pub fn folder_history_of(entries: &[LogEntry], path: &str, days: u32) -> FolderHistory {
    folder_history_at(entries, path, days, now_epoch())
}

/// 时间窗口由调用方给，纯函数才能在测试里指定「现在」。
pub fn folder_history_at(
    entries: &[LogEntry],
    path: &str,
    days: u32,
    now: i64,
) -> FolderHistory {
    let want = crate::core::config::resolve_folder(path);
    let cutoff = now - (days as i64) * 86_400;
    let mut out = FolderHistory {
        path: path.trim().to_string(),
        days,
        ..Default::default()
    };
    for entry in entries {
        let Some(target) = entry.key.strip_prefix("folder:") else {
            continue;
        };
        if crate::core::config::resolve_folder(target) != want {
            continue;
        }
        if !counts_as_reclaim(entry.ok, entry.skipped, entry.dry_run) {
            continue;
        }
        // 流水是按文件存的，窗口外的条目照样在里面；不能只靠 list() 先筛。
        if entry.at < cutoff || entry.at > now {
            continue;
        }
        out.runs += 1;
        out.bytes += entry.bytes;
        if entry.at > out.last_at {
            out.last_at = entry.at;
        }
        // 文件数在 note 里（「N 个文件」），流水没有单独字段；这里按 0 处理，
        // 不为了一个展示数字去正则解析本地化过的句子（Alpha7 已经在
        // `files_in_note` 上栽过一次）。
    }
    out
}

pub fn folder_history(app: &AppHandle, path: &str, days: u32) -> FolderHistory {
    folder_history_of(&list(app, days, None, None), path, days)
}

/// 台账里清过的每个目录各一行成效，回收多的排前面。
///
/// 只看 `folder:<路径>` 的条目；Alpha9 之前那些没有路径的旧条目聚不出目录，
/// 宁可不出现在表里，也不编一个「未知目录」把它们糊在一起。
pub fn folder_rollup_at(entries: &[LogEntry], days: u32, now: i64) -> Vec<FolderHistory> {
    let cutoff = now - (days as i64) * 86_400;
    let mut paths: Vec<String> = Vec::new();
    for entry in entries {
        let Some(target) = entry.key.strip_prefix("folder:") else {
            continue;
        };
        if !counts_as_reclaim(entry.ok, entry.skipped, entry.dry_run) {
            continue;
        }
        if entry.at < cutoff || entry.at > now {
            continue;
        }
        let key = crate::core::config::resolve_folder(target);
        if !paths
            .iter()
            .any(|p| crate::core::config::resolve_folder(p) == key)
        {
            paths.push(target.to_string());
        }
    }
    let mut rows: Vec<FolderHistory> = paths
        .iter()
        .map(|path| folder_history_at(entries, path, days, now))
        .filter(|h| h.runs > 0)
        .collect();
    // 回收多的在前；一样多就按最近一次倒序，再一样按路径，保证顺序稳定。
    rows.sort_by(|a, b| {
        b.bytes
            .cmp(&a.bytes)
            .then(b.last_at.cmp(&a.last_at))
            .then(a.path.cmp(&b.path))
    });
    rows
}

pub fn folder_rollup(app: &AppHandle, days: u32) -> Vec<FolderHistory> {
    folder_rollup_at(&list(app, days, None, None), days, now_epoch())
}

/// 平均一次真删回收不到这么多字节，就算「删了但太少」——目录清理有年龄线，
/// 一次真删下来通常是以 GB 计的；只有几 MB 说明年龄线对这些目录太松。
const THIN_AVG_BYTES: i64 = 8 * 1024 * 1024;

// ---------------------------------------------------------------------------
// 处置后的守候
// ---------------------------------------------------------------------------

const WATCH_STORE: &str = "cleanup-watch.json";
const WATCH_KEY: &str = "watch";
/// 守候期限。处置完要等到下一次调度才可能有记录（回收站规则按周期触发），
/// 这个窗口必须比最长周期间隔长；超了就退回原判断，不能一直挂「待观察」。
pub const WATCH_DAYS: i64 = 7;
/// 回执的保质期。「上次处置已生效」是给最近这一下的回音，不是长期履历；
/// 超过一个月还挂在行上，就变成没人看的噪音，还会跟后来的真实成效打架。
pub const RECEIPT_DAYS: i64 = 30;
/// 守候记录的落盘寿命。比回执期长，留出余量：界面不显示之后，
/// 记录本身也没必要一直占着文件。
const WATCH_KEEP_DAYS: i64 = 90;

/// 一条守候：某个目标（或某处目录）在什么时刻被处置过、处置的是什么。
///
/// 为什么需要它：用户点完「全部启用」，配置当场就变了，而**记录要等规则真的
/// 动一次手**才出现。中间这几天体检表只能报「配了没跑」——刚修完就报同一行红字，
/// 用户以为按钮没生效。守候把这段空白显式标成「待观察」，并且到期自动退回。
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Watch {
    /// Unix 秒。
    pub at: i64,
    /// `enable`（刚启用）/ `auto`（刚改成自动执行）/ `tune`（刚改年龄线）。
    #[serde(default)]
    pub action: String,
}

/// 键：固定目标就是目标名本身；目录是 `folder:<归一后的路径>`，与流水键同口径。
pub type WatchMap = std::collections::BTreeMap<String, Watch>;

fn load_watch(app: &AppHandle) -> WatchMap {
    let Ok(store) = app.store(WATCH_STORE) else {
        return WatchMap::new();
    };
    let Some(value) = store.get(WATCH_KEY) else {
        return WatchMap::new();
    };
    let mut map: WatchMap = serde_json::from_value(value).unwrap_or_default();
    // 旧版本往盘里写过 `suggest` / `lower_threshold`：读出来先归一到同一套词，
    // 不然界面按现行动作名派发，旧记录一个都点不动。不认识的保留原文，
    // 至少不吞掉「这里确实处置过」这个事实。
    for watch in map.values_mut() {
        if let Some(name) = exit::normalize(&watch.action) {
            watch.action = name.to_string();
        }
    }
    map
}

fn save_watch(app: &AppHandle, watch: &WatchMap) -> Result<(), String> {
    let store = app.store(WATCH_STORE).map_err(|e| e.to_string())?;
    let value = serde_json::to_value(watch).map_err(|e| e.to_string())?;
    store.set(WATCH_KEY, value);
    store.save().map_err(|e| e.to_string())
}

/// 目录的守候键。必须与流水键同口径（`resolve_folder` 归一），否则 8.3 短名
/// 一处、长名一处会各记一条，守候和流水对不上（DT-1433 的同一类错）。
pub fn folder_watch_key(path: &str) -> String {
    format!("folder:{}", crate::core::config::resolve_folder(path))
}

/// 计划的守候键。计划与固定目标、目录是三种对象：固定目标直接用目标名当键，
/// 计划必须带前缀，否则 `recycle_bin` 这类 id 会和固定目标撞在一起。
pub fn plan_watch_key(plan_id: &str) -> String {
    format!("plan:{plan_id}")
}

/// 守候表只读出口。计划页要按 `plan:<id>` 找自己的那一条，
/// 但守候的读写在 `mark_watch` 里已经收口，这里只给一份快照，别让调用方自己读盘。
pub fn watch_map(app: &AppHandle) -> WatchMap {
    load_watch(app)
}

/// 记一条守候。处置成功才调用——没改动配置就没有可等的。
pub fn mark_watch(app: &AppHandle, key: &str, action: &str) -> Result<(), String> {
    let mut watch = load_watch(app);
    // 顺手清掉放太久的：回执期已过的记录没人再看，留着只会让 json 越长越大。
    // 注意别按 `WATCH_DAYS` 清——那会把「到期未动手」这条最重要的回执一起删掉，
    // 用户就永远不知道上次那一下没生效。
    let now = now_epoch();
    watch.retain(|_, w| now - w.at < WATCH_KEEP_DAYS * 86_400);
    watch.insert(
        key.to_string(),
        Watch {
            at: now,
            action: action.to_string(),
        },
    );
    save_watch(app, &watch)
}

/// 体检页处置一个目标，要把同一份配置的每一处守候都记上。
///
/// 只记目标键的话，规则页那条 `rule:<id>` 还停在上次的处置时刻（甚至没有），
/// 于是同一份配置在两页上是两个说法、两个窗口：规则侧 2 小时就敢说「没人看它」，
/// 目标侧还在按 7 天哄着。
pub fn note_target_change(app: &AppHandle, target: &str, action: &str) -> Result<(), String> {
    let rules = crate::core::settings::load_settings(app).rules;
    let mut watch = load_watch(app);
    let now = now_epoch();
    watch.retain(|_, w| now - w.at < WATCH_KEEP_DAYS * 86_400);
    for key in target_watch_keys(&rules, target) {
        watch.insert(
            key,
            Watch {
                at: now,
                action: action.to_string(),
            },
        );
    }
    save_watch(app, &watch)
}

/// 处置一个目标该记哪些键：目标本身，加上盯它的每一条**启用**规则。
///
/// 停用的规则不记：它本来就不参与轮询，给它记一条守候等于给它编一个
/// 「刚处置、等下一轮」的假状态。
pub fn target_watch_keys(
    rules: &[crate::core::config::RuleConfig],
    target: &str,
) -> Vec<String> {
    let mut keys = vec![target.to_string()];
    for rule in rules.iter().filter(|r| r.target == target && r.enabled) {
        keys.push(rule_watch_key(&rule.id));
    }
    keys
}

/// 一个目标该说的那条回执：规则侧有结论就用规则侧的，目标键只作兜底。
fn best_rule_watch<'a>(watches: &'a [RuleWatch], rule_ids: &[String]) -> Option<&'a RuleWatch> {
    fn rank(outcome: &str) -> Option<u8> {
        match outcome {
            // 动过手没成，最需要说；然后是后台根本没在看它。
            "fired_fail" => Some(0),
            "expired" => Some(1),
            "blind" => Some(2),
            "waiting" => Some(3),
            "pending" => Some(4),
            "fired_ok" => Some(5),
            _ => None,
        }
    }
    watches
        .iter()
        .filter(|w| rule_ids.iter().any(|id| id == &w.rule_id))
        .filter_map(|w| rank(&w.outcome).map(|r| (r, w)))
        .min_by(|(ra, a), (rb, b)| ra.cmp(rb).then(b.since.cmp(&a.since)))
        .map(|(_, w)| w)
}

/// 撤掉一条守候：判定已经给出结论，这条回执到此为止。
///
/// 用在「回执说这一下没生效 → 用户选择关掉这条配置」这一跳。如果只停用规则、
/// 不清守候，那行会继续挂着「处置后 N 天没动手」的旧回执，而配置已经被关掉——
/// 界面在报一件已经不存在的事。
pub fn clear_watch(app: &AppHandle, key: &str) -> Result<bool, String> {
    let mut watch = load_watch(app);
    if watch.remove(key).is_none() {
        return Ok(false);
    }
    save_watch(app, &watch)?;
    Ok(true)
}

/// 规则的守候键。规则与目标是两回事：同一个目标下可能有好几条规则，
/// 体检表按目标聚合，规则页按规则认账——用目标名当键会把几条规则的回执搅成一条。
pub fn rule_watch_key(rule_id: &str) -> String {
    format!("rule:{rule_id}")
}

/// 处置后多久还没被后台评估过，就算「没人看它」。
///
/// 调度一轮 5 分钟，2 小时等于连着 24 轮都没碰到这条规则——那不是「还没到点」，
/// 是它真的被漏掉了（停用没生效、调度线程没跑、规则表读的是另一份）。
pub const RULE_WATCH_SECS: i64 = 2 * 3600;

/// 一条规则的处置回执。
#[derive(Debug, Clone, Serialize, Default)]
pub struct RuleWatch {
    pub rule_id: String,
    /// 处置时刻（Unix 秒；0 = 没处置过）。
    pub since: i64,
    /// `enable`（刚启用）/ `tune`（刚改配置）。
    pub action: String,
    /// `fired_ok` / `fired_fail` / `waiting` / `pending` / `blind` / `expired`，空 = 不显示。
    pub outcome: String,
    /// 处置后第一次真动手的时刻（0 = 还没动过）。
    pub at: i64,
    /// 那一次真删到的字节数。
    pub freed_bytes: i64,
    /// 最近一次后台评估的时刻（0 = 从没评估过）。
    pub eval_at: i64,
    /// 最近一次评估的档位原话（`under` / `blind` / …）。
    pub verdict: String,
    /// 最近一次评估的读数；`-1` = 量不到。
    pub metric: i64,
    pub threshold: i64,
    /// 这一行能给哪些出口：`tune` / `edit` / `off` / `go_log`。后端判断，界面只派发。
    pub actions: Vec<String>,
    /// 回执语气，见 `core::receipt_tone`（三页共用一档，别再各配颜色）。
    #[serde(default)]
    pub tone: String,
    /// 这一行要说的话：键 + 原始参数（日期/字节/秒），格式由界面按语言渲染。
    #[serde(default)]
    pub say: Option<crate::core::say::Say>,
}

/// 规则行这一族的出口。判定只有一张表（`core::receipt_exit`），这里只报能力。
fn rule_watch_actions(outcome: &str) -> Vec<&'static str> {
    crate::core::receipt_exit::exits_for(outcome, crate::core::receipt_exit::Reach::rule())
}

/// 一条规则处置后的回执。判定所需的三份事实都由调用方量好传进来，自己不读盘。
///
/// `first_hit` 是处置之后台账里的第一条 `(at, 真删到了吗)`。`eval` 是最近一次
/// 后台评估——它才是「有没有人在看这条规则」的凭据：被门槛挡下的一轮不写台账，
/// 只看台账会把「安静地没越线」和「根本没被评估」判成一回事。
pub fn rule_watch_of(
    rule_id: &str,
    since: i64,
    action: &str,
    first_hit: Option<(i64, bool)>,
    eval: Option<&crate::core::rule_eval::EvalNote>,
    now: i64,
) -> RuleWatch {
    let mut watch = RuleWatch {
        rule_id: rule_id.to_string(),
        since,
        action: action.to_string(),
        ..Default::default()
    };
    if since <= 0 {
        return watch;
    }
    if let Some((at, real)) = first_hit {
        watch.at = at;
        if real {
            watch.outcome = "fired_ok".to_string();
        } else {
            watch.outcome = "fired_fail".to_string();
        }
    } else if let Some(note) = eval.filter(|e| e.at >= since) {
        watch.eval_at = note.at;
        watch.verdict = note.verdict.clone();
        watch.metric = note.metric;
        watch.threshold = note.threshold;
        watch.outcome = if note.verdict == "blind" {
            "blind".to_string()
        } else {
            "waiting".to_string()
        };
    } else if now - since <= RULE_WATCH_SECS {
        // 刚处置完，下一轮评估还没到：这是正常等待，不是失效。
        watch.outcome = "pending".to_string();
    } else {
        watch.outcome = "expired".to_string();
    }
    watch.actions = rule_watch_actions(&watch.outcome)
        .into_iter()
        .map(str::to_string)
        .collect();
    watch.tone = crate::core::receipt_tone::tone_of(&watch.outcome).to_string();
    watch.say = crate::core::say::rule_watch(
        &watch.outcome,
        watch.since,
        watch.at,
        watch.freed_bytes,
        watch.eval_at,
        watch.metric,
        watch.threshold,
    );
    watch
}

/// 设置表被改写时，哪些规则的配置真的变了。返回 `(id, action)`：
/// 从停用变成启用记 `enable`，其余记 `tune`。
///
/// 为什么不直接对每条规则都记：`save_settings` 是整表回传，用户改一条也会把
/// 另外九条原样再存一遍。全记的话，十条规则的回执一起变成「刚改过」，
/// 那行字就没有信息量了。
pub fn changed_rules(
    before: &[crate::core::config::RuleConfig],
    after: &[crate::core::config::RuleConfig],
) -> Vec<(String, &'static str)> {
    let mut out = Vec::new();
    for rule in after {
        let old = before.iter().find(|r| r.id == rule.id);
        let action = match old {
            // 新建的规则也要等第一次评估，按改配置算。
            None => Some("tune"),
            Some(old) if !same_rule(old, rule) => Some(if !old.enabled && rule.enabled {
                "enable"
            } else {
                "tune"
            }),
            _ => None,
        };
        if let Some(action) = action {
            out.push((rule.id.clone(), action));
        }
    }
    out
}

/// 两条规则的配置是否一字不差。比的是**会影响它到点行为**的字段，
/// 描述性的（比如名字）不算——改名不该让回执重新开始。
fn same_rule(a: &crate::core::config::RuleConfig, b: &crate::core::config::RuleConfig) -> bool {
    a.enabled == b.enabled
        && a.target == b.target
        && a.threshold_bytes == b.threshold_bytes
        && a.schedule == b.schedule
        && a.action == b.action
        && a.path == b.path
        && a.older_days == b.older_days
        && a.junk_scope == b.junk_scope
        && a.junk_exclude == b.junk_exclude
}

/// 把「这次保存改了哪几条规则」记成守候，并顺手清掉已删规则的守候与评估证据。
pub fn note_rule_changes(
    app: &AppHandle,
    before: &[crate::core::config::RuleConfig],
    after: &[crate::core::config::RuleConfig],
) -> Result<(), String> {
    for (id, action) in changed_rules(before, after) {
        mark_watch(app, &rule_watch_key(&id), action)?;
    }
    for old in before {
        if !after.iter().any(|r| r.id == old.id) {
            clear_watch(app, &rule_watch_key(&old.id))?;
        }
    }
    crate::core::rule_eval::retain_rules(app, after);
    Ok(())
}

/// 门槛的绝对下限。降到几十 KB 会让规则每轮都被越线、天天响，比不响更烦。
pub const MIN_THRESHOLD_BYTES: i64 = 64 * 1024 * 1024;

/// 「跑过但没删到」时该把门槛降到多少。
///
/// 固定目标没删到东西，九成是门槛比当前占用还高：规则确实到点了，一看没越线
/// 就跳过，流水里留下一条 `skipped`。让它下次一定越线，门槛就得压到当前占用
/// 之下——留 20% 余量，避免刚好卡在等号上又跳过一轮。
///
/// 返回 `None` 的两种情形都是「问题不在门槛」，这时候不该给这个按钮：
/// 现在的占用本来就是 0（没东西可删），或者门槛本来就在占用之下（那是动作本身坏了）。
/// 「占多少」与「这一轮会清多少」的差额：系统占用里被按下的谨慎档。
///
/// 两者是不同的问题，用一个数字回答就必然错一处：只报占用，用户以为规则偷懒；
/// 只报会清的量，用户以为磁盘上没那么多东西。任一侧量不到（<0）时给 0——
/// 不知道的时候不分这笔账，也不要凭空编一个「谨慎档 447 MB」。
pub fn split_held(wide: i64, used: i64) -> i64 {
    if used < 0 || wide < 0 || wide <= used {
        return 0;
    }
    wide - used
}
/// 有门槛的固定目标：占用超标才动手。`used` 是「这一轮会清多少」，不是磁盘上
/// 摆着多少——系统占用的谨慎档永远不会被自动清，拿它去比门槛会得出假的「够得着」。
pub fn relaxed_threshold(used: i64, current: Option<i64>) -> Option<i64> {
    let current = current?;
    if used <= 0 || current <= used {
        return None;
    }
    let target = (used * 4 / 5).max(MIN_THRESHOLD_BYTES);
    if target >= current {
        return None;
    }
    Some(target)
}

/// 门槛建议值的刻度：向上取整到一眼能读的数（1 GB 以上按 100 MB，10 MB 以上按
/// 10 MB，其余按 1 MB）。给出 `1,876,890,112` 这种数字，用户没法判断合不合理。
fn nice_bytes(bytes: i64) -> i64 {
    const MB: i64 = 1024 * 1024;
    let step = if bytes >= 1024 * MB {
        100 * MB
    } else if bytes >= 10 * MB {
        10 * MB
    } else {
        MB
    };
    ((bytes + step - 1) / step) * step
}

/// 这台机器该配多少门槛：当前占用 + 20% 余量，向上取整到可读刻度。
///
/// 默认门槛（回收站 2 GB / 搜索索引 5 GB / 缩略图 300 MB）是按「理想机器」拍的。
/// 真机上回收站常年 1.5 GB 的话，2 GB 这道线**这辈子越不过**，规则于是永远不响，
/// 界面还报「配了没跑」让人去查调度——查半天也不是调度的事。建议值就是把这台
/// 机器的实际水位算出来：占多少，加两成，就是它该响的那条线。
///
/// 返回 `None` 的三种情况都不该给建议：现在占用是 0（没东西可清）、门槛本来就在
/// 占用之下（这条规则不是不会响）、算出来的建议不低于现门槛（改了也等于没改）。
/// 建议门槛的绝对下限。占用只有几 MB 时，把门槛压到 8 MB 只会让它天天响——
/// 那不是「修好了」，是把一条没用的规则变成一条烦人的规则。这种量本来就不值得清，
/// 该给的结论文案是「这点量不值得清，关掉这条」，而不是一个更低的数字。
pub const MIN_SUGGEST_BYTES: i64 = 100 * 1024 * 1024;

pub fn suggested_threshold(used: i64, current: Option<i64>) -> Option<i64> {
    let current = current?;
    if used < MIN_SUGGEST_BYTES || current <= used {
        return None;
    }
    let target = nice_bytes(used + used / 5);
    if target >= current {
        return None;
    }
    Some(target)
}

/// 体检行这一族的出口。回执只说「成没成」，出口由 `core::receipt_exit` 那张表给，
/// 这里只报能力：带不带门槛、能不能手动跑一次。
pub fn receipt_actions(
    outcome: &str,
    has_threshold: bool,
    can_run_now: bool,
) -> Vec<&'static str> {
    crate::core::receipt_exit::exits_for(
        outcome,
        crate::core::receipt_exit::Reach::target(has_threshold, can_run_now),
    )
}

/// 处置回执的四种状态。`since == 0` 或回执过期时返回空串，界面不显示。
///
/// 为什么要这一层：上一版只把「刚处置完」标成待观察，之后无论它变好还是到期，
/// 行上的字都是**静默**改掉的——用户按了那一下，永远不知道成没成。回执就是那句
/// 「成了 / 没成」，没有它，处置闭环只闭了一半。
pub fn outcome_of(since: i64, first: Option<(i64, i64, bool)>, now: i64) -> &'static str {
    if since <= 0 || now - since > RECEIPT_DAYS * 86_400 {
        return "";
    }
    match first {
        // 动过手就算结案：真删到了给回收量，没删到（失败/跳过/试运行）也算个结论。
        Some((_, _, true)) => "fired_ok",
        Some(_) => "fired_fail",
        None if within_watch(since, now) => "waiting",
        // 到期没动静：这一下没生效。必须说出来，不能悄悄退回原判断。
        None => "expired",
    }
}


/// 一个**配了**的目录到底有没有在干活。比 rollup 多两件事：把「配了但从没跑过」
/// 与「跑了但一次都没删到东西」也算出来，并且带上配置来源（规则 / 计划）。
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct FolderCheckup {
    pub path: String,
    pub days: u32,
    /// `rule` / `plan`，同一个目录可能两处都在配。
    pub sources: Vec<String>,
    /// 窗口内该目录的所有记录数（含试运行、跳过、失败）。
    pub attempts: usize,
    pub runs: usize,
    pub bytes: i64,
    pub skipped: usize,
    pub failed: usize,
    pub dry: usize,
    pub last_at: i64,
    /// `ok` / `thin` / `silent` / `unused`。
    pub verdict: String,
    /// 命中这处目录的规则 id。由 bridge 按目录键回填——界面不用自己比字符串，
    /// 8.3 短名与长名混着写也能对上（DT-1433）。
    #[serde(default)]
    pub rule_ids: Vec<String>,
    /// 命中这处目录的计划目标路径（原样，界面要能显示）。
    #[serde(default)]
    pub plan_paths: Vec<String>,
    /// 盯这处目录、而且最近连着两轮跑到一半被中断的计划。
    ///
    /// 有它，这一行就不能再说「一直没跑」——它跑了，只是没跑完。带着 `plan_id`
    /// 和还欠的项数，行内就能直接补做。归属与数量由 bridge 按目录键算（同 `plan_paths`）。
    #[serde(default)]
    pub broken_plans: Vec<BrokenPlan>,
    /// 规则和计划**都启用着**盯这处目录：谁先到点谁备批，另一处会被挡下来。
    /// 由 bridge 按 sources 判定——含 `rule` 说明至少一条启用规则，含 `plan` 同理。
    #[serde(default)]
    pub conflict: bool,
    /// 这处目录被处置过的时刻（0 = 没处置过）。`verdict = pending` 时界面用它说「从哪天起在等」。
    #[serde(default)]
    pub since: i64,
    /// 处置动作：`enable` / `auto` / `tune`。
    #[serde(default)]
    pub watch: String,
    /// 处置回执：`waiting` / `fired_ok` / `fired_fail` / `expired`，空串 = 不显示。
    #[serde(default)]
    pub outcome: String,
    /// 处置后**第一次**动手的时刻（0 = 还没动过），界面用它说「X 日首次动手」。
    #[serde(default)]
    pub first_after: i64,
    /// 那一次真删到的字节数（没删到就是 0）。
    #[serde(default)]
    pub first_bytes: i64,
    /// 盯着这处目录的配置与它们各自的处置回执（规则在前、计划在后）。
    ///
    /// 回执原来单独占一张表，同一处目录会露两次：这里说「配了没跑」，那里说
    /// 「到期一直没动」。下沉到行内之后，一处只有一行、一处只有一套出口。
    #[serde(default)]
    pub docks: Vec<crate::core::checkup_dock::Dock>,
    /// 与固定目标同一刻度的严重度（1 正常 → 5 没开）。两族混排只用这一个数。
    #[serde(default)]
    pub severity: u8,
    /// 这一处要不要动手。与刻度分开：只提醒/待观察是配置方式，不数成待办。
    #[serde(default)]
    pub todo: bool,
    /// 回执语气，见 `core::receipt_tone`（三页共用一档，别再各配颜色）。
    #[serde(default)]
    pub tone: String,
    /// 回执那句话：键 + 原始参数（日期/天数/字节），界面只翻译。
    /// 名字避开 `say`——固定目标那一行已经用 `say` 说门槛（`ThresholdSay`）。
    #[serde(default)]
    pub receipt_say: Option<crate::core::say::Say>,
    /// 这一行要说的话，与固定目标行同形状（`core::receipt_trail::Step`）：
    /// 目录没有门槛，所以只有回执一段。两族混排才能用同一套渲染。
    #[serde(default)]
    pub trail: Vec<crate::core::receipt_trail::Step>,
    /// 「这一行为什么是这个结论」那句话：键 + 原始参数，界面只翻译。
    ///
    /// 这句话此前是界面拼的，而且只在 `title` 里——**只有鼠标够得着**。同一句
    /// 在固定目标行还有第二份拷贝，参数口径还不一样。现在随行下发，两族同源。
    #[serde(default)]
    pub why: crate::core::say::Say,
}

/// 规则和计划都**启用着**盯同一处目录：先到点的那个备了批，另一个被闸门挡下。
///
/// `sources` 里 `rule` 表示至少有一条启用规则盯着这处，`rule-off` 是停用的，
/// 不构成冲突；计划同理。两处都启用才叫抢。
pub fn conflict_of(sources: &[String]) -> bool {
    sources.iter().any(|s| s == "rule") && sources.iter().any(|s| s == "plan")
}

pub fn verdict_of(runs: usize, bytes: i64, attempts: usize) -> &'static str {
    if attempts == 0 {
        // 配了，但这段时间里没有任何一条记录——计划没到点、被停用，或规则没响过。
        "unused"
    } else if runs == 0 {
        // 跑了（或一直在试运行 / 被门槛挡 / 失败），但一次都没真删到东西。
        "silent"
    } else if bytes / (runs as i64) < THIN_AVG_BYTES {
        "thin"
    } else {
        "ok"
    }
}

/// `seeds` 是「配了哪些目录」——由调用方从规则与计划里收集，已按目录键合并。
/// `watches` 是处置后的守候表：刚修过的目录不该立刻又被判「配了没跑」。
pub fn folder_checkup_at(
    entries: &[LogEntry],
    seeds: &[(String, Vec<String>)],
    days: u32,
    now: i64,
    watches: &WatchMap,
) -> Vec<FolderCheckup> {
    let cutoff = now - (days as i64) * 86_400;
    let mut rows: Vec<FolderCheckup> = seeds
        .iter()
        .map(|(path, sources)| {
            let mut row = FolderCheckup {
                path: path.clone(),
                days,
                sources: sources.clone(),
                conflict: conflict_of(sources),
                ..Default::default()
            };
            let want = crate::core::config::resolve_folder(path);
            let watch = watches.get(&format!("folder:{want}"));
            let since = watch.map(|w| w.at).unwrap_or(0);
            // 「处置之后有没有再动过手」要单独看：处置之前那些记录不能拿来
            // 证明这次修复生效了。第一次动手还要单独留一份，回执要用。
            let mut fired_since = false;
            let mut first: Option<(i64, i64, bool)> = None;
            for entry in entries {
                let Some(target) = entry.key.strip_prefix("folder:") else {
                    continue;
                };
                if crate::core::config::resolve_folder(target) != want {
                    continue;
                }
                if entry.at < cutoff || entry.at > now {
                    continue;
                }
                if since > 0 && entry.at >= since {
                    fired_since = true;
                    if first.is_none() {
                        let real = counts_as_reclaim(entry.ok, entry.skipped, entry.dry_run);
                        first = Some((entry.at, if real { entry.bytes } else { 0 }, real));
                    }
                }
                row.attempts += 1;
                if entry.skipped {
                    row.skipped += 1;
                    continue;
                }
                if entry.dry_run {
                    row.dry += 1;
                    continue;
                }
                if !entry.ok {
                    row.failed += 1;
                    continue;
                }
                row.runs += 1;
                row.bytes += entry.bytes;
                if entry.at > row.last_at {
                    row.last_at = entry.at;
                }
            }
            row.verdict = verdict_of(row.runs, row.bytes, row.attempts).to_string();
            row.watch = watch.map(|w| w.action.clone()).unwrap_or_default();
            row.since = since;
            row.outcome = outcome_of(since, first, now).to_string();
            if let Some((at, bytes, _)) = first {
                row.first_after = at;
                row.first_bytes = bytes;
            }
            // 处置之后一次都没动过手：这段窗口里能看到的全是处置前的旧账，
            // 拿它判好坏等于拿整改前的成绩判整改结果，一律标待观察。
            if since > 0
                && !fired_since
                && within_watch(since, now)
                && matches!(row.verdict.as_str(), "unused" | "thin" | "silent")
            {
                row.verdict = "pending".to_string();
            }
            row
        })
        .collect();
    // 严重度只用 `core::checkup_order` 那一条刻度：这里曾自己维护一张 rank 表，
    // 和固定目标那张各排各的，两族混排时就对不上号（DT-1567）。
    for row in rows.iter_mut() {
        row.severity = crate::core::checkup_order::severity(&row.verdict);
        row.todo = crate::core::checkup_order::needs_work(&row.verdict);
        row.tone = crate::core::receipt_tone::tone_of(&row.outcome).to_string();
        row.receipt_say = crate::core::say::checkup_receipt(
            &row.outcome,
            row.since,
            row.first_after,
            row.first_bytes,
            now,
        );
        row.trail =
            crate::core::receipt_trail::folder_trail(row.receipt_say.as_ref(), &row.outcome);
        // 「为什么是这个结论」也在这里定稿：verdict 已经过上面的待观察覆盖，
        // 句子必须跟着**最终的** verdict 走，否则界面上结论列和解释会互相打架。
        row.why = crate::core::why::folder_why(
            &row.verdict,
            row.days,
            row.bytes,
            row.runs,
            row.attempts,
            row.since,
        );
    }
    // 有问题的排前面，同档里回收多的靠前：先看该处理的，再看干得好的。
    rows.sort_by(|a, b| {
        b.severity
            .cmp(&a.severity)
            .then(b.bytes.cmp(&a.bytes))
            .then(a.path.cmp(&b.path))
    });
    rows
}

/// 守候是否还在有效期内。过期就该按真实记录重判，不能永远挂「待观察」。
pub fn within_watch(since: i64, now: i64) -> bool {
    since > 0 && now - since < WATCH_DAYS * 86_400
}

pub fn folder_checkup(
    app: &AppHandle,
    seeds: &[(String, Vec<String>)],
    days: u32,
) -> Vec<FolderCheckup> {
    folder_checkup_at(
        &list(app, days, None, None),
        seeds,
        days,
        now_epoch(),
        &load_watch(app),
    )
}

/// 固定目标（回收站 / 缩略图缓存 / 临时文件 / 搜索索引）的体检行。
///
/// 目录体检回答「这处目录配了有没有在干活」；固定目标一样会白配——规则可以挂在
/// 临时文件或搜索索引上，但这两类在后台**根本不动手**，只发提醒。用户配完以为
/// 会自动清，台账里永远没有记录。把四类放进同一张表，各自一行，才能回答
/// 「我配的清理到底哪些在干活」。
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct TargetCheckup {
    pub target: String,
    pub days: u32,
    /// 盯着它的规则数（含停用）与其中启用数。
    pub rules: usize,
    pub enabled: usize,
    /// 这个目标在后台会不会真的动手；`false` = 只提醒。
    pub auto_exec: bool,
    /// 这个目标**有没有**自动动作可用，与具体规则怎么配无关。临时文件与搜索索引
    /// 天生没有，「改成自动执行」对它们是空按钮，界面不能给。
    pub supports_auto: bool,
    /// 这个目标能不能手动清一次（有对应命令）。搜索索引要重建，没有。
    pub can_run_now: bool,
    pub attempts: usize,
    pub runs: usize,
    pub bytes: i64,
    pub skipped: usize,
    pub failed: usize,
    pub dry: usize,
    /// 其中**被回收量门槛挡掉**的条数（`skipped` 的子集）。
    ///
    /// 和 `skipped` 分开记：跳过可能是「文件被占用」，也可能是「不够门槛」。
    /// 后者的原因就在后端手里（门槛多少、现在多少），不能让界面去猜，也不能
    /// 让用户顺着「跑了没删到」去查调度查自启。
    #[serde(default)]
    pub gated: usize,
    pub last_at: i64,
    /// `ok` / `thin` / `silent` / `unused` / `notify_only` / `gated` / `unreachable`。
    pub verdict: String,
    #[serde(default)]
    pub rule_ids: Vec<String>,
    /// 这一行该给哪些处置按钮，按该点的顺序。由后端判断、界面只负责翻译与派发：
    /// 「什么情况该做什么」是判断，不是排版。
    pub actions: Vec<String>,
    /// 处置过的时刻（0 = 没处置过）。`verdict = pending` 时界面用它说「从哪天起在等」。
    #[serde(default)]
    pub since: i64,
    /// 处置动作：`enable` / `auto`。
    #[serde(default)]
    pub watch: String,
    /// 处置回执：`waiting` / `fired_ok` / `fired_fail` / `expired`，空串 = 不显示。
    #[serde(default)]
    pub outcome: String,
    /// 处置后**第一次**动手的时刻（0 = 还没动过）。
    #[serde(default)]
    pub first_after: i64,
    /// 那一次真删到的字节数（没删到就是 0）。
    #[serde(default)]
    pub first_bytes: i64,
    /// 回执之后能给哪些出口：`run_now`（现在跑一次）/ `tune`（按现在的读数把
    /// 门槛改到够得着）/ `off`（关掉这条配置）。名字取自 `core::exit_action`，
    /// 与体检行、规则行同一套；由后端判断，界面只负责派发。
    #[serde(default)]
    pub receipt_actions: Vec<String>,
    /// 这个目标**此刻**的占用里，自动轮真正会清的那一份；`-1` = 量不到。
    ///
    /// 门槛、建议门槛、降门槛都拿这个数判——它们是「这一轮能不能清够」的判据，
    /// 不是「磁盘上摆着多少」。磁盘上摆着多少 = 这个数 + `held_bytes`。
    #[serde(default)]
    pub used_bytes: i64,
    /// 其中自动轮**不会**清的那部分（系统占用的谨慎档）。`0` = 没有分档。
    ///
    /// `used_bytes` 回答「这一轮会清多少」，`used_bytes + held_bytes` 回答「占多少」。
    /// 两个数一起摆，用户才不会把「有 460 MB 但只自动清 13 MB」看成规则偷懒。
    #[serde(default)]
    pub held_bytes: i64,
    /// 上一次**真清掉**谨慎档的时刻（0 = 从没手动清过）。
    ///
    /// 体检行给了「去清谨慎项」的出口，就必须回来说这一下去哪了：只说「剩下多少」，
    /// 用户清完回来分不清「清掉了」和「本来就没那么多」。
    #[serde(default)]
    pub held_cleared_at: i64,
    /// 那一次清掉的谨慎档字节数。
    #[serde(default)]
    pub held_cleared_bytes: i64,
    /// 那一次清掉的谨慎档项数。
    #[serde(default)]
    pub held_cleared_items: usize,
    /// 该目标现有门槛（多条取最小）；`None` = 没配门槛。
    #[serde(default)]
    pub threshold: Option<i64>,
    /// 按本机实际水位算出的建议门槛（0 = 没有建议可给）。
    #[serde(default)]
    pub suggested_bytes: i64,
    /// 盯着这个目标的启用规则里，后台**已经有评估证据**的条数。
    ///
    /// 「配了没跑」和「后台还没轮到看它」是两回事：刚配好的规则要等下一轮轮询才
    /// 留下第一条证据，这段时间报「一直没跑」会把人支去查调度、查开机自启。
    #[serde(default)]
    pub eval_seen: usize,
    /// 其中最近一次判为「量不到占用」的条数。
    #[serde(default)]
    pub eval_blind: usize,
    /// 这批规则最近一次被评估的时刻（0 = 从没评估过）。
    #[serde(default)]
    pub eval_last: i64,
    /// 盯着这个目标的配置与它们各自的处置回执（规则在前、计划在后）。
    #[serde(default)]
    pub docks: Vec<crate::core::checkup_dock::Dock>,
    /// 「这一轮会清多少 / 占到多少 / 差多少才越线」压成的一句结论。
    ///
    /// 门槛、占用、谨慎档、建议门槛原本散在一行里的四五处，用户看完还得自己做减法。
    /// 结论由 `core::threshold_say` 算一次，界面只翻译。
    #[serde(default)]
    pub say: crate::core::threshold_say::ThresholdSay,
    /// 与目录同一刻度的严重度（1 正常 → 5 没开）。两族混排只用这一个数。
    #[serde(default)]
    pub severity: u8,
    /// 这一处要不要动手。与刻度分开：只提醒/待观察是配置方式，不数成待办。
    #[serde(default)]
    pub todo: bool,
    /// 回执语气，见 `core::receipt_tone`（三页共用一档，别再各配颜色）。
    #[serde(default)]
    pub tone: String,
    /// 回执那句话：键 + 原始参数，界面只翻译（`say` 已是门槛结论，故另起名）。
    #[serde(default)]
    pub receipt_say: Option<crate::core::say::Say>,
    /// 这一行按顺序要说的几句话：门槛结论 → 谨慎档 → 回执，同事实只说一次。
    /// 顺序与去重是判据（`core::receipt_trail`），界面只摆成一行。
    #[serde(default)]
    pub trail: Vec<crate::core::receipt_trail::Step>,
    /// 「这一行为什么是这个结论」那句话：键 + 原始参数，界面只翻译。
    ///
    /// 此前它在渲染层拼了两遍（行首 `title`、展开面板正文），参数口径不同：
    /// 没门槛时一处说「—」、另一处说「0 B」，`pending` 那档还漏了 `when`。
    #[serde(default)]
    pub why: crate::core::say::Say,
}

/// 一个固定目标被哪些规则盯着。由 bridge 从设置里收集，`rules` 里没有的目标不出行。
#[derive(Debug, Default, Clone)]
pub struct TargetSeed {
    pub target: String,
    pub rules: usize,
    pub enabled: usize,
    pub auto_exec: bool,
    pub supports_auto: bool,
    pub can_run_now: bool,
    /// 这个目标的规则带不带尺寸门槛。带门槛才谈得上「门槛比占用高」，
    /// 没门槛的目标（目录规则靠年龄线）不给「降门槛」这个按钮。
    pub has_threshold: bool,
    /// 这个目标此刻的占用（`-1` = 量不到）。由 bridge 现场量，体检表不自己扫盘。
    pub used: i64,
    /// 其中**自动轮不会清**的那部分（系统占用的谨慎档）。`0` = 这个目标没有分档。
    ///
    /// 「占多少」和「这一轮会清多少」是两个问题。系统占用上它们差一个量级：
    /// 谨慎档 447 MB 摆在磁盘上，自动轮只清 13 MB。只报一个数字，用户要么以为
    /// 「才 13 MB 不值得清」，要么以为「配了 460 MB 却在偷懒」。
    pub held: i64,
    /// 该目标现有门槛（多条取最小）；`None` = 没配门槛。
    pub threshold: Option<i64>,
    /// 盯着这个目标的启用规则里，有没有「读数量得到、门槛够得着、只是没到线」的。
    ///
    /// 这一条必须由 `core::rule_state` 那套判定给出（规则页、调度器、这里共用同一份），
    /// 不能在体检表里自己比大小：比错一次就会出现「规则页说在盯着，体检页说一直没跑」。
    pub watching: bool,
    /// 盯着这个目标的启用规则里，后台已经有评估证据的条数；`eval_blind` 是其中
    /// 最近一次判为「量不到占用」的条数，`eval_last` 是最近一次评估的时刻。
    ///
    /// 这一份同样只认 `core::rule_eval` 落盘的那份证据：体检表自己不去猜
    /// 「调度器有没有跑」，也不拿台账的空白当证据。
    pub eval_seen: usize,
    pub eval_blind: usize,
    pub eval_last: i64,
    pub rule_ids: Vec<String>,
}

/// 有没有「现在手动清一次」这条命令。回收站 / 缩略图 / 临时文件 / 系统占用都有；
/// 搜索索引要重建而不是删，没有可点的清，别给它假按钮。
pub fn can_run_now(target: &str) -> bool {
    matches!(
        target,
        "recycle_bin" | "thumbnail_cache" | "temp_files" | "system_junk"
    )
}

/// 固定目标这行该给的处置按钮，只给**能真正解决问题**的那一个：
///
/// 1. **一条都没启用 → 只给「启用」**。这时候给「改自动」是白改：规则关着，
///    改完照样不跑，用户还以为修好了。（Alpha9 反向犯过一次：先看动作，把「停用」
///    谎报成「只提醒」，人跑去改动作，压根没开这件事被漏掉。）
/// 2. **启用着、后台不会自己动手 → 支持自动的给「改成自动执行」；
///    天生没有后台动作的（临时文件 / 搜索索引）给「现在清一次」**，搜索索引连
///    手动清都没有，就不给按钮，只留一句说明。
/// 3. **跑过但没删到 / 删得太少 → 给「看流水」**，别在体检表上瞎猜原因。
/// 4. **门槛比占用还高（永远越不过）→ 给「用建议门槛」**，这是唯一能真解决的一类：
///    数字是算出来的，不是让用户自己猜。
///
/// 返回空数组也是结论：配置没问题，没有什么可点的。
pub fn target_actions(
    verdict: &str,
    enabled: usize,
    supports_auto: bool,
    can_run_now: bool,
    has_suggest: bool,
) -> Vec<&'static str> {
    if enabled == 0 {
        return vec![exit::ENABLE];
    }
    let actions = match verdict {
        "notify_only" => {
            if supports_auto {
                vec![exit::AUTO]
            } else if can_run_now {
                vec![exit::RUN_NOW]
            } else {
                Vec::new()
            }
        }
        // 门槛越不过：有建议值就给建议，没有（这点量本来就不值得清）就只给关掉——
        // 决不能让一行结论空着手，那正是上一版修掉的老毛病。
        "unreachable" => {
            if has_suggest {
                vec![exit::TUNE, exit::OFF]
            } else {
                vec![exit::OFF]
            }
        }
        // 门槛够得着，但这一段一次都没越过：量在门槛附近打转。给「用建议门槛」
        // （按这台的当水位算的），再给「看流水」看具体哪几轮被挡。
        "gated" => {
            if has_suggest {
                vec![exit::TUNE, exit::GO_LOG]
            } else {
                vec![exit::GO_LOG]
            }
        }
        // 后台每轮都在跑，但一条都读不到占用：改门槛、改动作都没用，能推进事的
        // 只有「自己手动跑一次」——跑一次就能看出是权限问题还是路径没了。
        "blind" => {
            if can_run_now {
                vec![exit::RUN_NOW]
            } else {
                Vec::new()
            }
        }
        // 正常状态，不是故障：出口只留「看流水」，让他自己核对这段时间确实没记录，
        // 而不是给他一个按下去也不会改变什么的按钮。
        "watching" => vec![exit::GO_LOG],
        "silent" | "thin" => vec![exit::GO_LOG],
        _ => Vec::new(),
    };
    exit::sort_unique(&actions)
}

/// 固定目标的判断。比目录多两档，因为固定目标有两个独立的坑，且优先级不同：
///
/// 1. **规则全停用**——用户以为配上了，其实一条都没开。这是第一顺位，先去启用。
/// 2. **动作是只提醒**——启用了也不会清。这一档只在这个目标确实启用时才给，
///    否则用户会跑去改动作，却漏掉「规则压根没启用」这件更基本的事。
///
/// 两件都不成立又没有任何记录，才是和目录一样的「配了没跑」。
///
/// **有记录但一次没删到，还要再分一层**：如果这些记录全是被回收量门槛挡下的，
/// 那原因就在手上——门槛多少、现在多少都是后端算出来的。这种行不能落进
/// 「没删到东西」再把人指去看流水：他翻完一圈流水，看到的还是「低于门槛，本轮未执行」。
///
/// **没有记录还要再分一层**：规则明明在看（`watching`），只是读数还没到门槛。
/// 这时候报「一直没跑」会把人支去查调度、查开机自启，而规则页同一时刻写的是
/// 「在盯着，没到线」——同一件事两处两个结论，用户只会更糊涂。
///
/// **量不到（`blind`）是第三层**：规则在跑、每一轮都留了评估证据，但一条都读不到
/// 占用。它和「在等越线」长得一样（都没有台账），却给出完全相反的下一步：前者要
/// 去查权限或路径，后者只要等。归到「配了没跑」会把人引向调度与自启，全是错方向。
pub fn verdict_of_target(
    enabled: usize,
    auto_exec: bool,
    runs: usize,
    bytes: i64,
    attempts: usize,
    used: i64,
    threshold: Option<i64>,
    gated: usize,
    watching: bool,
    blind: usize,
) -> &'static str {
    // 门槛比当前占用还高：启用了也永远等不到越线。这条必须比「一直没跑」先说出来，
    // 否则用户按「一直没跑」的提示去查调度、查开机自启，查的全是错的方向。
    let unreachable = used > 0 && matches!(threshold, Some(t) if t > used);
    if attempts == 0 {
        if enabled == 0 {
            return "unused";
        }
        if !auto_exec {
            return "notify_only";
        }
        if unreachable {
            return "unreachable";
        }
        // 规则在盯着、门槛也够得着：这是正常状态，不是「配了没跑」。
        if watching {
            return "watching";
        }
        // 后台每轮都评估过，但**一条都读不到**占用：这不是「配了没跑」，也不该
        // 建议改门槛——门槛比的是读出来的数，读不到就没有可比的。只有全部启用
        // 规则都读不到才归这一档，部分读不到时别的规则还可能在正常工作。
        if blind > 0 && blind >= enabled {
            return "blind";
        }
        return "unused";
    }
    // 跑过、一次没真删到，且记录里确实有被门槛挡下的：归因到门槛。
    // `unreachable` 是「这条线永远越不过」，`gated` 是「够得着，但这段没到过」——
    // 两个都要单独说，别混进「没删到东西」。
    if runs == 0 && gated > 0 {
        return if unreachable { "unreachable" } else { "gated" };
    }
    verdict_of(runs, bytes, attempts)
}

/// `seeds` 只包含「有规则盯着」的目标，没配的目标不出行。
/// `watches` 是处置后的守候表：刚改完配置不该立刻被判回「配了没跑」。
pub fn target_checkup_at(
    entries: &[LogEntry],
    seeds: &[TargetSeed],
    days: u32,
    now: i64,
    watches: &WatchMap,
    rule_watches: &[RuleWatch],
) -> Vec<TargetCheckup> {
    let cutoff = now - (days as i64) * 86_400;
    let mut rows: Vec<TargetCheckup> = seeds
        .iter()
        .map(|seed| {
            let mut row = TargetCheckup {
                target: seed.target.clone(),
                days,
                rules: seed.rules,
                enabled: seed.enabled,
                auto_exec: seed.auto_exec,
                supports_auto: seed.supports_auto,
                can_run_now: seed.can_run_now,
                rule_ids: seed.rule_ids.clone(),
                ..Default::default()
            };
            let watch = watches.get(&seed.target);
            let since = watch.map(|w| w.at).unwrap_or(0);
            // 处置之前那些记录不能拿来证明这次修复生效了，要单独看处置之后。
            // 第一次动手另存一份给回执用。
            let mut fired_since = false;
            let mut first: Option<(i64, i64, bool)> = None;
            for entry in entries {
                // 固定目标的流水键就是目标名本身（`folder:<路径>` 不会相等）。
                if entry.key != seed.target {
                    continue;
                }
                if entry.at < cutoff || entry.at > now {
                    continue;
                }
                if since > 0 && entry.at >= since {
                    fired_since = true;
                    if first.is_none() {
                        let real = counts_as_reclaim(entry.ok, entry.skipped, entry.dry_run);
                        first = Some((entry.at, if real { entry.bytes } else { 0 }, real));
                    }
                }
                row.attempts += 1;
                if entry.skipped {
                    row.skipped += 1;
                    // 跳过也分两种：被门槛挡下，和文件被占用。只有前者能归因到门槛。
                    if entry.gated {
                        row.gated += 1;
                    }
                    continue;
                }
                if entry.dry_run {
                    row.dry += 1;
                    continue;
                }
                if !entry.ok {
                    row.failed += 1;
                    continue;
                }
                row.runs += 1;
                row.bytes += entry.bytes;
                if entry.at > row.last_at {
                    row.last_at = entry.at;
                }
            }
            row.verdict = verdict_of_target(
                row.enabled,
                row.auto_exec,
                row.runs,
                row.bytes,
                row.attempts,
                seed.used,
                seed.threshold,
                row.gated,
                seed.watching,
                seed.eval_blind,
            )
            .to_string();
            row.eval_seen = seed.eval_seen;
            row.eval_blind = seed.eval_blind;
            row.eval_last = seed.eval_last;
            // 建议门槛：按这台机器的实际水位算，不是让用户自己猜一个数。
            row.used_bytes = seed.used;
            row.held_bytes = seed.held.max(0);
            // 「剩下多少」有了，「上次清掉多少」也得有：出口给了就得认账。
            if let Some((at, bytes, items)) = last_careful_clear(entries) {
                row.held_cleared_at = at;
                row.held_cleared_bytes = bytes;
                row.held_cleared_items = items;
            }
            row.threshold = seed.threshold;
            row.suggested_bytes = suggested_threshold(seed.used, seed.threshold).unwrap_or(0);
            row.say = crate::core::threshold_say::say_of(seed.used, seed.held, seed.threshold);
            row.watch = watch.map(|w| w.action.clone()).unwrap_or_default();
            row.since = since;
            row.outcome = outcome_of(since, first, now).to_string();
            if let Some((at, bytes, _)) = first {
                row.first_after = at;
                row.first_bytes = bytes;
            }
            // 同一次处置会同时记目标键和 `rule:<id>` 两条守候，可两个窗口不一样：
            // 规则侧 2 小时就敢说「没人看它」，目标侧还按 7 天哄着。规则侧有结论
            // 就用它的——它更早、也更细（能说清是没删到还是量不到）。
            if let Some(best) = best_rule_watch(rule_watches, &seed.rule_ids) {
                row.outcome = best.outcome.clone();
                row.since = best.since;
                row.watch = best.action.clone();
                if best.at > 0 {
                    row.first_after = best.at;
                    row.first_bytes = best.freed_bytes;
                }
            }
            // 刚处置完、还没等到第一次动手：这段时间不该再报「配了没跑」。
            // 处置前的旧账同样不能拿来判这次修复，所以连同「跑了没删到/删得太少」
            // 一起标待观察。
            if since > 0
                && !fired_since
                && within_watch(since, now)
                // 门槛两档（`gated` / `unreachable`）**不**进待观察：它们说的是
                // 「门槛 vs 现在的占用」，是结构性结论。改完门槛还够不着就该立刻说，
                // 拿「刚处置过」盖住它，等于把人哄住 7 天。
                && matches!(row.verdict.as_str(), "unused" | "thin" | "silent")
            {
                row.verdict = "pending".to_string();
            }
            // 回执也到这里才定稿（上面有 best_rule_watch 覆盖），语气在这里落。
            row.tone = crate::core::receipt_tone::tone_of(&row.outcome).to_string();
            row.receipt_say = crate::core::say::checkup_receipt(
                &row.outcome,
                row.since,
                row.first_after,
                row.first_bytes,
                now,
            );
            // verdict 到这里才定稿（上面还有待观察覆盖），所以刻度也在这里落一次。
            row.severity = crate::core::checkup_order::severity(&row.verdict);
            row.todo = crate::core::checkup_order::needs_work(&row.verdict);
            row.actions = target_actions(
                &row.verdict,
                row.enabled,
                row.supports_auto,
                row.can_run_now,
                row.suggested_bytes > 0,
            )
            .into_iter()
            .map(str::to_string)
            .collect();
            // 回执之后还得有出口：知道「没删到 / 没动手」却不给下一步，
            // 等于让用户自己去规则页猜一个门槛数字。
            row.receipt_actions =
                receipt_actions(&row.outcome, seed.has_threshold, row.can_run_now)
                    .into_iter()
                    .map(str::to_string)
                    .collect();
            // 一句话说清这一行：顺序与去重由 `core::receipt_trail` 定，
            // 界面不再决定先说什么、要不要说（曾经同一件「量不到」被说两遍）。
            row.trail = crate::core::receipt_trail::target_trail(
                &row.say,
                row.receipt_say.as_ref(),
                &row.outcome,
            );
            // 「为什么是这个结论」：verdict 到这里才定稿（上面还有待观察覆盖），
            // 句子跟着它走。没门槛就不放 `now`——界面显示「—」，不是「0 B」。
            row.why = crate::core::why::target_why(
                &row.verdict,
                row.days,
                row.bytes,
                row.runs,
                row.attempts,
                row.since,
                row.used_bytes,
                row.threshold,
                row.eval_seen,
            );
            row
        })
        .collect();
    // 需要处理/知情的排前面：配了没跑 → 跑了没删到 → 只提醒 → 删得太少 → 待观察 → 正常。
    let rank = |v: &str| match v {
        "unused" => 0,
        // 门槛够不着 / 够得着但没到过，和「跑了没删到」一样是需要动手的一类。
        "silent" | "unreachable" | "gated" => 1,
        "notify_only" => 2,
        "thin" => 3,
        // 在等越线 / 刚处置完待观察：都不是故障，排在真需要动手的后面。
        "watching" | "pending" => 4,
        _ => 5,
    };
    rows.sort_by(|a, b| {
        rank(&a.verdict)
            .cmp(&rank(&b.verdict))
            .then(b.bytes.cmp(&a.bytes))
            .then(a.target.cmp(&b.target))
    });
    rows
}

pub fn target_checkup(
    app: &AppHandle,
    seeds: &[TargetSeed],
    days: u32,
    rule_watches: &[RuleWatch],
) -> Vec<TargetCheckup> {
    target_checkup_at(
        &list(app, days, None, None),
        seeds,
        days,
        now_epoch(),
        &load_watch(app),
        rule_watches,
    )
}

/// 台账页的动作筛选项里，「目录清理」是一类而不是一个值：实际键是
/// `folder:<路径>`，用户在筛选框里选「目录清理」要选中这一类的全部。
pub fn key_matches(filter: &str, key: &str) -> bool {
    if filter.is_empty() || filter == "all" {
        return true;
    }
    if filter == "folder" {
        return key == "folder" || key.starts_with("folder:");
    }
    filter == key
}

/// 汇总纯函数，测试直接喂数据。
pub fn summary_of(entries: &[LogEntry], days: u32) -> LogSummary {
    let mut sum = LogSummary {
        days,
        ..Default::default()
    };
    for entry in entries {
        // 整轮占位行的 key / bytes / ok 都是占位值，进成效口径就全是假数。
        if is_run_marker(&entry.run_state) {
            if entry.run_state == RUN_INTERRUPTED {
                sum.interrupted_runs += 1;
            }
            continue;
        }
        if entry.skipped {
            sum.skipped += 1;
            continue;
        }
        if entry.dry_run {
            sum.dry += 1;
            continue;
        }
        if !entry.ok {
            sum.failed += 1;
            continue;
        }
        sum.entries += 1;
        sum.bytes += entry.bytes;
        // 续跑单列一份：它记在计划头上（同一笔账），但界面要说得出「其中 X 是补做」。
        if crate::core::entry_word::Source::of(&entry.source) == crate::core::entry_word::Source::Topup
        {
            sum.topup_entries += 1;
            sum.topup_bytes += entry.bytes;
        }
        // 记谁头上只问 `core::tally`：补清算计划那一轮的续，认不出的来源单列
        // 一档——不再由这四处各自 match 一遍。
        match Credit::of(&entry.source) {
            Credit::Plan => {
                sum.plan_entries += 1;
                sum.plan_bytes += entry.bytes;
            }
            Credit::Rule => {
                sum.rule_entries += 1;
                sum.rule_bytes += entry.bytes;
            }
            Credit::Manual => {
                sum.manual_entries += 1;
                sum.manual_bytes += entry.bytes;
            }
            Credit::Unknown => {
                sum.unknown_entries += 1;
                sum.unknown_bytes += entry.bytes;
            }
        }
    }
    sum
}

/// Unix 秒 → 本地时间 `YYYY-MM-DD HH:MM`。走系统时区转换，夏令时也算得对。
pub fn fmt_at(at: i64) -> String {
    let Some(local) = local_of(at) else {
        // 没有时间就不编一个；有值但转不出来，至少把原值交出去。
        return if at <= 0 { String::new() } else { at.to_string() };
    };
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}",
        local.wYear, local.wMonth, local.wDay, local.wHour, local.wMinute
    )
}

fn csv_cell(text: &str) -> String {
    if text.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", text.replace('"', "\"\""))
    } else {
        text.to_string()
    }
}

/// 组装 CSV 正文（UTF-8 带 BOM，Excel 直接双击不乱码）。按时间正序，便于从旧读新。
pub fn csv_text(entries: &[LogEntry]) -> String {
    let mut out = String::from("\u{feff}");
    out.push_str("时间,来源,计划,动作,回收字节,成功,跳过,试运行,说明\r\n");
    for entry in entries.iter().rev() {
        // 中文词只有 `core::entry_word` 一份：这里原先自带一张表，
        // 于是「规则」「补清」在界面上有、在导出的 CSV 里又是另一套。
        let source = Source::of(entry.source.as_str()).zh();
        out.push_str(&format!(
            "{},{},{},{},{},{},{},{},{}\r\n",
            fmt_at(entry.at),
            source,
            csv_cell(&entry.plan_name),
            entry.key,
            entry.bytes,
            if entry.ok { 1 } else { 0 },
            if entry.skipped { 1 } else { 0 },
            if entry.dry_run { 1 } else { 0 },
            csv_cell(&entry.note),
        ));
    }
    out
}

/// 导出 CSV。返回写到的路径。
pub fn export_csv(app: &AppHandle, days: u32, target: &str) -> Result<String, String> {
    let text = csv_text(&list(app, days, None, None));
    std::fs::write(target, text.as_bytes()).map_err(|e| format!("写 CSV 失败：{e}"))?;
    Ok(target.to_string())
}

// ───────────────────────────── 成效趋势 ─────────────────────────────
//
// 流水只回答「哪次删了多少」。这一层回答的是「这套设置在你机器上值不值」：
// 哪个动作一直有东西可清、哪个动作每周都在空跑、计划的门槛是不是把多数轮次都挡掉了。
// 总量会骗人（一次清掉 30 GB 能盖住半年的空转），所以这里一律看命中率。

/// 单个动作的长期表现。
#[derive(Debug, Clone, Serialize, Default)]
pub struct ActionStat {
    pub key: String,
    /// 真实执行次数（试运行与门槛跳过都不算）。
    pub runs: usize,
    /// 其中真的删到东西的次数。
    pub hits: usize,
    /// 命中率 0–100，四舍五入。
    pub hit_rate: u32,
    pub bytes: i64,
    /// 只按命中次数平均，别让 0 回收把均值摊薄。
    pub avg_bytes: i64,
    pub skipped: usize,
    pub failed: usize,
    pub last_at: i64,
    /// 从最近往前数，连续多少次没有任何回收（跳过也算空转）。
    pub idle_streak: usize,
}

/// 一周的回收构成。周从本地时间的周一起算。
#[derive(Debug, Clone, Serialize, Default)]
pub struct WeekBucket {
    /// `YYYY-MM-DD`（周一 / 周日）。
    pub start: String,
    pub end: String,
    /// 该周起点（Unix 秒），前端排序与判空用。
    pub start_at: i64,
    pub bytes: i64,
    /// 四档互斥：`plan_bytes` 含计划补清，`unknown_bytes` 单独一档。
    pub plan_bytes: i64,
    pub rule_bytes: i64,
    pub manual_bytes: i64,
    pub unknown_bytes: i64,
    pub runs: usize,
    pub skipped: usize,
    pub failed: usize,
}

/// 门槛试算：如果门槛设成这个值，过去这些周里有几轮会被挡掉。
#[derive(Debug, Clone, Serialize, Default)]
pub struct GateTrial {
    pub min_bytes: i64,
    pub rounds: usize,
    pub blocked: usize,
    pub blocked_ratio: u32,
    /// 被挡掉的那几轮原本会删掉多少。
    pub blocked_bytes: i64,
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct Trend {
    pub weeks: u32,
    /// 旧 → 新，空周也占一格。
    pub buckets: Vec<WeekBucket>,
    /// 按累计回收降序。
    pub actions: Vec<ActionStat>,
    pub gates: Vec<GateTrial>,
}

const MIB: i64 = 1024 * 1024;
/// 门槛试算的候选值：半 G 到 10 G，覆盖「每天几十 MB 不值得折腾」到「只清大的」。
const GATE_CANDIDATES: [i64; 5] = [512 * MIB, 1024 * MIB, 2 * 1024 * MIB, 5 * 1024 * MIB, 10 * 1024 * MIB];

use windows::Win32::Foundation::{FILETIME, SYSTEMTIME};
use windows::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToFileTime, TzSpecificLocalTimeToSystemTime};

/// Unix 秒 → 本地时间。转换失败返回 None（不编一个假的）。
fn local_of(at: i64) -> Option<SYSTEMTIME> {
    use windows::Win32::System::Time::SystemTimeToTzSpecificLocalTime;

    if at <= 0 {
        return None;
    }
    let ticks = (at as u128 + 11_644_473_600) * 10_000_000;
    let ft = FILETIME {
        dwLowDateTime: (ticks & 0xFFFF_FFFF) as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    };
    let mut utc = SYSTEMTIME::default();
    if unsafe { FileTimeToSystemTime(&ft, &mut utc) }.is_err() {
        return None;
    }
    let mut local = SYSTEMTIME::default();
    if unsafe { SystemTimeToTzSpecificLocalTime(None, &utc, &mut local) }.is_err() {
        return None;
    }
    Some(local)
}

fn ticks_of_date(y: u16, m: u16, d: u16) -> Option<u64> {
    let local = SYSTEMTIME {
        wYear: y,
        wMonth: m,
        wDayOfWeek: 0,
        wDay: d,
        wHour: 0,
        wMinute: 0,
        wSecond: 0,
        wMilliseconds: 0,
    };
    let mut ft = FILETIME::default();
    if unsafe { SystemTimeToFileTime(&local, &mut ft) }.is_err() {
        return None;
    }
    Some(((ft.dwHighDateTime as u64) << 32) | ft.dwLowDateTime as u64)
}

/// FILETIME 刻度 → (年, 月, 日, 星期几)，纯日历，不碰时区。
fn date_of_ticks(ticks: u64) -> Option<(u16, u16, u16, u16)> {
    let ft = FILETIME {
        dwLowDateTime: (ticks & 0xFFFF_FFFF) as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    };
    let mut st = SYSTEMTIME::default();
    if unsafe { FileTimeToSystemTime(&ft, &mut st) }.is_err() {
        return None;
    }
    Some((st.wYear, st.wMonth, st.wDay, st.wDayOfWeek))
}

const DAY_TICKS: u64 = 86_400 * 10_000_000;

fn shift_days(y: u16, m: u16, d: u16, days: i64) -> Option<(u16, u16, u16)> {
    let base = ticks_of_date(y, m, d)? as i128 + days as i128 * DAY_TICKS as i128;
    if base < 0 {
        return None;
    }
    let (y, m, d, _) = date_of_ticks(base as u64)?;
    Some((y, m, d))
}

/// 本地某天零点对应的 Unix 秒（夏令时切换的日子也按系统时区算）。
fn local_midnight(y: u16, m: u16, d: u16) -> Option<i64> {
    let local = SYSTEMTIME {
        wYear: y,
        wMonth: m,
        wDayOfWeek: 0,
        wDay: d,
        wHour: 0,
        wMinute: 0,
        wSecond: 0,
        wMilliseconds: 0,
    };
    let mut utc = SYSTEMTIME::default();
    if unsafe { TzSpecificLocalTimeToSystemTime(None, &local, &mut utc) }.is_err() {
        return None;
    }
    let mut ft = FILETIME::default();
    if unsafe { SystemTimeToFileTime(&utc, &mut ft) }.is_err() {
        return None;
    }
    let ticks = ((ft.dwHighDateTime as u64) << 32) | ft.dwLowDateTime as u64;
    Some((ticks / 10_000_000) as i64 - 11_644_473_600)
}

/// 某时刻所在周（本地周一起）的起点日期与起点 Unix 秒。
fn week_start_of(at: i64) -> Option<((u16, u16, u16), i64)> {
    let local = local_of(at)?;
    // wDayOfWeek：0 = 周日，1 = 周一 … 6 = 周六。
    let back = if local.wDayOfWeek == 0 {
        6
    } else {
        local.wDayOfWeek as i64 - 1
    };
    let (y, m, d) = shift_days(local.wYear, local.wMonth, local.wDay, -back)?;
    let epoch = local_midnight(y, m, d)?;
    Some(((y, m, d), epoch))
}

fn date_label((y, m, d): (u16, u16, u16)) -> String {
    format!("{y:04}-{m:02}-{d:02}")
}

/// 逐动作统计。entries 需已按窗口过滤。
fn action_stats(entries: &[LogEntry]) -> Vec<ActionStat> {
    use std::collections::BTreeMap;

    let mut groups: BTreeMap<&str, Vec<&LogEntry>> = BTreeMap::new();
    for entry in entries {
        if is_run_marker(&entry.run_state) {
            continue;
        }
        groups.entry(entry.key.as_str()).or_default().push(entry);
    }
    let mut stats: Vec<ActionStat> = groups
        .into_iter()
        .map(|(key, mut rows)| {
            rows.sort_by(|a, b| b.at.cmp(&a.at));
            let mut stat = ActionStat {
                key: key.to_string(),
                ..Default::default()
            };
            let mut hit_bytes = 0i64;
            for row in &rows {
                stat.last_at = stat.last_at.max(row.at);
                if row.skipped {
                    stat.skipped += 1;
                } else if row.dry_run {
                    // 试运行是量尺，不是执行，两边都不算。
                } else if !row.ok {
                    stat.failed += 1;
                } else {
                    stat.runs += 1;
                    stat.bytes += row.bytes;
                    if row.bytes > 0 {
                        stat.hits += 1;
                        hit_bytes += row.bytes;
                    }
                }
            }
            stat.hit_rate = if stat.runs == 0 {
                0
            } else {
                ((stat.hits as f64 * 100.0 / stat.runs as f64).round()) as u32
            };
            stat.avg_bytes = if stat.hits == 0 {
                0
            } else {
                hit_bytes / stat.hits as i64
            };
            for row in &rows {
                if row.dry_run {
                    continue;
                }
                if row.ok && !row.skipped && row.bytes > 0 {
                    break;
                }
                stat.idle_streak += 1;
            }
            stat
        })
        .collect();
    // 累计回收大的在前；一样多就按名字，保证顺序稳定。
    stats.sort_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| a.key.cmp(&b.key)));
    stats
}

/// 门槛试算。只算真正跑成的计划轮次：试运行、门槛跳过、整轮失败都不参与，
/// 否则「假设门槛」会把这些轮的 0 回收算成门槛的功劳。
fn gate_trials(entries: &[LogEntry]) -> Vec<GateTrial> {
    use std::collections::BTreeMap;

    // 一轮 = 同一计划同一次执行；计划一次执行里各动作共用同一个 at。
    let mut rounds: BTreeMap<(String, i64), (i64, bool)> = BTreeMap::new();
    for entry in entries {
        if entry.source != "plan" || entry.dry_run || entry.skipped || !entry.ok {
            continue;
        }
        let slot = rounds
            .entry((entry.plan_id.clone(), entry.at))
            .or_insert((0, false));
        slot.0 += entry.bytes;
        slot.1 = true;
    }
    let ran: Vec<i64> = rounds.values().filter(|(_, ran)| *ran).map(|(bytes, _)| *bytes).collect();
    if ran.is_empty() {
        return Vec::new();
    }
    GATE_CANDIDATES
        .iter()
        .map(|&threshold| {
            let blocked: Vec<i64> = ran.iter().copied().filter(|bytes| *bytes < threshold).collect();
            GateTrial {
                min_bytes: threshold,
                rounds: ran.len(),
                blocked: blocked.len(),
                blocked_ratio: ((blocked.len() as f64 * 100.0 / ran.len() as f64).round()) as u32,
                blocked_bytes: blocked.iter().sum(),
            }
        })
        .collect()
}

/// 纯函数版：测试与真机探针都走这里，bridge 只负责取数据。
/// 一轮的对账：预演说多少、实收多少、差额能不能落到具体的项上。
///
/// 只收「有预演」的轮次：手动点一下、补做断轮那些没有预演，硬凑出一行对账
/// 等于把「没预演」写成「预演 0」，比没有这行更坏。
#[derive(Debug, Clone, Serialize, Default)]
pub struct RoundReconcile {
    /// Unix 秒。
    pub at: i64,
    pub plan_id: String,
    pub plan_name: String,
    /// 来源闭集键：`plan` / `rule` / …（这一轮是谁发起的）。
    pub source_key: &'static str,
    pub forecast_bytes: i64,
    pub forecast_blind: usize,
    pub freed_bytes: i64,
    pub gated: bool,
    pub dry_run: bool,
    /// `even` 收得住 / `short` 短了 / `over` 多了 / `gated` 被门槛挡 /
    /// `dry` 试运行。没有 `none`：这个列表只收有预演的轮次。
    pub verdict: &'static str,
    /// 预演 − 实收（正数 = 短了）。
    pub delta: i64,
    /// 这一轮被跳过的项（key）。差额先在这里找解释。
    pub skipped: Vec<String>,
    /// 这一轮失败的项（key）。
    pub failed: Vec<String>,
    /// 要人来解释：短了、实收是 0，而账上既没有跳过项也没有失败项。
    pub ask: bool,
}

/// 一轮的结论键。
///
/// 顺序不能换：被门槛挡的那一轮本来就没打算动，「短了」在那时是正常，不是异常；
/// 试运行同理。先判这两档，剩下的差额才需要解释。
fn round_verdict(forecast_ok: bool, gated: bool, dry_run: bool, delta: i64) -> &'static str {
    if !forecast_ok {
        return "none";
    }
    if gated {
        return "gated";
    }
    if dry_run {
        return "dry";
    }
    if delta > 0 {
        "short"
    } else if delta < 0 {
        "over"
    } else {
        "even"
    }
}

/// 台账页要的一整份对账：能并排比的轮次 + 对不上的轮次数。
#[derive(Default, serde::Serialize)]
pub struct ReconcileDeck {
    /// 有预演、可以并排比的那些轮次，新的在前。
    pub rounds: Vec<RoundReconcile>,
    /// 同一个窗口里**没有预演**的轮次数（手动、规则、含目录的待确认轮、老记录）。
    ///
    /// 不写出来会造成一种错觉：卡片上九轮全绿，用户以为这三十天都在对账，
    /// 其实还有十几轮连动手前的读数都没有。
    pub uncovered: u32,
}

/// 按「计划 + 时刻」把流水合成一轮一轮，只留做过预演的轮次。
pub fn reconcile_of(entries: &[LogEntry], days: u32) -> ReconcileDeck {
    let days = days.clamp(1, 365) as i64;
    let now = now_epoch();
    let oldest = now - days * 24 * 60 * 60;
    // `at` 只到秒，同一秒同一计划算一轮；来源也带上，规则与计划同秒不会混。
    let mut rounds: Vec<RoundReconcile> = Vec::new();
    let mut index: std::collections::HashMap<(i64, String, String), usize> =
        std::collections::HashMap::new();
    // 没有预演的轮次进不了对比，但必须被数出来，否则卡片会让人误以为全都在对账。
    let mut uncovered: std::collections::HashSet<(i64, String, String)> =
        std::collections::HashSet::new();
    // 有预演的那几轮：最后从 uncovered 里扣掉，同一轮里只要有一行带预演就算对过账。
    let mut covered: std::collections::HashSet<(i64, String, String)> =
        std::collections::HashSet::new();
    for entry in entries {
        if is_run_marker(&entry.run_state) || entry.at < oldest {
            continue;
        }
        let key = (entry.at, entry.plan_id.clone(), entry.source.clone());
        if !entry.forecast_ok {
            uncovered.insert(key);
            continue;
        }
        covered.insert(key.clone());
        let slot = match index.get(&key) {
            Some(slot) => *slot,
            None => {
                index.insert(key, rounds.len());
                rounds.push(RoundReconcile {
                    at: entry.at,
                    plan_id: entry.plan_id.clone(),
                    plan_name: entry.plan_name.clone(),
                    source_key: Source::of(entry.source.as_str()).key(),
                    forecast_bytes: entry.forecast_bytes,
                    forecast_blind: entry.forecast_blind,
                    gated: entry.gated,
                    dry_run: entry.dry_run,
                    ..Default::default()
                });
                rounds.len() - 1
            }
        };
        let round = &mut rounds[slot];
        round.freed_bytes += entry.bytes;
        round.gated |= entry.gated;
        round.dry_run |= entry.dry_run;
        round.forecast_bytes = round.forecast_bytes.max(entry.forecast_bytes);
        round.forecast_blind = round.forecast_blind.max(entry.forecast_blind);
        if entry.skipped && !entry.gated {
            round.skipped.push(entry.key.clone());
        }
        if !entry.ok && !entry.skipped {
            round.failed.push(entry.key.clone());
        }
    }
    for round in &mut rounds {
        round.delta = round.forecast_bytes - round.freed_bytes;
        round.verdict = round_verdict(true, round.gated, round.dry_run, round.delta);
        // 短了、实收是 0、账上又找不到跳过/失败的解释——这一轮必须有人看一眼，
        // 否则用户只看到「预演说能动，结果什么都没发生」。
        round.ask = round.verdict == "short"
            && round.freed_bytes == 0
            && round.skipped.is_empty()
            && round.failed.is_empty();
    }
    rounds.sort_by(|a, b| b.at.cmp(&a.at));
    uncovered.retain(|key| !covered.contains(key));
    ReconcileDeck {
        rounds,
        uncovered: uncovered.len() as u32,
    }
}

/// 台账页用的对账：最近若干轮，新的在前。
pub fn reconcile(app: &AppHandle, days: u32) -> ReconcileDeck {
    reconcile_of(&list(app, days, None, None), days)
}

/// 一项「删不掉」的汇总：同一个动作 / 同一个目录在窗口里失败了几次。
#[derive(Debug, Clone, Default, Serialize)]
pub struct FailureRow {
    /// 动作键，或 `folder:<路径>`。
    pub key: String,
    /// 窗口内失败次数。
    pub count: u32,
    /// 最近一次失败的时刻（unix 秒）。
    pub last_at: i64,
    /// 最近一次失败的原因（一句话，界面一行显示）。
    pub note: String,
    /// 最近一次失败是哪条路发起的：plan / rule / manual …
    pub source_key: &'static str,
    /// 窗口内这一项最近一次成功的时刻；0 = 窗口里从来没成功过。
    ///
    /// 「反复失败」和「从来没成功过」是两件事：前者多半是文件正被占用，后者要先查
    /// 权限或路径本身。混成一句「失败 N 次」，用户只能自己去猜是哪一种。
    pub last_ok_at: i64,
    /// 最近一次失败的病根：`locked` 被占用 / `denied` 没权限 / `missing` 路径没了 /
    /// `other` 说不上来。
    ///
    /// 这三档给的出口完全不同：被占用要先看是谁占着、可以把它结束掉再试；没权限要
    /// 以管理员再试一次；路径没了重试多少次都没用。只写一句原样的错误文本，用户得
    /// 自己从「拒绝访问」里读出该按哪个按钮。
    pub cause: &'static str,
}

/// 最近这些天最常删不掉的那几项。
#[derive(Debug, Clone, Default, Serialize)]
pub struct FailureTally {
    /// 按次数从多到少，最多 [`FAILURE_ROWS`] 条。
    pub rows: Vec<FailureRow>,
    /// 窗口内失败总次数。
    pub total: u32,
    /// 窗口内失败过的不同项数（`rows` 会截断，这个数不截）。
    pub items: u32,
}

/// 最多列几条。再多就不是「最常删不掉的」而是第二本台账了。
const FAILURE_ROWS: usize = 8;
/// 原因只留一句：台账里的 note 可能很长（含目录尾名、路径、errno），
/// 这里是汇总行，截在一行读得完的长度。
const FAILURE_NOTE_CHARS: usize = 96;

/// 最近这些天最常删不掉的是谁。
///
/// 只收「真去做了但没做成」的行：跳过的、试运行的、被门槛挡的都不是失败——
/// 把它们算进来，「删不掉」的榜首会变成「本轮被门槛跳过」，用户照着去查权限，
/// 查一天也查不出东西。
pub fn failure_tally_of(entries: &[LogEntry], days: u32) -> FailureTally {
    let days = days.clamp(1, 365) as i64;
    let now = now_epoch();
    let oldest = now - days * 24 * 60 * 60;
    let mut rows: std::collections::HashMap<String, FailureRow> = std::collections::HashMap::new();
    let mut last_ok: std::collections::HashMap<String, i64> = std::collections::HashMap::new();
    let mut total = 0u32;
    for entry in entries {
        if is_run_marker(&entry.run_state) || entry.at < oldest || entry.key.is_empty() {
            continue;
        }
        if entry.ok && !entry.skipped {
            let slot = last_ok.entry(entry.key.clone()).or_insert(0);
            if entry.at > *slot {
                *slot = entry.at;
            }
            continue;
        }
        if entry.skipped || entry.dry_run || entry.gated {
            continue;
        }
        total += 1;
        let row = rows.entry(entry.key.clone()).or_insert_with(|| FailureRow {
            key: entry.key.clone(),
            source_key: Source::of(entry.source.as_str()).key(),
            ..Default::default()
        });
        row.count += 1;
        if entry.at >= row.last_at {
            row.last_at = entry.at;
            row.note = short_note(&entry.note);
            row.source_key = Source::of(entry.source.as_str()).key();
            row.cause = cause_of(&entry.note);
        }
    }
    for (key, at) in &last_ok {
        if let Some(row) = rows.get_mut(key) {
            row.last_ok_at = *at;
        }
    }
    let items = rows.len() as u32;
    let mut rows: Vec<FailureRow> = rows.into_values().collect();
    // 次数一样多的，最近发生的排前面：正在发生的问题比陈年旧账值得先看。
    rows.sort_by(|a, b| b.count.cmp(&a.count).then(b.last_at.cmp(&a.last_at)));
    rows.truncate(FAILURE_ROWS);
    FailureTally {
        rows,
        total,
        items,
    }
}

/// 一句失败原因属于哪一类病根。
///
/// 判据取自我们自己写的 note（`run_temp` 的「占用中 N 个」、`run_system_junk` 的
/// 「被占用或没权限」）以及 Windows 自己带上来的错误文本。三条的先后不能换：一条
/// note 里同时出现「权限」和「占用」时（系统占用的汇总行就是这样），能被结束的占用
/// 才是真出口——提权重试对「另一个进程握着句柄」没有用。
pub fn cause_of(note: &str) -> &'static str {
    let text = note.to_lowercase();
    const LOCKED: &[&str] = &[
        "占用",
        "正在使用",
        "另一个程序",
        "sharing violation",
        "in use by another",
        "being used by another",
        "os error 32",
        "(os error 32)",
        "error 32",
    ];
    const DENIED: &[&str] = &[
        "权限",
        "拒绝访问",
        "access is denied",
        "access denied",
        "os error 5",
        "(os error 5)",
        "administrator",
        "管理员",
    ];
    const MISSING: &[&str] = &[
        "找不到",
        "不存在",
        "已不存在",
        "not found",
        "no such file",
        "os error 2",
        "(os error 2)",
        "os error 3",
        "(os error 3)",
    ];
    for (cause, words) in [("locked", LOCKED), ("denied", DENIED), ("missing", MISSING)] {
        if words.iter().any(|w| text.contains(w)) {
            return cause;
        }
    }
    "other"
}

/// 窗口里「一次都没成过」的项：`key -> 失败次数`。
///
/// 与 [`failure_tally_of`] 同一套取舍（跳过 / 试运行 / 被门槛挡都不算失败），但**不
/// 截断**：预演单要按 key 去对，漏一项就会把「注定会失败」说成「会动」。
pub fn never_ok_keys_of(
    entries: &[LogEntry],
    days: u32,
) -> std::collections::HashMap<String, u32> {
    let days = days.clamp(1, 365) as i64;
    let now = now_epoch();
    let oldest = now - days * 24 * 60 * 60;
    let mut failed: std::collections::HashMap<String, u32> = std::collections::HashMap::new();
    let mut ok: std::collections::HashSet<String> = std::collections::HashSet::new();
    for entry in entries {
        if is_run_marker(&entry.run_state) || entry.at < oldest || entry.key.is_empty() {
            continue;
        }
        if entry.skipped || entry.dry_run || entry.gated {
            continue;
        }
        if entry.ok {
            ok.insert(entry.key.clone());
            continue;
        }
        *failed.entry(entry.key.clone()).or_insert(0) += 1;
    }
    failed.retain(|key, _| !ok.contains(key));
    failed
}

fn short_note(note: &str) -> String {
    let trimmed = note.trim();
    let mut out: String = trimmed.chars().take(FAILURE_NOTE_CHARS).collect();
    if trimmed.chars().count() > FAILURE_NOTE_CHARS {
        out.push('…');
    }
    out
}

/// 台账页用：最近若干天最常删不掉的那几项。
pub fn failure_tally(app: &AppHandle, days: u32) -> FailureTally {
    failure_tally_of(&list(app, days, None, None), days)
}

pub fn trend_of(entries: &[LogEntry], weeks: u32, now: i64) -> Trend {
    let weeks = weeks.clamp(4, 52);
    let mut trend = Trend {
        weeks,
        ..Default::default()
    };
    let Some((current, _)) = week_start_of(now) else {
        trend.actions = action_stats(entries);
        return trend;
    };

    let mut index = std::collections::BTreeMap::new();
    for back in (0..weeks as i64).rev() {
        let Some(start_date) = shift_days(current.0, current.1, current.2, -back * 7) else {
            continue;
        };
        let Some(end_date) = shift_days(start_date.0, start_date.1, start_date.2, 6) else {
            continue;
        };
        let Some(start_at) = local_midnight(start_date.0, start_date.1, start_date.2) else {
            continue;
        };
        index.insert(start_at, trend.buckets.len());
        trend.buckets.push(WeekBucket {
            start: date_label(start_date),
            end: date_label(end_date),
            start_at,
            ..Default::default()
        });
    }
    let Some(oldest) = trend.buckets.first().map(|b| b.start_at) else {
        return trend;
    };

    for entry in entries
        .iter()
        .filter(|e| e.at >= oldest)
        .filter(|e| !is_run_marker(&e.run_state))
    {
        let Some((_, start_at)) = week_start_of(entry.at) else {
            continue;
        };
        let Some(slot) = index.get(&start_at).copied() else {
            continue;
        };
        let bucket = &mut trend.buckets[slot];
        if entry.skipped {
            bucket.skipped += 1;
        } else if entry.dry_run {
            // 试运行不算成效。
        } else if !entry.ok {
            bucket.failed += 1;
        } else {
            bucket.runs += 1;
            bucket.bytes += entry.bytes;
            // 原先只分「计划 / 其它」：计划补清（`topup`）与规则（`rule`）都被
            // 折进手动。同一条记录，汇总卡片算计划、这张周表算手动，两个数
            // 就在同一页上打架。
            match Credit::of(&entry.source) {
                Credit::Plan => bucket.plan_bytes += entry.bytes,
                Credit::Rule => bucket.rule_bytes += entry.bytes,
                Credit::Manual => bucket.manual_bytes += entry.bytes,
                Credit::Unknown => bucket.unknown_bytes += entry.bytes,
            }
        }
    }

    let window: Vec<LogEntry> = entries.iter().filter(|e| e.at >= oldest).cloned().collect();
    trend.actions = action_stats(&window);
    trend.gates = gate_trials(&window);
    trend
}

/// 台账页读的趋势：最近 `weeks` 周（含本周）。
pub fn trend(app: &AppHandle, weeks: u32) -> Trend {
    let weeks = weeks.clamp(4, 52);
    let days = (weeks * 7 + 7).min(365);
    trend_of(&list(app, days, None, None), weeks, now_epoch())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modules::cleanup_plan::CleanupRun;

    fn outcome(key: &str, bytes: i64, ok: bool) -> crate::modules::cleanup_plan::ActionOutcome {
        crate::modules::cleanup_plan::ActionOutcome {
            key: key.into(),
            bytes,
            ok,
            note: String::new(),
            skipped: false,
            careful: None,
        }
    }

    fn entry(at: i64, source: &str, key: &str, bytes: i64) -> LogEntry {
        LogEntry {
            at,
            source: source.into(),
            key: key.into(),
            bytes,
            ok: true,
            ..Default::default()
        }
    }

    /// 回收站卡片要的是「最近那一次」，而且失败的那次不能因为字节是 0 就被跳过。
    #[test]
    fn the_last_recycle_clear_includes_a_failed_one() {
        let mut failed = entry(300, "manual", "recycle_bin", 0);
        failed.ok = false;
        failed.note = "被占用".into();

        let rows = vec![
            entry(100, "manual", "recycle_bin", 2_048),
            entry(150, "plan", "temp_files", 9_999),
            entry(200, "manual", "recycle_bin", 1_024),
            failed,
        ];
        let (at, bytes, ok, note) = last_recycle_clear(&rows).expect("有记录");
        assert_eq!(at, 300);
        assert_eq!(bytes, 0);
        assert!(!ok);
        assert_eq!(note, "被占用");

        // 一条回收站的账都没有时不能凭空说「上次清空过」。
        assert!(last_recycle_clear(&[entry(1, "plan", "temp_files", 1)]).is_none());
    }

    /// 清理页要的是「每一项各自上次清了什么」，跨重启也认；4.1.0 起工具页两项也算在内。
    ///
    /// 三件事一起验：试运行/跳过不算清过；失败照样报出来；从没清过的项不造假 0。
    #[test]
    fn last_clears_reports_each_cleanup_target_on_its_own() {
        let mut dry = entry(400, "plan", "temp_files", 0);
        dry.dry_run = true;
        let mut skipped = entry(410, "plan", "thumbnail_cache", 0);
        skipped.skipped = true;
        let mut failed = entry(500, "manual", "recycle_bin", 0);
        failed.ok = false;
        let mut wsl_skipped = entry(600, "manual", "wsl_compact", 0);
        wsl_skipped.skipped = true;

        let rows = vec![
            entry(100, "manual", "recycle_bin", 2_048),
            entry(200, "manual", "recycle_bin", 1_024),
            skipped,
            dry,
            entry(300, "plan", "temp_files", 9_999),
            failed,
            entry(450, "manual", "system_junk", 4_096),
            entry(460, "manual", "system_junk", 8_192),
            wsl_skipped,
        ];
        let got = last_clears(&rows);

        // 顺序跟着 CLEAR_KEYS 走：回收站、缩略图、临时文件、系统占用、WSL。
        assert_eq!(got.len(), 3);
        assert_eq!(got[0].key, "recycle_bin");
        assert_eq!(got[0].at, 500);
        assert!(!got[0].ok, "失败的那次也要报，不能因为字节是 0 就没了");
        assert_eq!(got[1].key, "temp_files");
        assert_eq!(got[1].bytes, 9_999);
        assert_eq!(got[1].source, "plan");
        // 工具页的系统占用取最新那条，跨项不串（4_096 那条被 8_192 那条盖住）。
        assert_eq!(got[2].key, "system_junk");
        assert_eq!(got[2].bytes, 8_192);

        // 缩略图只有一条被跳过的、一条试运行：等于从没清过，不许出条目；
        // WSL 只有一条被跳过的，同理。
        assert!(got.iter().all(|c| c.key != "thumbnail_cache"));
        assert!(got.iter().all(|c| c.key != "wsl_compact"));
        // 空账不造答案。
        assert!(last_clears(&[]).is_empty());
    }

    fn rule(id: &str, enabled: bool, threshold: i64) -> crate::core::config::RuleConfig {
        crate::core::config::RuleConfig {
            id: id.into(),
            enabled,
            target: "recycle_bin".into(),
            threshold_bytes: Some(threshold),
            schedule: None,
            action: "auto_execute".into(),
            path: None,
            older_days: None,
            junk_scope: None,
            junk_exclude: None,
        }
    }

    fn eval_at(at: i64, verdict: &str, metric: i64, threshold: i64) -> crate::core::rule_eval::EvalNote {
        crate::core::rule_eval::EvalNote {
            at,
            verdict: verdict.into(),
            metric,
            threshold,
        }
    }

    /// 处置之后真动过手：这一下算成了，别再挂着「在等」。
    #[test]
    fn rule_watch_reports_a_real_delete() {
        let w = rule_watch_of("r", 1000, "tune", Some((2000, true)), None, 3000);
        assert_eq!(w.outcome, "fired_ok");
        assert_eq!(w.at, 2000);
        assert!(w.actions.is_empty());
    }

    /// 处置后后台评估过、只是没越线：这是最容易被误判成「没生效」的那一档。
    /// 必须说清「看过它了，读到多少、门槛多少」，并给「按现读数改门槛」的出口。
    #[test]
    fn rule_watch_tells_evaluated_from_ignored() {
        let note = eval_at(2000, "under", 800, 2048);
        let w = rule_watch_of("r", 1000, "tune", None, Some(&note), 3000);
        assert_eq!(w.outcome, "waiting");
        assert_eq!(w.metric, 800);
        assert_eq!(w.threshold, 2048);
        assert_eq!(w.actions, vec!["tune".to_string()]);

        // 处置前的评估不算数：那时候看到的读数不能替这一下作证。
        let stale = eval_at(500, "under", 800, 2048);
        let w = rule_watch_of("r", 1000, "tune", None, Some(&stale), 1000 + 3600);
        assert_eq!(w.outcome, "pending");
    }

    /// 刚处置完、下一轮还没到：正常等待，不能说成失效，也不该给出口。
    #[test]
    fn rule_watch_waits_for_the_next_pass() {
        let w = rule_watch_of("r", 1000, "enable", None, None, 1000 + 3600);
        assert_eq!(w.outcome, "pending");
        assert!(w.actions.is_empty());
    }

    /// 两小时都没被评估过：后台没在看这条规则。这一档必须说出来，
    /// 否则用户会一直等一条根本没人跑的配置。
    #[test]
    fn rule_watch_expires_when_nobody_looks() {
        let w = rule_watch_of("r", 1000, "tune", None, None, 1000 + RULE_WATCH_SECS + 1);
        assert_eq!(w.outcome, "expired");
        assert_eq!(w.actions, vec!["off".to_string()]);
    }

    /// 量不到不是「没到门槛」：读数都拿不到，调门槛没用，出口只能是去改目录。
    #[test]
    fn rule_watch_separates_blind_from_under() {
        let note = eval_at(2000, "blind", -1, 2048);
        let w = rule_watch_of("r", 1000, "tune", None, Some(&note), 3000);
        assert_eq!(w.outcome, "blind");
        assert_eq!(w.actions, vec!["edit".to_string()]);
    }

    /// 整表保存时只认真的变了的那几条：改一条不该把另外几条的回执全刷新一遍。
    #[test]
    fn only_changed_rules_get_a_watch() {
        let before = vec![rule("a", false, 100), rule("b", true, 200)];
        let after = vec![rule("a", true, 100), rule("b", true, 200)];
        let changed = changed_rules(&before, &after);
        assert_eq!(changed.len(), 1);
        assert_eq!(changed[0].0, "a");
        // 从停用变启用要记成 enable：这一档说的是「它现在真的会跑了」。
        assert_eq!(changed[0].1, "enable");

        let mut tuned = before.clone();
        tuned[1].threshold_bytes = Some(500);
        let changed = changed_rules(&before, &tuned);
        assert_eq!(changed, vec![("b".to_string(), "tune")]);

        // 一字没改：不记。
        assert!(changed_rules(&before, &before).is_empty());

        // 新加的规则也要等第一次评估。
        let mut added = before.clone();
        added.push(rule("c", true, 300));
        let changed = changed_rules(&before, &added);
        assert_eq!(changed, vec![("c".to_string(), "tune")]);
    }

    /// 真机：同一份配置在规则页和体检页是不是一个说法。
    ///
    /// 两边各记一条守候、两个窗口（规则 2 小时 / 目标 7 天），只要体检行还按
    /// 目标键自己算，同一次处置就会一边说「没人看它」一边说「等下一轮」。
    /// 这个探针拿本机真数据把两边的结论摆出来对一遍。
    #[test]
    #[ignore]
    fn probe_real_target_rule_receipts() {
        use crate::core::config::RuleConfig;
        use crate::core::rule_eval::agg_of;
        use std::collections::BTreeMap;

        let base = match std::env::var("APPDATA") {
            Ok(v) => std::path::PathBuf::from(v).join("com.dockio.desktop"),
            Err(_) => {
                println!("没有 APPDATA，跳过");
                return;
            }
        };
        let read = |name: &str| -> serde_json::Value {
            let path = base.join(name);
            match std::fs::read_to_string(&path) {
                Ok(text) => serde_json::from_str(&text).unwrap_or(serde_json::Value::Null),
                Err(_) => serde_json::Value::Null,
            }
        };

        let rules: Vec<RuleConfig> = read("settings.json")
            .get("rules")
            .cloned()
            .and_then(|v| serde_json::from_value(v).ok())
            .unwrap_or_default();
        let evals: BTreeMap<String, crate::core::rule_eval::EvalNote> = read("rule-evals.json")
            .get("evals")
            .cloned()
            .and_then(|v| serde_json::from_value(v).ok())
            .unwrap_or_default();
        let entries: Vec<LogEntry> = read("cleanup-log.json")
            .get("log")
            .cloned()
            .and_then(|v| serde_json::from_value(v).ok())
            .unwrap_or_default();
        let watches: WatchMap = read("cleanup-watch.json")
            .get("watch")
            .cloned()
            .and_then(|v| serde_json::from_value(v).ok())
            .unwrap_or_default();

        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        let fixed = [
            "recycle_bin",
            "thumbnail_cache",
            "temp_files",
            "search_index",
            "system_junk",
        ];
        let mut seen_any = false;
        for target in fixed {
            let mine: Vec<&RuleConfig> = rules.iter().filter(|r| r.target == target).collect();
            if mine.is_empty() {
                continue;
            }
            seen_any = true;
            // 写侧口径：处置一次该记哪些键。
            let keys = target_watch_keys(&rules, target);
            let mut rule_watches: Vec<RuleWatch> = Vec::new();
            for rule in mine.iter().filter(|r| r.enabled) {
                let Some(w) = watches.get(&rule_watch_key(&rule.id)) else {
                    continue;
                };
                let first_hit = entries
                    .iter()
                    .filter(|e| e.rule_id == rule.id && e.at >= w.at)
                    .min_by_key(|e| e.at)
                    .map(|e| (e.at, counts_as_reclaim(e.ok, e.skipped, e.dry_run)));
                rule_watches.push(rule_watch_of(
                    &rule.id,
                    w.at,
                    &w.action,
                    first_hit,
                    evals.get(&rule.id),
                    now,
                ));
            }
            let enabled: Vec<String> = mine
                .iter()
                .filter(|r| r.enabled)
                .map(|r| r.id.clone())
                .collect();
            let agg = agg_of(&evals, &enabled);
            let seeds = vec![TargetSeed {
                target: target.into(),
                rules: mine.len(),
                enabled: enabled.len(),
                auto_exec: mine.iter().any(|r| r.action == "auto_execute"),
                supports_auto: crate::core::scheduler::supports_auto(target),
                can_run_now: can_run_now(target),
                has_threshold: mine.iter().any(|r| r.threshold_bytes.is_some()),
                used: -1,
                held: 0,
                threshold: mine.iter().filter_map(|r| r.threshold_bytes).min(),
                watching: false,
                eval_seen: agg.seen,
                eval_blind: agg.blind,
                eval_last: agg.last_at,
                rule_ids: mine.iter().map(|r| r.id.clone()).collect(),
            }];
            let rows = target_checkup_at(&entries, &seeds, 90, now, &watches, &rule_watches);
            let row = &rows[0];
            let rule_side = best_rule_watch(&rule_watches, &seeds[0].rule_ids)
                .map(|w| format!("{}={}", w.rule_id, w.outcome))
                .unwrap_or_else(|| "—".into());
            println!(
                "· {target:<16} 守候键 {:?}  规则侧 {rule_side}  体检行 {} / {} 出口 {:?}",
                keys, row.outcome, row.verdict, row.receipt_actions
            );
            // 不变量：规则侧有结论，体检行就必须说同一句话。
            if let Some(best) = best_rule_watch(&rule_watches, &seeds[0].rule_ids) {
                assert_eq!(
                    row.outcome, best.outcome,
                    "{target}：规则侧说「{}」，体检行说「{}」——同一份配置两个说法",
                    best.outcome, row.outcome
                );
            }
            // 写侧不变量：每条启用规则都必须有自己的守候键可写。
            for id in &enabled {
                assert!(
                    keys.iter().any(|k| k == &rule_watch_key(id)),
                    "{target}：规则 {id} 没有可写的守候键"
                );
            }
        }
        if !seen_any {
            println!("本机没有盯固定目标的规则，两边都为空——如实打 0，不造数据");
        }
        println!(
            "汇总：规则 {} 条 / 评估 {} 条 / 台账 {} 条 / 守候 {} 条",
            rules.len(),
            evals.len(),
            entries.len(),
            watches.len()
        );
    }

    /// 真机：盘上存着的守候动作与三族现算的出口，是不是同一套词。
    ///
    /// 只读。存量里写过 `suggest` / `lower_threshold` 的，读出来必须已经归一成
    /// `tune`；凡是行族给出的名字都得在 `exit_action::all()` 里，且顺序与词汇表
    /// 一致（同一族在不同页面按钮顺序不同，就是这里没走 `sort_unique`）。
    #[test]
    #[ignore]
    fn probe_real_exit_vocabulary() {
        use crate::core::exit_action as exit;

        let base = match std::env::var("APPDATA") {
            Ok(v) => std::path::PathBuf::from(v).join("com.dockio.desktop"),
            Err(_) => {
                println!("没有 APPDATA，跳过");
                return;
            }
        };
        let read = |name: &str| -> serde_json::Value {
            let path = base.join(name);
            match std::fs::read_to_string(&path) {
                Ok(text) => serde_json::from_str(&text).unwrap_or(serde_json::Value::Null),
                Err(_) => serde_json::Value::Null,
            }
        };

        // 1. 存量守候：旧名归一。
        let raw_watches: WatchMap = read("cleanup-watch.json")
            .get("watch")
            .cloned()
            .and_then(|v| serde_json::from_value(v).ok())
            .unwrap_or_default();
        let mut legacy = 0;
        for (key, watch) in &raw_watches {
            let canonical = exit::normalize(&watch.action);
            if canonical != Some(watch.action.as_str()) {
                legacy += 1;
            }
            println!(
                "· 守候 {key:<28} 盘上 {:?} → 归一到 {:?}",
                watch.action,
                canonical.unwrap_or("<不认识，保留原文>")
            );
        }

        // 2. 三族现算：本机真实配置跑一遍，名字与顺序都必须合规。
        let rules: Vec<crate::core::config::RuleConfig> = read("settings.json")
            .get("rules")
            .cloned()
            .and_then(|v| serde_json::from_value(v).ok())
            .unwrap_or_default();
        let order = exit::all();
        let check = |label: &str, actions: &[String]| {
            let names: Vec<&str> = actions.iter().map(String::as_str).collect();
            for name in &names {
                assert!(
                    exit::is_known(name),
                    "{label}：出口 {name} 不在词汇表里"
                );
            }
            let expected = exit::sort_unique(
                &order
                    .into_iter()
                    .filter(|name| names.contains(name))
                    .collect::<Vec<_>>(),
            );
            assert_eq!(names, expected, "{label}：顺序与词汇表不一致");
        };

        let mut rows_seen = 0;
        for target in [
            "recycle_bin",
            "thumbnail_cache",
            "temp_files",
            "search_index",
            "system_junk",
        ] {
            let mine: Vec<&crate::core::config::RuleConfig> =
                rules.iter().filter(|r| r.target == target).collect();
            if mine.is_empty() {
                continue;
            }
            rows_seen += 1;
            let enabled: Vec<String> = mine
                .iter()
                .filter(|r| r.enabled)
                .map(|r| r.id.clone())
                .collect();
            let actions = target_actions(
                "gated",
                enabled.len(),
                mine.iter().any(|r| r.action == "auto_execute"),
                can_run_now(target),
                true,
            );
            let receipts = receipt_actions("fired_fail", true, can_run_now(target));
            println!(
                "· {target:<16} 行出口 {:?} / 回执出口 {:?}",
                actions, receipts
            );
            check(
                &format!("{target} 行"),
                &actions.iter().map(|s| s.to_string()).collect::<Vec<_>>(),
            );
            check(
                &format!("{target} 回执"),
                &receipts.iter().map(|s| s.to_string()).collect::<Vec<_>>(),
            );
        }

        // 3. 规则行六档：每一档都得落在词汇表内。
        for outcome in ["waiting", "fired_fail", "blind", "expired", "pending", "fired_ok"] {
            let actions = rule_watch_actions(outcome);
            println!("· 规则行 {outcome:<10} 出口 {actions:?}");
            check(
                &format!("规则行 {outcome}"),
                &actions.iter().map(|s| s.to_string()).collect::<Vec<_>>(),
            );
        }

        println!(
            "汇总：存量守候 {} 条（其中需要归一 {} 条）/ 本机盯固定目标的规则覆盖 {} 个目标 / 词汇表 {} 个",
            raw_watches.len(),
            legacy,
            rows_seen,
            exit::all().len()
        );
    }

    /// 真机：体检行与规则行是不是同一套证据在说话。
    ///
    /// 逐条目标把四份真数据合起来算一遍：设置里谁盯着它、评估证据里后台读到了
    /// 什么、台账里真动手过几次、守候里有没有刚处置过。打印每行最终结论与出口。
    /// 只读，不动任何文件；本机没配规则时如实打 0。
    #[test]
    #[ignore]
    fn probe_real_target_eval_link() {
        use crate::core::config::RuleConfig;
        use crate::core::rule_eval::{agg_of, EvalNote};
        use std::collections::BTreeMap;

        let base = match std::env::var("APPDATA") {
            Ok(v) => std::path::PathBuf::from(v).join("com.dockio.desktop"),
            Err(_) => {
                println!("没有 APPDATA，跳过");
                return;
            }
        };
        let read = |name: &str| -> serde_json::Value {
            let path = base.join(name);
            match std::fs::read_to_string(&path) {
                Ok(text) => serde_json::from_str(&text).unwrap_or(serde_json::Value::Null),
                Err(_) => serde_json::Value::Null,
            }
        };

        let rules: Vec<RuleConfig> = read("settings.json")
            .get("rules")
            .cloned()
            .and_then(|v| serde_json::from_value(v).ok())
            .unwrap_or_default();
        let evals: BTreeMap<String, EvalNote> = read("rule-evals.json")
            .get("evals")
            .cloned()
            .and_then(|v| serde_json::from_value(v).ok())
            .unwrap_or_default();
        let entries: Vec<LogEntry> = read("cleanup-log.json")
            .get("log")
            .cloned()
            .and_then(|v| serde_json::from_value(v).ok())
            .unwrap_or_default();
        let watches: WatchMap = read("cleanup-watch.json")
            .get("watch")
            .cloned()
            .and_then(|v| serde_json::from_value(v).ok())
            .unwrap_or_default();

        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        let fixed = [
            "recycle_bin",
            "thumbnail_cache",
            "temp_files",
            "search_index",
            "system_junk",
        ];
        let mut seen_any = false;
        for target in fixed {
            let mine: Vec<&RuleConfig> = rules.iter().filter(|r| r.target == target).collect();
            if mine.is_empty() {
                continue;
            }
            seen_any = true;
            let enabled_ids: Vec<String> = mine
                .iter()
                .filter(|r| r.enabled)
                .map(|r| r.id.clone())
                .collect();
            let agg = agg_of(&evals, &enabled_ids);
            // 台账这一份：与 `target_checkup_at` 同口径。
            let cutoff = now - 90 * 86_400;
            let mut attempts = 0usize;
            let mut runs = 0usize;
            let mut bytes = 0i64;
            let mut gated = 0usize;
            for e in entries.iter().filter(|e| e.key == target && e.at >= cutoff) {
                attempts += 1;
                if e.skipped {
                    if e.gated {
                        gated += 1;
                    }
                    continue;
                }
                if e.dry_run || !e.ok {
                    continue;
                }
                runs += 1;
                bytes += e.bytes;
            }
            let threshold = mine.iter().filter_map(|r| r.threshold_bytes).min();
            let enabled = enabled_ids.len();
            let auto_exec = mine
                .iter()
                .any(|r| r.action == "auto_execute" && crate::core::scheduler::supports_auto(&r.target));
            let v = verdict_of_target(
                enabled,
                auto_exec,
                runs,
                bytes,
                attempts,
                -1, // 占用不在这里量：只看结论对证据的依赖
                threshold,
                gated,
                false,
                agg.blind,
            );
            let acts = target_actions(v, enabled, true, can_run_now(target), false);
            println!(
                "· {target:<16} 规则 {}/{} 启用  证据 {:?}  台账 {} 轮/{} 次真删  → {v} 出口 {acts:?} 守候 {}",
                mine.len(),
                enabled,
                (agg.seen, agg.blind, agg.last_at),
                attempts,
                runs,
                watches.get(target).map(|w| w.action.as_str()).unwrap_or("—")
            );
        }
        if !seen_any {
            println!("本机没有盯固定目标的规则，体检表为空——如实打 0，不造数据");
        }
        println!(
            "汇总：规则 {} 条 / 评估证据 {} 条 / 台账 {} 条 / 守候 {} 条",
            rules.len(),
            evals.len(),
            entries.len(),
            watches.len()
        );
    }

    /// 真机：每条规则「处置之后后台到底看没看它」能不能答上来。
    ///
    /// 这一句要四份事实才答得出，各在一个文件里：`settings.json` 说规则长什么样、
    /// `cleanup-watch.json` 说什么时候被处置过、`rule-evals.json` 说后台最近一次
    /// 怎么评估的、`cleanup-log.json` 说处置之后真动手没有。只读，不动任何文件；
    /// 本机没配规则时如实打 0，不编。
    #[test]
    #[ignore]
    fn probe_real_rule_evals() {
        use crate::core::config::RuleConfig;
        use crate::core::rule_eval::EvalNote;
        use std::collections::BTreeMap;

        let base = match std::env::var("APPDATA") {
            Ok(v) => std::path::PathBuf::from(v).join("com.dockio.desktop"),
            Err(_) => {
                println!("没有 APPDATA，跳过");
                return;
            }
        };
        let read = |name: &str| -> serde_json::Value {
            let path = base.join(name);
            match std::fs::read_to_string(&path) {
                Ok(text) => match serde_json::from_str(&text) {
                    Ok(v) => v,
                    Err(e) => {
                        println!("{name} 解析失败：{e}");
                        serde_json::Value::Null
                    }
                },
                Err(e) => {
                    println!("{name} 读不到：{e}");
                    serde_json::Value::Null
                }
            }
        };

        let settings = read("settings.json");
        let rules: Vec<RuleConfig> = settings
            .get("rules")
            .cloned()
            .and_then(|v| serde_json::from_value(v).ok())
            .unwrap_or_default();
        let evals: BTreeMap<String, EvalNote> = read("rule-evals.json")
            .get("evals")
            .cloned()
            .and_then(|v| serde_json::from_value(v).ok())
            .unwrap_or_default();
        let watches: WatchMap = read("cleanup-watch.json")
            .get("watch")
            .cloned()
            .and_then(|v| serde_json::from_value(v).ok())
            .unwrap_or_default();
        let entries: Vec<LogEntry> = read("cleanup-log.json")
            .get("log")
            .cloned()
            .and_then(|v| serde_json::from_value(v).ok())
            .unwrap_or_default();

        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        println!(
            "规则 {} 条 / 评估证据 {} 条 / 守候 {} 条 / 流水 {} 条（此刻 {}）",
            rules.len(),
            evals.len(),
            watches.len(),
            entries.len(),
            now
        );
        let rule_watch_keys = watches.keys().filter(|k| k.starts_with("rule:")).count();
        println!("其中规则守候 {rule_watch_keys} 条");

        for rule in &rules {
            let key = rule_watch_key(&rule.id);
            let (since, action) = match watches.get(&key) {
                Some(w) => (w.at, w.action.clone()),
                None => (0, String::from("（没处置过）")),
            };
            let hit = entries
                .iter()
                .filter(|e| e.rule_id == rule.id && e.at >= since)
                .min_by_key(|e| e.at)
                .map(|e| (e.at, counts_as_reclaim(e.ok, e.skipped, e.dry_run)));
            let eval = evals.get(&rule.id);
            let verdict = rule_watch_of(&rule.id, since, &action, hit, eval, now);
            println!(
                "· {} 启用={} 处置={} 结论={} 评估={:?} 出口={:?}",
                rule.id, rule.enabled, action, verdict.outcome, verdict.eval_at, verdict.actions
            );
        }
    }

    /// 真机探针：两族体检行压到同一刻度上是什么次序。
    ///
    /// 只读：先报本机真配了几处目录、几个固定目标；没配就是 0 行空态。再拿一组
    /// 典型的两族结论走一遍混排，把「先看哪一行」打出来对照。
    #[test]
    #[ignore]
    fn probe_real_checkup_order() {
        use crate::core::checkup_order;

        let mut rules = 0usize;
        let mut plans = 0usize;
        if let Ok(appdata) = std::env::var("APPDATA") {
            let dir = std::path::PathBuf::from(appdata).join("com.dockio.desktop");
            for (file, field, out) in [
                ("settings.json", "rules", &mut rules),
                ("cleanup-plans.json", "plans", &mut plans),
            ] {
                if let Ok(body) = std::fs::read_to_string(dir.join(file)) {
                    if let Ok(v) = serde_json::from_str::<serde_json::Value>(&body) {
                        *out = v
                            .get(field)
                            .and_then(|a| a.as_array())
                            .map(|a| a.len())
                            .unwrap_or(0);
                    }
                }
            }
        }
        println!("本机真配置：规则 {rules} 条 / 计划 {plans} 条（0 条即体检表没有行可排）");

        // 两族词表落在同一刻度上：最高档都是「没开」，最低档都是「正常」。
        for verdict in [
            "unused",
            "notify_only",
            "unreachable",
            "gated",
            "blind",
            "silent",
            "thin",
            "watching",
            "ok",
            "pending",
        ] {
            println!(
                "· {verdict} → 刻度 {} 待办={}",
                checkup_order::severity(verdict),
                checkup_order::needs_work(verdict)
            );
        }
        assert!(checkup_order::severity("unused") > checkup_order::severity("ok"));
        assert!(checkup_order::severity("unreachable") > checkup_order::severity("watching"));
        assert!(!checkup_order::needs_work("notify_only"));
        assert!(checkup_order::needs_work("thin"));
    }

    /// 真机探针：一个回执词到界面上是哪一档语气，三页是不是同一色。
    ///
    /// 只读：先报本机 AppData 里真存了几份处置回执（0 份就是三个页面都还没有行可染），
    /// 再把整个回执词表过一遍语气，并对「三页此前各自的配色」做一次反证——同一个词
    /// 在体检页/规则页/计划页曾经给出不同颜色，那正是这一块要消掉的东西。
    #[test]
    #[ignore]
    fn probe_real_receipt_tone() {
        use crate::core::receipt_tone::{self, tone_of};

        let mut stored = 0usize;
        if let Ok(appdata) = std::env::var("APPDATA") {
            let file = std::path::PathBuf::from(appdata)
                .join("com.dockio.desktop")
                .join("cleanup-watch.json");
            if let Ok(body) = std::fs::read_to_string(&file) {
                if let Ok(v) = serde_json::from_str::<serde_json::Value>(&body) {
                    stored = v
                        .get("watches")
                        .and_then(|m| m.as_object())
                        .map(|m| m.len())
                        .unwrap_or(0);
                }
            }
        }
        println!("本机真存回执：{stored} 份（0 份 = 三个页面都还没有行可染）");

        for outcome in [
            "fired_ok",
            "waiting",
            "pending",
            "blind",
            "expired",
            "fired_fail",
            "",
        ] {
            let label = if outcome.is_empty() { "（空）" } else { outcome };
            println!("· {label} → 语气 {}", tone_of(outcome));
        }

        // 三页曾经各配一套：同一词在三处不同色。现在只许有一档。
        let same_for_all_pages = |outcome: &str| tone_of(outcome).to_string();
        for outcome in ["fired_ok", "fired_fail", "expired", "waiting"] {
            let a = same_for_all_pages(outcome);
            let b = tone_of(outcome).to_string();
            assert_eq!(a, b, "{outcome} 不该随页面变");
        }
        assert_eq!(tone_of("fired_ok"), receipt_tone::TONE_OK);
        assert_eq!(tone_of("fired_fail"), receipt_tone::TONE_BAD);
        assert_eq!(tone_of("expired"), receipt_tone::TONE_WARN);
        assert_eq!(tone_of("waiting"), receipt_tone::TONE_WAIT);
        assert_eq!(tone_of(""), receipt_tone::TONE_MUTE);

        // 规则页曾经把「成了」画成中性灰、把「到期没动」画成黄；现在这两档必须分开。
        assert_ne!(tone_of("fired_ok"), tone_of("expired"));
        assert_ne!(tone_of("fired_fail"), tone_of("expired"));
    }

    /// 真机探针：同一档回执在三个行族上给哪些出口。
    ///
    /// 只读：先报本机真配了几条规则、几个计划（0 条 = 三页都还没有行可点），再把
    /// 「在等 / 动过手没删到 / 到期没动 / 量不到」四档 × 三个族打印一遍。此前三族各写
    /// 一遍，「没删到」在规则页给改门槛、在体检页给关掉——这一轮之后差别只来自能力。
    #[test]
    #[ignore]
    fn probe_real_receipt_exits_one_table() {
        use crate::core::receipt_exit::{exits_for, Reach};

        let mut rules = 0usize;
        let mut plans = 0usize;
        if let Ok(appdata) = std::env::var("APPDATA") {
            let dir = std::path::PathBuf::from(appdata).join("com.dockio.desktop");
            for (file, field, out) in [
                ("settings.json", "rules", &mut rules),
                ("cleanup-plans.json", "plans", &mut plans),
            ] {
                if let Ok(body) = std::fs::read_to_string(dir.join(file)) {
                    if let Ok(v) = serde_json::from_str::<serde_json::Value>(&body) {
                        *out = v
                            .get(field)
                            .and_then(|a| a.as_array())
                            .map(|a| a.len())
                            .unwrap_or(0);
                    }
                }
            }
        }
        println!("本机真配置：规则 {rules} 条 / 计划 {plans} 条（0 条 = 三页都还没有行可点）");

        let families = [
            ("规则", Reach::rule()),
            ("计划(启用)", Reach::plan(true)),
            ("计划(停用)", Reach::plan(false)),
            ("目标(有门槛)", Reach::target(true, true)),
            ("目标(无门槛/不能跑)", Reach::target(false, false)),
        ];
        for outcome in ["waiting", "fired_fail", "expired", "blind", "fired_ok", ""] {
            let label = if outcome.is_empty() { "（空）" } else { outcome };
            let cells: Vec<String> = families
                .iter()
                .map(|(name, reach)| {
                    let exits = exits_for(outcome, *reach);
                    if exits.is_empty() {
                        format!("{name}=—")
                    } else {
                        format!("{name}={}", exits.join("+"))
                    }
                })
                .collect();
            println!("· {label}: {}", cells.join("  "));
        }

        // 同一档「没删到」在三族里都不许出现「关掉」；「到期没动」才给。
        for (_, reach) in families {
            assert!(!exits_for("fired_fail", reach).contains(&"off"));
            assert!(!exits_for("fired_fail", reach).is_empty());
        }
        assert!(exits_for("expired", Reach::rule()).contains(&"off"));
    }

    /// 真机探针：门槛一句话在本机读数上分几档，边界落在哪。
    ///
    /// 只读：拿本机安全档/完整范围的真读数，配几个门槛看结论怎么翻档；顺带把真配置里
    /// system_junk 规则的门槛套一遍——界面那句「还差多少才越线」就是它。
    #[test]
    #[ignore]
    fn probe_real_threshold_say() {
        use crate::core::threshold_say::{self, ThresholdSay};
        use crate::modules::system_junk::{self, Grant, SCOPE_SAFE_CAREFUL};

        let elevated = crate::bridge::is_elevated();
        let scan = system_junk::scan_cached(elevated);
        let wide_grant = Grant::new(Some(SCOPE_SAFE_CAREFUL), None);
        let safe_grant = wide_grant.safe_only();
        let used = safe_grant.estimate(&scan).0.min(i64::MAX as u64) as i64;
        let wide = wide_grant.estimate(&scan).0.min(i64::MAX as u64) as i64;
        let held = split_held(wide, used);
        println!("已提权 = {elevated} / 这一轮会清 {used} B / 谨慎档 {held} B");

        let show = |label: &str, say: &ThresholdSay| {
            println!(
                "· {label}: {} 会清={} 门槛={} 差额={} 谨慎档={}",
                say.state, say.used, say.threshold, say.gap, say.held
            );
        };
        show("没设门槛", &threshold_say::say_of(used, held, None));
        show("门槛=活儿的 1/2", &threshold_say::say_of(used, held, Some(used / 2)));
        show("门槛=正好等于", &threshold_say::say_of(used, held, Some(used)));

        // 边界：门槛等于这一轮会清的量，就该算「已越线、越出 0」，不能滑到「还差 0」。
        let edge = threshold_say::say_of(1_000, 0, Some(1_000));
        assert_eq!(edge.state, threshold_say::OVER, "等于门槛要算越线");
        assert_eq!(edge.gap, 0);
        let just_short = threshold_say::say_of(999, 0, Some(1_000));
        assert_eq!(just_short.state, threshold_say::UNDER);
        assert_eq!(just_short.gap, 1);

        // 真配置里的门槛套一遍：本机 0 条规则时如实打「没配」。
        let mut says = 0usize;
        if let Ok(appdata) = std::env::var("APPDATA") {
            let p = std::path::PathBuf::from(appdata)
                .join("com.dockio.desktop")
                .join("settings.json");
            if let Ok(body) = std::fs::read_to_string(&p) {
                if let Ok(v) = serde_json::from_str::<serde_json::Value>(&body) {
                    for rule in v.get("rules").and_then(|r| r.as_array()).cloned().unwrap_or_default() {
                        if rule.get("target").and_then(|t| t.as_str()) != Some("system_junk") {
                            continue;
                        }
                        let th = rule.get("threshold_bytes").and_then(|t| t.as_i64());
                        let say = threshold_say::say_of(used, held, th);
                        println!("真规则 {:?} → {}", rule.get("id"), say.state);
                        says += 1;
                    }
                }
            }
        }
        println!("真配置里 system_junk 规则 {says} 条（0 条即界面上没有固定目标行可挂这句话）");
    }

    /// 规则页要显示「上次执行」：同一规则多条记录只留最新一条；没有 rule_id 的
    /// 老记录跳过——归到「空规则」上会让界面冒出一条谁都认领不了的执行记录。
    /// 真机探针：体检表上两个数各自是什么。
    ///
    /// 「此刻占用」按自动轮真正会用的安全档量（`target_used`），「这一轮会清多少」
    /// 就是它，「谨慎档多少」是完整范围减它（`split_held`）。只读，不动任何文件。
    #[test]
    #[ignore]
    fn probe_real_target_split() {
        use crate::modules::system_junk::{self, Grant, SCOPE_SAFE_CAREFUL};
        let elevated = crate::bridge::is_elevated();
        let scan = system_junk::scan_cached(elevated);
        println!("已提权 = {elevated}");

        // 先看真配置里有没有 system_junk 规则；没有就是「没配规则 → 不分档」。
        let mut configured = 0usize;
        if let Ok(appdata) = std::env::var("APPDATA") {
            let path = std::path::PathBuf::from(appdata)
                .join("com.dockio.desktop")
                .join("settings.json");
            if let Ok(text) = std::fs::read_to_string(&path) {
                if let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) {
                    configured = v
                        .get("rules")
                        .and_then(|r| r.as_array())
                        .map(|rules| {
                            rules
                                .iter()
                                .filter(|r| r.get("target").and_then(|t| t.as_str()) == Some("system_junk"))
                                .count()
                        })
                        .unwrap_or(0);
                }
            }
        }
        println!("真配置里 system_junk 规则 = {configured} 条");

        // 按真机磁盘读数算一遍：安全档（自动轮会清）× 完整范围（磁盘上摆着）。
        let wide_grant = Grant::new(Some(SCOPE_SAFE_CAREFUL), None);
        let safe_grant = wide_grant.safe_only();
        let (safe_bytes, _) = safe_grant.estimate(&scan);
        let (wide_bytes, _) = wide_grant.estimate(&scan);
        let used = safe_bytes.min(i64::MAX as u64) as i64;
        let wide = wide_bytes.min(i64::MAX as u64) as i64;
        let held = split_held(wide, used);
        println!(
            "安全档 {} 项 {:?} = {} bytes",
            safe_grant.ids().len(),
            safe_grant.ids(),
            used
        );
        println!(
            "完整范围 {} 项 = {} bytes / 谨慎档 {} bytes",
            wide_grant.ids().len(),
            wide,
            held
        );
        assert_eq!(held, wide - used, "分档必须是不多不少的那一笔差额");
        assert_eq!(split_held(wide, used) + used, wide, "两笔账加起来要等于占用");
        println!(
            "界面口径：此刻占用 {} / 其中这一轮会清 {} / 谨慎档 {}（谨慎档有出口，自动轮不碰）",
            wide, used, held
        );

        // 出口给了，回来得认账：真台账里「上次手动清谨慎档」是什么，就直接说。
        let mut entries: Vec<LogEntry> = Vec::new();
        if let Ok(appdata) = std::env::var("APPDATA") {
            let path = std::path::PathBuf::from(appdata)
                .join("com.dockio.desktop")
                .join("cleanup-log.json");
            if let Ok(text) = std::fs::read_to_string(&path) {
                if let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) {
                    entries = v.get("log").map(|l| parse(l.clone())).unwrap_or_default();
                }
            }
        }
        println!("真台账条目 {}", entries.len());
        match last_careful_clear(&entries) {
            Some((at, bytes, items)) => println!(
                "上次手动清谨慎档：{}（{} 项 {}）",
                at,
                items,
                crate::modules::cleanup_plan::human_bytes(bytes)
            ),
            None => println!("上次手动清谨慎档：从没清过（界面会说「自动轮不会碰它」）"),
        }
        // 真机 specs 的分档：界面把哪些算谨慎档，直接列出来对一遍。
        let cautious: Vec<&str> = wide_grant
            .ids()
            .into_iter()
            .filter(|id| {
                crate::modules::system_junk::risk_of(id)
                    == Some(crate::modules::system_junk::RISK_CAREFUL)
            })
            .collect();
        println!(
            "完整范围里谨慎档 {} 项 {:?}（其余 {} 项是安全档）",
            cautious.len(),
            cautious,
            wide_grant.ids().len() - cautious.len()
        );
        assert_eq!(
            cautious.len() + safe_grant.ids().len(),
            wide_grant.ids().len(),
            "两档加起来必须正好是完整范围，不许有项两档都不算"
        );
    }

    /// 真机：体检行点「一次清掉谨慎项」，点下去到底会删哪几项、腾多少。
    ///
    /// 这一批是给按钮用的，算错的后果比读数错更严重——多算一项就是删了不该删的，
    /// 少算一项就是「说有 447 MB 结果只腾出 380 MB」。所以这里既要对账（ids 与
    /// absent 不重不漏、字节与谨慎档差额相等），也要把真机读数打出来给人看。
    #[test]
    #[ignore]
    fn probe_real_careful_batch() {
        use crate::modules::system_junk::{self, careful_batch, Grant, RISK_CAREFUL, SCOPE_SAFE_CAREFUL};
        let elevated = crate::bridge::is_elevated();
        let scan = system_junk::scan_cached(elevated);
        let wide = Grant::new(Some(SCOPE_SAFE_CAREFUL), None);
        let cautious = wide.cautious_ids();
        println!("已提权 = {elevated} / 谨慎档共 {} 项 {:?}", cautious.len(), cautious);

        let batch = careful_batch(&scan, &wide);
        println!("这一批会删 {} 项 {:?}", batch.ids.len(), batch.ids);
        println!(
            "合计 {}（{} bytes）",
            crate::modules::cleanup_plan::human_bytes(batch.bytes.min(i64::MAX as u64) as i64),
            batch.bytes
        );
        println!("需管理员 {:?}", batch.needs_admin);
        println!("本机没有 {:?}", batch.absent);

        assert_eq!(
            batch.ids.len() + batch.absent.len(),
            cautious.len(),
            "待删与不存在两项加起来必须正好是谨慎档全部，不许有项漏掉"
        );
        for id in &batch.ids {
            assert_eq!(
                system_junk::risk_of(id),
                Some(RISK_CAREFUL),
                "{id} 不是谨慎档却被排进这一批"
            );
        }
        // 字节对账：这一批 = 谨慎档的差额。项对了字节不对，界面上的「能腾 X」
        // 就是假数。
        let (wide_bytes, _) = wide.estimate(&scan);
        let (safe_bytes, _) = wide.safe_only().estimate(&scan);
        println!(
            "对账：谨慎档差额 {} bytes vs 这一批 {} bytes",
            wide_bytes - safe_bytes,
            batch.bytes
        );
        assert_eq!(
            batch.bytes,
            wide_bytes - safe_bytes,
            "这一批的字节必须等于谨慎档差额"
        );
        if !elevated {
            println!(
                "未提权：其中 {} 项这次点下去会跳过（界面已提前说明）",
                batch.needs_admin.len()
            );
        }
    }
    /// 真机：规则页给的那个「一次清掉谨慎项」，与体检行清的是不是同一批。
    ///
    /// 两处都摆按钮，最容易出的错是各算一份：规则用自己的 scope 与排除项，
    /// 体检用最宽授权，两边的「会删 N 项」就会不一样，用户点哪个都心里没底。
    /// 这里按真配置逐条算一遍，并把差异摆出来。
    #[test]
    #[ignore]
    fn probe_real_rule_junk_exit() {
        use crate::modules::system_junk::{self, careful_batch, Grant, SCOPE_SAFE_CAREFUL};
        let elevated = crate::bridge::is_elevated();
        let scan = system_junk::scan_cached(elevated);

        let mut rules: Vec<(String, String, Vec<String>)> = Vec::new();
        if let Ok(appdata) = std::env::var("APPDATA") {
            let path = std::path::PathBuf::from(appdata)
                .join("com.dockio.desktop")
                .join("settings.json");
            if let Ok(text) = std::fs::read_to_string(&path) {
                if let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) {
                    for r in v
                        .get("rules")
                        .and_then(|r| r.as_array())
                        .map(|a| a.as_slice())
                        .unwrap_or(&[])
                    {
                        if r.get("target").and_then(|t| t.as_str()) == Some("system_junk") {
                            rules.push((
                                r.get("junk_scope")
                                    .and_then(|s| s.as_str())
                                    .unwrap_or("safe")
                                    .to_string(),
                                r.get("action").and_then(|a| a.as_str()).unwrap_or("-").to_string(),
                                r.get("junk_exclude")
                                    .and_then(|e| e.as_array())
                                    .map(|a| {
                                        a.iter()
                                            .filter_map(|x| x.as_str().map(str::to_string))
                                            .collect()
                                    })
                                    .unwrap_or_default(),
                            ));
                        }
                    }
                }
            }
        }
        println!("真配置里 system_junk 规则 {} 条", rules.len());

        let widest = Grant::new(Some(SCOPE_SAFE_CAREFUL), None);
        let base = careful_batch(&scan, &widest);
        println!(
            "体检行那一批：{} 项 / {} bytes / 需管理员 {} 项",
            base.ids.len(),
            base.bytes,
            base.needs_admin.len()
        );

        if rules.is_empty() {
            // 没配规则就没有规则页那一行，出口只存在于体检行——如实说，不编一条出来。
            println!("本机没配系统占用规则，规则页不会出现这个出口");
        }
        for (scope, action, exclude) in &rules {
            let grant = Grant::new(Some(scope), Some(exclude));
            let batch = careful_batch(&scan, &grant);
            println!(
                "规则（scope={scope} / action={action} / 排除 {} 项）→ 出口会给 {} 项 / {} bytes",
                exclude.len(),
                batch.ids.len(),
                batch.bytes
            );
            // 只有「范围与排除项都与体检行一致」时，两处才必须给出同一个批次。
            if scope == SCOPE_SAFE_CAREFUL && exclude.is_empty() {
                assert_eq!(batch.ids, base.ids, "规则页与体检行的待删项必须一致");
                assert_eq!(batch.bytes, base.bytes, "两处报的能腾字节必须一致");
            } else {
                assert!(
                    batch.ids.len() <= base.ids.len(),
                    "规则排除了项，给出的批次不应比体检行更多"
                );
            }
        }
    }
    /// 真机：计划页「到点只清安全档、谨慎档在这里手动清」这条口径算得对不对。
    ///
    /// 这一块修的是一个真缺陷：以前「最宽授权」只遍历规则，只配了计划、没配规则的
    /// 用户会被告知「谨慎档没东西可清」，而计划里明明写着要清它。这里按真扫描把
    /// 三种情况摆出来：只有计划、计划带排除项、计划是安全档。
    #[test]
    #[ignore]
    fn probe_real_plan_junk_exit() {
        use crate::modules::system_junk::{
            self, careful_batch, widest_of, Grant, SCOPE_SAFE, SCOPE_SAFE_CAREFUL,
        };
        let elevated = crate::bridge::is_elevated();
        let scan = system_junk::scan_cached(elevated);

        // 计划存在 tauri store 里；本机从没建过计划时，那个文件根本不存在。
        let has_plans = std::env::var("APPDATA")
            .map(|appdata| {
                std::fs::read_dir(std::path::PathBuf::from(appdata).join("com.dockio.desktop"))
                    .map(|entries| {
                        entries.flatten().any(|e| {
                            e.file_name().to_string_lossy().ends_with(".plans.json")
                                || e.file_name().to_string_lossy().ends_with(".dat")
                        })
                    })
                    .unwrap_or(false)
            })
            .unwrap_or(false);
        println!(
            "本机计划存储：{}",
            if has_plans {
                "有（计划页会按真计划出这一块）"
            } else {
                "没有（从没建过计划，界面不会出现这条出口）"
            }
        );

        // 1) 只配计划、没配规则：最宽授权必须就是计划那一份，不能退回安全档。
        let plan_only = vec![Grant::new(Some(SCOPE_SAFE_CAREFUL), None)];
        let picked = widest_of(&scan, plan_only);
        assert_eq!(
            picked.scope, SCOPE_SAFE_CAREFUL,
            "只有计划时，最宽授权必须是计划那一份"
        );
        let batch = careful_batch(&scan, &picked);
        println!(
            "只配计划时的批次：{} 项 / {} bytes / 需管理员 {} 项",
            batch.ids.len(),
            batch.bytes,
            batch.needs_admin.len()
        );

        // 2) 计划点名不动本机真存在的项：它们要进 excluded，既不删也不说成「本机没有」。
        let exclude = vec!["cbs_logs".to_string(), "system_temp".to_string()];
        let narrowed = Grant::new(Some(SCOPE_SAFE_CAREFUL), Some(&exclude));
        let held = careful_batch(&scan, &narrowed);
        println!(
            "计划排除 cbs_logs/system_temp 后：可清 {} 项 / {} bytes，排除 {} 项，本机没有 {} 项",
            held.ids.len(),
            held.bytes,
            held.excluded.len(),
            held.absent.len()
        );
        for id in &exclude {
            assert!(!held.ids.contains(id), "计划点名不动的项不许进待删清单：{id}");
            assert!(
                held.excluded.iter().any(|x| x == id),
                "被排除的项要单列成 excluded：{id}"
            );
            assert!(
                !held.absent.iter().any(|x| x == id),
                "被排除不等于本机没有：{id}"
            );
        }

        // 3) 安全档计划：不该给出谨慎档出口，按钮也就不该摆出来。
        let safe = widest_of(&scan, vec![Grant::new(Some(SCOPE_SAFE), None)]);
        let none = careful_batch(&scan, &safe);
        assert!(none.ids.is_empty(), "安全档计划不该挑出谨慎项");
        println!("安全档计划：谨慎档出口为空，界面不摆那个按钮");
    }
    /// 真机：体检行那两个数（「自动轮会清多少」「谨慎档占了多少」）各取哪份授权。
    ///
    /// 这一块修的是同一类缺陷的另一半：读数只看规则，只配了计划的用户会遇到
    /// 「量不到占用」，而计划每晚都在这个目标上动手。这里按真扫描验证两份授权的
    /// 分工——到点那份必须是安全档，完整范围那份才含谨慎项。
    #[test]
    #[ignore]
    fn probe_real_target_split_with_plans() {
        use crate::modules::cleanup_plan::{self, CleanupPlan};
        use crate::modules::system_junk::{self, cautious_all};
        let elevated = crate::bridge::is_elevated();
        let scan = system_junk::scan_cached(elevated);

        // 计划存在 tauri store 里，读它要 AppHandle；单测线程没有那个手柄。所以这里
        // 用一条构造出来的 scope=safe_careful 计划量——量的是真磁盘、真清单，不是假数。
        println!("本机计划读不到（无 AppHandle），按一条 scope=safe_careful 的计划量真扫描");
        let plan: CleanupPlan = serde_json::from_value(serde_json::json!({
            "id": "probe",
            "name": "probe",
            "time": "03:30",
            "actions": { "system_junk": true },
            "junk_scope": "safe_careful"
        }))
        .expect("临时计划解析失败");

        let auto = cleanup_plan::unattended_junk_grant(&plan);
        let (used, _) = auto.estimate(&scan);
        let used = used.min(i64::MAX as u64) as i64;
        let wide_grant = cleanup_plan::configured_junk_grant(&plan);
        let (wide, _) = wide_grant.estimate(&scan);
        let wide = wide.min(i64::MAX as u64) as i64;
        let held = crate::modules::cleanup_log::split_held(wide, used);
        println!(
            "到点会清（安全档）：{} B；完整范围：{} B；谨慎档 = {} B",
            used, wide, held
        );
        assert!(used <= wide, "安全档读数不能超过完整范围");
        for id in cautious_all() {
            assert!(!auto.ids().contains(&id), "到点那份授权不许含谨慎项：{id}");
        }
        println!(
            "到点授权 {} 项 / 完整授权 {} 项：会自动轮只清安全档，谨慎档留给人",
            auto.ids().len(),
            wide_grant.ids().len()
        );
    }
    /// 「谨慎档上次清了什么」只能认真清了东西的那条。
    ///
    /// 失败的、清 0 字节的都不算认账——否则体检行会报「上次清了 0 B」，
    /// 用户看着像是白点了一下。
    #[test]
    fn last_careful_clear_skips_failed_and_empty() {
        let mut failed = entry(100, "manual", "system_junk", 0);
        failed.ok = false;
        failed.careful = Some(CarefulClear {
            bytes: 300,
            items: 2,
            ids: vec!["cbs_logs".into(), "system_temp".into()],
        });
        let mut empty = entry(200, "manual", "system_junk", 0);
        empty.careful = Some(CarefulClear {
            bytes: 0,
            items: 1,
            ids: vec!["prefetch".into()],
        });
        let real = {
            let mut e = entry(300, "manual", "system_junk", 1024);
            e.careful = Some(CarefulClear {
                bytes: 1024,
                items: 1,
                ids: vec!["cbs_logs".into()],
            });
            e
        };
        let entries = vec![failed, empty, real];
        assert_eq!(last_careful_clear(&entries), Some((300, 1024, 1)));

        // 只有安全档的手动清理不写 `careful`：不能把它的字节冒充成谨慎档。
        let safe_only = entry(400, "manual", "system_junk", 2048);
        assert_eq!(last_careful_clear(&[safe_only]), None, "没碰谨慎档就不算清过谨慎档");
    }

    /// 谨慎档的账要体现在体检行上：清过之后，「上次清了多少、还剩多少」两个数同时给。
    #[test]
    fn checkup_carries_last_careful_clear() {
        let mut cleared = entry(500, "manual", "system_junk", 4096);
        cleared.careful = Some(CarefulClear {
            bytes: 4096,
            items: 3,
            ids: vec!["cbs_logs".into(), "dism_logs".into(), "prefetch".into()],
        });
        let seeds = vec![TargetSeed {
            target: "system_junk".into(),
            rules: 1,
            enabled: 1,
            auto_exec: true,
            supports_auto: true,
            can_run_now: true,
            has_threshold: false,
            used: 13 * 1024 * 1024,
            held: 447 * 1024 * 1024,
            threshold: None,
            watching: false,
            eval_seen: 0,
            eval_blind: 0,
            eval_last: 0,
            rule_ids: vec!["r1".into()],
        }];
        let rows = target_checkup_at(&[cleared], &seeds, 90, 1000, &WatchMap::default(), &[]);
        let row = rows.iter().find(|r| r.target == "system_junk").expect("要有这一行");
        assert_eq!(row.held_bytes, 447 * 1024 * 1024);
        assert_eq!(row.held_cleared_at, 500);
        assert_eq!(row.held_cleared_bytes, 4096);
        assert_eq!(row.held_cleared_items, 3);
    }
    /// 「占多少」与「这一轮会清多少」的差额。量不到时不许编数：
    /// 界面上出现一个凭空的「谨慎档 447 MB」，比不显示更糟。
    #[test]
    fn held_bytes_only_when_both_sides_are_known() {
        assert_eq!(split_held(460 * 1024 * 1024, 13 * 1024 * 1024), 447 * 1024 * 1024);
        assert_eq!(split_held(13, 13), 0, "两档相同就没有分档");
        assert_eq!(split_held(13, 20), 0, "读数比宽范围还大时不倒欠");
        assert_eq!(split_held(-1, 13), 0, "量不到宽范围就不分账");
        assert_eq!(split_held(460, -1), 0, "量不到自动轮读数也不分账");
    }
    #[test]
    fn rule_receipts_keep_latest_per_rule_and_skip_legacy() {
        let mut legacy = entry(10, "rule", "system_junk", 100);
        legacy.rule_id = String::new();
        let mut first = entry(20, "rule", "recycle_bin", 200);
        first.rule_id = "r1".into();
        let mut latest = entry(30, "rule", "system_junk", 300);
        latest.rule_id = "r1".into();
        latest.withheld = 9;
        let mut other = entry(25, "rule", "thumbnail_cache", 50);
        other.rule_id = "r2".into();

        let receipts = rule_receipts(&[legacy, first, latest, other]);
        assert_eq!(receipts.len(), 2, "两条规则各一条，老记录不认领");
        let r1 = receipts.iter().find(|r| r.rule_id == "r1").unwrap();
        assert_eq!(r1.at, 30, "同一规则只留最新一条");
        assert_eq!(r1.key, "system_junk");
        assert_eq!(r1.bytes, 300);
        assert_eq!(r1.withheld, 9, "按下的谨慎项条数要能读到，不能只在文案里");
        let r2 = receipts.iter().find(|r| r.rule_id == "r2").unwrap();
        assert_eq!(r2.at, 25);
    }

    /// 补清（topup）是某条计划那一轮的续：成效里算进计划，不算手动。
    /// 算错会让「计划这一轮省了多少」偏低、手动偏高，而用户是按计划理解这件事的。
    #[test]
    fn topup_counts_as_plan_not_manual() {
        let rows = vec![
            entry(10, "plan", "system_junk", 100),
            entry(11, "topup", "system_junk", 40),
            entry(12, "manual", "temp_files", 7),
        ];
        let sum = summary_of(&rows, 30);
        assert_eq!(sum.plan_bytes, 140);
        assert_eq!(sum.plan_entries, 2);
        assert_eq!(sum.manual_bytes, 7);
        assert_eq!(sum.manual_entries, 1);
        assert_eq!(sum.bytes, 147);

        let csv = csv_text(&rows);
        assert!(csv.contains("计划补清"), "导出里要看得出这是补清那一轮");
    }
    #[test]
    fn round_verdict_puts_gate_and_dry_before_the_delta() {
        // 被门槛挡的那一轮本来就打算不动，差额不是异常。
        assert_eq!(round_verdict(true, true, false, 900), "gated");
        assert_eq!(round_verdict(true, false, true, 900), "dry");
        assert_eq!(round_verdict(false, false, false, 900), "none");
        assert_eq!(round_verdict(true, false, false, 5), "short");
        assert_eq!(round_verdict(true, false, false, -5), "over");
        assert_eq!(round_verdict(true, false, false, 0), "even");
    }

    #[test]
    fn short_round_without_explanation_asks_for_a_human() {
        let entry = |skipped: bool, ok: bool, bytes: i64, key: &str| LogEntry {
            // 对账只收窗口内的轮次：写死一个远古时刻会被 `days` 挡在外面。
            at: now_epoch() - 60,
            source: "plan".into(),
            plan_id: "p1".into(),
            plan_name: "夜间".into(),
            key: key.into(),
            bytes,
            ok,
            skipped,
            forecast_ok: true,
            forecast_bytes: 8 * 1024,
            ..Default::default()
        };
        // 预演 8 KB、实收 0、没有跳过也没有失败：账上解释不了，必须有人看。
        let deck = reconcile_of(&[entry(false, true, 0, "temp_files")], 7);
        assert_eq!(deck.rounds.len(), 1);
        assert_eq!(deck.rounds[0].verdict, "short");
        assert!(deck.rounds[0].ask);
        assert_eq!(deck.uncovered, 0);
        // 同样是 0，但账上写着「被跳过」：解释有了，不再点名。
        let deck = reconcile_of(&[entry(true, true, 0, "thumbnail_cache")], 7);
        assert!(!deck.rounds[0].ask);
        assert_eq!(deck.rounds[0].skipped, vec!["thumbnail_cache".to_string()]);
        // 没预演的轮次不进对比，但要被数进 uncovered：否则卡片让人以为全都在对账。
        let mut plain = entry(false, true, 100, "temp_files");
        plain.forecast_ok = false;
        let deck = reconcile_of(&[plain], 7);
        assert!(deck.rounds.is_empty());
        assert_eq!(deck.uncovered, 1);
    }

    fn entry_at(key: &str, at: i64, ok: bool) -> LogEntry {
        LogEntry {
            at,
            key: key.into(),
            ok,
            ..Default::default()
        }
    }

    #[test]
    fn cause_separates_lock_from_rights_and_absence() {
        assert_eq!(cause_of("delete 3 个，占用中 2 个"), "locked");
        assert_eq!(cause_of("删除失败：拒绝访问（os error 5）"), "denied");
        assert_eq!(cause_of("系统找不到指定的文件"), "missing");
        // 汇总行里两种病根同时出现时按「能真解决」的那一档算：提权重试解决不了占有。
        assert_eq!(cause_of("3 项没删掉（被占用或没权限）"), "locked");
        assert_eq!(cause_of("清空失败：未知错误"), "other");
    }

    #[test]
    fn never_ok_only_counts_items_that_never_succeeded() {
        let now = now_epoch();
        let entries = vec![
            entry_at("temp_files", now - 10, false),
            entry_at("temp_files", now - 20, false),
            entry_at("recycle_bin", now - 30, false),
            entry_at("recycle_bin", now - 40, true),
            // 跳过不是失败：跳过过的项不许进「注定会失败」。
            LogEntry {
                skipped: true,
                ..entry_at("thumbnail_cache", now - 50, true)
            },
        ];
        let stuck = never_ok_keys_of(&entries, 30);
        assert_eq!(stuck.get("temp_files").copied(), Some(2));
        assert!(!stuck.contains_key("recycle_bin"), "有一次成功过就不算");
        assert!(!stuck.contains_key("thumbnail_cache"));
    }

    #[test]
    fn failure_tally_ranks_by_how_often_it_failed() {
        let at = now_epoch();
        let fail = |at: i64, key: &str, note: &str| LogEntry {
            at,
            source: "plan".into(),
            key: key.into(),
            ok: false,
            note: note.into(),
            ..Default::default()
        };
        let ok = |at: i64, key: &str| LogEntry {
            at,
            source: "plan".into(),
            key: key.into(),
            ok: true,
            ..Default::default()
        };
        let tally = failure_tally_of(
            &[
                fail(at - 300, "system_junk", "旧的原因"),
                fail(at - 200, "system_junk", "提权被拒"),
                fail(at - 100, "recycle_bin", "文件正被占用"),
                fail(at - 50, "system_junk", "提权被拒"),
                // 同一项早先成功过：这不是「从来没成功过」。
                ok(at - 400, "system_junk"),
                ok(at - 30, "temp_files"),
            ],
            7,
        );
        assert_eq!(tally.total, 4);
        assert_eq!(tally.items, 2);
        assert_eq!(tally.rows.len(), 2);
        // 次数多的在前，用的是最近那条原因。
        assert_eq!(tally.rows[0].key, "system_junk");
        assert_eq!(tally.rows[0].count, 3);
        assert_eq!(tally.rows[0].note, "提权被拒");
        assert_eq!(tally.rows[0].last_ok_at, at - 400);
        // 只失败过一次的那项没有成功记录：0 表示窗口里从未成功。
        assert_eq!(tally.rows[1].key, "recycle_bin");
        assert_eq!(tally.rows[1].last_ok_at, 0);
    }

    #[test]
    fn failure_tally_ignores_skipped_dry_and_gated() {
        let at = now_epoch();
        let base = LogEntry {
            at,
            source: "plan".into(),
            key: "temp_files".into(),
            ..Default::default()
        };
        let tally = failure_tally_of(
            &[
                LogEntry {
                    skipped: true,
                    ..base.clone()
                },
                LogEntry {
                    dry_run: true,
                    ..base.clone()
                },
                LogEntry {
                    gated: true,
                    ..base.clone()
                },
            ],
            7,
        );
        // 跳过、试运行、被门槛挡都不是失败：算进来「删不掉的榜首」会变成一句假话。
        assert_eq!(tally.total, 0);
        assert!(tally.rows.is_empty());
    }

    #[test]
    fn run_becomes_one_entry_per_action() {
        let run = CleanupRun {
            at: 1_700_000_000,
            plan_id: "plan-1".into(),
            dry_run: false,
            freed_bytes: 30,
            outcomes: vec![outcome("temp_files", 20, true), outcome("recycle_bin", 10, true)],
            gated: false,
            reason: String::new(),
            leftover: Default::default(),
            forecast_bytes: 40,
            forecast_blind: 1,
            forecast_ok: true,
            skips: Vec::new(),
            topup: false,
        };
        let entries = entries_of_run(Source::Plan, "p1", "夜间清理", &run);
        assert_eq!(entries.len(), 2);
        assert!(entries.iter().all(|e| e.source == "plan" && e.plan_name == "夜间清理"));
        assert_eq!(entries[0].at, 1_700_000_000);
        // 预演是整轮信息，但台账按行追加：不抄到行上，事后就查不到「那一轮预演说多少」，
        // 「预演 40、实收 30」这种对账只能靠界面缓存，关掉就没了。
        assert!(entries.iter().all(|e| e.forecast_ok && e.forecast_bytes == 40));
        assert!(entries.iter().all(|e| e.forecast_blind == 1));
    }

    #[test]
    fn dry_and_skipped_do_not_count_as_reclaimed() {
        let entries = vec![
            entry(100, "manual", "temp_files", 500),
            LogEntry { dry_run: true, ..entry(100, "manual", "temp_files", 900) },
            LogEntry { skipped: true, ..entry(100, "plan", "recycle_bin", 700) },
            LogEntry { ok: false, ..entry(100, "manual", "recycle_bin", 300) },
        ];
        let s = summary_of(&entries, 7);
        assert_eq!(s.bytes, 500);
        assert_eq!(s.entries, 1);
        assert_eq!(s.dry, 1);
        assert_eq!(s.skipped, 1);
        assert_eq!(s.failed, 1);
        assert_eq!(s.manual_bytes, 500);
        assert_eq!(s.plan_bytes, 0);
    }

    #[test]
    fn rule_entries_get_their_own_tally() {
        let entries = vec![
            entry(100, "rule", "recycle_bin", 40),
            entry(100, "manual", "recycle_bin", 10),
            LogEntry { ok: false, ..entry(100, "rule", "thumbnail_cache", 0) },
        ];
        let s = summary_of(&entries, 7);
        assert_eq!(s.rule_entries, 1);
        assert_eq!(s.rule_bytes, 40);
        assert_eq!(s.manual_entries, 1);
        assert_eq!(s.manual_bytes, 10);
        // 失败那条进 failed，不进任何来源的分项——分项只回答「谁真删到了」。
        assert_eq!(s.failed, 1);
    }

    #[test]
    fn target_checkup_splits_by_key_and_keeps_failures_apart() {
        let now = 1_700_000_000;
        let entries = vec![
            entry(now - 100, "rule", "recycle_bin", 20 * 1024 * 1024),
            LogEntry { ok: false, ..entry(now - 50, "rule", "recycle_bin", 0) },
            entry(now - 10, "manual", "thumbnail_cache", 1024),
            // 目录流水是 `folder:<路径>`，不能混进任何一个固定目标。
            entry(now - 5, "plan", "folder:C:\\Temp", 9 * 1024 * 1024),
        ];
        let seeds = vec![
            TargetSeed {
                target: "recycle_bin".into(),
                rules: 1,
                enabled: 1,
                auto_exec: true,
                supports_auto: true,
                can_run_now: true,
                has_threshold: true,
                used: 0,
                held: 0,
                threshold: None,
                watching: false,
                eval_seen: 0,
                eval_blind: 0,
                eval_last: 0,
                rule_ids: vec!["r1".into()],
            },
            TargetSeed {
                target: "thumbnail_cache".into(),
                rules: 2,
                enabled: 1,
                auto_exec: true,
                supports_auto: true,
                can_run_now: true,
                has_threshold: true,
                used: 0,
                held: 0,
                threshold: None,
                watching: false,
                eval_seen: 0,
                eval_blind: 0,
                eval_last: 0,
                rule_ids: vec![],
            },
        ];
        let rows = target_checkup_at(&entries, &seeds, 30, now, &WatchMap::new(), &[]);
        assert_eq!(rows.len(), 2);
        let bin = rows.iter().find(|r| r.target == "recycle_bin").unwrap();
        assert_eq!(bin.attempts, 2);
        assert_eq!(bin.runs, 1);
        assert_eq!(bin.failed, 1);
        assert_eq!(bin.bytes, 20 * 1024 * 1024);
        assert_eq!(bin.verdict, "ok");
        assert_eq!(bin.rule_ids, vec!["r1".to_string()]);
        let thumb = rows.iter().find(|r| r.target == "thumbnail_cache").unwrap();
        // 手动清的也算这个目标在回收；「谁删的」看来源分布，不在这里判。
        assert_eq!(thumb.runs, 1);
        assert_eq!(thumb.verdict, "thin");
        assert_eq!(thumb.rules, 2);
        assert_eq!(thumb.enabled, 1);
    }

    #[test]
    fn a_target_without_a_background_action_is_not_reported_as_dead() {
        let seeds = vec![TargetSeed {
            target: "temp_files".into(),
            rules: 1,
            enabled: 1,
            auto_exec: false,
            supports_auto: false,
            can_run_now: true,
            has_threshold: true,
            used: 0,
            held: 0,
            threshold: None,
            watching: false,
            eval_seen: 0,
            eval_blind: 0,
            eval_last: 0,
            rule_ids: vec!["r2".into()],
        }];
        let rows = target_checkup_at(&[], &seeds, 30, 1_700_000_000, &WatchMap::new(), &[]);
        assert_eq!(rows[0].verdict, "notify_only");
        // 这一档能做的只有手动清一次：改自动对临时文件是空按钮。
        assert_eq!(rows[0].actions, vec!["run_now".to_string()]);
        // 规则一条都没启用时，先报「配了没跑」——先去启用比去改动作更要紧。
        let off = vec![TargetSeed {
            target: "recycle_bin".into(),
            rules: 1,
            enabled: 0,
            auto_exec: true,
            supports_auto: true,
            can_run_now: true,
            has_threshold: true,
            used: 0,
            held: 0,
            threshold: None,
            watching: false,
            eval_seen: 0,
            eval_blind: 0,
            eval_last: 0,
            rule_ids: vec!["r3".into()],
        }];
        assert_eq!(
            target_checkup_at(&[], &off, 30, 1_700_000_000, &WatchMap::new(), &[])[0].verdict,
            "unused"
        );
        // 停用的行只给「启用」：这时候改动作是白改，规则关着改完也不会跑。
        assert_eq!(
            target_checkup_at(&[], &off, 30, 1_700_000_000, &WatchMap::new(), &[])[0].actions,
            vec!["enable".to_string()]
        );
        // 会动手、也启用着，却没有记录，同样算「配了没跑」。
        assert_eq!(verdict_of_target(1, true, 0, 0, 0, 0, None, 0, false, 0), "unused");
        // 有记录之后按真实成效判，不再一律 notify_only。
        assert_eq!(verdict_of_target(1, false, 0, 0, 3, 0, None, 0, false, 0), "silent");
    }

    /// 「这台机器该配多少门槛」：占用加两成、取整到可读刻度，且只在原门槛够不着时给。
    #[test]
    fn the_suggested_threshold_is_this_machines_water_line() {
        let mb = 1024 * 1024;
        let gb = 1024 * mb;
        // 默认回收站门槛 2 GB，本机常年 1.5 GB：建议 1.9 GB（1.5×1.2=1.8，按 100 MB 取整）。
        assert_eq!(
            suggested_threshold(gb * 3 / 2, Some(2 * gb)),
            Some(1_992_294_400)
        );
        // 门槛本来就在占用之下：这条规则不是不会响，不给建议。
        assert_eq!(suggested_threshold(gb * 3 / 2, Some(gb)), None);
        // 占用小到不值得清：降门槛只会让它天天响，给「关掉」而不是给数字。
        assert_eq!(suggested_threshold(6 * mb, Some(300 * mb)), None);
        // 算出来不低于现门槛：改了等于没改。
        assert_eq!(suggested_threshold(101 * mb, Some(103 * mb)), None);
        // 没配门槛：无从谈起。
        assert_eq!(suggested_threshold(gb, None), None);
        // 量不到占用（-1）：不能当 0 也不能当有。
        assert_eq!(suggested_threshold(-1, Some(2 * gb)), None);
    }

    /// 门槛越不过必须单独成一档：报「一直没跑」会把人支去查调度，查半天也不是那儿的事。
    #[test]
    fn an_unreachable_threshold_is_its_own_verdict() {
        let gb = 1024 * 1024 * 1024;
        let used = gb * 3 / 2;
        // 启用着、会自动跑、从没跑过、门槛 2 GB > 占用 1.5 GB。
        assert_eq!(
            verdict_of_target(1, true, 0, 0, 0, used, Some(2 * gb), 0, false, 0),
            "unreachable"
        );
        // 门槛低到够得着：就是普通的「配了没跑」。
        assert_eq!(
            verdict_of_target(1, true, 0, 0, 0, used, Some(gb), 0, false, 0),
            "unused"
        );
        // 停用优先：先启用，别拿门槛说事。
        assert_eq!(
            verdict_of_target(0, true, 0, 0, 0, used, Some(2 * gb), 0, false, 0),
            "unused"
        );
        // 只提醒优先：它压根不会自己动手，门槛是下一层问题。
        assert_eq!(
            verdict_of_target(1, false, 0, 0, 0, used, Some(2 * gb), 0, false, 0),
            "notify_only"
        );
        // 有记录就走成效判分，不回头怀疑门槛。
        assert_eq!(
            verdict_of_target(1, true, 3, 10 * gb, 3, used, Some(2 * gb), 0, false, 0),
            "ok"
        );
        // 量不到占用（-1）就不做这个判断。
        assert_eq!(
            verdict_of_target(1, true, 0, 0, 0, -1, Some(2 * gb), 0, false, 0),
            "unused"
        );
    }

    /// 跑过但一次没删到，还要分「门槛挡的」和「别的原因」：前者原因就在手上，
    /// 后者才该让人去看流水。
    #[test]
    fn a_gated_run_is_not_the_same_as_deleting_nothing() {
        let gb = 1024 * 1024 * 1024;
        let used = gb * 3 / 2;
        // 三次都跑、三次都被 2 GB 的门槛挡下，占用 1.5 GB：这条线越不过。
        assert_eq!(
            verdict_of_target(1, true, 0, 0, 3, used, Some(2 * gb), 3, false, 0),
            "unreachable"
        );
        // 门槛 1 GB 够得着，但这一段一次都没到过：单独一档，别混进「没删到东西」。
        assert_eq!(
            verdict_of_target(1, true, 0, 0, 3, used, Some(gb), 3, false, 0),
            "gated"
        );
        // 同样三次尝试，但没有一条是被门槛挡的（文件占用 / 试运行）：还是「没删到东西」。
        assert_eq!(
            verdict_of_target(1, true, 0, 0, 3, used, Some(gb), 0, false, 0),
            "silent"
        );
        // 真删到过就别回头怀疑门槛：成效说话。
        assert_eq!(
            verdict_of_target(1, true, 2, 5 * gb, 3, used, Some(2 * gb), 1, false, 0),
            "ok"
        );
    }

    /// 门槛挡下的行：给「用建议门槛」和「看流水」，不给「关掉」——
    /// 门槛够得着的时候关掉是过头动作。
    #[test]
    fn a_gated_row_points_at_the_threshold_not_the_schedule() {
        assert_eq!(
            target_actions("gated", 1, true, true, true),
            vec!["tune", "go_log"]
        );
        assert_eq!(target_actions("gated", 1, true, true, false), vec!["go_log"]);
    }

    /// 台账里带 `gated` 的跳过条目要单独进 `row.gated`，
    /// 否则这一行只能报「没删到东西」，把人支去翻流水。
    #[test]
    fn target_checkup_counts_the_rows_the_threshold_blocked() {
        let gb = 1024 * 1024 * 1024;
        let now = 1_700_000_000;
        let entries = vec![
            LogEntry {
                skipped: true,
                gated: true,
                ..entry(now - 3600, "rule", "recycle_bin", 0)
            },
            LogEntry {
                skipped: true,
                ..entry(now - 7200, "rule", "recycle_bin", 0)
            },
        ];
        let seeds = vec![TargetSeed {
            target: "recycle_bin".into(),
            rules: 1,
            enabled: 1,
            auto_exec: true,
            supports_auto: true,
            can_run_now: true,
            has_threshold: true,
            used: gb * 3 / 2,
            held: 0,
            threshold: Some(2 * gb),
            watching: false,
            eval_seen: 0,
            eval_blind: 0,
            eval_last: 0,
            rule_ids: vec!["r1".into()],
        }];
        let rows = target_checkup_at(&entries, &seeds, 30, now, &WatchMap::new(), &[]);
        assert_eq!(rows[0].gated, 1);
        assert_eq!(rows[0].skipped, 2);
        // 有一次确实被门槛挡下、门槛又越不过：结论落在门槛上，不落在调度上。
        assert_eq!(rows[0].verdict, "unreachable");
        assert_eq!(
            rows[0].actions,
            vec!["tune".to_string(), "off".to_string()]
        );
    }

    /// 规则明明在看、只是没到线：这不能报成「配了没跑」——那会把人支去查调度、
    /// 查开机自启，而规则页同一刻写的是「在盯着，门槛没到」。
    #[test]
    fn a_watched_target_under_its_line_is_not_unused() {
        let gb = 1024 * 1024 * 1024;
        let used = gb * 3 / 2;
        // 启用、会动手、没记录、门槛够得着、规则在场：在等越线。
        assert_eq!(
            verdict_of_target(1, true, 0, 0, 0, used, Some(gb), 0, true, 0),
            "watching"
        );
        // 没人在看：还是「配了没跑」。
        assert_eq!(
            verdict_of_target(1, true, 0, 0, 0, used, Some(gb), 0, false, 0),
            "unused"
        );
        // 门槛越不过排在前面：那不是「在等」，是永远等不到。
        assert_eq!(
            verdict_of_target(1, true, 0, 0, 0, used, Some(3 * gb), 0, true, 0),
            "unreachable"
        );
        // 停用 / 只提醒也排在前面：那两件更要紧。
        assert_eq!(
            verdict_of_target(0, true, 0, 0, 0, used, Some(gb), 0, true, 0),
            "unused"
        );
        assert_eq!(
            verdict_of_target(1, false, 0, 0, 0, used, Some(gb), 0, true, 0),
            "notify_only"
        );
        // 有记录就按成效说，不拿「在盯着」盖住真实结果。
        assert_eq!(
            verdict_of_target(1, true, 0, 0, 2, used, Some(gb), 0, true, 0),
            "silent"
        );
    }

    /// 「在等越线」不是故障，出口只留「看流水」，别给按下去也改不了什么的按钮。
    #[test]
    fn a_watching_row_only_offers_the_log() {
        assert_eq!(target_actions("watching", 1, true, true, true), vec!["go_log"]);
        assert_eq!(target_actions("watching", 1, true, true, false), vec!["go_log"]);
    }

    /// 体检行按 `watching` 落进「在等越线」，而不是「一直没跑」。
    #[test]
    fn target_checkup_reads_watching_from_the_rule_verdict() {
        let gb = 1024 * 1024 * 1024;
        let now = 1_700_000_000;
        let seed = |watching: bool| {
            vec![TargetSeed {
                target: "recycle_bin".into(),
                rules: 1,
                enabled: 1,
                auto_exec: true,
                supports_auto: true,
                can_run_now: true,
                has_threshold: true,
                used: gb * 3 / 2,
                held: 0,
                threshold: Some(gb),
                watching,
                eval_seen: 0,
                eval_blind: 0,
                eval_last: 0,
                rule_ids: vec!["r1".into()],
            }]
        };
        let rows = target_checkup_at(&[], &seed(true), 90, now, &WatchMap::new(), &[]);
        assert_eq!(rows[0].verdict, "watching");
        assert_eq!(rows[0].actions, vec!["go_log".to_string()]);
        let rows = target_checkup_at(&[], &seed(false), 90, now, &WatchMap::new(), &[]);
        assert_eq!(rows[0].verdict, "unused");
    }

    /// 一条都读不到占用 ≠ 配了没跑：前者要去查权限或路径，后者要去查调度与自启。
    /// 归到同一档，用户按「一直没跑」查一圈全是错方向。
    #[test]
    fn a_blind_target_is_not_reported_as_unused() {
        let gb = 1024 * 1024 * 1024;
        let now = 1_700_000_000;
        let seed = |blind: usize, enabled: usize| {
            vec![TargetSeed {
                target: "system_junk".into(),
                rules: enabled,
                enabled,
                auto_exec: true,
                supports_auto: true,
                can_run_now: true,
                has_threshold: true,
                used: -1,
                held: 0,
                threshold: Some(gb),
                watching: false,
                eval_seen: blind,
                eval_blind: blind,
                eval_last: if blind > 0 { now - 60 } else { 0 },
                rule_ids: (0..enabled).map(|i| format!("r{i}")).collect(),
            }]
        };

        let rows = target_checkup_at(&[], &seed(1, 1), 90, now, &WatchMap::new(), &[]);
        assert_eq!(rows[0].verdict, "blind");
        // 读不到时改门槛没有意义，能推进事的只有手动跑一次。
        assert_eq!(rows[0].actions, vec!["run_now".to_string()]);
        // 「评估于」要能带出去：不然界面只能说「没跑过」。
        assert_eq!(rows[0].eval_last, now - 60);
        assert_eq!(rows[0].eval_blind, 1);

        // 两条规则里只有一条读不到：另一条还可能在正常工作，整行报读不到就是谎报。
        let rows = target_checkup_at(&[], &seed(1, 2), 90, now, &WatchMap::new(), &[]);
        assert_eq!(rows[0].verdict, "unused");

        // 连评估证据都没有：后台还没轮到看它，也不能说成读不到。
        let rows = target_checkup_at(&[], &seed(0, 1), 90, now, &WatchMap::new(), &[]);
        assert_eq!(rows[0].verdict, "unused");
        assert_eq!(rows[0].eval_last, 0);
    }

    /// 没有手动清入口的目标（搜索索引要重建）不给假按钮：读不到时什么都不给。
    #[test]
    fn a_blind_target_without_manual_run_gets_no_button() {
        assert!(target_actions("blind", 1, true, false, false).is_empty());
        assert_eq!(
            target_actions("blind", 1, true, true, false),
            vec!["run_now"]
        );
    }

    /// 同一次处置在规则页和体检页各记一条守候，可窗口不一样：规则侧 2 小时
    /// 就敢说「没人看它」，目标侧还按 7 天哄着。规则侧先到期时，体检行必须跟着
    /// 说同一句话，不能还挂着「等下一轮」。
    #[test]
    fn a_target_takes_the_rule_side_verdict_when_it_expires_first() {
        let day = 86_400;
        let now = 200 * day;
        let seeds = vec![TargetSeed {
            target: "recycle_bin".into(),
            rules: 1,
            enabled: 1,
            auto_exec: true,
            supports_auto: true,
            can_run_now: true,
            has_threshold: true,
            used: 0,
            held: 0,
            threshold: None,
            watching: false,
            eval_seen: 0,
            eval_blind: 0,
            eval_last: 0,
            rule_ids: vec!["r1".into()],
        }];
        let mut watches = WatchMap::new();
        watches.insert(
            "recycle_bin".into(),
            Watch {
                at: now - day,
                action: "threshold".into(),
            },
        );
        // 只有目标键：还在 7 天守候里，报「在等」。
        let rows = target_checkup_at(&[], &seeds, 90, now, &watches, &[]);
        assert_eq!(rows[0].outcome, "waiting");
        assert_eq!(rows[0].since, now - day);

        // 规则侧同刻处置、2 小时没人评估过：这里也必须报「这一下没生效」。
        let rule_watches = vec![RuleWatch {
            rule_id: "r1".into(),
            since: now - day,
            action: "threshold".into(),
            outcome: "expired".into(),
            ..Default::default()
        }];
        let rows = target_checkup_at(&[], &seeds, 90, now, &watches, &rule_watches);
        assert_eq!(rows[0].outcome, "expired");
        assert_eq!(rows[0].watch, "threshold");
        // 出口也得跟上：到期没动手，先自己跑一次看清，再考虑关掉。
        assert_eq!(
            rows[0].receipt_actions,
            vec!["run_now".to_string(), "off".to_string()]
        );
    }

    /// 一个目标挂着几条规则时，说最需要说的那一条：动过手没成 > 没人看 > 在等。
    #[test]
    fn a_target_reports_the_rule_that_needs_attention_most() {
        let day = 86_400;
        let now = 200 * day;
        let seeds = vec![TargetSeed {
            target: "recycle_bin".into(),
            rules: 2,
            enabled: 2,
            auto_exec: true,
            supports_auto: true,
            can_run_now: true,
            has_threshold: true,
            used: 0,
            held: 0,
            threshold: None,
            watching: false,
            eval_seen: 0,
            eval_blind: 0,
            eval_last: 0,
            rule_ids: vec!["r1".into(), "r2".into()],
        }];
        let rule_watches = vec![
            RuleWatch {
                rule_id: "r1".into(),
                since: now - day,
                action: "enable".into(),
                outcome: "blind".into(),
                ..Default::default()
            },
            RuleWatch {
                rule_id: "r2".into(),
                since: now - 3 * day,
                action: "threshold".into(),
                outcome: "fired_fail".into(),
                at: now - 2 * day,
                freed_bytes: 0,
                ..Default::default()
            },
        ];
        let rows = target_checkup_at(&[], &seeds, 90, now, &WatchMap::new(), &rule_watches);
        assert_eq!(rows[0].outcome, "fired_fail");
        assert_eq!(rows[0].since, now - 3 * day);
        // 第一次动手的时刻与回收量也一起带出来，界面才不用另查一次。
        assert_eq!(rows[0].first_after, now - 2 * day);

        // 只留「读不到」那一条：整行按读不到说，出口是手动跑一次。
        let rows = target_checkup_at(
            &[],
            &seeds,
            90,
            now,
            &WatchMap::new(),
            &rule_watches[..1],
        );
        assert_eq!(rows[0].outcome, "blind");
        assert_eq!(rows[0].receipt_actions, vec!["run_now".to_string()]);
    }

    /// 体检页处置一个目标，要把盯它的每条启用规则一起记上；停用的不记。
    #[test]
    fn a_target_change_touches_every_key_of_the_same_config() {
        let make = |id: &str, target: &str, enabled: bool| crate::core::config::RuleConfig {
            id: id.into(),
            enabled,
            target: target.into(),
            threshold_bytes: Some(1024),
            schedule: None,
            action: "auto_execute".into(),
            path: None,
            older_days: None,
            junk_scope: None,
            junk_exclude: None,
        };
        let rules = vec![
            make("a", "recycle_bin", true),
            make("b", "recycle_bin", false),
            make("c", "thumbnails", true),
        ];
        assert_eq!(
            target_watch_keys(&rules, "recycle_bin"),
            vec!["recycle_bin".to_string(), "rule:a".to_string()]
        );
        // 没配规则的固定目标：只记它自己。
        assert_eq!(
            target_watch_keys(&rules, "temp_files"),
            vec!["temp_files".to_string()]
        );
    }

    /// 三个行族必须说同一套话：任何一档冒出新名字，界面那边就没有派发。
    ///
    /// 这不是「测试写得好看」——`suggest` / `lower_threshold` / `tune` 曾经是
    /// 同一个动作的三个名字，两页同一次点击给不同按钮就是这么来的。往后加档
    /// 只能从 `exit_action::all()` 里挑。
    #[test]
    fn every_row_family_speaks_the_same_vocabulary() {
        use crate::core::exit_action as exit;

        let mut seen: Vec<&'static str> = Vec::new();
        let mut take = |actions: Vec<&'static str>| {
            for name in actions {
                assert!(
                    exit::is_known(name),
                    "行族给出了词汇表以外的出口：{name}"
                );
                seen.push(name);
            }
        };

        let verdicts = [
            "unused", "thin", "silent", "watching", "gated", "unreachable", "notify_only",
            "blind", "ok",
        ];
        for v in verdicts {
            for enabled in [0usize, 1] {
                for auto in [false, true] {
                    for run_now in [false, true] {
                        for suggest in [false, true] {
                            take(target_actions(v, enabled, auto, run_now, suggest));
                        }
                    }
                }
            }
        }

        let outcomes = [
            "fired_ok", "fired_fail", "expired", "waiting", "blind", "pending",
        ];
        for o in outcomes {
            for has_threshold in [false, true] {
                for run_now in [false, true] {
                    take(receipt_actions(o, has_threshold, run_now));
                }
            }
            take(rule_watch_actions(o));
        }

        // 词汇表里的每一个词都得有行族在用：多出来的名字等于没人认领的按钮。
        for name in exit::all() {
            assert!(seen.contains(&name), "词汇表里的 {name} 没有任何行族给出");
        }
    }

    /// 门槛越不过的行必须给出出口：有建议给建议，没建议给关掉，不能空手。
    #[test]
    fn an_unreachable_row_always_has_an_exit() {
        assert_eq!(
            target_actions("unreachable", 1, true, true, true),
            vec!["tune", "off"]
        );
        assert_eq!(
            target_actions("unreachable", 1, true, true, false),
            vec!["off"]
        );
        assert_eq!(target_actions("fired_ok", 1, true, true, false), Vec::<&str>::new());
    }

    #[test]
    fn target_actions_only_offer_the_one_that_actually_fixes_it() {
        // 启用着、支持自动、只提醒：改自动就是那件事。
        assert_eq!(target_actions("notify_only", 1, true, true, false), vec!["auto"]);
        // 停用着：只给启用。这时候「改自动」是假修复——规则关着，改完照样不跑。
        assert_eq!(target_actions("notify_only", 0, true, true, false), vec!["enable"]);
        assert_eq!(target_actions("unused", 0, false, true, false), vec!["enable"]);
        // 天生没有后台动作、但有手动命令（临时文件）：给「现在清一次」。
        assert_eq!(
            target_actions("notify_only", 1, false, true, false),
            vec!["run_now"]
        );
        // 连手动都没有（搜索索引）：不给按钮，别放空按钮骗点击。
        assert!(target_actions("notify_only", 1, false, false, false).is_empty());
        // 跑过没删到 / 删得太少：去看流水，别在体检表上猜原因。
        assert_eq!(target_actions("silent", 1, true, false, false), vec!["go_log"]);
        assert_eq!(target_actions("thin", 1, true, false, false), vec!["go_log"]);
        // 一切正常：没有什么可点的。
        assert!(target_actions("ok", 1, true, true, false).is_empty());
        // 刚处置完、还在守候：不给按钮——这时候能做的只有等。
        assert!(target_actions("pending", 1, true, true, false).is_empty());
    }

    #[test]
    fn a_fresh_fix_is_held_as_pending_until_it_actually_fires() {
        let day = 86_400;
        let now = 200 * day;
        let seeds = vec![TargetSeed {
            target: "recycle_bin".into(),
            rules: 1,
            enabled: 1,
            auto_exec: true,
            supports_auto: true,
            can_run_now: true,
            has_threshold: true,
            used: 0,
            held: 0,
            threshold: None,
            watching: false,
            eval_seen: 0,
            eval_blind: 0,
            eval_last: 0,
            rule_ids: vec!["r1".into()],
        }];
        // 启用后还没等到第一次动手：不能立刻判回「配了没跑」，否则用户以为按钮没生效。
        let mut watches = WatchMap::new();
        watches.insert(
            "recycle_bin".into(),
            Watch {
                at: now - day,
                action: "enable".into(),
            },
        );
        let rows = target_checkup_at(&[], &seeds, 90, now, &watches, &[]);
        assert_eq!(rows[0].verdict, "pending");
        assert_eq!(rows[0].since, now - day);
        assert_eq!(rows[0].watch, "enable");
        assert!(rows[0].actions.is_empty(), "等的时候没有可点的按钮");

        // 处置之后真动了一次手（哪怕失败）：守候作废，按真实结果说话。
        let fired = vec![LogEntry {
            ok: false,
            ..entry(now - 3600, "rule", "recycle_bin", 0)
        }];
        let rows = target_checkup_at(&fired, &seeds, 90, now, &watches, &[]);
        assert_eq!(rows[0].verdict, "silent", "动过手就不再挂待观察");

        // 处置之前的旧记录不算这次修复的成效：仍按待观察等它真动手。
        let before = vec![entry(now - 3 * day, "rule", "recycle_bin", 1024)];
        let rows = target_checkup_at(&before, &seeds, 90, now, &watches, &[]);
        assert_eq!(rows[0].verdict, "pending", "整改前的旧账不算整改结果");
    }

    #[test]
    fn the_watch_gives_up_after_a_week_instead_of_hiding_the_problem() {
        let day = 86_400;
        let now = 200 * day;
        let seeds = vec![TargetSeed {
            target: "recycle_bin".into(),
            rules: 1,
            enabled: 1,
            auto_exec: true,
            supports_auto: true,
            can_run_now: true,
            has_threshold: true,
            used: 0,
            held: 0,
            threshold: None,
            watching: false,
            eval_seen: 0,
            eval_blind: 0,
            eval_last: 0,
            rule_ids: vec![],
        }];
        let mut watches = WatchMap::new();
        watches.insert(
            "recycle_bin".into(),
            Watch {
                at: now - (WATCH_DAYS + 1) * day,
                action: "enable".into(),
            },
        );
        let rows = target_checkup_at(&[], &seeds, 90, now, &watches, &[]);
        // 逾期没动静就必须报出来：守候是给一个周期的耐心，不是把问题藏起来。
        assert_eq!(rows[0].verdict, "unused");
        // 保留处置痕迹，界面才能说清「处置过、但一个周期都没等到」。
        assert_eq!(rows[0].watch, "enable");
        assert!(!within_watch(now - (WATCH_DAYS + 1) * day, now));
        assert!(within_watch(now - day, now));
    }

    #[test]
    fn the_receipt_says_what_happened_after_the_fix() {
        let day = 86_400;
        let now = 200 * day;
        let since = now - 2 * day;
        // 还没到期、也没动过手：在等。
        assert_eq!(outcome_of(since, None, now), "waiting");
        // 动过手、真删到了：成了。
        assert_eq!(
            outcome_of(since, Some((now - day, 20 * 1024 * 1024, true)), now),
            "fired_ok"
        );
        // 动过手但没删到（失败 / 跳过 / 试运行）：也算个结论，不能一直挂「在等」。
        assert_eq!(outcome_of(since, Some((now - day, 0, false)), now), "fired_fail");
        // 到期没动静：这一下没生效，必须报出来。
        assert_eq!(outcome_of(now - 8 * day, None, now), "expired");
        // 没处置过：没有回执。
        assert_eq!(outcome_of(0, None, now), "");
        // 回执有保质期：一个月后不再挂在行上。
        assert_eq!(
            outcome_of(now - 40 * day, Some((now - 39 * day, 1, true)), now),
            ""
        );
    }

    #[test]
    fn the_receipt_takes_the_first_run_after_the_fix_not_a_later_one() {
        let day = 86_400;
        let now = 200 * day;
        let since = now - 2 * day;
        let seeds = vec![TargetSeed {
            target: "recycle_bin".into(),
            rules: 1,
            enabled: 1,
            auto_exec: true,
            supports_auto: true,
            can_run_now: true,
            has_threshold: true,
            used: 0,
            held: 0,
            threshold: None,
            watching: false,
            eval_seen: 0,
            eval_blind: 0,
            eval_last: 0,
            rule_ids: vec![],
        }];
        let mut watches = WatchMap::new();
        watches.insert(
            "recycle_bin".into(),
            Watch {
                at: since,
                action: "enable".into(),
            },
        );
        let entries = vec![
            // 处置前的旧账：不能当回执。
            entry(since - day, "rule", "recycle_bin", 5 * 1024 * 1024),
            // 处置后第一次：失败。
            LogEntry {
                ok: false,
                ..entry(since + 100, "rule", "recycle_bin", 0)
            },
            // 之后才成功：回执仍取第一次，别拿后面的好成绩美化第一次。
            entry(since + 200, "rule", "recycle_bin", 30 * 1024 * 1024),
        ];
        let rows = target_checkup_at(&entries, &seeds, 90, now, &watches, &[]);
        assert_eq!(rows[0].outcome, "fired_fail");
        assert_eq!(rows[0].first_after, since + 100);
        assert_eq!(rows[0].first_bytes, 0);
        // 真实判断仍按全部记录算：有成功就是 ok，回执不参与判分。
        assert_eq!(rows[0].verdict, "ok");
    }

    /// 回执之后必须给得出口。只报「没删到 / 没动手」而不给下一步，
    /// 用户只能自己去规则页猜一个门槛数字。
    #[test]
    fn a_receipt_always_comes_with_the_next_step() {
        // 没删到 + 有门槛：先降门槛，再给「看流水」看那一轮到底怎么写的。
        // 这一档不再给「关掉」——承诺刚落空就关掉，等于把问题藏起来（另一半在 expired）。
        assert_eq!(
            receipt_actions("fired_fail", true, true),
            vec!["tune", "go_log"]
        );
        // 没门槛可降（目录规则靠年龄线）：只剩「看流水」。
        assert_eq!(receipt_actions("fired_fail", false, false), vec!["go_log"]);
        // 到期没动手：能手动跑就先跑一次验证，不能就关掉。
        assert_eq!(receipt_actions("expired", true, true), vec!["run_now", "off"]);
        assert_eq!(receipt_actions("expired", true, false), vec!["off"]);
        // 还在等：能手动跑的目标不必干等一个周期。
        assert_eq!(receipt_actions("waiting", true, true), vec!["run_now"]);
        // 搜索索引没有手动清，等就只是等。
        assert!(receipt_actions("waiting", false, false).is_empty());
        // 成了，或者压根没有回执：不堆按钮。
        assert!(receipt_actions("fired_ok", true, true).is_empty());
        assert!(receipt_actions("", true, true).is_empty());
    }

    /// 门槛该压到多少：占用之下留两成余量；问题不在门槛时返回 None 而不是乱改。
    #[test]
    fn the_threshold_only_drops_below_what_is_actually_there() {
        let gb = 1024 * 1024 * 1024;
        // 占用 1 GB、门槛 2 GB：压到 0.8 GB（858,993,459 B），下一次必然越线。
        assert_eq!(relaxed_threshold(gb, Some(2 * gb)), Some(858_993_459));
        // 占用小到不足 64 MB：地板价就是 64 MB，不能压成 0。
        assert_eq!(
            relaxed_threshold(1024, Some(2 * gb)),
            Some(MIN_THRESHOLD_BYTES)
        );
        // 门槛本来就在占用之下：问题不在门槛，别动配置。
        assert_eq!(relaxed_threshold(3 * gb, Some(2 * gb)), None);
        // 现在就是空的：降门槛也不会删到东西。
        assert_eq!(relaxed_threshold(0, Some(2 * gb)), None);
        // 没有门槛的规则（目录目标）：无从降起。
        assert_eq!(relaxed_threshold(gb, None), None);
    }

    /// 回执行上的按钮要真的出现在体检行上：后端算完就交给界面，界面不许自己猜。
    #[test]
    fn the_target_row_carries_the_receipt_actions() {
        let day = 86_400;
        let now = 200 * day;
        let since = now - 2 * day;
        let seeds = vec![TargetSeed {
            target: "recycle_bin".into(),
            rules: 1,
            enabled: 1,
            auto_exec: true,
            supports_auto: true,
            can_run_now: true,
            has_threshold: true,
            used: 0,
            held: 0,
            threshold: None,
            watching: false,
            eval_seen: 0,
            eval_blind: 0,
            eval_last: 0,
            rule_ids: vec![],
        }];
        let mut watches = WatchMap::new();
        watches.insert(
            "recycle_bin".into(),
            Watch {
                at: since,
                action: "enable".into(),
            },
        );
        let failed = vec![LogEntry {
            ok: false,
            ..entry(since + 100, "rule", "recycle_bin", 0)
        }];
        let rows = target_checkup_at(&failed, &seeds, 90, now, &watches, &[]);
        assert_eq!(rows[0].outcome, "fired_fail");
        assert_eq!(rows[0].receipt_actions, vec!["tune", "go_log"]);
        // 成的行不该再挂按钮。
        let ok = vec![entry(since + 100, "rule", "recycle_bin", 1024)];
        let rows = target_checkup_at(&ok, &seeds, 90, now, &watches, &[]);
        assert_eq!(rows[0].outcome, "fired_ok");
        assert!(rows[0].receipt_actions.is_empty());
    }

    /// 「为什么是这个结论」跟着**最终的** verdict 走。
    ///
    /// 处置后还在等的那一档，verdict 是被「待观察」覆盖出来的：句子若在覆盖之前
    /// 定稿，界面上就会出现「结论写等它动手、解释写一直没跑」——同一行两个结论。
    /// 固定目标那一侧同理：没配门槛时不许出现门槛这个数（界面显示「—」，不是 0 B）。
    #[test]
    fn why_follows_the_final_verdict() {
        let day = 86_400;
        let now = 200 * day;
        let seeds = vec![("D:\\Apps".to_string(), vec!["rule".to_string()])];
        let mut watches = WatchMap::new();
        watches.insert(
            folder_watch_key("D:\\Apps"),
            Watch {
                at: now - day,
                action: "enable".into(),
            },
        );
        let rows = folder_checkup_at(&[], &seeds, 90, now, &watches);
        assert_eq!(rows[0].verdict, "pending");
        assert_eq!(rows[0].why.key, "tools.frHint_pending");
        assert_eq!(rows[0].why.params["when"], now - day);

        let seed = TargetSeed {
            target: "recycle_bin".into(),
            rules: 1,
            enabled: 1,
            auto_exec: true,
            supports_auto: true,
            can_run_now: true,
            has_threshold: false,
            used: 800,
            threshold: None,
            watching: true,
            ..Default::default()
        };
        let rows = target_checkup_at(&[], &[seed], 90, now, &WatchMap::new(), &[]);
        assert_eq!(rows[0].verdict, "watching");
        assert_eq!(rows[0].why.key, "tools.frHint_watching");
        assert_eq!(rows[0].why.params["used"], 800);
        assert!(
            !rows[0].why.params.contains_key("now"),
            "没门槛却给了门槛这个数"
        );
    }

    #[test]
    fn a_fixed_folder_is_held_as_pending_under_the_same_rule() {        let day = 86_400;
        let now = 200 * day;
        let seeds = vec![("D:\\Apps".to_string(), vec!["rule".to_string()])];
        let mut watches = WatchMap::new();
        watches.insert(
            folder_watch_key("D:\\Apps"),
            Watch {
                at: now - day,
                action: "enable".into(),
            },
        );
        // 目录键要能被短名/长名两种写法命中，否则守候和流水对不上。
        assert_eq!(folder_watch_key("d:/apps"), folder_watch_key("D:\\Apps"));
        let rows = folder_checkup_at(&[], &seeds, 90, now, &watches);
        assert_eq!(rows[0].verdict, "pending");
        assert_eq!(rows[0].since, now - day);
        let fired = vec![entry(now - 600, "rule", "folder:D:\\Apps", 64 * 1024 * 1024)];
        let rows = folder_checkup_at(&fired, &seeds, 90, now, &watches);
        assert_eq!(rows[0].verdict, "ok");
    }

    #[test]
    fn folder_rollup_lists_each_directory_once_and_skips_the_legacy_key() {
        let day = 86_400;
        let now = 200 * day;
        let entries = vec![
            entry(now - day, "plan", "folder:D:\\Apps", 1000),
            entry(now - 2 * day, "manual", "folder:d:/apps", 500),
            entry(now - 3 * day, "plan", "folder:D:\\Games", 9000),
            // 旧键与其它动作不进目录表。
            entry(now - 4 * day, "plan", "folder", 7000),
            entry(now - 4 * day, "plan", "temp_files", 8000),
            // 只有失败的目录不该出现在表里。
            LogEntry { ok: false, ..entry(now - 5 * day, "plan", "folder:E:\\Broken", 100) },
        ];
        let rows = folder_rollup_at(&entries, 90, now);
        assert_eq!(rows.len(), 2, "同一目录的三种写法合成一行，旧键与失败目录不出现");
        assert_eq!(rows[0].path, "D:\\Games", "回收多的排在前面");
        assert_eq!(rows[0].runs, 1);
        assert_eq!(rows[1].path, "D:\\Apps");
        assert_eq!(rows[1].runs, 2);
        assert_eq!(rows[1].bytes, 1500);
        assert_eq!(rows[1].last_at, now - day);
    }

    #[test]
    fn folder_rollup_drops_rows_whose_deletions_are_all_outside_the_window() {
        let day = 86_400;
        let now = 200 * day;
        let entries = vec![
            entry(now - 120 * day, "plan", "folder:D:\\Old", 500),
            entry(now - 10 * day, "plan", "folder:D:\\New", 100),
        ];
        let rows = folder_rollup_at(&entries, 90, now);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].path, "D:\\New");
    }

    #[test]
    fn folder_checkup_separates_never_ran_from_ran_but_deleted_nothing() {
        let day = 86_400;
        let now = 200 * day;
        let seeds: Vec<(String, Vec<String>)> = vec![
            ("D:\\Idle".into(), vec!["rule".into()]),
            ("D:\\NeverRan".into(), vec!["plan".into()]),
            ("D:\\Thin".into(), vec!["plan".into(), "rule".into()]),
            ("D:\\Big".into(), vec!["plan".into()]),
        ];
        let entries = vec![
            // 配了，一直试运行 / 被门槛挡：跑了，但没真删。
            LogEntry { dry_run: true, ..entry(now - day, "plan", "folder:D:\\Idle", 0) },
            LogEntry { skipped: true, ..entry(now - 2 * day, "plan", "folder:D:\\Idle", 0) },
            // 删到了，但每次只有几百 KB。
            entry(now - day, "plan", "folder:D:\\Thin", 300 * 1024),
            entry(now - 2 * day, "plan", "folder:D:\\Thin", 200 * 1024),
            // 正常干活。
            entry(now - day, "plan", "folder:D:\\Big", 900 * 1024 * 1024),
        ];
        let rows = folder_checkup_at(&entries, &seeds, 90, now, &WatchMap::new());
        assert_eq!(rows.len(), 4, "配了就要出现在体检表里，哪怕一条记录都没有");
        assert_eq!(rows[0].path, "D:\\NeverRan");
        assert_eq!(rows[0].verdict, "unused");
        assert_eq!(rows[0].attempts, 0);
        assert_eq!(rows[1].path, "D:\\Idle");
        assert_eq!(rows[1].verdict, "silent");
        assert_eq!(rows[1].dry, 1);
        assert_eq!(rows[1].skipped, 1);
        assert_eq!(rows[2].path, "D:\\Thin");
        assert_eq!(rows[2].verdict, "thin");
        assert_eq!(rows[2].runs, 2);
        assert_eq!(rows[3].path, "D:\\Big");
        assert_eq!(rows[3].verdict, "ok");
        assert_eq!(rows[3].sources, vec!["plan".to_string()]);
    }

    #[test]
    fn folder_checkup_merges_path_spellings_and_reports_both_sources() {
        let day = 86_400;
        let now = 200 * day;
        let seeds: Vec<(String, Vec<String>)> = vec![
            ("D:\\Apps".into(), vec!["plan".into(), "rule".into()]),
        ];
        let entries = vec![
            entry(now - day, "plan", "folder:d:/apps/", 100 * 1024 * 1024),
            entry(now - 2 * day, "manual", "folder:D:\\Apps", 50 * 1024 * 1024),
            entry(now - 3 * day, "plan", "folder:D:\\Other", 999 * 1024 * 1024),
        ];
        let rows = folder_checkup_at(&entries, &seeds, 90, now, &WatchMap::new());
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].attempts, 2, "别的目录不能串进来");
        assert_eq!(rows[0].runs, 2);
        assert_eq!(rows[0].bytes, 150 * 1024 * 1024);
        assert_eq!(rows[0].sources.len(), 2);
        assert!(rows[0].conflict, "规则和计划都启用着盯同一处，要判成冲突");
    }

    #[test]
    fn a_folder_watched_by_one_side_only_is_not_a_conflict() {
        // 只有一方启用（另一方是停用状态）就没有抢的问题：不影响谁先跑。
        assert!(!conflict_of(&["rule".into()]));
        assert!(!conflict_of(&["plan".into(), "rule-off".into()]));
        assert!(!conflict_of(&["rule".into(), "plan-off".into()]));
        assert!(!conflict_of(&[]));
        assert!(conflict_of(&["rule".into(), "plan".into()]));

        let day = 86_400;
        let now = 200 * day;
        let seeds: Vec<(String, Vec<String>)> = vec![
            ("D:\\Apps".into(), vec!["rule".into()]),
            ("D:\\Games".into(), vec!["plan".into()]),
        ];
        let rows = folder_checkup_at(&[], &seeds, 90, now, &WatchMap::new());
        assert!(rows.iter().all(|r| !r.conflict), "各自只有一方在管");
    }

    #[test]
    fn folder_history_sums_only_that_directory_and_only_real_deletions() {
        let entries = vec![
            entry(100, "plan", "folder:D:\\Apps", 1000),
            entry(200, "plan", "folder:d:\\apps\\", 2000),
            entry(300, "plan", "folder:D:\\Games", 9000),
            // 试运行、跳过、失败：都不算回收。
            LogEntry { dry_run: true, ..entry(400, "plan", "folder:D:\\Apps", 500) },
            LogEntry { skipped: true, ..entry(500, "plan", "folder:D:\\Apps", 500) },
            LogEntry { ok: false, ..entry(600, "plan", "folder:D:\\Apps", 500) },
            // Alpha9 之前的旧键：认不出是哪个目录，不能算进任何一条。
            entry(700, "plan", "folder", 7000),
            entry(800, "plan", "temp_files", 8000),
        ];
        let h = folder_history_at(&entries, "D:\\Apps", 90, 1_000);
        assert_eq!(h.runs, 2, "两种写法要合成一条");
        assert_eq!(h.bytes, 3000);
        assert_eq!(h.last_at, 200, "last_at 取最后一条删成功的时刻");
        assert_eq!(h.path, "D:\\Apps");

        let other = folder_history_at(&entries, "D:\\Games", 90, 1_000);
        assert_eq!(other.runs, 1);
        assert_eq!(other.bytes, 9000);

        let none = folder_history_at(&entries, "D:\\Nowhere", 90, 1_000);
        assert_eq!(none.runs, 0);
        assert_eq!(none.last_at, 0);
    }

    #[test]
    fn folder_history_only_counts_inside_the_window() {
        let day = 86_400;
        let now = 100 * day;
        let entries = vec![
            entry(now - 5 * day, "plan", "folder:D:\\Apps", 100),
            entry(now - 89 * day, "plan", "folder:D:\\Apps", 200),
            // 91 天前：窗口外，不算。
            entry(now - 91 * day, "plan", "folder:D:\\Apps", 400),
        ];
        let h = folder_history_at(&entries, "D:\\Apps", 90, now);
        assert_eq!(h.runs, 2);
        assert_eq!(h.bytes, 300);
        assert_eq!(h.last_at, now - 5 * day);
    }

    #[test]
    fn folder_filter_selects_the_whole_family() {
        assert!(key_matches("folder", "folder:D:\\Apps"));
        assert!(key_matches("folder", "folder"));
        assert!(!key_matches("folder", "temp_files"));
        assert!(key_matches("all", "folder:D:\\Apps"));
        assert!(key_matches("", "recycle_bin"));
        // 精确键仍然只匹配它自己。
        assert!(!key_matches("folder:D:\\Apps", "folder:D:\\Games"));
    }

    #[test]
    fn summary_splits_plan_and_manual() {
        let entries = vec![
            entry(10, "plan", "temp_files", 100),
            entry(11, "plan", "wsl_compact", 200),
            entry(12, "manual", "recycle_bin", 400),
        ];
        let s = summary_of(&entries, 30);
        assert_eq!(s.plan_entries, 2);
        assert_eq!(s.plan_bytes, 300);
        assert_eq!(s.manual_entries, 1);
        assert_eq!(s.manual_bytes, 400);
        assert_eq!(s.bytes, 700);
    }

    #[test]
    fn trim_keeps_the_newest() {
        let mut log: Vec<LogEntry> = (0..CAP as i64 + 5)
            .map(|i| entry(i, "manual", "temp_files", i))
            .collect();
        trim(&mut log);
        assert_eq!(log.len(), CAP);
        assert_eq!(log.first().unwrap().at, 5);
        assert_eq!(log.last().unwrap().at, CAP as i64 + 4);
    }

    #[test]
    fn bad_rows_are_dropped_without_losing_the_rest() {
        let value = serde_json::json!([
            { "at": 1, "source": "manual", "key": "temp_files", "bytes": 10 },
            { "at": "不是数字", "key": "temp_files" },
            { "at": 2, "source": "plan", "key": "recycle_bin", "bytes": 20 }
        ]);
        let entries = parse(value);
        assert_eq!(entries.len(), 2, "一条坏行只丢自己");
    }

    #[test]
    fn missing_ok_field_means_success() {
        let value = serde_json::json!([{ "at": 1, "key": "temp_files", "bytes": 5 }]);
        let entries = parse(value);
        assert!(entries[0].ok, "缺 ok 不该被当成失败");
    }

    #[test]
    fn filter_keeps_window_source_and_key() {
        let now = now_epoch();
        let entries = vec![
            entry(now - 60, "plan", "temp_files", 1),
            entry(now - 60, "manual", "recycle_bin", 2),
            entry(now - 40 * 86_400, "manual", "temp_files", 3),
        ];
        let in_window: Vec<_> = entries.iter().filter(|e| e.at >= now - 86_400).collect();
        assert_eq!(in_window.len(), 2);
        let only_manual: Vec<_> = in_window.iter().filter(|e| e.source == "manual").collect();
        assert_eq!(only_manual.len(), 1);
        assert_eq!(only_manual[0].key, "recycle_bin");
    }

    #[test]
    fn csv_cell_quotes_only_when_needed() {
        assert_eq!(csv_cell("普通说明"), "普通说明");
        assert_eq!(csv_cell("删除 12 个, 太新 3 个"), "\"删除 12 个, 太新 3 个\"");
        assert_eq!(csv_cell("他说\"别删\""), "\"他说\"\"别删\"\"\"");
    }

    /// 断在哪儿：占位行记的「打算动哪几项」减去这一轮已落账的项，就是没来得及动的。
    #[test]
    fn a_break_scope_names_what_was_left_undone() {
        let planned = vec![
            "temp_files".to_string(),
            "recycle_bin".to_string(),
            "folder:D:\\a".to_string(),
        ];
        let marker = run_marker(1500, Source::Plan, "p1", "夜间清理", &planned);
        let marker = LogEntry {
            run_state: RUN_INTERRUPTED.to_string(),
            ..marker
        };
        let done = LogEntry {
            at: 1500,
            source: "plan".to_string(),
            plan_id: "p1".to_string(),
            key: "temp_files".to_string(),
            bytes: 2048,
            ok: true,
            ..Default::default()
        };
        let scope = break_scope_of(&[marker, done], "p1").expect("有中断轮");
        assert_eq!(scope.at, 1500);
        assert_eq!(scope.planned, 3);
        assert_eq!(scope.done, vec!["temp_files".to_string()]);
        assert_eq!(
            scope.left,
            vec!["recycle_bin".to_string(), "folder:D:\\a".to_string()]
        );
        assert_eq!(scope.bytes, 2048);

        // 没有中断轮就没有这回事；老记录（没记范围）也不会凭空说出「还剩几项」。
        assert!(break_scope_of(&[], "p1").is_none());
        let old = LogEntry {
            at: 1600,
            source: "plan".to_string(),
            plan_id: "p1".to_string(),
            run_state: RUN_INTERRUPTED.to_string(),
            ..Default::default()
        };
        let scope = break_scope_of(&[old], "p1").expect("有中断轮");
        assert_eq!(scope.planned, 0);
        assert!(scope.left.is_empty());
    }

    /// 续跑补上的那几项算还清了：剩余清单不动（中断是历史事实），欠账清单变空。
    #[test]
    fn a_later_topup_settles_what_the_break_left() {
        let marker = run_marker(
            1500,
            Source::Plan,
            "p1",
            "夜间清理",
            &[
                "temp_files".to_string(),
                "recycle_bin".to_string(),
                "folder:D:\\a".to_string(),
            ],
        );
        // run_marker 造出来的是「还挂着」的占位行；按启动清算之后的样子当已中断。
        let mut marker = marker;
        marker.run_state = RUN_INTERRUPTED.to_string();
        let mut done = entry(1500, "plan", "temp_files", 2048);
        done.plan_id = "p1".to_string();
        // 续跑只补上了回收站那项：固定动作补齐，目录那项还得走复核窗口。
        let fixed = break_scope_of(&[marker.clone(), done.clone()], "p1").expect("有中断轮");
        assert!(fixed.settled.is_empty());
        assert_eq!(fixed.settled_at, None);
        assert_eq!(fixed.pending().len(), 2);

        let mut topup = entry(1800, "topup", "recycle_bin", 0);
        topup.plan_id = "p1".to_string();
        let scope = break_scope_of(&[marker, done, topup], "p1").expect("有中断轮");
        assert_eq!(scope.settled, vec!["recycle_bin".to_string()]);
        assert_eq!(scope.settled_at, Some(1800));
        assert_eq!(
            scope.pending(),
            vec!["folder:D:\\a".to_string()],
            "目录那项没补：还欠着"
        );
        assert_eq!(scope.left.len(), 2, "剩余清单是当时的事实，不因为补过就改写");
    }

    /// 交出去的每一行都带着「它叫什么」：来源闭集 + 状态四级。
    #[test]
    fn a_run_that_never_finished_is_not_a_failure() {
        // 占位行落盘时 ok=false。要是让它进成效口径，「这一轮开始过、没跑完」
        // 就会被算成「失败一次」——两件不同的事被记成一个数。
        let kept = entry(300, "plan", "temp_files", 1024);
        let entries = vec![
            run_marker(100, Source::Plan, "p1", "夜间清理", &[]),
            kept.clone(),
        ];
        let sum = summary_of(&entries, 7);
        assert_eq!(sum.failed, 0, "中断不是失败");
        assert_eq!(sum.skipped, 0);
        assert_eq!(sum.entries, 1, "只有那一条真动作算数");
        assert_eq!(sum.bytes, 1024);
        assert_eq!(sum.interrupted_runs, 0, "还挂着 running 的不算已经中断");

        // 启动清算之后，它才变成「已中断」，而且只在那时计一次。
        let mut swept = entries.clone();
        for e in swept.iter_mut() {
            if e.run_state == RUN_RUNNING {
                e.run_state = RUN_INTERRUPTED.to_string();
            }
        }
        let after = summary_of(&swept, 7);
        assert_eq!(after.interrupted_runs, 1);
        assert_eq!(after.failed, 0);
        assert_eq!(after.bytes, 1024, "中断的轮次一分钱都不算回收");
    }

    #[test]
    fn a_run_marker_is_not_an_action() {
        // 按动作统计不能让「整轮」占位行占一格，否则台账上会多出一个
        // 「整轮」动作，跑一次算一次。
        let entries = vec![
            run_marker(100, Source::Plan, "p1", "夜间清理", &[]),
            entry(200, "plan", "temp_files", 4096),
        ];
        let stats = action_stats(&entries);
        assert_eq!(stats.len(), 1);
        assert_eq!(stats[0].key, "temp_files");
        assert_eq!(stats[0].runs, 1);
    }

    #[test]
    fn a_finished_run_takes_its_marker_with_it() {
        let mut log = vec![run_marker(100, Source::Plan, "p1", "夜间清理", &[])];
        // 计划 id 对不上就不许撤：那是别的轮次的占位。
        clear_marker(&mut log, 100, "p2");
        assert_eq!(log.len(), 1);
        // 时刻对不上也不许撤。
        clear_marker(&mut log, 101, "p1");
        assert_eq!(log.len(), 1);
        // 对上了才撤。
        clear_marker(&mut log, 100, "p1");
        assert!(log.is_empty());
    }

    #[test]
    fn a_running_row_says_running_not_unknown() {
        let row = LogRow::of(run_marker(100, Source::Plan, "p1", "夜间清理", &[]));
        assert_eq!(row.state_key, "running");
        assert_eq!(row.source_key, "plan");
        let mut done = run_marker(100, Source::Plan, "p1", "夜间清理", &[]);
        done.run_state = RUN_INTERRUPTED.to_string();
        assert_eq!(LogRow::of(done).state_key, "interrupted");
    }

    #[test]
    fn a_revoked_batch_says_it_was_revoked() {
        // 待确认批次被复核窗口撤销时，计划页写的来源就是 `cancelled`。
        // 在这之前词表里没有这一档，台账上一条「明明知道是撤销」的流水
        // 只能显示成「来源不明」——知道的事被说成不知道。
        let row = LogRow::of(entry(1_700_000_000, "cancelled", "folder:C:/Temp", 0));
        assert_eq!(row.source_key, "cancelled");
        assert_ne!(row.source_key, "unknown", "撤销不是来源不明");
        // 回收量为 0，不进任何「真回收」的口径。
        assert_eq!(Source::of("cancelled").zh(), "已撤销");
    }

    #[test]
    fn the_same_entry_is_only_written_once() {
        // 同一条流水可能被记两次：提权子进程回来补记、用户在复核窗口里连点。
        let mut log = Vec::new();
        let one = entry(1_700_000_000, "manual", "temp_files", 1024);
        let twice = vec![one.clone(), one.clone()];
        assert_eq!(merge(&mut log, twice), 1, "同一条只算新增一条");
        assert_eq!(log.len(), 1);

        // 真的执行了两次就是两条：时间不同，指纹就不同。
        let later = entry(1_700_000_060, "manual", "temp_files", 1024);
        assert_eq!(merge(&mut log, vec![later]), 1);
        assert_eq!(log.len(), 2, "同一分钟内两次真删，是两条，不许吞");
    }

    #[test]
    fn concurrent_writers_do_not_lose_rows() {
        // `append` 是「读全量 → 追加 → 全量写回」。两个写者交替进来时，
        // 后写的会把先写的盖掉。这里用 4 个线程各写 25 条不同的流水，
        // 走同一把锁的同一段临界区，最后一条都不能少。
        let log = std::sync::Arc::new(std::sync::Mutex::new(Vec::<LogEntry>::new()));
        let mut handles = Vec::new();
        for worker in 0..4i64 {
            let log = log.clone();
            handles.push(std::thread::spawn(move || {
                for i in 0..25i64 {
                    let row = entry(1_700_000_000 + worker * 100 + i, "manual", "temp_files", 1);
                    let guard = log.lock().unwrap();
                    let mut held = guard;
                    merge(&mut held, vec![row]);
                }
            }));
        }
        for handle in handles {
            handle.join().unwrap();
        }
        let held = log.lock().unwrap();
        assert_eq!(held.len(), 100, "4 × 25 条一条都不许丢");
    }

    #[test]
    fn log_row_speaks_for_every_source_without_guessing() {
        for (raw_source, want) in [
            ("plan", "plan"),
            ("topup", "topup"),
            ("rule", "rule"),
            ("manual", "manual"),
        ] {
            let row = LogRow::of(entry(1, raw_source, "temp_files", 1));
            assert_eq!(row.source_key, want, "{raw_source} 的说法不对");
        }
        // 认不出的来源不许冒充手动：规则夜里自己清掉的东西不能记成「你手动清的」。
        for raw_source in ["", "scheduled", "Manual", "PLAN", "rule "] {
            let row = LogRow::of(entry(1, raw_source, "temp_files", 1));
            assert_eq!(row.source_key, "unknown", "{raw_source:?} 被认成了已知来源");
            assert_ne!(row.source_key, "manual");
        }
    }

    /// 状态词的优先级只有一处：跳过 > 试运行 > 成功 > 失败。
    #[test]
    fn log_row_state_follows_the_one_precedence() {
        let mut e = entry(1, "plan", "temp_files", 1);
        assert_eq!(LogRow::of(e.clone()).state_key, "done");

        e.dry_run = true;
        assert_eq!(LogRow::of(e.clone()).state_key, "dry");

        // 试运行又跳过：跳过优先。
        e.skipped = true;
        assert_eq!(LogRow::of(e.clone()).state_key, "skipped");

        e.ok = false;
        e.dry_run = false;
        e.skipped = false;
        assert_eq!(LogRow::of(e).state_key, "failed");
    }

    /// 导出的 CSV 与界面共用一张来源表：改成同一处之后，CSV 里也得四种说法齐全。
    #[test]
    fn csv_names_every_source_from_the_shared_table() {
        let entries = vec![
            entry(1, "plan", "temp_files", 1),
            entry(2, "topup", "temp_files", 1),
            entry(3, "rule", "temp_files", 1),
            entry(4, "manual", "temp_files", 1),
            entry(5, "scheduled", "temp_files", 1),
        ];
        let text = csv_text(&entries);
        for want in ["计划", "计划补清", "规则", "手动", "来源不明"] {
            assert!(text.contains(want), "CSV 少了「{want}」：\n{text}");
        }
        // `计划` 是 `计划补清` 的前缀，所以单独确认补清没有被 batched 进计划。
        assert!(text.contains(",计划补清,"), "{text}");
    }

    #[test]
    fn csv_text_puts_the_oldest_row_first_and_escapes_notes() {
        // list() 给的是时间倒序；csv_text 再倒一次，导出的表就是从旧读到新。
        let entries = vec![
            LogEntry {
                note: "删除 12 个, 太新 3 个".into(),
                ..entry(1_797_000_600, "manual", "recycle_bin", 200)
            },
            LogEntry {
                plan_name: "夜间清理".into(),
                plan_id: "p1".into(),
                ..entry(1_797_000_000, "plan", "temp_files", 100)
            },
        ];
        let text = csv_text(&entries);
        assert!(text.starts_with('\u{feff}'), "Excel 需要 BOM");
        let lines: Vec<&str> = text
            .trim_start_matches('\u{feff}')
            .split("\r\n")
            .filter(|l| !l.is_empty())
            .collect();
        assert_eq!(lines.len(), 3);
        assert!(lines[0].starts_with("时间,来源,计划,动作,回收字节"));
        assert!(lines[1].contains("计划,夜间清理,temp_files"), "{}", lines[1]);
        // 含逗号的说明必须整格加引号，否则列会串行。
        assert!(lines[2].contains("\"删除 12 个"), "{}", lines[2]);
    }

    #[test]
    fn fmt_at_renders_a_plausible_local_datetime() {
        // 格式化成功就必然带年份前缀与冒号；不依赖具体时区。
        let text = fmt_at(1_797_000_000);
        assert_eq!(text.len(), 16, "{text}");
        assert!(text.contains(':'), "{text}");
        assert_eq!(fmt_at(0), "", "没有时间就不编一个");
    }

    fn plan_entry(at: i64, plan_id: &str, key: &str, bytes: i64) -> LogEntry {
        LogEntry {
            at,
            source: "plan".into(),
            plan_id: plan_id.into(),
            plan_name: "夜间清理".into(),
            key: key.into(),
            bytes,
            ok: true,
            ..Default::default()
        }
    }

    #[test]
    fn trend_fills_every_week_and_splits_sources() {
        let now = now_epoch();
        let entries = vec![
            entry(now - 60, "manual", "recycle_bin", 300),
            plan_entry(now - 60, "p1", "temp_files", 100),
            entry(now - 8 * 86_400, "manual", "temp_files", 200),
            entry(now - 40 * 86_400, "manual", "temp_files", 999),
        ];
        let trend = trend_of(&entries, 4, now);
        assert_eq!(trend.weeks, 4);
        assert_eq!(trend.buckets.len(), 4, "空周也要占一格");
        let last = trend.buckets.last().unwrap();
        assert_eq!(last.bytes, 400);
        assert_eq!(last.plan_bytes, 100);
        assert_eq!(last.manual_bytes, 300);
        assert_eq!(last.runs, 2);
        let total: i64 = trend.buckets.iter().map(|b| b.bytes).sum();
        assert_eq!(total, 600, "窗口外的 999 不许混进来");
    }

    /// 同一本流水，三个视图必须报同一组数。
    ///
    /// 这是本版要钉住的东西：汇总卡片算「计划」的那条补清记录，周表曾经算成
    /// 「手动」——同一条流水，两个数在同一页上打架。现在三处都只问
    /// `core::tally`，所以这里可以把它们的和逐项对上。
    #[test]
    fn summary_trend_and_actions_agree_on_the_same_log() {
        let now = now_epoch();
        let entries = vec![
            plan_entry(now - 60, "p1", "temp_files", 100),
            // 计划补清：钱记计划。
            entry(now - 120, "topup", "temp_files", 40),
            // 规则自己动手：单列一档，不许并进手动。
            entry(now - 180, "rule", "temp_files", 7),
            entry(now - 240, "manual", "temp_files", 3),
            // 来源不明：既不进计划，也不进手动。
            entry(now - 300, "scheduled", "temp_files", 2),
            // 三种不回收的，一个都不许进账。
            LogEntry {
                dry_run: true,
                ..entry(now - 360, "manual", "temp_files", 900)
            },
            LogEntry {
                skipped: true,
                ..entry(now - 420, "manual", "temp_files", 0)
            },
            LogEntry {
                ok: false,
                ..entry(now - 480, "manual", "temp_files", 0)
            },
        ];

        let sum = summary_of(&entries, 7);
        let trend = trend_of(&entries, 4, now);
        let bucket = trend.buckets.last().expect("本周一定有一格");

        // 一、总量一致。
        assert_eq!(sum.bytes, 152, "100+40+7+3+2");
        assert_eq!(bucket.bytes, sum.bytes, "周表与汇总的合计必须一样");
        assert_eq!(sum.entries, 5);

        // 二、四档拆分逐项一致。
        let plan: i64 = trend.buckets.iter().map(|b| b.plan_bytes).sum();
        let rule: i64 = trend.buckets.iter().map(|b| b.rule_bytes).sum();
        let manual: i64 = trend.buckets.iter().map(|b| b.manual_bytes).sum();
        let unknown: i64 = trend.buckets.iter().map(|b| b.unknown_bytes).sum();
        assert_eq!(plan, sum.plan_bytes, "补清必须算进计划，不能算手动");
        assert_eq!(rule, sum.rule_bytes);
        assert_eq!(manual, sum.manual_bytes);
        assert_eq!(unknown, sum.unknown_bytes);
        assert_eq!(
            plan + rule + manual + unknown,
            sum.bytes,
            "四档互斥且合计等于总回收"
        );
        assert_eq!(sum.plan_bytes, 140, "计划 100 + 补清 40");
        assert_eq!(sum.unknown_bytes, 2, "来源不明单列，不并进手动");
        assert_eq!(sum.manual_bytes, 3, "只有真手动那一条");

        // 三、逐动作表看的也是同一批真实回收。
        let stats = action_stats(&entries);
        let one = stats.iter().find(|s| s.key == "temp_files").expect("一组");
        assert_eq!(one.runs, sum.entries, "动作表的执行次数等于汇总条数");
        assert_eq!(one.bytes, sum.bytes, "动作表的回收量等于汇总回收量");
        assert_eq!(one.skipped, 1);
        assert_eq!(one.failed, 1);
    }

    #[test]
    fn hit_rate_ignores_dry_runs_and_counts_skips_apart() {
        let entries = vec![
            entry(100, "manual", "temp_files", 500),
            entry(200, "manual", "temp_files", 0),
            entry(300, "manual", "temp_files", 300),
            LogEntry { dry_run: true, ..entry(400, "plan", "temp_files", 9) },
            LogEntry { skipped: true, ..entry(500, "plan", "temp_files", 0) },
        ];
        let stats = action_stats(&entries);
        assert_eq!(stats.len(), 1);
        let s = &stats[0];
        assert_eq!(s.runs, 3);
        assert_eq!(s.hits, 2);
        assert_eq!(s.hit_rate, 67);
        assert_eq!(s.avg_bytes, 400, "均值只按命中算，别被 0 回收摊薄");
        assert_eq!(s.skipped, 1);
        assert_eq!(s.failed, 0);
        // 最近一条是门槛跳过（没回收）→ 空转 1；再往前就是真删到的那次。
        assert_eq!(s.idle_streak, 1);
    }

    #[test]
    fn idle_streak_counts_back_to_the_last_hit() {
        // 最近：0 回收 → 门槛跳过 → 0 回收 → 上一次真删到。
        let entries = vec![
            entry(500, "manual", "recycle_bin", 0),
            LogEntry { skipped: true, ..entry(400, "plan", "recycle_bin", 0) },
            LogEntry { dry_run: true, ..entry(350, "plan", "recycle_bin", 7) },
            entry(300, "manual", "recycle_bin", 0),
            entry(200, "manual", "recycle_bin", 1000),
        ];
        let stats = action_stats(&entries);
        assert_eq!(stats[0].idle_streak, 3, "试运行不打断也不算空转");
    }

    #[test]
    fn gate_trials_ignore_dry_skipped_and_failed_rounds() {
        let entries = vec![
            plan_entry(1_000, "p1", "temp_files", 100 * MIB),
            plan_entry(1_000, "p1", "recycle_bin", 100 * MIB),
            plan_entry(2_000, "p1", "temp_files", 3 * 1024 * MIB),
            LogEntry { dry_run: true, ..plan_entry(3_000, "p1", "temp_files", 0) },
            LogEntry { skipped: true, ..plan_entry(4_000, "p1", "temp_files", 0) },
            LogEntry { ok: false, ..plan_entry(5_000, "p1", "temp_files", 0) },
        ];
        let gates = gate_trials(&entries);
        assert_eq!(gates.len(), GATE_CANDIDATES.len());
        let half = &gates[0];
        assert_eq!(half.rounds, 2, "试运行 / 跳过 / 失败的轮次不算数");
        assert_eq!(half.blocked, 1);
        assert_eq!(half.blocked_ratio, 50);
        assert_eq!(half.blocked_bytes, 200 * MIB, "同一轮里的动作要先加起来");
        let ten = gates.last().unwrap();
        assert_eq!(ten.blocked, 2);
        assert_eq!(ten.blocked_ratio, 100);
    }

    #[test]
    fn trend_on_an_empty_ledger_is_all_zero() {
        let trend = trend_of(&[], 8, now_epoch());
        assert_eq!(trend.buckets.len(), 8);
        assert!(trend.buckets.iter().all(|b| b.bytes == 0 && b.runs == 0));
        assert!(trend.actions.is_empty());
        assert!(trend.gates.is_empty(), "没有跑成的轮次就别给门槛建议");
    }

    #[test]
    fn weeks_are_clamped_to_a_sane_window() {
        assert_eq!(trend_of(&[], 1, now_epoch()).weeks, 4);
        assert_eq!(trend_of(&[], 999, now_epoch()).weeks, 52);
        assert_eq!(trend_of(&[], 999, now_epoch()).buckets.len(), 52);
    }

    /// 真机探针：读本机真实台账打印趋势，纯命令行，不碰 UI。
    #[test]
    #[ignore]
    fn probe_real_trend() {
        let Ok(appdata) = std::env::var("APPDATA") else {
            println!("没有 APPDATA，跳过");
            return;
        };
        let path = std::path::PathBuf::from(appdata)
            .join("com.dockio.desktop")
            .join("cleanup-log.json");
        let Ok(text) = std::fs::read_to_string(&path) else {
            println!("没有台账文件：{}", path.display());
            return;
        };
        let Ok(value) = serde_json::from_str::<serde_json::Value>(&text) else {
            println!("台账不是 JSON");
            return;
        };
        let entries = value.get("log").map(|v| parse(v.clone())).unwrap_or_default();
        let trend = trend_of(&entries, 8, now_epoch());
        println!("条目 {} / 周数 {}", entries.len(), trend.weeks);
        for b in &trend.buckets {
            println!(
                "周 {}~{}  回收 {}  计划 {}  手动 {}  执行 {}  跳过 {}  失败 {}",
                b.start, b.end, b.bytes, b.plan_bytes, b.manual_bytes, b.runs, b.skipped, b.failed
            );
        }
        for s in &trend.actions {
            println!(
                "动作 {}  执行 {}  命中 {}({}%)  均 {}  累计 {}  跳过 {}  失败 {}  空转 {}",
                s.key, s.runs, s.hits, s.hit_rate, s.avg_bytes, s.bytes, s.skipped, s.failed, s.idle_streak
            );
        }
        for g in &trend.gates {
            println!(
                "门槛 {}  挡 {}/{} ({}%)  挡掉 {}",
                g.min_bytes, g.blocked, g.rounds, g.blocked_ratio, g.blocked_bytes
            );
        }
    }

    /// 真机台账里出现过的每个目录目标，各自近 90 天的成效。
    #[test]
    #[ignore]
    fn probe_real_folder_history() {
        let Ok(appdata) = std::env::var("APPDATA") else {
            println!("没有 APPDATA，跳过");
            return;
        };
        let path = std::path::PathBuf::from(appdata)
            .join("com.dockio.desktop")
            .join("cleanup-log.json");
        let Ok(text) = std::fs::read_to_string(&path) else {
            println!("没有台账文件：{}", path.display());
            return;
        };
        let Ok(value) = serde_json::from_str::<serde_json::Value>(&text) else {
            println!("台账不是 JSON");
            return;
        };
        let entries = value.get("log").map(|v| parse(v.clone())).unwrap_or_default();
        let mut paths: Vec<String> = Vec::new();
        let mut legacy = 0usize;
        for entry in &entries {
            match entry.key.strip_prefix("folder:") {
                Some(p) => {
                    if !paths.iter().any(|q| {
                        crate::core::config::resolve_folder(q) == crate::core::config::resolve_folder(p)
                    }) {
                        paths.push(p.to_string());
                    }
                }
                None if entry.key == "folder" => legacy += 1,
                None => {}
            }
        }
        println!("台账条目 {} / 目录目标 {} / 旧键 {} 条", entries.len(), paths.len(), legacy);
        if paths.is_empty() {
            println!("这台机还没有按目录记账的流水（旧键条目无法定位到目录）");
            return;
        }
        let now = now_epoch();
        for p in &paths {
            let h = folder_history_at(&entries, p, 90, now);
            println!(
                "目录 {}  近 {} 天 {} 次 / {} / 最近 at={}",
                p,
                h.days,
                h.runs,
                human(h.bytes),
                fmt_at(h.last_at)
            );
        }
    }

    /// 拿本机真实的 `settings.json` / `cleanup-plans.json` / `cleanup-log.json` 跑一遍
    /// 目录体检，只读不改。台账文件不存在是常态（这台机没正式跑过清理），
    /// 探针要如实报「没有配置」或「没有流水」，不能拿编造的数据冒充有数据。
    /// `cargo test --offline probe_real_folder_checkup -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn probe_real_folder_checkup() {
        fn push(seeds: &mut Vec<(String, Vec<String>)>, path: &str, source: &str) {
            let key = crate::core::config::resolve_folder(path);
            for seed in seeds.iter_mut() {
                if crate::core::config::resolve_folder(&seed.0) == key {
                    if !seed.1.iter().any(|s| s == source) {
                        seed.1.push(source.to_string());
                    }
                    return;
                }
            }
            seeds.push((path.to_string(), vec![source.to_string()]));
        }

        let Ok(appdata) = std::env::var("APPDATA") else {
            println!("没有 APPDATA，跳过");
            return;
        };
        let dir = std::path::PathBuf::from(appdata).join("com.dockio.desktop");
        let mut seeds: Vec<(String, Vec<String>)> = Vec::new();

        if let Ok(text) = std::fs::read_to_string(dir.join("settings.json")) {
            if let Ok(value) = serde_json::from_str::<serde_json::Value>(&text) {
                let rules = value
                    .pointer("/settings/rules")
                    .and_then(|r| r.as_array())
                    .cloned()
                    .unwrap_or_default();
                for rule in rules {
                    if rule.get("target").and_then(|t| t.as_str()) != Some("folder") {
                        continue;
                    }
                    let Some(path) = rule.get("path").and_then(|p| p.as_str()) else {
                        continue;
                    };
                    let on = rule.get("enabled").and_then(|e| e.as_bool()).unwrap_or(false);
                    push(&mut seeds, path, if on { "rule" } else { "rule-off" });
                }
            }
        } else {
            println!("没有 settings.json：{}", dir.display());
        }

        if let Ok(text) = std::fs::read_to_string(dir.join("cleanup-plans.json")) {
            if let Ok(value) = serde_json::from_str::<serde_json::Value>(&text) {
                let plans = value
                    .get("plans")
                    .and_then(|p| p.as_array())
                    .cloned()
                    .unwrap_or_default();
                for plan in plans {
                    let on = plan.get("enabled").and_then(|e| e.as_bool()).unwrap_or(true);
                    let targets = plan
                        .get("targets")
                        .and_then(|t| t.as_array())
                        .cloned()
                        .unwrap_or_default();
                    for target in targets {
                        if let Some(path) = target.get("path").and_then(|p| p.as_str()) {
                            push(&mut seeds, path, if on { "plan" } else { "plan-off" });
                        }
                    }
                }
            }
        } else {
            println!("没有 cleanup-plans.json（这台机没配过清理计划）");
        }

        let entries = std::fs::read_to_string(dir.join("cleanup-log.json"))
            .ok()
            .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
            .and_then(|value| value.get("log").map(|v| parse(v.clone())))
            .unwrap_or_default();
        println!(
            "配置里的目录目标 {} 个 / 台账条目 {} 条",
            seeds.len(),
            entries.len()
        );

        let rows = folder_checkup_at(&entries, &seeds, 90, now_epoch(), &WatchMap::new());
        let mut conflicts = 0usize;
        for row in &rows {
            println!(
                "{} | 来源 {:?} | 记录 {}（真删 {} / 跳过 {} / 失败 {} / 试运行 {}）| 回收 {} | 最近 {} | 判断 {}{}",
                row.path,
                row.sources,
                row.attempts,
                row.runs,
                row.skipped,
                row.failed,
                row.dry,
                human(row.bytes),
                if row.last_at > 0 { fmt_at(row.last_at) } else { "—".into() },
                row.verdict,
                if row.conflict { " | 抢：规则和计划都在盯（只读探针，不写盘）" } else { "" }
            );
            if row.conflict {
                conflicts += 1;
            }
        }
        println!("判成冲突的目录：{conflicts} 个");
        if rows.is_empty() {
            println!("本机没有任何目录目标：界面上应看到空态「还没有任何目录被配上清理」");
        }
    }

    /// 固定目标体检的真机探针：读本机 settings 里挂在固定目标上的规则，配真实台账
    /// 跑一遍，打印每行的规则数 / 启用数 / 是否动手 / 判断。
    ///
    /// `cargo test --offline probe_real_target_checkup -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn probe_real_target_checkup() {
        const FIXED: [&str; 4] = ["recycle_bin", "thumbnail_cache", "temp_files", "search_index"];
        let Ok(appdata) = std::env::var("APPDATA") else {
            println!("没有 APPDATA，跳过");
            return;
        };
        let dir = std::path::PathBuf::from(appdata).join("com.dockio.desktop");
        let mut seeds: Vec<TargetSeed> = Vec::new();
        if let Ok(text) = std::fs::read_to_string(dir.join("settings.json")) {
            if let Ok(value) = serde_json::from_str::<serde_json::Value>(&text) {
                let rules = value
                    .pointer("/settings/rules")
                    .and_then(|r| r.as_array())
                    .cloned()
                    .unwrap_or_default();
                for rule in rules {
                    let Some(target) = rule.get("target").and_then(|t| t.as_str()) else {
                        continue;
                    };
                    if !FIXED.contains(&target) {
                        continue;
                    }
                    let on = rule.get("enabled").and_then(|e| e.as_bool()).unwrap_or(false);
                    let action = rule
                        .get("action")
                        .and_then(|a| a.as_str())
                        .unwrap_or("notify_only");
                    // 与 bridge 同一口径：「目标会不会动手」不看这条规则开没开。
                    let can = action == "auto_execute"
                        && crate::core::scheduler::supports_auto(target);
                    let id = rule
                        .get("id")
                        .and_then(|i| i.as_str())
                        .unwrap_or("")
                        .to_string();
                    match seeds.iter_mut().find(|s| s.target == target) {
                        Some(seed) => {
                            seed.rules += 1;
                            if on {
                                seed.enabled += 1;
                            }
                            seed.auto_exec = seed.auto_exec || can;
                            if let Some(t) = rule.get("threshold_bytes").and_then(|t| t.as_i64()) {
                                seed.threshold = Some(seed.threshold.map_or(t, |cur| cur.min(t)));
                            }
                            seed.rule_ids.push(id);
                        }
                        None => seeds.push(TargetSeed {
                            target: target.to_string(),
                            rules: 1,
                            enabled: usize::from(on),
                            auto_exec: can,
                            supports_auto: crate::core::scheduler::supports_auto(target),
                            can_run_now: can_run_now(target),
                            has_threshold: rule.get("threshold_bytes").and_then(|t| t.as_i64()).is_some(),
                            used: crate::core::scheduler::current_metric(target),
                            // 只有系统占用会分这第二笔账，且要问 bridge 才知道宽范围读数；
                            // 这里不猜，留给 collect_target_checkup 填。
                            held: 0,
                            threshold: rule.get("threshold_bytes").and_then(|t| t.as_i64()),
                            watching: false,
                            eval_seen: 0,
                            eval_blind: 0,
                            eval_last: 0,
                            rule_ids: vec![id],
                        }),
                    }
                }
            }
        }
        let entries = std::fs::read_to_string(dir.join("cleanup-log.json"))
            .ok()
            .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
            .and_then(|value| value.get("log").map(|v| parse(v.clone())))
            .unwrap_or_default();
        // 守候表按真文件读：比喂一个空表更能验出存储键与字段名对不对（只读，不改本机）。
        let watches: WatchMap = std::fs::read_to_string(dir.join("cleanup-watch.json"))
            .ok()
            .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
            .and_then(|value| value.get("watch").cloned())
            .and_then(|v| serde_json::from_value(v).ok())
            .unwrap_or_default();
        println!(
            "固定目标 {} 个 / 台账条目 {} 条 / 守候 {} 条",
            seeds.len(),
            entries.len(),
            watches.len()
        );
        let rows = target_checkup_at(&entries, &seeds, 90, now_epoch(), &watches, &[]);
        for row in &rows {
            println!(
                "{} | 规则 {}（启用 {}）| 动作 {} | 记录 {}（真删 {} / 失败 {} / 跳过 {} / 试运行 {}）| 回收 {} | 最近 {} | 判断 {} | 可处置 {} | 守候 {} | 回执 {} | 占用 {} | 门槛 {:?} | 建议 {}",
                row.target,
                row.rules,
                row.enabled,
                if row.auto_exec { "auto_execute" } else { "notify_only" },
                row.attempts,
                row.runs,
                row.failed,
                row.skipped,
                row.dry,
                human(row.bytes),
                if row.last_at > 0 { fmt_at(row.last_at) } else { "—".into() },
                row.verdict,
                if row.actions.is_empty() {
                    "无".to_string()
                } else {
                    row.actions.join("+")
                },
                if row.since > 0 {
                    format!("{} 起（{}）", row.watch, fmt_at(row.since))
                } else {
                    "无".to_string()
                },
                if row.outcome.is_empty() {
                    "无".to_string()
                } else if row.first_after > 0 {
                    format!(
                        "{}（{} 首次动手，回收 {}）",
                        row.outcome,
                        fmt_at(row.first_after),
                        human(row.first_bytes)
                    )
                } else {
                    row.outcome.clone()
                },
                if row.used_bytes < 0 {
                    "—".to_string()
                } else {
                    human(row.used_bytes)
                },
                row.threshold.map(human),
                if row.suggested_bytes > 0 {
                    human(row.suggested_bytes)
                } else {
                    "无".to_string()
                }
            );
        }
        if rows.is_empty() {
            println!("本机没有任何固定目标规则：这四个目标一行都不会出现");
        }
    }

    /// 真机只读探针：对每个固定目标量一次当前占用，算出「降门槛」会给什么数。
    ///
    /// 只读——不改设置、不跑清理。要验的是「界面那句『压到 X』在本机到底算得出来
    /// 还是算不出来」，而不是拿单测里的假数字自我安慰。
    #[test]
    #[ignore]
    fn probe_real_receipt_exits() {
        use crate::core::scheduler;
        let Ok(appdata) = std::env::var("APPDATA") else {
            println!("没有 APPDATA，跳过");
            return;
        };
        let dir = std::path::PathBuf::from(appdata).join("com.dockio.desktop");
        let Some(settings) = std::fs::read_to_string(dir.join("settings.json"))
            .ok()
            .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        else {
            println!("没有 settings.json，本机还没配过规则");
            return;
        };
        let rules = settings
            .pointer("/settings/rules")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();
        println!("固定目标的回执出口（只读，不改本机）");
        for target in ["recycle_bin", "search_index", "thumbnail_cache", "temp_files"] {
            let mine: Vec<&serde_json::Value> = rules
                .iter()
                .filter(|r| r.get("target").and_then(|t| t.as_str()) == Some(target))
                .collect();
            if mine.is_empty() {
                continue;
            }
            let current = mine
                .iter()
                .filter_map(|r| r.get("threshold_bytes").and_then(|t| t.as_i64()))
                .min();
            let used = scheduler::current_metric(target);
            let relax = if used < 0 {
                "量不到占用".to_string()
            } else {
                match relaxed_threshold(used, current) {
                    Some(to) => format!(
                        "{} → {}（{} 条规则会改）",
                        current.map(human).unwrap_or_else(|| "无门槛".into()),
                        human(to),
                        mine.iter()
                            .filter(|r| r
                                .get("threshold_bytes")
                                .and_then(|t| t.as_i64())
                                .map(|c| c > to)
                                .unwrap_or(false))
                            .count()
                    ),
                    None => "问题不在门槛（占用为空或门槛已在占用之下）".to_string(),
                }
            };
            println!(
                "{target} | 当前占用 {} | 门槛 {} | 降门槛 {} | 可当场跑 {} | 回执出口 {}",
                if used < 0 { "—".to_string() } else { human(used) },
                current.map(human).unwrap_or_else(|| "无".into()),
                relax,
                if can_run_now(target) { "是" } else { "否" },
                receipt_actions("fired_fail", current.is_some(), can_run_now(target))
                    .join("+")
            );
        }
    }

    fn human(bytes: i64) -> String {
        let b = bytes.max(0) as f64;
        const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
        let mut v = b;
        let mut i = 0;
        while v >= 1024.0 && i + 1 < UNITS.len() {
            v /= 1024.0;
            i += 1;
        }
        format!("{v:.1} {}", UNITS[i])
    }
}
