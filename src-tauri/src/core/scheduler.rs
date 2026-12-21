// Background polling loop: collect watched metrics, evaluate enabled rules,
// and fire on the Idle -> Triggered edge. Each module is isolated: a failing
// collection or action must not take down the others.
//
// Blocking Win32 / COM / registry / filesystem calls run on the async runtime's
// blocking thread pool via `spawn_blocking`, so they never stall an async
// worker. Settings/rules are still loaded from the persisted store each pass.

use std::collections::HashMap;
use std::time::Duration;

use serde::Serialize;
use tauri::{AppHandle, Emitter};

use crate::core::config::RuleConfig;
use crate::core::metrics;
use crate::core::rule_engine::{evaluate_size_rule, RuleVerdict};
use crate::core::settings;
use crate::modules::{
    namespace_icons, recycle_bin, search_index, system, temp_files, thumbnail_cache,
};

const POLL_INTERVAL_SECS: u64 = 300;
/// Delay before the first collection pass, so the UI finishes booting and
/// does not contend with the scheduler for COM / file handles on startup.
const STARTUP_DELAY_SECS: u64 = 5;
/// Cleanup plans are wall-clock bound; the long sleep is sliced this fine so a
/// plan set for `03:30` is not slept through.
const PLAN_SLICE_SECS: u64 = 20;
/// Event emitted to the frontend when a rule crosses its threshold.
pub const RULE_FIRED_EVENT: &str = "dockio://rule-fired";

/// Size-based metrics the rules watch. `-1` means that metric failed to collect.
#[derive(Debug, Default, Clone, Copy)]
struct Metrics {
    recycle_bin: i64,
    search_index: i64,
    thumbnail_cache: i64,
    temp_files: i64,
    cpu_percent: f32,
    mem_percent: f32,
}

#[derive(Debug, Serialize, Clone)]
struct RuleFiredEvent {
    rule_id: String,
    target: String,
    action: String,
    metric_bytes: i64,
    threshold_bytes: i64,
    /// Whether the background action actually ran.
    executed: bool,
    message: String,
}

fn metric_for(metrics: &Metrics, target: &str) -> i64 {
    match target {
        "recycle_bin" => metrics.recycle_bin,
        "search_index" => metrics.search_index,
        "thumbnail_cache" => metrics.thumbnail_cache,
        "temp_files" => metrics.temp_files,
        _ => -1,
    }
}

/// 每一步的耗时写一行到 `logs\sched.log`。真机上出现「隐藏启动后常驻烧两核、
/// 日志一个字没有」的情况，没有分步计时就只能靠猜。`DOCKIO_DISABLE_SCHEDULER=1`
/// 可以在定位时整段关掉后台采集（发布版也能用）。
pub(crate) fn trace_step(step: &str, elapsed: std::time::Duration) {
    use std::io::Write;
    let Some(local) = std::env::var_os("LOCALAPPDATA") else {
        return;
    };    let dir = std::path::PathBuf::from(local)
        .join("com.dockio.desktop")
        .join("logs");
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("sched.log"))
    {
        let _ = writeln!(file, "{step}\t{}ms", elapsed.as_millis());
    }
}

/// 当前线程的 OS 线程号写一行，用来跟外部按线程量的 CPU 对上号。
pub(crate) fn trace_tid(role: &str) {
    let tid = unsafe { windows::Win32::System::Threading::GetCurrentThreadId() };
    trace_step(&format!("tid:{role}={tid}"), std::time::Duration::ZERO);
}

fn collect_metrics() -> Metrics {
    let sys = system::query();
    let mem_percent = if sys.mem_total_bytes > 0 {
        ((sys.mem_total_bytes - sys.mem_available_bytes) as f32
            / sys.mem_total_bytes as f32)
            * 100.0
    } else {
        -1.0
    };
    let recycle_bin = recycle_bin::query_cached(false)
        .map(|i| i.size_bytes)
        .unwrap_or(-1);
    let search_index = search_index::query().map(|i| i.edb_size_bytes).unwrap_or(-1);
    let thumbnail_cache = thumbnail_cache::scan().map(|i| i.size_bytes).unwrap_or(-1);
    let temp_files = temp_files::cached().map(|i| i.size_bytes).unwrap_or(-1);
    Metrics {
        recycle_bin,
        search_index,
        thumbnail_cache,
        temp_files,
        cpu_percent: sys.cpu_percent,
        mem_percent,
    }
}

/// Run the background action for an auto-execute rule. Returns
/// (did_run, human-readable detail). Index rebuild is intentionally not run
/// here: it is a heavy full-crawl and stays notify-only.
fn execute_action(rule: &RuleConfig) -> (bool, String) {
    match rule.target.as_str() {
        "recycle_bin" => match recycle_bin::empty() {
            Ok(before) => (
                true,
                format!(
                    "emptied recycle bin: {} items, {} bytes freed",
                    before.item_count, before.size_bytes
                ),
            ),
            Err(e) => (false, e.to_string()),
        },
        "thumbnail_cache" => match thumbnail_cache::cleanup() {
            Ok(res) => (
                true,
                format!(
                    "removed {} cache files, {} bytes freed, {} locked",
                    res.removed_count,
                    res.freed_bytes,
                    res.locked_names.len()
                ),
            ),
            Err(e) => (false, e.to_string()),
        },
        // Temp deletion is still a manual/notify-only action in this build; the
        // rule can surface a threshold alert but does not wipe temp on its own.
        "temp_files" => (false, "temp file cleanup is notify-only in this build".to_string()),
        other => (false, format!("no background action for target {other}")),
    }
}

/// Targets that have a real background action. Everything else is
/// threshold-alert only, and a persisted `auto_execute` rule must not pretend
/// to have run.
fn supports_auto(target: &str) -> bool {
    matches!(target, "recycle_bin" | "thumbnail_cache")
}

fn handle_fire(app: &AppHandle, rule: &RuleConfig, metric: i64) {
    let (executed, message) = if rule.action == "auto_execute" && supports_auto(&rule.target) {
        execute_action(rule)
    } else if rule.action == "auto_execute" {
        (
            false,
            format!(
                "target {} has no background action in this build; notification only",
                rule.target
            ),
        )
    } else {
        (false, "threshold exceeded; notification only".to_string())
    };

    let payload = RuleFiredEvent {
        rule_id: rule.id.clone(),
        target: rule.target.clone(),
        action: rule.action.clone(),
        metric_bytes: metric,
        threshold_bytes: rule.threshold_bytes.unwrap_or(-1),
        executed,
        message,
    };
    let _ = app.emit(RULE_FIRED_EVENT, payload);
}

/// 后台采集跑在**独立线程**里，不用 async 运行时。
///
/// 真机 2026-12-21：`--autostart` 隐藏启动后进程常驻吃 1.5–2 核，关掉调度器就归零。
/// 分步计时证明一整遍采集只要 15 ms、循环也不再重复触发，但那个 `tokio::time::interval`
/// 任务只要活着就一直烧——pid 上量得出来、代码里找不到对应的活。睡眠等下一轮本来就不
/// 需要 async，换成一条具名线程 + `thread::sleep`，顺带把三个 `spawn_blocking` 的往返
/// 也省掉：这条线程自己就是阻塞线程。
pub fn spawn_scheduler(app: AppHandle) {
    if std::env::var_os("DOCKIO_DISABLE_SCHEDULER").is_some() {
        return;
    }
    let spawned = std::thread::Builder::new()
        .name("dockio-scheduler".to_string())
        .spawn(move || {
            // 诊断用：`DOCKIO_POLL_SECS` 可以临时把轮询周期调短，便于观察循环行为。
            let interval = std::env::var("DOCKIO_POLL_SECS")
                .ok()
                .and_then(|v| v.parse::<u64>().ok())
                .unwrap_or(POLL_INTERVAL_SECS);
            trace_step("thread-up", Duration::from_millis(0));
            std::thread::sleep(Duration::from_secs(STARTUP_DELAY_SECS));
            let mut last_triggered: HashMap<String, bool> = HashMap::new();
            trace_tid("scheduler");

            loop {
                // 先查计划再采集：一轮采集在真机上能跑到三分钟（临时文件盘点），
                // 排在后面的计划检查会被整分钟漏过去。先查一次，读的是个小 JSON。
                let early = crate::modules::cleanup_plan::tick(&app);
                if early > 0 {
                    eprintln!("dockio: cleanup plan ran {early}");
                }
                let pass = std::time::Instant::now();
                let collected = collect_metrics();
                let settings = settings::load_settings(&app);

                // Guard pass: remove per-user This PC entries on the blocklist.
                let blocklist = settings.blocked_namespace.clone();
                let _ = namespace_icons::apply_blocklist(&blocklist);

                // Retain a sample for the Monitor trend charts, then mirror it to
                // the persisted history so the trend survives restarts.
                metrics::record(
                    collected.recycle_bin,
                    collected.search_index,
                    collected.thumbnail_cache,
                    collected.cpu_percent,
                    collected.mem_percent,
                );
                metrics::persist(&app);

                for rule in &settings.rules {
                    if !rule.enabled {
                        continue;
                    }
                    let metric = metric_for(&collected, &rule.target);
                    if metric < 0 {
                        continue;
                    }

                    let triggered = evaluate_size_rule(rule, metric) == RuleVerdict::Triggered;
                    let was = last_triggered.get(&rule.id).copied().unwrap_or(false);

                    // Fire only on the Idle -> Triggered edge, not on every poll
                    // while the metric stays above threshold.
                    if triggered && !was {
                        handle_fire(&app, rule, metric);
                    }
                    last_triggered.insert(rule.id.clone(), triggered);
                }

                trace_step("pass-total", pass.elapsed());

                // 清理计划要按分钟触发，而这一轮采集的周期是 5 分钟。长睡会
                // 让「周三 03:30」这种计划整分钟被睡过去，所以把长睡切成 20 秒
                // 的片，每片检查一次计划（读一个小 JSON，成本可忽略）。
                let mut slept = 0u64;
                while slept < interval {
                    let chunk = PLAN_SLICE_SECS.min(interval - slept);
                    std::thread::sleep(Duration::from_secs(chunk));
                    slept += chunk;
                    let ran = crate::modules::cleanup_plan::tick(&app);
                    if ran > 0 {
                        eprintln!("dockio: cleanup plan ran {ran}");
                    }
                }
            }
        });
    if let Err(e) = spawned {
        eprintln!("dockio: scheduler thread failed to start: {e}");
    }
}
