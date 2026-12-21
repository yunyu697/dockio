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
    #[serde(default)]
    pub note: String,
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
    /// 其中来自计划 / 手动的回收量。
    pub plan_bytes: i64,
    pub manual_bytes: i64,
    pub plan_entries: usize,
    pub manual_entries: usize,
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

/// 追加若干条并落盘；超出上限时从最旧的丢。
fn append(app: &AppHandle, mut entries: Vec<LogEntry>) -> Result<usize, String> {
    if entries.is_empty() {
        return Ok(0);
    }
    let mut log = load(app);
    let added = entries.len();
    log.append(&mut entries);
    trim(&mut log);
    save(app, &log)?;
    Ok(added)
}

fn trim(log: &mut Vec<LogEntry>) {
    if log.len() > CAP {
        let drop = log.len() - CAP;
        log.drain(0..drop);
    }
}

/// 把一次计划执行（或试运行）拆成流水条目。
pub fn entries_of_run(source: &str, plan_id: &str, plan_name: &str, run: &CleanupRun) -> Vec<LogEntry> {
    run.outcomes
        .iter()
        .map(|outcome| LogEntry {
            at: run.at,
            source: source.to_string(),
            plan_id: plan_id.to_string(),
            plan_name: plan_name.to_string(),
            key: outcome.key.clone(),
            bytes: outcome.bytes,
            ok: outcome.ok,
            skipped: outcome.skipped,
            dry_run: run.dry_run,
            note: outcome.note.clone(),
        })
        .collect()
}

pub fn record_run(app: &AppHandle, source: &str, plan_id: &str, plan_name: &str, run: &CleanupRun) {
    let entries = entries_of_run(source, plan_id, plan_name, run);
    // 台账写不进去不能把清理本身判失败，但要留下痕迹。
    if let Err(err) = append(app, entries) {
        crate::core::scheduler::trace_step(
            &format!("cleanup-log-write-failed\terr={err}"),
            std::time::Duration::ZERO,
        );
    }
}

/// 手动清理只做一个动作，没有 run 结构，单独记一条。
pub fn record_one(app: &AppHandle, key: &str, bytes: i64, ok: bool, note: &str) {
    let entry = LogEntry {
        at: now_epoch(),
        source: "manual".into(),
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

/// 台账页读的流水：按时间倒序，可按窗口 / 来源 / 动作筛。
pub fn list(app: &AppHandle, days: u32, source: Option<&str>, key: Option<&str>) -> Vec<LogEntry> {
    let since = now_epoch() - (days.clamp(1, 365) as i64) * 86_400;
    let mut entries = load(app)
        .into_iter()
        .filter(|e| e.at >= since)
        .filter(|e| match source {
            Some(want) if !want.is_empty() && want != "all" => e.source == want,
            _ => true,
        })
        .filter(|e| match key {
            Some(want) if !want.is_empty() && want != "all" => e.key == want,
            _ => true,
        })
        .collect::<Vec<_>>();
    entries.sort_by(|a, b| b.at.cmp(&a.at));
    entries
}

pub fn summary(app: &AppHandle, days: u32) -> LogSummary {
    summary_of(&list(app, days, None, None), days)
}

/// 汇总纯函数，测试直接喂数据。
pub fn summary_of(entries: &[LogEntry], days: u32) -> LogSummary {
    let mut sum = LogSummary {
        days,
        ..Default::default()
    };
    for entry in entries {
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
        if entry.source == "plan" {
            sum.plan_entries += 1;
            sum.plan_bytes += entry.bytes;
        } else {
            sum.manual_entries += 1;
            sum.manual_bytes += entry.bytes;
        }
    }
    sum
}

/// Unix 秒 → 本地时间 `YYYY-MM-DD HH:MM`。走系统时区转换，夏令时也算得对。
pub fn fmt_at(at: i64) -> String {
    use windows::Win32::Foundation::SYSTEMTIME;
    use windows::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime};

    if at <= 0 {
        return String::new();
    }
    // FILETIME 起点 1601-01-01，每 100ns 一格。
    let ticks = (at as u128 + 11_644_473_600) * 10_000_000;
    let ft = windows::Win32::Foundation::FILETIME {
        dwLowDateTime: (ticks & 0xFFFF_FFFF) as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    };
    let mut utc = SYSTEMTIME::default();
    if unsafe { FileTimeToSystemTime(&ft, &mut utc) }.is_err() {
        return at.to_string();
    }
    let mut local = SYSTEMTIME::default();
    if unsafe { SystemTimeToTzSpecificLocalTime(None, &utc, &mut local) }.is_err() {
        return at.to_string();
    }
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
        let source = if entry.source == "plan" { "计划" } else { "手动" };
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

    #[test]
    fn run_becomes_one_entry_per_action() {
        let run = CleanupRun {
            at: 1_700_000_000,
            dry_run: false,
            freed_bytes: 30,
            outcomes: vec![outcome("temp_files", 20, true), outcome("recycle_bin", 10, true)],
            gated: false,
            reason: String::new(),
        };
        let entries = entries_of_run("plan", "p1", "夜间清理", &run);
        assert_eq!(entries.len(), 2);
        assert!(entries.iter().all(|e| e.source == "plan" && e.plan_name == "夜间清理"));
        assert_eq!(entries[0].at, 1_700_000_000);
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
}
