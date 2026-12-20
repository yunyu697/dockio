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

/// Offload a blocking closure onto the runtime's blocking thread pool.
/// Join failures fall back to the supplied default instead of panicking.
async fn run_blocking<T, F>(f: F, fallback: T) -> T
where
    F: FnOnce() -> T + Send + 'static,
    T: Send + 'static,
{
    tauri::async_runtime::spawn_blocking(f)
        .await
        .unwrap_or(fallback)
}

const POLL_INTERVAL_SECS: u64 = 300;
/// Delay before the first collection pass, so the UI finishes booting and
/// does not contend with the scheduler for COM / file handles on startup.
const STARTUP_DELAY_SECS: u64 = 5;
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

fn collect_metrics() -> Metrics {
    let sys = system::query();
    let mem_percent = if sys.mem_total_bytes > 0 {
        ((sys.mem_total_bytes - sys.mem_available_bytes) as f32
            / sys.mem_total_bytes as f32)
            * 100.0
    } else {
        -1.0
    };
    Metrics {
        recycle_bin: recycle_bin::query_cached(false)
            .map(|i| i.size_bytes)
            .unwrap_or(-1),
        search_index: search_index::query().map(|i| i.edb_size_bytes).unwrap_or(-1),
        thumbnail_cache: thumbnail_cache::scan().map(|i| i.size_bytes).unwrap_or(-1),
        temp_files: temp_files::cached().map(|i| i.size_bytes).unwrap_or(-1),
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

async fn handle_fire(app: &AppHandle, rule: &RuleConfig, metric: i64) {
    let (executed, message) = if rule.action == "auto_execute" && supports_auto(&rule.target) {
        let rule = rule.clone();
        // The cleanup action touches the shell / filesystem; run it off the
        // async worker. A failed join reports as a non-executed notify.
        run_blocking(
            move || execute_action(&rule),
            (false, "background cleanup failed to join".to_string()),
        )
        .await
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

pub fn spawn_scheduler(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_secs(STARTUP_DELAY_SECS)).await;
        let mut tick = tokio::time::interval(Duration::from_secs(POLL_INTERVAL_SECS));
        let mut last_triggered: HashMap<String, bool> = HashMap::new();

        loop {
            tick.tick().await;

            // Collect on the blocking pool: recycle-bin / index COM and cache
            // scans can block; they must not occupy an async worker.
            let collected = run_blocking(collect_metrics, Metrics::default()).await;
            let settings = settings::load_settings(&app);

            // Guard pass: remove per-user This PC entries on the blocklist.
            let blocklist = settings.blocked_namespace.clone();
            let _ = run_blocking(
                move || namespace_icons::apply_blocklist(&blocklist),
                Ok(Default::default()),
            )
            .await;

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
                    handle_fire(&app, rule, metric).await;
                }
                last_triggered.insert(rule.id.clone(), triggered);
            }
        }
    });
}
