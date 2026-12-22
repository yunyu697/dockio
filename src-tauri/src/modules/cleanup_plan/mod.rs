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
}

impl CleanupActions {
    pub fn any(&self) -> bool {
        self.temp_files || self.recycle_bin || self.thumbnail_cache || self.wsl_compact
    }

    /// 能被「回收量门槛」判定的动作。WSL 压缩的可回收量只有压缩后才知道，
    /// 停着的发行版也不唤醒去估，所以它不参加门槛：门槛不该把它挡掉。
    pub fn measurable(&self) -> bool {
        self.temp_files || self.recycle_bin || self.thumbnail_cache
    }
}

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
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CleanupRun {
    /// Unix 秒。
    pub at: i64,
    pub dry_run: bool,
    pub freed_bytes: i64,
    pub outcomes: Vec<ActionOutcome>,
    /// 整轮被门槛挡掉（一个文件都没删）。
    #[serde(default)]
    pub gated: bool,
    /// 被挡掉的原因，给历史看。
    #[serde(default)]
    pub reason: String,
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
}

fn yes() -> bool {
    true
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct PlanFile {
    #[serde(default)]
    plans: Vec<CleanupPlan>,
    #[serde(default)]
    history: Vec<CleanupRun>,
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
    if !plan.enabled || !plan.actions.any() {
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
    plans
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
    for plan in plans.iter().filter(|p| p.enabled && p.actions.any()) {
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
        .filter(|p| p.enabled && p.actions.any())
        .count();
    stats.next_run = next_occurrence(&file.plans, &now);
    stats
}

/// 新建或整体更新一条计划。`id` 为空时生成新的。
pub fn upsert(app: &AppHandle, mut plan: CleanupPlan) -> Result<CleanupPlan, String> {
    if plan.name.trim().is_empty() {
        return Err("计划需要一个名字".into());
    }
    if parse_hhmm(&plan.time).is_none() {
        return Err(format!("时间「{}」不是 HH:MM", plan.time));
    }
    if !plan.actions.any() {
        return Err("至少选一个清理动作".into());
    }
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
        *slot = plan.clone();
    }
    save_file(app, &file)?;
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
    let updated = plan.clone();
    save_file(app, &file)?;
    Ok(updated)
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
    if !plan.actions.any() {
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

// ------------------------------------------------------------------ 执行

fn outcome(key: &str, bytes: i64, ok: bool, note: impl Into<String>) -> ActionOutcome {
    ActionOutcome {
        key: key.to_string(),
        bytes,
        ok,
        note: note.into(),
        skipped: false,
    }
}

fn skipped_outcome(key: &str, note: impl Into<String>) -> ActionOutcome {
    ActionOutcome {
        key: key.to_string(),
        bytes: 0,
        ok: true,
        note: note.into(),
        skipped: true,
    }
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
        Ok(after) => outcome(
            "recycle_bin",
            (before - after.size_bytes).max(0),
            true,
            format!("清空后剩 {} 项", after.item_count),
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

fn human_bytes(bytes: i64) -> String {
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
fn gauge_cached(actions: &CleanupActions) -> (i64, usize) {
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
    (total, unknown)
}

/// 门槛判定：只有「设了门槛、全部动作都拿到快照、且估算低于门槛」才挡。
/// 纯函数，测试直接喂数。WSL 动作不参与——它的回收量压缩前不可知。
fn gate_blocks(min_bytes: i64, estimated: i64, unknown: usize) -> bool {
    min_bytes > 0 && unknown == 0 && estimated < min_bytes
}

fn execute(actions: &CleanupActions, dry_run: bool) -> CleanupRun {
    let mut outcomes = Vec::new();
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
    let freed_bytes = outcomes.iter().map(|o| o.bytes).sum();
    CleanupRun {
        at: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0),
        dry_run,
        freed_bytes,
        outcomes,
        gated: false,
        reason: String::new(),
    }
}

/// 真跑一条计划：先按门槛判断，必要时整轮跳过。
fn run_plan(plan: &CleanupPlan) -> CleanupRun {
    if plan.actions.measurable() && plan.min_bytes > 0 {
        let (estimated, unknown) = gauge_cached(&plan.actions);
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
            run.gated = true;
            run.reason = reason;
            return run;
        }
    }
    execute(&plan.actions, plan.dry_run)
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
        keys
    }
}

fn notify_plan(app: &AppHandle, plan: &CleanupPlan, run: &CleanupRun) {
    if !plan.notify || run.dry_run {
        return;
    }
    use tauri_plugin_notification::NotificationExt;
    let body = if run.gated {
        format!("{}：{}", plan.name, run.reason)
    } else {
        let skipped = run.outcomes.iter().filter(|o| o.skipped).count();
        let tail = if skipped > 0 {
            format!("，{skipped} 项跳过")
        } else {
            String::new()
        };
        format!("{}：回收 {}{}", plan.name, human_bytes(run.freed_bytes), tail)
    };
    let _ = app
        .notification()
        .builder()
        .title("Dockio 清理计划")
        .body(body)
        .show();
}

/// 手动执行一条计划（试运行也走这里）。试运行不受门槛影响：它本来就是量尺。
pub fn run_now(app: &AppHandle, id: &str, dry_run: bool) -> Result<CleanupRun, String> {
    let mut file = load_file(app);
    let plan = file
        .plans
        .iter_mut()
        .find(|p| p.id == id)
        .ok_or_else(|| format!("没有这个计划：{id}"))?;
    let run = if dry_run {
        execute(&plan.actions, true)
    } else {
        run_plan(plan)
    };
    let now = now_local();
    plan.last_run = Some(run.clone());
    if !dry_run {
        plan.last_key = minute_key(&now);
    }
    let notified = plan.clone();
    file.history.push(run.clone());
    if file.history.len() > HISTORY_CAP {
        let drop = file.history.len() - HISTORY_CAP;
        file.history.drain(0..drop);
    }
    save_file(app, &file)?;
    // 台账把手动执行也算进总账：成效卡上的回收量不能只算计划。
    crate::modules::cleanup_log::record_run(app, "manual", &notified.id, &notified.name, &run);
    notify_plan(app, &notified, &run);
    Ok(run)
}

/// 调度线程每轮调一次：到点、且这一分钟没跑过的计划就地执行。
/// 返回本轮真跑了几条（含被门槛跳过、记了历史的），供日志使用。
pub fn tick(app: &AppHandle) -> usize {
    let now = now_local();
    let mut file = load_file(app);
    let mut ran = 0usize;
    let mut notices: Vec<(CleanupPlan, CleanupRun)> = Vec::new();
    for plan in file.plans.iter_mut() {
        if !is_due(plan, &now) {
            continue;
        }
        let run = run_plan(plan);
        plan.last_run = Some(run.clone());
        plan.last_key = minute_key(&now);
        notices.push((plan.clone(), run.clone()));
        file.history.push(run);
        ran += 1;
    }
    if ran > 0 {
        if file.history.len() > HISTORY_CAP {
            let drop = file.history.len() - HISTORY_CAP;
            file.history.drain(0..drop);
        }
        let _ = save_file(app, &file);
        for (plan, run) in notices {
            crate::modules::cleanup_log::record_run(app, "plan", &plan.id, &plan.name, &run);
            notify_plan(app, &plan, &run);
        }
    }
    ran
}


#[cfg(test)]
mod tests {
    use super::*;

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
            },
            enabled,
            last_run: None,
            last_key: 0,
            min_bytes: 0,
            notify: false,
            dry_run: false,
        }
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

    fn run_at(at: i64, dry: bool, gated: bool, outcomes: Vec<ActionOutcome>) -> CleanupRun {
        CleanupRun {
            at,
            dry_run: dry,
            freed_bytes: outcomes.iter().map(|o| o.bytes).sum(),
            outcomes,
            gated,
            reason: String::new(),
        }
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
        };
        assert_eq!(
            actions.selected_keys(),
            vec!["temp_files", "recycle_bin", "thumbnail_cache", "wsl_compact"]
        );
    }

    #[test]
    fn skipped_outcomes_are_not_failures() {
        let s = skipped_outcome("wsl_compact", "有发行版在运行");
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
}
