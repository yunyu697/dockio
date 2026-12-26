//! 一键体检：把散在各页的「这台机器现在哪里不对劲」聚成一张只读清单。
//!
//! 两条自我约束：
//!
//! 1. **只聚合已经量过的数**。体检不为了自己好看去全盘扫描——一次点击要等几分钟，
//!    用户第二次就不点了。没量过的项进 `unmeasured`，由页面给出「去测量」的出口。
//! 2. **不编造数字**。启动项只说能验证的事实（命令指向的文件已经不在了、禁用着还留着）。
//!    要讲「开机慢」就只读系统自己记的那份账（`boot_perf`），读不到时说读不到，
//!    绝不按条数折算成秒数。
//!
//! 文案一律由前端按 `kind` 取词条再填 `params`：Rust 里不写中文界面话。

use std::collections::BTreeMap;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Serialize;

use crate::modules::{
    boot_perf, disk_volumes, port_usage, recycle_bin, scheduled_tasks, service, startup, startup_deed,
    temp_files, thumbnail_cache,
};

pub const SEV_HIGH: &str = "high";
pub const SEV_MEDIUM: &str = "medium";
pub const SEV_LOW: &str = "low";

pub const KIND_DISK_LOW: &str = "disk_low";
pub const KIND_RECYCLE_BIN: &str = "recycle_bin";
pub const KIND_TEMP_FILES: &str = "temp_files";
pub const KIND_STARTUP_DEAD: &str = "startup_dead";
pub const KIND_STARTUP_CROWD: &str = "startup_crowd";
pub const KIND_PORT_OWNER_GONE: &str = "port_owner_gone";
pub const KIND_BOOT_SLOW: &str = "boot_slow";
pub const KIND_THUMB_CACHE: &str = "thumb_cache";

/// 该去哪儿处理。前端把它映射成路由，不认具体页面实现。
pub const ACTION_CLEANUP: &str = "cleanup";
pub const ACTION_TOOLS_STARTUP: &str = "tools-startup";
pub const ACTION_TOOLS_PORTS: &str = "tools-ports";
pub const ACTION_TOOLS_DISK: &str = "tools-disk";
/// 「这一项得换管理员身份才量得到」——前端据此给提权重跑的出口。
pub const ACTION_ELEVATE: &str = "elevate";


const GIB: u64 = 1024 * 1024 * 1024;

/// 磁盘可用比例的两条线。低于 10% 是「很快就写不进去了」，
/// 低于 15% 是「该安排了」——都是 Windows 自己也会提示的量级。
const DISK_PCT_HIGH: f64 = 10.0;
const DISK_PCT_MEDIUM: f64 = 15.0;

/// 空间类事项的报出下限。低于这个量，清它不如不看：一条 200MB 的提醒只会稀释清单。
const BIN_BYTES_MEDIUM: u64 = 1 * GIB;
const BIN_BYTES_HIGH: u64 = 10 * GIB;
const TEMP_BYTES_MEDIUM: u64 = 2 * GIB;
const TEMP_BYTES_HIGH: u64 = 10 * GIB;
/// 缩略图与图标缓存：几百兆很常见，上 G 才值得说一句。
const THUMB_BYTES_MEDIUM: u64 = 512 * 1024 * 1024;
const THUMB_BYTES_HIGH: u64 = 2 * GIB;

/// 自启项超过这个数才算「有点多」。Windows 上 5 条以内很常见。
const STARTUP_CROWD: usize = 8;

/// 进桌面之后系统还在忙多久算问题——用户实际等的是这段时间。
const BOOT_POST_HIGH_MS: u64 = 60_000;
const BOOT_POST_MEDIUM_MS: u64 = 30_000;

/// 一条体检结论。
#[derive(Debug, Clone, Serialize)]
pub struct HealthIssue {
    /// 稳定标识，前端拿它做 key，处置完回执也靠它认领。
    pub id: String,
    /// `disk_low` / `recycle_bin` / … 之一。
    pub kind: String,
    /// `high` / `medium` / `low`。
    pub severity: String,
    /// 填进文案的占位值（`root`、`free`、`count`…），全部是已经量出来的数。
    pub params: BTreeMap<String, String>,
    /// 去哪儿处理。
    pub action: String,
    /// 这条结论背后的读数是什么时候量的（Unix 秒）。沿用缓存时它会比体检时刻旧。
    pub measured_at: Option<i64>,
}

/// 没量过、所以这一轮报不出来的项。
#[derive(Debug, Clone, Serialize)]
pub struct HealthUnmeasured {
    /// `recycle_bin` / `temp_files`。
    pub key: String,
    pub action: String,
}

/// 命令指向的文件已经不在的自启项。
#[derive(Debug, Clone, Serialize)]
pub struct HealthDeadStartup {
    pub id: String,
    pub name: String,
    pub command: String,
    /// 目前只有 `missing_file`：路径是绝对的、也解析过了，就是文件不在。
    pub reason: String,
}

/// 自启项汇总。只放能验证的事实。
#[derive(Debug, Clone, Serialize)]
pub struct HealthStartup {
    pub total: usize,
    pub disabled: usize,
    pub dead: Vec<HealthDeadStartup>,
}

/// 一次体检的完整结果。
#[derive(Debug, Clone, Serialize)]
pub struct HealthReport {
    pub checked_at: i64,
    pub issues: Vec<HealthIssue>,
    pub unmeasured: Vec<HealthUnmeasured>,
    pub startup: HealthStartup,
    /// 系统自己记的开机账。读不到（非管理员）就是 `None`，此时 `unmeasured` 里会有 `boot`。
    pub boot: Option<boot_perf::BootPerf>,
    /// 清单里这些空间项加起来的量：清掉大概能回来多少。
    pub reclaimable_bytes: u64,
}

fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn gib_text(bytes: u64) -> String {
    format!("{:.1}", bytes as f64 / GIB as f64)
}

fn secs_text(ms: u64) -> String {
    format!("{:.1}", ms as f64 / 1000.0)
}

/// 开机账的严重度：看进桌面之后还在忙多久，系统自己判定退化时最少也报一条。
fn boot_severity(post_ms: u64, degraded: bool) -> Option<&'static str> {
    if post_ms >= BOOT_POST_HIGH_MS {
        Some(SEV_HIGH)
    } else if post_ms >= BOOT_POST_MEDIUM_MS {
        Some(SEV_MEDIUM)
    } else if degraded {
        Some(SEV_LOW)
    } else {
        None
    }
}

fn issue(kind: &str, severity: &str, action: &str) -> HealthIssue {
    HealthIssue {
        id: kind.to_string(),
        kind: kind.to_string(),
        severity: severity.to_string(),
        params: BTreeMap::new(),
        action: action.to_string(),
        measured_at: None,
    }
}

fn with(issue: HealthIssue, key: &str, value: impl Into<String>) -> HealthIssue {
    let mut issue = issue;
    issue.params.insert(key.to_string(), value.into());
    issue
}

/// 磁盘可用比例（0–100）。总量为 0 的卷（空光驱）不当问题报。
fn free_percent(total: u64, free: u64) -> Option<f64> {
    if total == 0 {
        return None;
    }
    Some(free as f64 * 100.0 / total as f64)
}

fn disk_severity(percent: f64) -> Option<&'static str> {
    if percent < DISK_PCT_HIGH {
        Some(SEV_HIGH)
    } else if percent < DISK_PCT_MEDIUM {
        Some(SEV_MEDIUM)
    } else {
        None
    }
}

fn size_severity(bytes: u64, medium: u64, high: u64) -> Option<&'static str> {
    if bytes >= high {
        Some(SEV_HIGH)
    } else if bytes >= medium {
        Some(SEV_MEDIUM)
    } else {
        None
    }
}

/// 从命令行里取出要执行的文件。带引号取引号内，否则取第一个空白前的段。
/// 取不出来（空命令、只有一个裸文件名）就返回 None——那种情况的「文件不在」
/// 可能只是靠 PATH 找，报了就是误伤。
fn exe_of(command: &str) -> Option<String> {
    let trimmed = command.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some(rest) = trimmed.strip_prefix('"') {
        let end = rest.find('"')?;
        let inner = rest[..end].trim();
        if inner.is_empty() {
            return None;
        }
        return Some(inner.to_string());
    }
    let first = trimmed.split_whitespace().next()?;
    if first.is_empty() {
        None
    } else {
        Some(first.to_string())
    }
}

/// 展开 `%SystemRoot%` 这类环境变量。展开不了的保持原样，
/// 后面按「路径不存在」判的时候会因为含 `%` 而跳过。
fn expand_env(raw: &str) -> String {
    let chars: Vec<char> = raw.chars().collect();
    let mut out = String::with_capacity(raw.len());
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '%' {
            if let Some(offset) = chars[i + 1..].iter().position(|c| *c == '%') {
                let name: String = chars[i + 1..i + 1 + offset].iter().collect();
                if !name.is_empty() {
                    if let Ok(value) = std::env::var(&name) {
                        out.push_str(&value);
                        i = i + offset + 2;
                        continue;
                    }
                }
            }
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

/// 这条自启项指的文件还在不在。只有「绝对路径 + 变量已展开 + 文件真的不在」
/// 才判死；文件夹源给的是 .lnk 文件名，靠 PATH 找的裸命令，一律不下结论。
fn dead_reason(item: &startup::StartupItem) -> Option<&'static str> {
    if item.source.ends_with("_startup") {
        return None;
    }
    let exe = exe_of(&item.command)?;
    let expanded = expand_env(&exe);
    if expanded.contains('%') {
        return None;
    }
    let path = Path::new(&expanded);
    if !path.is_absolute() {
        return None;
    }
    if path.exists() {
        None
    } else {
        Some("missing_file")
    }
}

fn startup_section(items: &[startup::StartupItem]) -> HealthStartup {
    let mut dead = Vec::new();
    let mut disabled = 0usize;
    for item in items {
        if item.disabled {
            disabled += 1;
        }
        if let Some(reason) = dead_reason(item) {
            dead.push(HealthDeadStartup {
                id: item.id.clone(),
                name: item.name.clone(),
                command: item.command.clone(),
                reason: reason.to_string(),
            });
        }
    }
    // 失效项按名字排，输出稳定，同一台机器两次体检顺序一致。
    dead.sort_by(|a, b| a.name.cmp(&b.name));
    HealthStartup {
        total: items.len(),
        disabled,
        dead,
    }
}

/// 跑一次体检。只读，不动手，不阻断：单项失败只让那一项退化成「没量过」。
///
/// 需要 `app` 只为读处置账（3.7/3.8 记的那本）：慢应用背后有没有一笔处置还在位，
/// 只有那份账知道。读不到就当作没有账，结论退回「没处置过」，不假装认账。
pub fn checkup(app: &tauri::AppHandle) -> HealthReport {
    let mut issues: Vec<HealthIssue> = Vec::new();
    let mut unmeasured: Vec<HealthUnmeasured> = Vec::new();
    let mut reclaimable: u64 = 0;

    // 磁盘余量：唯一不需要任何采集就有答案的一项。
    if let Ok(volumes) = disk_volumes::query() {
        for volume in volumes {
            if volume.drive_type != "fixed" {
                continue;
            }
            let percent = match free_percent(volume.total_bytes, volume.free_bytes) {
                Some(p) => p,
                None => continue,
            };
            let severity = match disk_severity(percent) {
                Some(s) => s,
                None => continue,
            };
            let mut row = issue(KIND_DISK_LOW, severity, ACTION_TOOLS_DISK);
            // 一个盘一条，id 要能区分开。
            row.id = format!("{KIND_DISK_LOW}:{}", volume.root);
            row = with(row, "root", volume.root.clone());
            row = with(row, "free", gib_text(volume.free_bytes));
            row = with(row, "total", gib_text(volume.total_bytes));
            row = with(row, "percent", format!("{percent:.0}"));
            issues.push(row);
        }
    }

    // 回收站：走缓存，没量过就报「没量过」。
    match recycle_bin::query_cached(false) {
        Ok(info) => {
            let bytes = info.size_bytes.max(0) as u64;
            if let Some(severity) = size_severity(bytes, BIN_BYTES_MEDIUM, BIN_BYTES_HIGH) {
                let mut row = issue(KIND_RECYCLE_BIN, severity, ACTION_CLEANUP);
                row = with(row, "size", gib_text(bytes));
                row = with(row, "count", info.item_count.to_string());
                row.measured_at = Some(info.measured_at);
                issues.push(row);
                reclaimable += bytes;
            }
        }
        Err(_) => unmeasured.push(HealthUnmeasured {
            key: KIND_RECYCLE_BIN.to_string(),
            action: ACTION_CLEANUP.to_string(),
        }),
    }

    // 临时文件：同样只认缓存。
    match temp_files::cached() {
        Some(info) => {
            let bytes = info.size_bytes.max(0) as u64;
            if let Some(severity) = size_severity(bytes, TEMP_BYTES_MEDIUM, TEMP_BYTES_HIGH) {
                let mut row = issue(KIND_TEMP_FILES, severity, ACTION_CLEANUP);
                row = with(row, "size", gib_text(bytes));
                row = with(row, "count", info.file_count.to_string());
                row.measured_at = Some(info.measured_at);
                issues.push(row);
                reclaimable += bytes;
            }
        }
        None => unmeasured.push(HealthUnmeasured {
            key: KIND_TEMP_FILES.to_string(),
            action: ACTION_CLEANUP.to_string(),
        }),
    }

    // 自启项：只报能验证的两件事——指向的文件没了、数量明显偏多。
    let startup_items = startup::query().ok();
    let startup = match startup_items.as_ref() {
        Some(items) => {
            let summary = startup_section(items);
            if !summary.dead.is_empty() {
                let mut row = issue(KIND_STARTUP_DEAD, SEV_LOW, ACTION_TOOLS_STARTUP);
                row = with(row, "count", summary.dead.len().to_string());
                issues.push(row);
            }
            let live = summary.total.saturating_sub(summary.disabled);
            if live > STARTUP_CROWD {
                let mut row = issue(KIND_STARTUP_CROWD, SEV_LOW, ACTION_TOOLS_STARTUP);
                row = with(row, "count", live.to_string());
                issues.push(row);
            }
            summary
        }
        None => {
            unmeasured.push(HealthUnmeasured {
                key: "startup".to_string(),
                action: ACTION_TOOLS_STARTUP.to_string(),
            });
            HealthStartup {
                total: 0,
                disabled: 0,
                dead: Vec::new(),
            }
        }
    };

    // 端口：进程已经没了但监听还挂着——这种端口点了就通、但谁也接不住。
    if let Ok(entries) = port_usage::query() {
        let gone = entries
            .iter()
            .filter(|e| e.owner_gone && e.state == "LISTEN")
            .count();
        if gone > 0 {
            let mut row = issue(KIND_PORT_OWNER_GONE, SEV_LOW, ACTION_TOOLS_PORTS);
            row = with(row, "count", gone.to_string());
            issues.push(row);
        }
    }

    // 缩略图与图标缓存：只列一个目录里的几十个 .db，量一次不到几十毫秒。
    match thumbnail_cache::scan() {
        Ok(info) => {
            let bytes = info.size_bytes.max(0) as u64;
            if let Some(severity) = size_severity(bytes, THUMB_BYTES_MEDIUM, THUMB_BYTES_HIGH) {
                let mut row = issue(KIND_THUMB_CACHE, severity, ACTION_CLEANUP);
                row = with(row, "size", gib_text(bytes));
                row = with(row, "count", info.file_count.to_string());
                issues.push(row);
                reclaimable += bytes;
            }
        }
        Err(_) => unmeasured.push(HealthUnmeasured {
            key: KIND_THUMB_CACHE.to_string(),
            action: ACTION_CLEANUP.to_string(),
        }),
    }

    // 开机账：系统自己记的，要管理员才读得到。读不到就进「没量过」。
    let boot = match boot_perf::read() {
        Ok(mut perf) => {
            // 慢应用里哪些本身就是自启项：标出来，体检页才能给一条「在启动项里看」
            // 的直达路；标不上的（计划任务、服务拉起的）就不给出口，别让人点了扑空。
            if let Some(items) = startup_items.as_ref() {
                for app in perf.slow_apps.iter_mut() {
                    let want = app.name.to_ascii_lowercase();
                    app.startup_id = items
                        .iter()
                        .find(|item| {
                            boot_perf::image_of(&item.command).as_deref() == Some(want.as_str())
                        })
                        .map(|item| item.id.clone());
                }
            }
            // 剩下的多半是计划任务或服务拉起的：那是「体检看得见、动手点不到」
            // 的另一半。按镜像名对一遍，**只有唯一命中才给出口**——
            // 同一个 exe 被一串任务共用（更新器、遥测），或者 svchost.exe 这种
            // 共享宿主挂了十几个服务时，指哪一条都是猜，猜错比不给更糟。
            // 命中多条不等于没法给出路：把它们列成候选让人自己认（R1）。
            // 唯一命中仍走 `task_path` / `service_name`，那是唯一真身；
            // 候选只在「没有唯一答案」时才有内容，不把同一条说两遍。
            // 顺序是任务优先：同一条目两边都命中极罕见，界面只留一个出口。
            let tasks = scheduled_tasks::query().ok();
            let services = service::query().ok();
            let mut facts = startup_deed::Facts::default();
            if let Some(costs) = boot_perf::app_costs().ok() {
                facts.boot_at = costs.at.clone();
                facts.apps = costs.apps;
            }
            if let Some(items) = startup_items.as_ref() {
                facts.startup = items.iter().map(|i| (i.id.clone(), i.disabled)).collect();
            }
            if let Some(list) = tasks.as_ref() {
                facts.tasks = list
                    .iter()
                    .map(|t| (t.path.to_lowercase(), t.enabled))
                    .collect();
            }
            if let Some(list) = services.as_ref() {
                facts.services = list
                    .iter()
                    .map(|s| (s.name.to_lowercase(), s.start_type.clone()))
                    .collect();
            }
            let deeds = startup_deed::latest(&startup_deed::all(app));

            for app in perf.slow_apps.iter_mut() {
                if app.startup_id.is_some() {
                    continue;
                }
                let want = app.name.to_ascii_lowercase();
                if let Some(list) = tasks.as_ref() {
                    let hit = list
                        .iter()
                        .filter(|task| task.exec_image.as_deref() == Some(want.as_str()))
                        .collect::<Vec<_>>();
                    if hit.len() == 1 {
                        app.task_path = Some(hit[0].path.clone());
                        continue;
                    }
                    if hit.len() > 1 {
                        // 多条任务共用一个 exe：不指哪一条，但把候选摊开。
                        app.candidate_total = hit.len();
                        app.candidates = hit
                            .iter()
                            .take(candidate_slots(0, hit.len()))
                            .map(|task| boot_perf::SlowCandidate {
                                kind: startup_deed::KIND_TASK.to_string(),
                                id: task.path.clone(),
                                label: task.name.clone(),
                            })
                            .collect();
                    }
                }
                if let Some(list) = services.as_ref() {
                    let hit = list
                        .iter()
                        .filter(|svc| {
                            boot_perf::image_of(&svc.binary_path).as_deref() == Some(want.as_str())
                        })
                        .collect::<Vec<_>>();
                    if hit.len() == 1 {
                        app.service_name = Some(hit[0].name.clone());
                        // 任务已经给出候选时，服务这条唯一命中仍是更准的答案：
                        // 候选留着不影响出口，但结论按唯一的那条算。
                    } else if hit.len() > 1 {
                        let carried = app.candidates.len();
                        app.candidate_total += hit.len();
                        app.candidates.extend(
                            hit.iter()
                                .take(candidate_slots(carried, hit.len()))
                                .map(|svc| boot_perf::SlowCandidate {
                                    kind: startup_deed::KIND_SERVICE.to_string(),
                                    id: svc.name.clone(),
                                    label: svc.display_name.clone(),
                                }),
                        );
                    }
                }
            }

            // 处置账认账：这一行背后有没有一笔处置还在位。只有「还在位」
            // （kept / pending）才标出来——still / undone / unknown 正是该报的问题，
            // 标成「已处置」就是把没做好的事说成做好了。
            // 历史读数一个字节都不改：秒数、行数都照旧，处置另标一处。
            for app in perf.slow_apps.iter_mut() {
                let want = app.name.to_ascii_lowercase();
                let hit = deeds
                    .iter()
                    .filter(|deed| match deed.kind.as_str() {
                        startup_deed::KIND_TASK => {
                            app.task_path.as_deref() == Some(deed.id.as_str())
                                || app
                                    .candidates
                                    .iter()
                                    .any(|c| c.kind == deed.kind && c.id.eq_ignore_ascii_case(&deed.id))
                                || deed
                                    .image
                                    .as_deref()
                                    .map(|img| img.eq_ignore_ascii_case(&want))
                                    .unwrap_or(false)
                        }
                        startup_deed::KIND_SERVICE => {
                            app.service_name.as_deref() == Some(deed.id.as_str())
                                || app
                                    .candidates
                                    .iter()
                                    .any(|c| c.kind == deed.kind && c.id.eq_ignore_ascii_case(&deed.id))
                        }
                        _ => app.startup_id.as_deref() == Some(deed.id.as_str()),
                    })
                    .max_by_key(|deed| deed.at);
                let Some(deed) = hit else {
                    continue;
                };
                let verdict = startup_deed::verdict(deed, &facts);
                if verdict != startup_deed::V_KEPT && verdict != startup_deed::V_PENDING {
                    continue;
                }
                app.deed = Some(boot_perf::SlowDeed {
                    kind: deed.kind.clone(),
                    action: deed.action.clone(),
                    at: deed.at,
                    verdict: verdict.to_string(),
                });
            }
            let handled = perf.slow_apps.iter().filter(|a| a.deed.is_some()).count();
            if let Some(sample) = perf.samples.first() {
                if let Some(severity) = boot_severity(sample.post_boot_ms, sample.degraded) {
                    let mut row = issue(KIND_BOOT_SLOW, severity, ACTION_TOOLS_STARTUP);
                    row = with(row, "at", sample.at.clone());
                    row = with(row, "boot", secs_text(sample.boot_ms));
                    row = with(row, "post", secs_text(sample.post_boot_ms));
                    row = with(row, "apps", sample.startup_apps.to_string());
                    if let Some(top) = perf.slow_apps.first() {
                        row = with(row, "top", top.name.clone());
                        row = with(row, "topsec", secs_text(top.total_ms));
                        row = with(row, "extrasec", secs_text(top.extra_ms));
                    }
                    // 已处置几项单列一个数：这一行说的还是那次开机的事实，
                    // 只是顺带把「其中 N 项已经动过手」摆出来，不让人以为没治理过。
                    if handled > 0 {
                        row = with(row, "handled", handled.to_string());
                    }
                    issues.push(row);
                }
            }
            Some(perf)
        }
        Err(_) => {
            unmeasured.push(HealthUnmeasured {
                key: "boot".to_string(),
                action: ACTION_ELEVATE.to_string(),
            });
            None
        }
    };

    // 严重度优先、同级按 kind 和 id 排，保证同一台机器两次体检顺序一致。
    issues.sort_by(|a, b| {
        severity_rank(&a.severity)
            .cmp(&severity_rank(&b.severity))
            .then_with(|| a.kind.cmp(&b.kind))
            .then_with(|| a.id.cmp(&b.id))
    });

    HealthReport {
        checked_at: now_secs(),
        issues,
        unmeasured,
        startup,
        boot,
        reclaimable_bytes: reclaimable,
    }
}

/// 候选还剩几个位置：已经收了 `already` 条，最多到 [`boot_perf::CANDIDATE_LIMIT`]。
///
/// 单独拿出来是为了能测：上限算错的表现是「界面说 5 条却列了 9 条」，
/// 而那种错在真机上极难按出证据。
fn candidate_slots(already: usize, hits: usize) -> usize {
    boot_perf::CANDIDATE_LIMIT
        .saturating_sub(already)
        .min(hits)
}

fn severity_rank(severity: &str) -> u8 {
    match severity {
        SEV_HIGH => 0,
        SEV_MEDIUM => 1,
        _ => 2,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn free_percent_ignores_empty_volume() {
        assert_eq!(free_percent(0, 0), None);
        assert_eq!(free_percent(100, 25), Some(25.0));
    }

    #[test]
    fn disk_severity_has_two_lines() {
        assert_eq!(disk_severity(9.9), Some(SEV_HIGH));
        assert_eq!(disk_severity(10.0), Some(SEV_MEDIUM));
        assert_eq!(disk_severity(14.9), Some(SEV_MEDIUM));
        assert_eq!(disk_severity(15.0), None);
    }

    #[test]
    fn size_severity_needs_both_lines() {
        assert_eq!(size_severity(0, 1, 10), None);
        assert_eq!(size_severity(1, 1, 10), Some(SEV_MEDIUM));
        assert_eq!(size_severity(10, 1, 10), Some(SEV_HIGH));
    }

    #[test]
    fn exe_of_handles_quotes_and_bare_words() {
        assert_eq!(
            exe_of(r#""C:\Program Files\App\app.exe" --min"#),
            Some(r"C:\Program Files\App\app.exe".to_string())
        );
        assert_eq!(exe_of(r"C:\app.exe -x"), Some(r"C:\app.exe".to_string()));
        assert_eq!(exe_of("app.exe"), Some("app.exe".to_string()));
        assert_eq!(exe_of(""), None);
        assert_eq!(exe_of("   "), None);
    }

    #[test]
    fn expand_env_leaves_unknown_vars_alone() {
        std::env::set_var("DOCKIO_HEALTH_PROBE", "C:/probe");
        assert_eq!(expand_env("%DOCKIO_HEALTH_PROBE%/x"), "C:/probe/x");
        // 认不出来的变量保持原样：后面靠含 `%` 这条跳过，不会误判成「文件不在」
        assert_eq!(expand_env("%NOPE_NOT_SET%/x"), "%NOPE_NOT_SET%/x");
        assert_eq!(expand_env("plain"), "plain");
    }

    #[test]
    fn severity_rank_orders_high_first() {
        assert!(severity_rank(SEV_HIGH) < severity_rank(SEV_MEDIUM));
        assert!(severity_rank(SEV_MEDIUM) < severity_rank(SEV_LOW));
    }

    #[test]
    fn boot_severity_follows_post_boot_wait() {
        // 进桌面后还在忙半分钟以下、系统也没判退化：不值得占一条清单。
        assert_eq!(boot_severity(29_000, false), None);
        assert_eq!(boot_severity(30_000, false), Some(SEV_MEDIUM));
        assert_eq!(boot_severity(60_000, false), Some(SEV_HIGH));
        // 系统自己判定这次比平时慢：哪怕等得不长也说一声。
        assert_eq!(boot_severity(5_000, true), Some(SEV_LOW));
    }

    #[test]
    fn secs_text_keeps_one_decimal() {
        assert_eq!(secs_text(86_279), "86.3");
        assert_eq!(secs_text(1_003), "1.0");
        assert_eq!(secs_text(0), "0.0");
    }

    #[test]
    fn candidate_slots_stops_at_limit() {
        // 没占位：给到上限为止。
        assert_eq!(candidate_slots(0, 3), 3);
        assert_eq!(candidate_slots(0, 9), boot_perf::CANDIDATE_LIMIT);
        // 任务侧已经吃掉一部分：服务侧只补剩下的空位，合计不超上限。
        assert_eq!(candidate_slots(2, 9), boot_perf::CANDIDATE_LIMIT - 2);
        // 位子用完了不是「负数」而是 0：宁可不列，也不能 panic。
        assert_eq!(candidate_slots(boot_perf::CANDIDATE_LIMIT, 4), 0);
        assert_eq!(candidate_slots(boot_perf::CANDIDATE_LIMIT + 3, 4), 0);
    }
}
