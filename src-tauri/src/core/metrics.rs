// Retained metric samples rendered by the Monitor trend charts.
//
// The in-memory ring buffer is mirrored to the plugin-store JSON so the trend
// history survives restarts. Samples are capped at MAX_SAMPLES; persistence
// happens after each background collection pass, so writes are infrequent
// (one per poll interval).

use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::sync::Mutex;
use tauri::AppHandle;
use tauri_plugin_store::StoreExt;

/// Maximum samples retained per metric series.
const MAX_SAMPLES: usize = 60;

const METRICS_STORE: &str = "metrics.json";
const HISTORY_KEY: &str = "history";

/// One collected metric snapshot, in bytes. `-1` means that metric failed to
/// collect on that poll. CPU / memory are percentages 0..=100; `-1` means the
/// sample was unavailable.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MetricSample {
    pub timestamp: u64,
    pub recycle_bin: i64,
    pub search_index: i64,
    pub thumbnail_cache: i64,
    #[serde(default)]
    pub cpu_percent: f32,
    #[serde(default)]
    pub mem_percent: f32,
}

static HISTORY: Mutex<VecDeque<MetricSample>> = Mutex::new(VecDeque::new());

/// Append one sample, dropping the oldest once the buffer is full.
pub fn record(
    recycle_bin: i64,
    search_index: i64,
    thumbnail_cache: i64,
    cpu_percent: f32,
    mem_percent: f32,
) {
    let timestamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);

    let Ok(mut history) = HISTORY.lock() else {
        return;
    };
    if history.len() >= MAX_SAMPLES {
        history.pop_front();
    }
    history.push_back(MetricSample {
        timestamp,
        recycle_bin,
        search_index,
        thumbnail_cache,
        cpu_percent,
        mem_percent,
    });
}

/// Return the retained samples in chronological order.
pub fn snapshot() -> Vec<MetricSample> {
    HISTORY
        .lock()
        .map(|h| h.iter().cloned().collect())
        .unwrap_or_default()
}

/// Load persisted history into the in-memory buffer. Called once at startup
/// before the scheduler first polls. A missing or corrupt store falls back to an
/// empty buffer.
pub fn load_history(app: &AppHandle) {
    let Ok(store) = app.store(METRICS_STORE) else {
        return;
    };
    let Some(value) = store.get(HISTORY_KEY) else {
        return;
    };
    let samples: Vec<MetricSample> = serde_json::from_value(value.clone()).unwrap_or_default();

    let Ok(mut history) = HISTORY.lock() else {
        return;
    };
    *history = samples.into_iter().take(MAX_SAMPLES).collect();
}

/// Persist the current buffer to the store. Best-effort: a write failure does
/// not abort the collection pass.
pub fn persist(app: &AppHandle) {
    let samples = snapshot();
    let Ok(store) = app.store(METRICS_STORE) else {
        return;
    };
    let Ok(value) = serde_json::to_value(&samples) else {
        return;
    };
    store.set(HISTORY_KEY, value);
    let _ = store.save();
}
