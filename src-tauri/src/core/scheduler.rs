// Background polling loop: collect watched metrics, evaluate enabled rules,
// and fire on the Idle -> Triggered edge. Each module is isolated: a failing
// collection or action must not take down the others.
//
// Blocking Win32 / COM / registry / filesystem calls run on the async runtime's
// blocking thread pool via `spawn_blocking`, so they never stall an async
// worker. Settings/rules are still loaded from the persisted store each pass.

use std::time::Duration;

use serde::Serialize;
use tauri::{AppHandle, Emitter};

use crate::core::config::RuleConfig;
use crate::core::metrics;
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
/// 同一条规则两次触发之间的最小间隔。
///
/// 原本只有「Idle → Triggered 的边沿」这一道闸：指标掉回阈值以下才重新武装。
/// 对目录规则来说这条边沿永远不会回来——`D:\Apps` 清掉一批够老的文件之后
/// 依然在上限之上，于是它「响一次，之后就永不响」，规则变成一次性开关。
/// 反过来若改成每轮都判，则每 5 分钟备一批/发一条通知。两条都错，所以要一个
/// 平静期：同一条规则至少隔 24 小时才重新武装，用户撤销过的批次也在这一档里
/// 沉一沉，不会三分钟后又弹回来。
const REARM_SECS: i64 = 24 * 3600;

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

/// 某个固定目标**此刻**的占用。`-1` = 量不到（模块报错），调用方不能当成 0。
///
/// 体检表里的 `bytes` 是「窗口内累计回收量」，不是当前占用；谈门槛够不够，
/// 只能现场量一次。这里走的是同一套 `collect_metrics`，口径与后台判规则时一致——
/// 两处各量一套，就会出现「界面说 1.9 GB、调度按 2.1 GB 判跳过」的分裂。
pub(crate) fn current_metric(target: &str) -> i64 {
    metric_for(&collect_metrics(), target)
}

/// 目录规则的读数：现场量一遍（带 30 分钟缓存）。拿不到就是 `-1`，
/// 让上层按「这次不知道」跳过，而不是当成 0 字节去比对阈值。
///
/// 第二个返回值是「量不到的原因」：界面要说清是目录没填、被守卫挡了、目录
/// 已经不在了，还是扫盘失败——四种原因的处置完全不同（改配置 / 换目录 /
/// 等权限），合并成一句「量不到」等于让人自己猜。
fn folder_probe(rule: &RuleConfig) -> (i64, &'static str) {
    let Some(path) = rule
        .path
        .as_deref()
        .map(str::trim)
        .filter(|p| !p.is_empty())
    else {
        return (-1, "no_path");
    };
    if crate::modules::cleanup_plan::target_guard(path).is_err() {
        return (-1, "guarded");
    }
    // 目录不在了与扫不出来是两件事：前者要改配置，后者是权限或占用。
    if !std::path::Path::new(path).is_dir() {
        return (-1, "missing");
    }
    let usage = crate::modules::folder_usage::measure_cached(
        path,
        Duration::from_secs(crate::modules::folder_usage::CACHE_TTL_SECS),
    );
    if !usage.ok() {
        return (-1, "unreadable");
    }
    (usage.bytes.min(i64::MAX as u64) as i64, "")
}

#[cfg(test)]
fn folder_metric(rule: &RuleConfig) -> i64 {
    folder_probe(rule).0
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
    // edb 读不到（非提权被拒）是 `None`：按「量不到」给 -1，不能当成 0 字节去比门槛。
    let search_index = search_index::query()
        .ok()
        .and_then(|i| i.edb_size_bytes)
        .unwrap_or(-1);
    let thumbnail_cache = thumbnail_cache::scan().map(|i| i.size_bytes).unwrap_or(-1);
    let temp_files = temp_files::cached().map(|i| i.size_bytes).unwrap_or(-1);
    // 系统占用**不在这里算**：它是唯一要真扫盘（CBS 日志几百 MB）的读数，而这份
    // 轻量读数每轮都要交。只有真配了系统占用规则时才按规则现场量一次（`junk_metric`），
    // 没配的人不该为它付代价。
    Metrics {
        recycle_bin,
        search_index,
        thumbnail_cache,
        temp_files,
        cpu_percent: sys.cpu_percent,
        mem_percent,
    }
}

/// 规则真正会用哪份授权，以及按下多少谨慎项。
///
/// 规则和清理计划到点那一轮是同一类执行者：**没人看着**。阈值一到就动手，用户
/// 可能正在开会、在打游戏、或者根本不在电脑前。所以两处必须同一口径——只清安全档，
/// 谨慎档（CBS 日志、Windows.old、预读取、转储）一律留着，等用户自己到系统占用页
/// 点名确认再清。
///
/// 读数、门槛、执行三处都从这一个函数取，避免「尺子量的是宽范围、剪刀只敢剪
/// 安全档」这种自相矛盾：那样会显示「可清 460 MB」，实际只清掉 13 MB。
pub(crate) fn rule_junk_job(
    rule: &RuleConfig,
) -> (
    crate::modules::system_junk::Grant,
    crate::modules::cleanup_plan::JunkLeftover,
) {
    let configured = crate::modules::system_junk::Grant::new(
        rule.junk_scope.as_deref(),
        rule.junk_exclude.as_ref(),
    );
    let withheld = configured
        .cautious_ids()
        .into_iter()
        .map(str::to_string)
        .collect();
    (
        configured.safe_only(),
        crate::modules::cleanup_plan::JunkLeftover {
            skipped_admin: Vec::new(),
            withheld,
        },
    )
}

/// 系统占用规则的读数：按**这一轮真正会清的那份授权**量一次（带 300s 缓存）。
///
/// 范围与清理动作必须是同一个：规则读数过去按「配置的完整范围」算，而执行只敢清
/// 安全档，于是会出现「读到 460 MB、过了门槛、实际只清 13 MB」。现在两边都取
/// `rule_junk_job`，读到的就是会清掉的。
pub(crate) fn junk_metric(rule: &RuleConfig) -> i64 {
    let (grant, _held) = rule_junk_job(rule);
    let scan = crate::modules::system_junk::scan_cached(crate::bridge::is_elevated());
    let (bytes, _unknown) = grant.estimate(&scan);
    bytes.min(i64::MAX as u64) as i64
}

/// 一条规则这一轮的读数，外加量不到时的原因键。后台每轮复用同一份轻量读数，
/// 规则页则现量一份——两处走同一个函数，界面上的「现在多少」与后台判门槛用的
/// 就是同一个数。
fn probe_with(rule: &RuleConfig, light: &Metrics) -> (i64, &'static str) {
    let (bytes, why) = match rule.target.as_str() {
        "folder" => folder_probe(rule),
        "system_junk" => (junk_metric(rule), ""),
        other => (metric_for(light, other), ""),
    };
    if bytes < 0 && why.is_empty() {
        (-1, "unreadable")
    } else {
        (bytes, why)
    }
}

/// 现量一条规则的读数（真机探针用）。整页读取走下面的 `probe_all`，别一条一条采。
#[cfg(test)]
pub(crate) fn rule_probe(rule: &RuleConfig) -> (i64, &'static str) {
    probe_with(rule, &collect_metrics())
}

/// 一次量一批规则的读数（规则页整页用）。
///
/// 必须批量：轻量读数里磁盘缩略图扫描与回收站聚合都不便宜，一条规则采一遍，
/// 五条规则就是五遍——页面卡在加载上，用户只会觉得「规则页打不开」。
pub(crate) fn probe_all(rules: &[RuleConfig]) -> Vec<(i64, &'static str)> {
    let light = collect_metrics();
    rules.iter().map(|rule| probe_with(rule, &light)).collect()
}

/// 规则在后台动手的结果，外加「该记一条台账」的信息。
///
/// 在这之前规则动手**完全不记账**：回收站规则到点清空，台账里一个字都没有，
/// 成效视图会把「规则一直在干活」显示成「配了从来没跑」。所以动作本身要把
/// 「键 + 回收字节 + 成败」一起带出来，由调用方写台账。
struct ActionResult {
    executed: bool,
    message: String,
    log: Option<ActionLog>,
}

/// 「这一轮该记哪一条台账」。只有真的动过手的目标才给——备批（folder）与只提醒
/// （temp_files / search_index）都没删东西，不能记成一次清理。
struct ActionLog {
    key: &'static str,
    bytes: i64,
    ok: bool,
    /// 被按下的谨慎项条数。规则无人值守只清安全档，这一条必须一起进台账：
    /// 界面上「清了 3 项但还有 9 项没动」要有据可查，而不是埋在提示文案里。
    withheld: usize,
}

impl ActionLog {
    fn plain(key: &'static str, bytes: i64, ok: bool) -> Self {
        Self {
            key,
            bytes,
            ok,
            withheld: 0,
        }
    }
}

impl ActionResult {
    fn done(message: String, log: Option<ActionLog>) -> Self {
        Self {
            executed: true,
            message,
            log,
        }
    }

    fn failed(message: String, log: Option<ActionLog>) -> Self {
        Self {
            executed: false,
            message,
            log,
        }
    }

    fn quiet(message: impl Into<String>) -> Self {
        Self {
            executed: false,
            message: message.into(),
            log: None,
        }
    }
}

/// Run the background action for an auto-execute rule. Index rebuild is
/// intentionally not run here: it is a heavy full-crawl and stays notify-only.
fn execute_action(app: &AppHandle, rule: &RuleConfig) -> ActionResult {
    match rule.target.as_str() {
        "recycle_bin" => match recycle_bin::empty() {
            // 有卷被拦/超时：给了「成功」就是把假账写进流水，按失败记并把哪几卷
            // 没清成写出来。
            Ok(outcome) if outcome.partial => ActionResult::failed(
                format!(
                    "recycle bin partly cleared: {} bytes freed, blocked on {}",
                    outcome.freed_bytes,
                    outcome.blocked_drives.join(" ")
                ),
                Some(ActionLog::plain("recycle_bin", outcome.freed_bytes, false)),
            ),
            Ok(outcome) => ActionResult::done(
                format!(
                    "emptied recycle bin: {} items, {} bytes freed",
                    outcome.freed_items, outcome.freed_bytes
                ),
                Some(ActionLog::plain("recycle_bin", outcome.freed_bytes, true)),
            ),
            Err(e) => ActionResult::failed(e.to_string(), Some(ActionLog::plain("recycle_bin", 0, false))),
        },
        "thumbnail_cache" => match thumbnail_cache::cleanup() {
            Ok(res) => ActionResult::done(
                format!(
                    "removed {} cache files, {} bytes freed, {} locked",
                    res.removed_count,
                    res.freed_bytes,
                    res.locked_names.len()
                ),
                Some(ActionLog::plain("thumbnail_cache", res.freed_bytes, true)),
            ),
            Err(e) => ActionResult::failed(e.to_string(), Some(ActionLog::plain("thumbnail_cache", 0, false))),
        },
        // Temp deletion is still a manual/notify-only action in this build; the
        // rule can surface a threshold alert but does not wipe temp on its own.
        "temp_files" => ActionResult::quiet("temp file cleanup is notify-only in this build"),
        // 系统占用：规则是无人值守触发的，所以和清理计划到点那一轮同口径——只清
        // 安全档，谨慎档一律留着。规则里显式选 `safe_careful` 也不会越过这条线：
        // 用户选范围时脑子里想的是「我在的时候清到哪一档」，而规则没人看着。
        // 排除项列到的永远不动，只报项（休眠 / 交换 / 页面文件）任何范围都不进来。
        "system_junk" => {
            let (grant, held) = rule_junk_job(rule);
            let held_note = if held.withheld.is_empty() {
                String::new()
            } else {
                format!(", {} careful item(s) left alone", held.withheld.len())
            };
            if grant.is_empty() {
                // 范围与排除项把清单削空了：没有可清的东西，也不该记一条 0 字节的清理。
                return ActionResult::quiet(format!(
                    "system junk scope is empty after exclusions{held_note}"
                ));
            }
            let done = grant.clean(crate::bridge::is_elevated());
            if done.touched.is_empty() {
                // 没提权、需要管理员：什么都没动。这不是失败，是前提不满足，
                // 所以既不说「清完了」，也不写一条 0 字节的清理进台账。
                return ActionResult::quiet(format!(
                    "system junk needs admin: {} item(s) skipped, nothing deleted{held_note}",
                    done.skipped_admin.len()
                ));
            }
            let mut note = format!(
                "system junk[{}]: {} item(s), {} entries, {} bytes freed",
                grant.describe(),
                done.touched.len(),
                done.removed,
                done.freed
            );
            if done.failed > 0 {
                note.push_str(&format!(", {} failed", done.failed));
            }
            if !done.skipped_admin.is_empty() {
                note.push_str(&format!(", {} need admin", done.skipped_admin.len()));
            }
            note.push_str(&held_note);
            ActionResult::done(
                note,
                Some(ActionLog {
                    key: "system_junk",
                    bytes: done.freed as i64,
                    ok: true,
                    withheld: held.withheld.len(),
                }),
            )
        }
        // 目录规则命中后**不删**：按年龄线备一批，交给清理计划页的复核窗口。
        // 规则只是触发器，「删什么」仍然由那一套闸门决定。
        "folder" => {
            let Some(path) = rule
                .path
                .as_deref()
                .map(str::trim)
                .filter(|p| !p.is_empty())
            else {
                return ActionResult::quiet("rule has no folder path");
            };
            let days = rule.older_days.unwrap_or(30).clamp(1, 3650);
            let label = format!("规则：{}", short_dir(path));
            match crate::modules::cleanup_plan::stage_folder(
                app,
                path,
                days,
                &format!("rule:{}", rule.id),
                &label,
                10,
            ) {
                Ok(batch) => ActionResult::done(
                    format!(
                        "staged {} files / {} bytes from {} ({}+ days), confirm within 10 min",
                        batch.files,
                        batch.bytes,
                        short_dir(path),
                        days
                    ),
                    // 备批不是删除，台账按目录流水算「删过几次」的口径不能被他污染。
                    None,
                ),
                Err(e) => ActionResult::failed(e, None),
            }
        }
        other => ActionResult::quiet(format!("no background action for target {other}")),
    }
}

fn short_dir(path: &str) -> String {
    std::path::Path::new(path)
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| path.to_string())
}

/// 一条规则上次真的触发过的时间现在放在 `core::rule_state` 里：调度线程写、
/// 规则页读。**不能再有一份本地副本**——那样界面上的「还要等几小时」和后台
/// 真正的平静期会各走一套时钟，第一轮就对不上。
pub(crate) fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// 平静期（秒）。`DOCKIO_REARM_SECS` 可以在真机上把它调小，便于观察「到点
/// 重新武装」这一跳；填 0 = 每一轮都可以再触发（诊断用，别常开）。
fn rearm_secs() -> i64 {
    std::env::var("DOCKIO_REARM_SECS")
        .ok()
        .and_then(|v| v.parse::<i64>().ok())
        .filter(|v| *v >= 0)
        .unwrap_or(REARM_SECS)
}

/// 平静期的毫秒值。规则页要算「还要等多久」，必须跟后台判的是同一个数
/// （含 `DOCKIO_REARM_SECS` 的诊断覆盖），不能各算一份。
pub(crate) fn rearm_ms() -> i64 {
    rearm_secs() * 1000
}

/// 这个目录是不是已经有一批在等确认了（规则自己的批次或某条计划的批次）。
///
/// 目录规则和清理计划可以盯同一个目录：计划到点备了批，规则巡检又备一批，
/// 用户会在待确认条里看到两遍同一件事，删的却是同一批文件。
pub(crate) fn folder_waiting_for(app: &AppHandle, path: &str) -> bool {
    let key = crate::core::config::resolve_folder(path);
    crate::modules::cleanup_plan::pending_list(app)
        .iter()
        .any(|b| {
            b.targets
                .iter()
                .any(|t| crate::core::config::resolve_folder(&t.path) == key)
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::rule_engine::{evaluate_size_rule, RuleVerdict};

    fn folder_rule(path: Option<&str>, threshold: i64) -> RuleConfig {
        RuleConfig {
            id: "rule-dir".into(),
            enabled: true,
            target: "folder".into(),
            threshold_bytes: Some(threshold),
            schedule: None,
            action: "notify_only".into(),
            path: path.map(str::to_string),
            older_days: Some(30),
            junk_scope: None,
            junk_exclude: None,
        }
    }

    fn sandbox(tag: &str) -> std::path::PathBuf {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!("dockio-rule-{tag}-{stamp}"));
        std::fs::create_dir_all(&dir).expect("建测试目录");
        dir
    }

    #[test]
    fn folder_rule_reads_the_real_size() {
        let dir = sandbox("size");
        std::fs::write(dir.join("a.bin"), vec![b'x'; 2048]).expect("写文件");
        let path = dir.to_string_lossy().to_string();
        crate::modules::folder_usage::forget(&path);
        let rule = folder_rule(Some(&path), 1024);
        assert_eq!(folder_metric(&rule), 2048);
        assert_eq!(
            evaluate_size_rule(&rule, folder_metric(&rule)),
            RuleVerdict::Triggered
        );
        crate::modules::folder_usage::forget(&path);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn folder_rule_without_a_usable_path_is_skipped_not_zero() {
        // 没有路径：跳过（-1），不能当 0 字节去比阈值。
        assert_eq!(folder_metric(&folder_rule(None, 1)), -1);
        assert_eq!(folder_metric(&folder_rule(Some("   "), 1)), -1);
        // 盘符根与系统目录被守卫挡掉，同样跳过。
        assert_eq!(folder_metric(&folder_rule(Some("C:\\"), 1)), -1);
        assert_eq!(folder_metric(&folder_rule(Some("C:\\Windows"), 1)), -1);
        // 不存在的目录也是跳过，不是 0。
        assert_eq!(
            folder_metric(&folder_rule(Some("C:\\definitely-not-here-dockio"), 1)),
            -1
        );
    }

    #[test]
    fn folder_keys_treat_windows_spellings_as_one_directory() {
        let key = crate::core::config::folder_key;
        assert_eq!(key("D:\\Apps"), key("d:\\apps\\"));
        assert_eq!(key("D:\\Apps\\"), key("  D:\\Apps  "));
        assert_ne!(key("D:\\Apps"), key("D:\\Apps2"));
    }

    fn junk_rule(threshold: i64) -> RuleConfig {
        junk_rule_in(threshold, None)
    }

    fn junk_rule_in(threshold: i64, scope: Option<&str>) -> RuleConfig {
        RuleConfig {
            id: "rule-junk".into(),
            enabled: true,
            target: "system_junk".into(),
            threshold_bytes: Some(threshold),
            schedule: None,
            action: "auto_execute".into(),
            path: None,
            older_days: None,
            junk_scope: scope.map(str::to_string),
            junk_exclude: None,
        }
    }

    /// 带排除项的规则：范围与排除项一起决定读数。
    fn junk_rule_ex(scope: Option<&str>, exclude: &[&str]) -> RuleConfig {
        let mut rule = junk_rule_in(1, scope);
        rule.junk_exclude = Some(exclude.iter().map(|s| s.to_string()).collect());
        rule
    }

    /// 系统占用能吃「自动执行」——否则规则页给了开关，后台却当成没有动作的
    /// 目标只发通知，等于假开关。同时它**不走那份轻量读数**：要真扫盘的东西
    /// 不能进每 5 分钟必交的 `Metrics`，没配这条规则的人不该为它付代价。
    #[test]
    fn system_junk_is_auto_but_not_on_the_light_metrics() {
        assert!(supports_auto("system_junk"));
        // 搜索索引要重建而不是删，永远不该被当成自动清理目标。
        assert!(!supports_auto("search_index"));

        let metrics = Metrics::default();
        assert_eq!(metric_for(&metrics, "system_junk"), -1);
        assert_eq!(metric_for(&metrics, "wildcard"), -1);
    }

    /// 规则上的范围与排除项必须真的走到授权里：读数、动作、台账备注取的是同一个
    /// 授权，否则界面选的「别动 Windows.old」在后台等于不存在。
    #[test]
    fn junk_rule_scope_and_exclusions_reach_the_grant() {
        let rule = junk_rule_ex(
            Some(crate::modules::system_junk::SCOPE_SAFE_CAREFUL),
            &["windows_old"],
        );
        let grant = crate::modules::system_junk::Grant::new(
            rule.junk_scope.as_deref(),
            rule.junk_exclude.as_ref(),
        );
        assert_eq!(grant.scope, crate::modules::system_junk::SCOPE_SAFE_CAREFUL);
        assert!(grant.ids().contains(&"cbs_logs"));
        assert!(!grant.ids().contains(&"windows_old"));
        assert_eq!(grant.describe(), "safe_careful -windows_old");
    }

    /// 规则是无人值守的：配了宽范围也只许清安全档，谨慎项按下来并如实报出几项。
    ///
    /// 这条和清理计划「到点那一轮降到安全档」是同一口径。之前规则这条路径用的是
    /// 配置的完整范围——同一个缺陷换了入口，阈值一触发就直接清 CBS 日志、
    /// Windows.old、预读取，而用户可能根本不在电脑前。
    #[test]
    fn junk_rule_never_cleans_careful_items_on_its_own() {
        use crate::modules::system_junk::{SCOPE_SAFE, SCOPE_SAFE_CAREFUL};

        let wide = junk_rule_ex(Some(SCOPE_SAFE_CAREFUL), &[]);
        let (grant, held) = rule_junk_job(&wide);
        assert_eq!(grant.scope, SCOPE_SAFE, "规则无人值守，必须降到安全档");
        assert!(
            grant.cautious_ids().is_empty(),
            "降到安全档之后不该再含任何谨慎项"
        );
        assert!(held.withheld.len() >= 3, "被按下的要逐项记下来");
        assert!(
            !held.withheld.contains(&"wer_user".to_string()),
            "安全档的项不能算进「被按下」"
        );

        // 排除项照旧生效：安全档里排掉一项，授权里就没有它。
        let narrowed = junk_rule_ex(Some(SCOPE_SAFE_CAREFUL), &["wer_system"]);
        let (grant, _held) = rule_junk_job(&narrowed);
        assert!(!grant.ids().contains(&"wer_system"));

        // 本来就是安全档：原样执行，不报「按下了几项」。
        let safe = junk_rule_ex(Some(SCOPE_SAFE), &[]);
        let (grant, held) = rule_junk_job(&safe);
        assert_eq!(grant.scope, SCOPE_SAFE);
        assert!(held.withheld.is_empty());
    }

    /// 系统占用的读数下限：读不到（-1）时整条跳过，绝不因为「读到 0」
    /// 把一条配好的规则判成没越线又判成越线。
    #[test]
    fn system_junk_rule_respects_the_read_and_the_threshold() {
        let rule = junk_rule(1024);
        assert_eq!(evaluate_size_rule(&rule, -1), RuleVerdict::Idle);
        assert_eq!(evaluate_size_rule(&rule, 1023), RuleVerdict::Idle);
        assert_eq!(evaluate_size_rule(&rule, 1024), RuleVerdict::Triggered);
    }

    /// 真机探针：拿本机**真实读数**走一遍七档判定，看规则页那句结论会不会
    /// 说错。只读，不动任何文件。
    ///
    /// 本机的三条默认规则全是停用状态，所以这些状态用真读数现场构造：回收站
    /// 真有多大就按它判，门槛高低换着看。这样报出来的不是「设计上应该如此」，
    /// 而是这台机器上的实际结论。
    #[test]
    #[ignore]
    fn probe_real_rule_verdicts() {
        use crate::core::rule_state::{verdict_of, Facts};

        let now = now_ms();
        let day = REARM_SECS * 1000;
        let mut rule = RuleConfig {
            id: "probe-bin".into(),
            enabled: true,
            target: "recycle_bin".into(),
            threshold_bytes: Some(0),
            schedule: None,
            action: "auto_execute".into(),
            path: None,
            older_days: None,
            junk_scope: None,
            junk_exclude: None,
        };
        let (metric, why) = rule_probe(&rule);
        println!("回收站真实读数 = {metric} bytes（原因键 \"{why}\"）");

        let cases: Vec<(&str, bool, i64, i64, Option<i64>, bool, bool)> = vec![
            ("停用", false, metric, 0, None, false, true),
            ("量不到", true, -1, 0, None, false, true),
            ("没到门槛", true, metric, metric.saturating_add(1), None, false, true),
            ("刚动过手", true, metric, 0, Some(now - 3 * 3600 * 1000), false, true),
            ("等确认批次", true, metric, 0, None, true, true),
            ("只提醒", true, metric, 0, None, false, false),
            ("会动手", true, metric, 0, None, false, true),
        ];
        for (label, enabled, m, threshold, last, waiting, auto_ok) in cases {
            rule.enabled = enabled;
            rule.threshold_bytes = Some(threshold);
            let v = verdict_of(
                &rule,
                &Facts {
                    metric: m,
                    now_ms: now,
                    last_ms: last,
                    rearm_ms: day,
                    waiting,
                    auto_ok,
                },
            );
            println!("  {label:>10} → {}", v.as_str());
        }

        // 本机设置里真实存在的那几条规则，各自落在哪一档。
        println!("（真实规则状态需要 AppHandle，界面接口里由 rule_fire_states 给出）");
    }

    /// 真机探针：体检行对「门槛」的三种归因，在**本机真实读数**上各落哪一档。
    ///
    /// 只读，不动任何文件。它回答的是「同一件门槛的事，体检表会不会说错方向」：
    /// 越不过要说越不过、一直被挡要说一直被挡、在等越线要说在等越线，
    /// 都不能混成「跑了没删到」或「配了没跑」。
    #[test]
    #[ignore]
    fn probe_real_target_gate_verdicts() {
        use crate::modules::cleanup_log::{target_actions, verdict_of_target};

        let rule = RuleConfig {
            id: "probe-gate".into(),
            enabled: true,
            target: "recycle_bin".into(),
            threshold_bytes: Some(0),
            schedule: None,
            action: "auto_execute".into(),
            path: None,
            older_days: None,
            junk_scope: None,
            junk_exclude: None,
        };
        let (used, why) = rule_probe(&rule);
        println!("回收站本机真实读数 = {used} bytes（原因键 \"{why}\"）");
        if used <= 0 {
            println!("量不到占用：门槛判断这条链本该走 blind，不在本轮结论范围内。");
            return;
        }
        let reachable = used / 2; // 够得着：门槛只有占用的一半
        let beyond = used * 2; // 越不过：门槛是占用的两倍

        let cases: Vec<(&str, usize, usize, Option<i64>, usize, bool)> = vec![
            ("门槛越不过、从没跑过", 0, 0, Some(beyond), 0, false),
            ("门槛越不过、跑过且全被挡", 0, 3, Some(beyond), 3, false),
            ("门槛够得着、跑过且全被挡", 0, 3, Some(reachable), 3, false),
            ("门槛够得着、规则在盯着", 0, 0, Some(reachable), 0, true),
            ("门槛够得着、没人在盯", 0, 0, Some(reachable), 0, false),
            ("真删到过（成效说话）", 3, 3, Some(beyond), 1, true),
        ];
        for (label, runs, attempts, threshold, gated, watching) in cases {
            let v = verdict_of_target(
                1, true, runs, runs as i64 * (used / 4), attempts, used, threshold, gated, watching,
                0,
            );
            let acts = target_actions(v, 1, true, true, true);
            println!("  {label:>22} → {v:<12} 出口 {acts:?}");
        }

        // 本机设置里真有几条规则盯着固定目标：没有时体检表本来就该空着。
        let appdata = std::env::var("APPDATA").unwrap_or_default();
        let path = std::path::Path::new(&appdata)
            .join("com.dockio.desktop")
            .join("settings.json");
        let mut total = 0usize;
        let mut on = 0usize;
        let mut fixed = 0usize;
        if let Ok(text) = std::fs::read_to_string(&path) {
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) {
                if let Some(rules) = v.get("rules").and_then(|r| r.as_array()) {
                    for r in rules {
                        total += 1;
                        if r.get("enabled").and_then(|e| e.as_bool()).unwrap_or(false) {
                            on += 1;
                        }
                        let target = r.get("target").and_then(|t| t.as_str()).unwrap_or("");
                        if matches!(
                            target,
                            "recycle_bin" | "thumbnail_cache" | "temp_files" | "search_index" | "system_junk"
                        ) {
                            fixed += 1;
                        }
                    }
                }
            }
        }
        println!(
            "本机设置：规则 {total} 条（启用 {on}），其中盯固定目标的 {fixed} 条 → 体检表固定目标区应有 {fixed} 行"
        );
    }

    /// 真机探针：越线历史到底有没有在这台机器上落盘、落了几条。
    ///
    /// 只读：不写设置、不碰任何文件。它回答的是「该写的时候真写了、不该写的
    /// 时候真没写」——本机三条默认规则全部停用，所以正确的结果是**这个文件不存在**：
    /// 没启用的规则不该在盘上留任何观察记录。
    #[test]
    #[ignore]
    fn probe_real_rule_crossings_store() {
        let appdata = std::env::var("APPDATA").unwrap_or_default();
        let dir = std::path::Path::new(&appdata).join("com.dockio.desktop");
        println!("配置目录 = {}", dir.display());
        if let Ok(entries) = std::fs::read_dir(&dir) {
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().to_string();
                let size = entry.metadata().map(|m| m.len()).unwrap_or(0);
                println!("  {name} = {size} bytes");
            }
        }

        // 规则启用几条：直接读盘上的设置原文，不经设置层（那是要 AppHandle 的）。
        let settings_path = dir.join("settings.json");
        if let Ok(raw) = std::fs::read_to_string(&settings_path) {
            if let Ok(json) = serde_json::from_str::<serde_json::Value>(&raw) {
                let rules = json.get("rules").and_then(|r| r.as_array()).cloned().unwrap_or_default();
                let enabled = rules
                    .iter()
                    .filter(|r| r.get("enabled").and_then(|e| e.as_bool()).unwrap_or(false))
                    .count();
                println!("规则 {}/{} 条启用", enabled, rules.len());
                let cross = dir.join(crate::core::rule_history::STORE_PATH);
                match std::fs::metadata(&cross) {
                    Ok(m) => println!(
                        "越线历史文件存在，{} bytes —— 有启用规则在盯，属正常",
                        m.len()
                    ),
                    Err(_) => println!("越线历史文件不存在 —— 与「{enabled} 条启用」一致（没在盯就不该有记录）"),
                }
            }
        } else {
            println!("读不到 settings.json：{}", settings_path.display());
        }
    }

    /// 真机探针：系统占用作为规则目标时，两个范围各读到多少、按各档阈值会怎么判。
    /// 只读，不动任何文件。
    #[test]
    #[ignore]
    fn probe_real_junk_metric() {
        let scopes = [
            crate::modules::system_junk::SCOPE_SAFE,
            crate::modules::system_junk::SCOPE_SAFE_CAREFUL,
        ];
        for scope in scopes {
            let rule = junk_rule_in(1, Some(scope));
            let used = junk_metric(&rule);
            println!("范围 {scope} 当前读数 = {used} bytes");
            for threshold in [0i64, 1, 100 * 1024 * 1024, 500 * 1024 * 1024] {
                println!(
                    "  阈值 {threshold} → {:?}",
                    evaluate_size_rule(&rule, used)
                );
            }
        }
        println!("supports_auto(system_junk) = {}", supports_auto("system_junk"));
        println!(
            "can_run_now(system_junk) = {}",
            crate::modules::cleanup_log::can_run_now("system_junk")
        );
    }

    /// 真机探针：规则配了宽范围时，这一轮**真正会清什么**、读数是多少。
    /// 只读，不动任何文件——只打印授权、清单和体积。
    #[test]
    #[ignore]
    fn probe_real_rule_junk_job() {
        use crate::modules::system_junk::{SCOPE_SAFE, SCOPE_SAFE_CAREFUL};
        let elevated = crate::bridge::is_elevated();
        let scan = crate::modules::system_junk::scan_cached(elevated);
        println!("已提权 = {elevated}");
        for scope in [SCOPE_SAFE, SCOPE_SAFE_CAREFUL] {
            let rule = junk_rule_in(1, Some(scope));
            let (grant, held) = rule_junk_job(&rule);
            let (bytes, unknown) = grant.estimate(&scan);
            println!(
                "配置 {scope} → 实际授权 [{}] / 会清 {} 项 {:?} / 读数 {} bytes / 未知 {} 项",
                grant.describe(),
                grant.ids().len(),
                grant.ids(),
                bytes,
                unknown
            );
            println!(
                "   按下谨慎项 {} 项：{:?}",
                held.withheld.len(),
                held.withheld
            );
            println!("   junk_metric 读数 = {} bytes", junk_metric(&rule));
        }
    }
}

/// Targets that have a real background action. Everything else is
/// threshold-alert only, and a persisted `auto_execute` rule must not pretend
/// to have run.
///
/// `folder` 也算：它的动作是「按年龄线备一批待确认」，不是当场删。
pub fn supports_auto(target: &str) -> bool {
    matches!(
        target,
        "recycle_bin" | "thumbnail_cache" | "folder" | "system_junk"
    )
}

fn handle_fire(app: &AppHandle, rule: &RuleConfig, metric: i64) {
    let result = if rule.action == "auto_execute" && supports_auto(&rule.target) {
        execute_action(app, rule)
    } else if rule.action == "auto_execute" {
        ActionResult::quiet(format!(
            "target {} has no background action in this build; notification only",
            rule.target
        ))
    } else {
        ActionResult::quiet("threshold exceeded; notification only")
    };

    // 规则动手也进台账：不写的话，成效视图只能看到手动与计划两种来源，
    // 规则清掉的几十 GB 一个字节都不算进「回收量」。
    if let Some(log) = result.log {
        let note = if log.ok {
            format!("rule:{} {}", rule.id, result.message)
        } else {
            format!("rule:{} failed: {}", rule.id, result.message)
        };
        crate::modules::cleanup_log::record_rule(
            app,
            &rule.id,
            log.key,
            log.bytes,
            log.ok,
            log.withheld,
            &note,
        );
    }

    let payload = RuleFiredEvent {
        rule_id: rule.id.clone(),
        target: rule.target.clone(),
        action: rule.action.clone(),
        metric_bytes: metric,
        threshold_bytes: rule.threshold_bytes.unwrap_or(-1),
        executed: result.executed,
        message: result.message,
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
            crate::core::heartbeat::mark_started(&app, interval);
            std::thread::sleep(Duration::from_secs(STARTUP_DELAY_SECS));
            trace_tid("scheduler");

            loop {
                // 先查计划再采集：一轮采集在真机上能跑到三分钟（临时文件盘点），
                // 排在后面的计划检查会被整分钟漏过去。先查一次，读的是个小 JSON。
                let early = crate::modules::cleanup_plan::tick(&app);
                if early > 0 {
                    eprintln!("dockio: cleanup plan ran {early}");
                }
                // 水位守卫紧跟着计划检查：盘见底时不等到点，按用户点名的那条计划
                // 当场跑一遍（判据全在 `disk_guard::should_fire`）。
                if crate::modules::disk_guard::tick(&app) > 0 {
                    eprintln!("dockio: disk guard fired");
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
                    // 目录与系统占用都没有常驻读数：要么现场量（带缓存），要么
                    // 这条规则无效。系统占用按规则自己的范围量，与清理范围同一把尺子。
                    let (metric, _why) = probe_with(rule, &collected);
                    let waiting = rule.target == "folder"
                        && rule
                            .path
                            .as_deref()
                            .map(|path| folder_waiting_for(&app, path))
                            .unwrap_or(false);
                    let now = now_ms();
                    // 越线事实先记：它说的不是「这一轮动不动」，而是「这台机器上
                    // 这条规则到底会不会涨过门槛」。平静期、批次闸都挡不住这条记录。
                    if let Some(threshold) = rule.threshold_bytes {
                        crate::core::rule_history::observe(
                            &app,
                            &rule.id,
                            now / 1000,
                            metric,
                            threshold,
                        );
                    }
                    let verdict = crate::core::rule_state::verdict_of(
                        rule,
                        &crate::core::rule_state::Facts {
                            metric,
                            now_ms: now,
                            last_ms: crate::core::rule_state::last_fire(&rule.id),
                            rearm_ms: rearm_secs() * 1000,
                            waiting,
                            auto_ok: rule.action == "auto_execute" && supports_auto(&rule.target),
                        },
                    );
                    // 评估证据先落盘：它是「后台到底看过这条规则没有」的唯一凭据。
                    // 被门槛挡下的一轮不写台账（那不是一次清理），少了这条记录，
                    // 规则行就分不出「一直没越线」和「根本没在看」——上一版把这两种
                    // 情形报成同一句，用户只能怀疑规则坏了。
                    crate::core::rule_eval::note(
                        &app,
                        &rule.id,
                        now / 1000,
                        verdict.as_str(),
                        metric,
                        rule.threshold_bytes.unwrap_or(0),
                    );
                    match verdict {
                        // 掉回阈值以下就清掉状态：下一次越线要能立刻响，不能被
                        // 上一次的平静期压住。
                        crate::core::rule_state::FireVerdict::Under => {
                            crate::core::rule_state::forget(&rule.id);
                            continue;
                        }
                        crate::core::rule_state::FireVerdict::Live
                        | crate::core::rule_state::FireVerdict::Notify => {}
                        // 停用 / 量不到 / 平静期 / 已有一批在等确认：这一轮不动。
                        _ => continue,
                    }
                    handle_fire(&app, rule, metric);
                    crate::core::rule_state::note_fire(&rule.id, now);
                }

                trace_step("pass-total", pass.elapsed());
                // 一轮跑完就打一次心跳：这个数是「后台还在看」的唯一证据，
                // 体检表里那些「一直没跑」的行要能区分「没在跑」和「配错了」。
                crate::core::heartbeat::mark_pass(&app);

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
                    crate::modules::disk_guard::tick(&app);
                    // 换窄之后连跑几轮都更糟的，自己退回去：判定在模块里，这里只负责按时问一次。
                    // 计划配置改完连弱几轮的，也自己退回改前那份配置。
                    crate::modules::cleanup_plan::revert_plan_trials(&app);
                    for receipt in crate::modules::cleanup_plan::auto_rollback(&app) {
                        eprintln!(
                            "dockio: narrow rolled back\t{}\truns={}",
                            receipt.old_value, receipt.runs
                        );
                    }
                }
            }
        });
    if let Err(e) = spawned {
        eprintln!("dockio: scheduler thread failed to start: {e}");
    }
}
