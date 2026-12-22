//! 后台心跳：调度线程还活着吗。
//!
//! 这一块存在的理由很简单：清理规则**只在 Dockio 开着的时候**才会被看一眼。
//! 关掉应用，规则一条都不会响；机器休眠过夜，早上打开也补不回来。这个前提
//! 从来没写在界面上，于是体检表里那些「一直没跑」的行会把所有人支向配置，
//! 而真相是后台根本没在跑。
//!
//! 心跳每跑完一轮采集写一次（轮询周期 300 秒，一次落盘的代价可忽略）。落盘
//! 而不是只放内存，是为了回答跨进程的问题：上次后台活动是多久以前——那正是
//! 「应用关了多久」的同一个数。

use serde::{Deserialize, Serialize};
use tauri::AppHandle;
use tauri_plugin_store::StoreExt;

const BEAT_STORE: &str = "scheduler-heartbeat.json";
const BEAT_KEY: &str = "beat";

/// 默认轮询周期；`DOCKIO_POLL_SECS` 能改，所以真实值跟着心跳一起落盘。
pub const DEFAULT_INTERVAL_SECS: u64 = 300;

/// 判定「还在跑」的宽限：两个周期 + 一分钟。一轮采集在慢机上能跑三分钟，
/// 宽限只给一个周期的话，慢机会被误报成「后台停了」——比不报更坏。
fn grace_secs(interval: u64) -> i64 {
    (interval.max(1) as i64) * 2 + 60
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Beat {
    /// 本次进程里调度线程起来的时刻。
    pub started: i64,
    /// 最近一次跑完采集的时刻。跨进程保留——这就是「上次后台活动」。
    pub last_pass: i64,
    /// 累计跑完多少轮。不清零：它回答的是「这台机器上一共被看过多少次」。
    pub passes: u64,
    /// 本轮实际使用的轮询周期（秒）。
    pub interval_secs: u64,
}

/// `running` 在跑 · `starting` 刚起来还没跑完第一轮 · `stopped` 后台早停了 ·
/// `unknown` 从来没留下过心跳（刚装、或老版本还没这一块）。
#[derive(Debug, Clone, Serialize)]
pub struct Health {
    pub state: &'static str,
    pub started: i64,
    pub last_pass: i64,
    pub passes: u64,
    pub interval_secs: u64,
    /// 后台停摆多久了（秒）；在跑时为 0。
    pub down_secs: i64,
}

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn load_beat(app: &AppHandle) -> Option<Beat> {
    let store = app.store(BEAT_STORE).ok()?;
    let value = store.get(BEAT_KEY)?;
    serde_json::from_value(value.clone()).ok()
}

fn save_beat(app: &AppHandle, beat: &Beat) {
    let Ok(store) = app.store(BEAT_STORE) else {
        return;
    };
    if let Ok(value) = serde_json::to_value(beat) {
        store.set(BEAT_KEY, value);
        let _ = store.save();
    }
}

/// 调度线程起来时写一次：`started` 换成本次进程的时刻，历史累计照旧留着。
pub fn mark_started(app: &AppHandle, interval_secs: u64) {
    let old = load_beat(app).unwrap_or_default();
    save_beat(
        app,
        &Beat {
            started: now(),
            last_pass: old.last_pass,
            passes: old.passes,
            interval_secs,
        },
    );
}

/// 每跑完一轮采集写一次。
pub fn mark_pass(app: &AppHandle) {
    let mut beat = load_beat(app).unwrap_or_default();
    beat.last_pass = now();
    beat.passes = beat.passes.saturating_add(1);
    if beat.interval_secs == 0 {
        beat.interval_secs = DEFAULT_INTERVAL_SECS;
    }
    save_beat(app, &beat);
}

/// 纯判定：给定「现在」与读到的心跳，得出后台状态。写成纯函数是为了能在
/// 单测里精确控制时钟——「停了 3 小时」这种结论没法靠真等出来。
pub fn health_of(now: i64, beat: Option<&Beat>) -> Health {
    let Some(beat) = beat else {
        return Health {
            state: "unknown",
            started: 0,
            last_pass: 0,
            passes: 0,
            interval_secs: DEFAULT_INTERVAL_SECS,
            down_secs: 0,
        };
    };
    let interval = if beat.interval_secs == 0 {
        DEFAULT_INTERVAL_SECS
    } else {
        beat.interval_secs
    };
    let grace = grace_secs(interval);
    let fresh = beat.last_pass > 0 && now - beat.last_pass <= grace;
    let booting = beat.started > 0 && beat.last_pass < beat.started && now - beat.started <= grace;
    let (state, down) = if fresh {
        ("running", 0)
    } else if booting {
        ("starting", 0)
    } else {
        // 停摆从「最后一次有动静」算起：跑过就用 last_pass，没跑过就是线程起来那刻。
        let anchor = if beat.last_pass > 0 {
            beat.last_pass
        } else {
            beat.started
        };
        ("stopped", if anchor > 0 { (now - anchor).max(0) } else { 0 })
    };
    Health {
        state,
        started: beat.started,
        last_pass: beat.last_pass,
        passes: beat.passes,
        interval_secs: interval,
        down_secs: down,
    }
}

pub fn health(app: &AppHandle) -> Health {
    health_of(now(), load_beat(app).as_ref())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn beat(started: i64, last_pass: i64, passes: u64) -> Beat {
        Beat {
            started,
            last_pass,
            passes,
            interval_secs: 300,
        }
    }

    /// 一轮刚跑完就是「在跑」，宽限内（慢机跑一轮三分钟）也不许误报停。
    #[test]
    fn a_recent_pass_means_the_background_is_alive() {
        let now = 1_000_000;
        for age in [0, 60, 360, 660] {
            let h = health_of(now, Some(&beat(now - 7200, now - age, 7)));
            assert_eq!(h.state, "running", "上一轮在 {age}s 前，应当仍算在跑");
            assert_eq!(h.down_secs, 0);
        }
    }

    /// 关掉应用睡一夜再打开：线程刚起来、上一轮是昨天的——这是「刚开始」，
    /// 不是「停了」，否则每次启动都会先红一下。
    #[test]
    fn a_fresh_restart_is_starting_not_stopped() {
        let now = 1_000_000;
        let h = health_of(now, Some(&beat(now - 5, now - 86_400, 42)));
        assert_eq!(h.state, "starting");
        assert_eq!(h.passes, 42);
    }

    /// 真的是后台停了：要报出停了多久，而停摆从最后一次有动静算起。
    #[test]
    fn a_silent_background_reports_how_long_it_has_been_down() {
        let now = 1_000_000;
        let h = health_of(now, Some(&beat(now - 10_800, now - 10_800, 42)));
        assert_eq!(h.state, "stopped");
        assert_eq!(h.down_secs, 10_800);
    }

    /// 从没跑完过一轮、线程也起在过去：仍按「停了」报，且从线程起来那刻算。
    #[test]
    fn a_thread_that_never_finished_a_pass_still_counts_as_down() {
        let now = 1_000_000;
        let h = health_of(now, Some(&beat(now - 5_000, 0, 0)));
        assert_eq!(h.state, "stopped");
        assert_eq!(h.down_secs, 5_000);
    }

    /// 没留下过心跳（刚装、老版本）：如实说不知道，不要冒充「停了」。
    #[test]
    fn no_beat_at_all_is_unknown_not_stopped() {
        let h = health_of(1_000_000, None);
        assert_eq!(h.state, "unknown");
        assert_eq!(h.down_secs, 0);
    }

    /// 本机只读探针：真文件里的心跳长什么样、判成什么状态。只读，不动本机。
    #[test]
    #[ignore]
    fn probe_real_heartbeat() {
        let Ok(appdata) = std::env::var("APPDATA") else {
            println!("没有 APPDATA，跳过");
            return;
        };
        let path = std::path::PathBuf::from(appdata)
            .join("com.dockio.desktop")
            .join(BEAT_STORE);
        println!("心跳文件：{}（存在 {}）", path.display(), path.exists());
        let beat = std::fs::read_to_string(&path)
            .ok()
            .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
            .and_then(|value| value.get(BEAT_KEY).cloned())
            .and_then(|v| serde_json::from_value::<Beat>(v).ok());
        match &beat {
            Some(b) => println!(
                "原始：started={} last_pass={} passes={} interval={}s",
                b.started, b.last_pass, b.passes, b.interval_secs
            ),
            None => println!("原始：没有心跳（这一版第一次跑完一轮之前就是这样）"),
        }
        let h = health_of(now(), beat.as_ref());
        println!(
            "判定：{}（停摆 {}s，累计 {} 轮，周期 {}s）",
            h.state, h.down_secs, h.passes, h.interval_secs
        );
    }
}
