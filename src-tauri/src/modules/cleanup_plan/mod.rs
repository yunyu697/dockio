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
use tauri_plugin_store::StoreExt;

const STORE_PATH: &str = "cleanup-plans.json";
const STORE_KEY: &str = "plans";
const HISTORY_CAP: usize = 30;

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
}

impl CleanupActions {
    pub fn any(&self) -> bool {
        self.temp_files || self.recycle_bin || self.thumbnail_cache
    }
}

/// One action's result inside a run.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ActionOutcome {
    /// temp_files | recycle_bin | thumbnail_cache
    pub key: String,
    pub bytes: i64,
    pub ok: bool,
    /// Human-readable detail: what was removed, or why it failed.
    pub note: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CleanupRun {
    /// Unix 秒。
    pub at: i64,
    pub dry_run: bool,
    pub freed_bytes: i64,
    pub outcomes: Vec<ActionOutcome>,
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

/// 这个计划此刻是否该跑。纯函数，测试直接喂时间。
pub fn is_due(plan: &CleanupPlan, now: &LocalTime) -> bool {
    if !plan.enabled || !plan.actions.any() {
        return false;
    }
    let Some((hour, minute)) = parse_hhmm(&plan.time) else {
        return false;
    };
    if now.hour != hour || now.minute != minute {
        return false;
    }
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
    // 同一分钟只跑一次：调度线程每 N 秒走一遍，不能一路删。
    plan.last_key != minute_key(now)
}

// ------------------------------------------------------------------ 存储

fn load_file(app: &AppHandle) -> PlanFile {
    let Ok(store) = app.store(STORE_PATH) else {
        return PlanFile::default();
    };
    match store.get(STORE_KEY) {
        Some(value) => serde_json::from_value::<PlanFile>(value).unwrap_or_default(),
        None => PlanFile::default(),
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

// ------------------------------------------------------------------ 执行

fn run_temp(dry: bool) -> ActionOutcome {
    // refresh() 会真走一遍 %TEMP%；这个动作被选中时这一步无法避免，因为要先
    // 知道有多少可删。走盘线程本身已降优先级（temp_files 内部处理）。
    let info = crate::modules::temp_files::refresh();
    if dry {
        return ActionOutcome {
            key: "temp_files".into(),
            bytes: info.size_bytes,
            ok: true,
            note: format!("{} 个文件可删（试运行，未删）", info.file_count),
        };
    }
    let result = crate::modules::temp_files::cleanup();
    ActionOutcome {
        key: "temp_files".into(),
        bytes: result.freed_bytes,
        ok: true,
        note: format!(
            "删除 {} 个，占用中 {} 个，太新跳过 {} 个",
            result.removed_count, result.locked_count, result.skipped_age
        ),
    }
}

fn run_recycle_bin(dry: bool) -> ActionOutcome {
    let before = match crate::modules::recycle_bin::query(true) {
        Ok(info) => info.size_bytes,
        Err(err) => {
            return ActionOutcome {
                key: "recycle_bin".into(),
                bytes: 0,
                ok: false,
                note: format!("读取回收站失败：{err}"),
            }
        }
    };
    if dry {
        return ActionOutcome {
            key: "recycle_bin".into(),
            bytes: before,
            ok: true,
            note: "可清空（试运行，未删）".into(),
        };
    }
    match crate::modules::recycle_bin::empty() {
        Ok(after) => ActionOutcome {
            key: "recycle_bin".into(),
            bytes: (before - after.size_bytes).max(0),
            ok: true,
            note: format!("清空后剩 {} 项", after.item_count),
        },
        Err(err) => ActionOutcome {
            key: "recycle_bin".into(),
            bytes: 0,
            ok: false,
            note: format!("清空失败：{err}"),
        },
    }
}

fn run_thumbnail(dry: bool) -> ActionOutcome {
    let info = match crate::modules::thumbnail_cache::scan() {
        Ok(info) => info,
        Err(err) => {
            return ActionOutcome {
                key: "thumbnail_cache".into(),
                bytes: 0,
                ok: false,
                note: format!("扫描缩略图缓存失败：{err}"),
            }
        }
    };
    if dry {
        return ActionOutcome {
            key: "thumbnail_cache".into(),
            bytes: info.size_bytes,
            ok: true,
            note: format!("{} 个文件可删（试运行，未删）", info.file_count),
        };
    }
    match crate::modules::thumbnail_cache::cleanup() {
        Ok(result) => ActionOutcome {
            key: "thumbnail_cache".into(),
            bytes: result.freed_bytes,
            ok: true,
            note: format!(
                "删除 {} 个，占用中 {} 个",
                result.removed_count,
                result.locked_names.len()
            ),
        },
        Err(err) => ActionOutcome {
            key: "thumbnail_cache".into(),
            bytes: 0,
            ok: false,
            note: format!("清理失败：{err}"),
        },
    }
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
    let freed_bytes = outcomes.iter().map(|o| o.bytes).sum();
    CleanupRun {
        at: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0),
        dry_run,
        freed_bytes,
        outcomes,
    }
}

/// 手动执行一条计划（试运行也走这里）。
pub fn run_now(app: &AppHandle, id: &str, dry_run: bool) -> Result<CleanupRun, String> {
    let mut file = load_file(app);
    let plan = file
        .plans
        .iter_mut()
        .find(|p| p.id == id)
        .ok_or_else(|| format!("没有这个计划：{id}"))?;
    let run = execute(&plan.actions, dry_run);
    let now = now_local();
    plan.last_run = Some(run.clone());
    if !dry_run {
        plan.last_key = minute_key(&now);
    }
    file.history.push(run.clone());
    if file.history.len() > HISTORY_CAP {
        let drop = file.history.len() - HISTORY_CAP;
        file.history.drain(0..drop);
    }
    save_file(app, &file)?;
    Ok(run)
}

/// 调度线程每轮调一次：到点、且这一分钟没跑过的计划就地执行。
/// 返回本轮真跑了几条，供日志使用。
pub fn tick(app: &AppHandle) -> usize {
    let now = now_local();
    let mut file = load_file(app);
    let mut ran = 0usize;
    for plan in file.plans.iter_mut() {
        if !is_due(plan, &now) {
            continue;
        }
        let run = execute(&plan.actions, false);
        plan.last_run = Some(run.clone());
        plan.last_key = minute_key(&now);
        file.history.push(run);
        ran += 1;
    }
    if ran > 0 {
        if file.history.len() > HISTORY_CAP {
            let drop = file.history.len() - HISTORY_CAP;
            file.history.drain(0..drop);
        }
        let _ = save_file(app, &file);
    }
    ran
}

#[cfg(test)]
mod tests {
    use super::*;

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
            },
            enabled,
            last_run: None,
            last_key: 0,
        }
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
        // 同一分钟之前之后都不跑。
        assert!(!is_due(&p, &at(1, 3, 29)));
        assert!(!is_due(&p, &at(1, 3, 31)));
        // 周二同一时刻不跑。
        assert!(!is_due(&p, &at(2, 3, 30)));
        // 关掉就不跑。
        assert!(!is_due(&plan("03:30", vec!["mon"], false), &at(1, 3, 30)));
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

    /// 真机只跑试运行：三个动作各走一遍真实盘点，一个文件都不删。
    /// `cargo test --offline cleanup_plan::tests::real_machine -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn real_machine_dry_run() {
        let actions = CleanupActions {
            temp_files: true,
            recycle_bin: true,
            thumbnail_cache: true,
        };
        let run = execute(&actions, true);
        for outcome in &run.outcomes {
            println!(
                "{}: ok={} bytes={} ({})",
                outcome.key, outcome.ok, outcome.bytes, outcome.note
            );
        }
        println!("total reclaimable: {} bytes", run.freed_bytes);
        assert_eq!(run.outcomes.len(), 3, "每个动作都要出一行结果");
        assert!(run.dry_run);
    }
}
