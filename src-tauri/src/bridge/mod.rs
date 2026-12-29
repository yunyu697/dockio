use serde::Serialize;
use tauri::{AppHandle, Emitter};
use crate::core::checkup_dock::{self, Dock};
use crate::core::checkup_snooze;
use crate::core::checkup_union;
use crate::core::config::AppSettings;
use crate::core::metrics::{self, MetricSample};
use crate::core::settings;
use crate::modules::recycle_bin::{self, RecycleBinInfo};
use crate::modules::program_residue::{self, ResidueErase, ResidueScan};
use crate::modules::cleanup_plan;
use crate::modules::system_junk;
use crate::modules::cleanup_log;
use crate::modules::firewall;
use crate::modules::service::{self, ServiceInfo};
use crate::modules::search_index::{self, RebuildMode, SearchIndexInfo};
use crate::modules::thumbnail_cache::{self, CleanupResult, ThumbnailCacheInfo};
use crate::modules::context_menu::{self, ContextMenuEntry};
use crate::modules::clipboard::{self, ClipboardText};
use crate::modules::disk_volumes::{self, VolumeInfo};
use crate::modules::duplicates::{self, DuplicatesResult};
use crate::modules::file_hash::{self, FileHashResult};
use crate::modules::env_vars::{self, EnvVar};
use crate::modules::fonts::{self, FontEntry};
use crate::modules::health::{self, HealthReport};
use crate::modules::boot_perf;
use crate::modules::installed_programs::{self, InstalledProgram};
use crate::modules::installed_updates::{self, InstalledUpdate};
use crate::modules::graphics_adapters::{self, GraphicsAdapter};
use crate::modules::disk_drives::{self, DiskDrive};
use crate::modules::disk_guard;
use crate::modules::memory_modules::{self, MemoryModule};
use crate::modules::network_shares::{self, NetworkShare};
use crate::modules::monitors::{self, Monitor};
use crate::modules::network_adapters::{self, AdapterInfo};
use crate::modules::network_check::{self, PortProbe};
use crate::modules::netdiag::{self, DiagnosticsReport, DiagnosticsRun};
use crate::modules::netdiag::repair::RepairOutcome;
use tauri_plugin_store::StoreExt;

/// 诊断历史的落盘位置。和 settings.json 同在应用数据目录，随应用卸载一并清掉。
const NETDIAG_STORE: &str = "netdiag.json";
const NETDIAG_KEY: &str = "runs";
use crate::modules::namespace_icons::{self, GuardResult, NamespaceIcon};
use crate::modules::policy_tweaks::{self, PolicyTweak};
use crate::modules::port_usage::{self, PortEntry};
use crate::modules::power_schemes::{self, PowerScheme};
use crate::modules::user_profiles::{self, UserProfile};
use crate::modules::processes::{self, ProcessInfo};
use crate::modules::rename::{self, RenameEntry, RenameOutcome, RenamePlan};
use crate::modules::sensors;
use crate::modules::startup::{self, StartupItem};
use crate::modules::startup_deed;
use crate::modules::scheduled_tasks::{self, ScheduledTask};
use crate::modules::system::{self, SystemMetrics};
use crate::modules::system_info::{self, SystemInfo};
use crate::modules::temp_files::{self, TempCleanupResult, TempFilesInfo};
use crate::modules::tray_toggles::{self, TrayItem};
use crate::modules::wsl;

#[derive(Debug, Serialize)]
pub struct EmptyBinResult {
    /// 真实少掉的字节（清前清后两次读数的差）。
    pub freed_bytes: i64,
    pub freed_items: i64,
    /// 有卷没清成：这次不算干净，界面别报「已清空」。
    pub partial: bool,
    pub blocked_drives: Vec<String>,
    pub drives: Vec<recycle_bin::EmptyDrive>,
}

#[derive(Debug, Serialize)]
pub struct InstallScope {
    /// Installed machine-wide under Program Files, otherwise per-user.
    pub machine_wide: bool,
    /// 真实的运行形态：`machine`（Program Files 机器级安装）、`user`
    /// （%LOCALAPPDATA%\Programs 当前用户安装）、`portable`（从别的目录直接跑）。
    pub kind: String,
}

/// Run a blocking Win32 / COM / registry / filesystem operation on the
/// async runtime's blocking thread pool. Tauri runs non-async commands on the
/// main thread, so any heavy call there freezes the WebView and marks the
/// window "Not Responding"; these commands are `async` and offloaded here.
async fn run_blocking<T, E, F>(f: F) -> Result<T, E>
where
    F: FnOnce() -> Result<T, E> + Send + 'static,
    T: Send + 'static,
    E: Send + 'static + From<String>,
{
    tauri::async_runtime::spawn_blocking(f)
        .await
        .map_err(|e| e.to_string())?
}

/// F-01: Query Recycle Bin size and item count.
///
/// 按卷并行 + 五分钟缓存，见 `recycle_bin` 模块头：全盘聚合在真机上要 67 秒，
/// 前端等不到。`force` 为真时跳过缓存重算（界面上「重新统计」用）。
#[tauri::command]
pub async fn query_recycle_bin(force: Option<bool>) -> Result<RecycleBinInfo, String> {
    let force = force.unwrap_or(false);
    run_blocking(move || {
        // force 只表示「跳过缓存重新问系统」，不再清历史：清了之后慢卷（真机 E:
        // 要三分钟）读数会原地消失，界面又退回「仍在统计」。
        recycle_bin::query_cached(force).map_err(|e| e.to_string())
    })
    .await
}

/// 清理进度事件：`{ target, done, total, label, freed_bytes }`。
///
/// 三项清理共用一条事件，靠 `target` 分辨。`total` 只给「此刻知道总量的那几项」
/// （临时文件用缓存快照的件数、回收站用卷数）；拿不到总量的项给 0，界面就只报
/// 「第 n 步」，不编百分比。
const CLEANUP_PROGRESS_EVENT: &str = "cleanup:progress";

#[derive(Clone, Serialize)]
struct CleanupProgressEvent {
    target: &'static str,
    done: i64,
    total: i64,
    label: String,
    freed_bytes: i64,
}

/// F-01: Empty the Recycle Bin silently.
///
/// `roots` 为空表示全部固定卷；传了就只清那几卷（真机上 E: 单独 19.7 GB，用户
/// 常常只想清 C/D）。`freed_*` 是清前清后两次量出来的差，不是「清前有多少」——
/// 被 HIPS 拦住的机器上系统会回成功而一个文件没删，按清前体积记账就是假账。
#[tauri::command]
pub async fn empty_recycle_bin(
    app: AppHandle,
    roots: Option<Vec<String>>,
) -> Result<EmptyBinResult, String> {
    let roots = roots.unwrap_or_default();
    run_blocking(move || {
        let emit_app = app.clone();
        let outcome = match recycle_bin::empty_drives_with_progress(&roots, |done, total, root| {
            // 卷级进度：盘内进度 shell API 拿不到，这里只说「清完第几块」。
            let _ = emit_app.emit(
                CLEANUP_PROGRESS_EVENT,
                CleanupProgressEvent {
                    target: "recycleBin",
                    done: done as i64,
                    total: total as i64,
                    label: root.to_string(),
                    freed_bytes: 0,
                },
            );
        }) {
            Ok(outcome) => outcome,
            Err(err) => {
                // 失败也留一条：界面只弹一句话，事后想知道「哪次没清掉、为什么」得有出处。
                crate::modules::cleanup_log::record_one(
                    &app,
                    "recycle_bin",
                    0,
                    false,
                    &err.to_string(),
                );
                return Err(err.to_string());
            }
        };
        // 一句话说清每卷的结局：清掉的说释放量，卡住的说没返回，没轮到的直接说
        // 没轮到——三种结局混成「没清成（…）」会让人以为这些卷自己有毛病。
        let note = outcome
            .drives
            .iter()
            .map(|drive| match drive.outcome.as_str() {
                "cleared" if drive.note.is_empty() => {
                    format!("{} 释放 {} B", drive.root, drive.freed_bytes())
                }
                // 空卷也会走 cleared，但要说出「本来就是空的」，不然「释放 0 B」像没干活。
                "cleared" => format!(
                    "{} {}（释放 {} B）",
                    drive.root,
                    drive.note,
                    drive.freed_bytes()
                ),
                "residue" => format!(
                    "{} 释放 {} B，{}",
                    drive.root,
                    drive.freed_bytes(),
                    drive.note
                ),
                "skipped" => format!("{} 没轮到：{}", drive.root, drive.note),
                _ => format!("{} 没清成（{}）", drive.root, drive.note),
            })
            .collect::<Vec<_>>()
            .join("；");
        crate::modules::cleanup_log::record_one(
            &app,
            "recycle_bin",
            outcome.freed_bytes,
            !outcome.partial,
            &note,
        );
        Ok(EmptyBinResult {
            freed_bytes: outcome.freed_bytes,
            freed_items: outcome.freed_items,
            partial: outcome.partial,
            blocked_drives: outcome.blocked_drives,
            drives: outcome.drives,
        })
    })
    .await
}

/// 回收站卡片的「上次清空」回执。
///
/// 清空动作本来就记账（成功记字节、失败记原因），但卡片上一直没有出口——清完只
/// 剩一句 toast，用户第二天再打开就分不清「现在是空的」和「上次清空失败了」。
#[tauri::command]
pub fn recycle_bin_last(app: AppHandle) -> Option<RecycleBinLast> {
    crate::modules::cleanup_log::last_recycle_clear_of(&app)
        .map(|(at, bytes, ok, note)| RecycleBinLast { at, bytes, ok, note })
}

#[derive(serde::Serialize)]
pub struct RecycleBinLast {
    pub at: i64,
    pub bytes: i64,
    pub ok: bool,
    pub note: String,
}

/// 只报不删的那几档（休眠、页面文件）要一个「去系统里改」的出口。
///
/// 刻意只认这两类目标：`target` 由界面给，但真正被执行的是这里写死的常量，
/// 拼进来的字符串一律不落地——这类命令最容易被写成一条万能 `cmd start`。
#[tauri::command]
pub fn open_system_settings(target: String) -> Result<(), String> {
    // (URI 或可执行名, 参数)
    let (program, args): (&str, [&str; 0]) = match target.as_str() {
        // 休眠：设置 → 系统 → 电源和睡眠。命令行 `powercfg /h off` 更直接，
        // 但那是替用户改系统行为，不是给出口。
        "hibernate" => ("ms-settings:powersleep", []),
        // 页面文件：系统属性 → 高级。虚拟内存还在「性能选项 → 高级」下一层，
        // 界面文案里写清这几步，别假装一键能到。
        "pagefile" => ("SystemPropertiesAdvanced.exe", []),
        other => return Err(format!("不支持的目标：{other}")),
    };
    std::process::Command::new(program)
        .args(args)
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("打不开系统设置：{e}"))
}

/// F-02: Query Windows Search index size, counts and catalog status.
#[tauri::command]
pub async fn query_search_index() -> Result<SearchIndexInfo, String> {
    run_blocking(|| search_index::query().map_err(|e| e.to_string())).await
}

/// F-02: Rebuild the index. `mode` is `reindex` (full re-crawl) or
/// `reset` (database rebuild, last resort).
#[tauri::command]
pub async fn rebuild_search_index(mode: String) -> Result<(), String> {
    let parsed = RebuildMode::parse(&mode)
        .ok_or_else(|| format!("unknown rebuild mode: {mode}"))?;
    run_blocking(move || search_index::rebuild(parsed).map_err(|e| e.to_string())).await
}

/// F-03: Scan thumbnail / icon cache databases and report size and counts.
#[tauri::command]
pub async fn query_thumbnail_cache() -> Result<ThumbnailCacheInfo, String> {
    run_blocking(|| thumbnail_cache::scan().map_err(|e| e.to_string())).await
}

/// F-03: Delete unlocked thumbnail / icon cache databases.
#[tauri::command]
pub async fn cleanup_thumbnail_cache(app: AppHandle) -> Result<CleanupResult, String> {
    run_blocking(move || {
        // 这一项内部没有可切的节点（一次 shell 调用把几个缓存库整体删掉），
        // 只报「开始 / 结束」，剩余时间留给前端按前一项的速率推，不在这里编。
        let _ = app.emit(
            CLEANUP_PROGRESS_EVENT,
            CleanupProgressEvent {
                target: "thumbnail",
                done: 0,
                total: 1,
                label: String::new(),
                freed_bytes: 0,
            },
        );
        let result = thumbnail_cache::cleanup().map_err(|e| e.to_string())?;
        let note = format!(
            "清理 {} 个缓存库，{} 个占用中",
            result.removed_count,
            result.locked_names.len()
        );
        let _ = app.emit(
            CLEANUP_PROGRESS_EVENT,
            CleanupProgressEvent {
                target: "thumbnail",
                done: 1,
                total: 1,
                label: String::new(),
                freed_bytes: result.freed_bytes,
            },
        );
        crate::modules::cleanup_log::record_one(&app, "thumbnail_cache", result.freed_bytes, true, &note);
        Ok(result)
    })
    .await
}

/// Read persisted settings and automation rules. Light store read; stays sync.
#[tauri::command]
pub fn get_settings(app: AppHandle) -> Result<AppSettings, String> {
    Ok(settings::load_settings(&app))
}

/// Persist settings and automation rules. Light store write; stays sync.
///
/// 保存是整表回传：用户改一条也会把其余几条原样再存一遍。所以这里要比对前后，
/// 只给**真的变了**的那几条记守候——十条一起记「刚改过」，那行字就没有信息量了。
#[tauri::command]
pub fn save_settings(app: AppHandle, settings: AppSettings) -> Result<(), String> {
    let before = settings::load_settings(&app).rules;
    let after = settings.rules.clone();
    settings::save_settings(&app, settings)?;
    cleanup_log::note_rule_changes(&app, &before, &after)
}

/// 记一次「打开过这个工具」，返回整张计数表。网格的「最近用过」排序读它。
/// 只写计数，不碰提权选择与规则表（见 `settings::bump_tool_use`）。
#[tauri::command]
pub fn bump_tool_use(
    app: AppHandle,
    view: String,
) -> Result<std::collections::BTreeMap<String, u32>, String> {
    settings::bump_tool_use(&app, &view)
}

/// 只翻一条规则的开关。返回是否真的变了（已经是目标值时返回 false）。
/// 体检页里「规则·停用」那一行要能就地打开，但不能因此把整份设置重写一遍。
#[tauri::command]
pub fn cleanup_rule_set_enabled(app: AppHandle, id: String, enabled: bool) -> Result<bool, String> {
    let changed = settings::set_rule_enabled(&app, &id, enabled)?;
    // 打开了才记守候：关掉不需要等什么。守候键要与流水键同口径——规则盯目录就记
    // 目录键，盯固定目标就记目标名，否则体检表那行认不出来。
    if changed && enabled {
        if let Some(rule) = settings::load_settings(&app).rules.iter().find(|r| r.id == id) {
            // 两条键都记：规则页按规则认账（`rule:<id>`），体检表按目标/目录认账。
            // 只记目标键的话，同一目标下的多条规则会共用一个「刚启用」，规则行认不出自己。
            let key = match rule.target.as_str() {
                "folder" => cleanup_log::folder_watch_key(rule.path.as_deref().unwrap_or("")),
                other => other.to_string(),
            };
            cleanup_log::mark_watch(&app, &key, "enable")?;
            cleanup_log::mark_watch(&app, &cleanup_log::rule_watch_key(&id), "enable")?;
        }
    } else if changed && !enabled {
        // 停用就撤掉这条规则自己的回执：配置已经不跑了，还挂「N 小时没人看」
        // 是在报一件不存在的事。
        cleanup_log::clear_watch(&app, &cleanup_log::rule_watch_key(&id))?;
    }
    Ok(changed)
}

/// Report whether the app was installed machine-wide (for all users).
#[tauri::command]
pub fn get_install_scope() -> InstallScope {
    let kind = settings::install_kind();
    InstallScope {
        machine_wide: kind == "machine",
        kind: kind.to_string(),
    }
}

/// 当前进程是否真的提了权。设置页要按它显示「以管理员身份常驻」的现状，
/// 而不是把用户偏好当成事实（真机实测：选了常驻但进程没提权，界面却说常驻）。
#[tauri::command]
pub fn is_elevated() -> bool {
    netdiag::repair::is_elevated()
}

#[derive(Debug, Serialize)]
pub struct ElevationResult {
    /// True when the elevated copy was launched (and this instance is exiting).
    pub elevated: bool,
}

/// 温度与风扇读数（只读）。
///
/// `full = false`：先用立刻能拿到的读数占位。
/// `full = true`：要全套（每核 / 主板 / 风扇 / GPU / 硬盘）。
///
/// 顺序是「服务 → ACPI → 提权 sidecar」：常驻服务以 LocalSystem 跑，传感器枚举本就在它里面，
/// 走管道问一句就是全量，免提权、不弹 UAC，也不用再拉起那个 78 MB 的 sidecar。
/// 只有服务没装/没起来时，才回落到 ACPI 热区；`full = true` 才会去试提权那条老路。
///
/// 提权被拒或 sidecar 没跑通时，不吞掉已经拿到的 ACPI 那条，也不把它说成 0：
/// 返回降级快照，`reason` 说明是哪一步没成，界面据此给一个重试/提权出口。
#[tauri::command]
pub async fn query_thermal(app: AppHandle, full: bool) -> Result<sensors::Snapshot, String> {
    let via_service = tauri::async_runtime::spawn_blocking(sensors::service_snapshot).await;
    if let Ok(Ok(snap)) = via_service {
        if snap.ok && !snap.readings.is_empty() {
            return Ok(snap);
        }
    }

    if !full {
        return Ok(sensors::fallback_acpi());
    }

    let exe = resolve_sidecar_exe(&app);
    let out = std::env::temp_dir().join("dockio-sensors.json");
    let result = tauri::async_runtime::spawn_blocking(move || sensors::run_sidecar(&exe, &out))
        .await
        .map_err(|e| e.to_string())?;

    Ok(match result {
        Ok(snap) => snap,
        Err(err) => sensors::degraded(&sensors::sidecar_failure_reason(&err)),
    })
}

/// 风扇控制通道清单（批 X）。
///
/// 通道数、通道名、是否可写全部由 sidecar 运行时枚举：换一台机器，清单跟着变。
/// `probe = true` 时做一次写探（写入当前值再交回自动），只为判「能不能写」，不改转速。
///
/// 提权被拒 / sidecar 没跑通时返回 `ok=false` 的空清单并带稳定原因码，
/// 界面按码发言（`elevation_declined` / `sidecar_missing` / `sidecar_timeout` …），不编通道。
#[tauri::command]
pub async fn query_fan_channels(
    app: AppHandle,
    probe: bool,
) -> Result<sensors::ChannelSnapshot, String> {
    let exe = resolve_sidecar_exe(&app);
    let out = std::env::temp_dir().join("dockio-fan-channels.json");
    let result = tauri::async_runtime::spawn_blocking(move || {
        sensors::run_sidecar_channels(&exe, &out, probe)
    })
    .await
    .map_err(|e| e.to_string())?;

    Ok(match result {
        Ok(snap) => snap,
        Err(err) => sensors::ChannelSnapshot {
            ok: false,
            collected_at: String::new(),
            elevated: false,
            probed: probe,
            reason: sensors::sidecar_failure_reason(&err),
            channels: Vec::new(),
        },
    })
}

// ---------- 风扇服务（批 X · 常驻 Windows 服务）----------

/// 服务在不在、跑没跑。免提权、只读，不弹 UAC。
#[tauri::command]
pub fn fan_service_status(app: AppHandle) -> Result<sensors::ServiceStatus, String> {
    let exe = resolve_sidecar_exe(&app);
    sensors::service_status(&exe).map_err(|e| sensors::sidecar_failure_reason(&e))
}

/// 装服务（会弹一次 UAC）。装完所有读写都走管道，不再提权。
#[tauri::command]
pub async fn fan_service_install(app: AppHandle) -> Result<sensors::ServiceActionResult, String> {
    let exe = resolve_sidecar_exe(&app);
    let out = std::env::temp_dir().join("dockio-service-install.json");
    let result = tauri::async_runtime::spawn_blocking(move || sensors::install_service(&exe, &out))
        .await
        .map_err(|e| e.to_string())?;

    Ok(match result {
        Ok(res) => res,
        Err(err) => sensors::ServiceActionResult {
            ok: false,
            reason: sensors::sidecar_failure_reason(&err),
            step: String::new(),
            exit: 0,
            hint: "service_install_failed".to_string(),
            installed: String::new(),
            pipe: String::new(),
        },
    })
}

/// 卸服务（会弹一次 UAC）。
#[tauri::command]
pub async fn fan_service_uninstall(app: AppHandle) -> Result<sensors::ServiceActionResult, String> {
    let exe = resolve_sidecar_exe(&app);
    let out = std::env::temp_dir().join("dockio-service-uninstall.json");
    let result = tauri::async_runtime::spawn_blocking(move || sensors::uninstall_service(&exe, &out))
        .await
        .map_err(|e| e.to_string())?;

    Ok(match result {
        Ok(res) => res,
        Err(err) => sensors::ServiceActionResult {
            ok: false,
            reason: sensors::sidecar_failure_reason(&err),
            step: String::new(),
            exit: 0,
            hint: "service_uninstall_failed".to_string(),
            installed: String::new(),
            pipe: String::new(),
        },
    })
}

/// 通道清单：服务在跑就走管道（不弹 UAC）；服务不在跑就如实说「服务没起来」，
/// 不偷偷换成一次性提权——那会在用户没预期的时候弹一个 UAC。
#[tauri::command]
pub async fn fan_channels(probe: bool) -> Result<sensors::ChannelSnapshot, String> {
    let result = tauri::async_runtime::spawn_blocking(move || sensors::service_channels(probe))
        .await
        .map_err(|e| e.to_string())?;

    Ok(match result {
        Ok(snap) => snap,
        Err(err) => sensors::ChannelSnapshot {
            ok: false,
            collected_at: String::new(),
            elevated: false,
            probed: probe,
            reason: format!("service_not_running:{}", sensors::sidecar_failure_reason(&err)),
            channels: Vec::new(),
        },
    })
}

/// 写一路风扇：回执里带写后读回值、配对转速与 `applied`。
#[tauri::command]
pub async fn fan_set(id: String, percent: f64) -> Result<serde_json::Value, String> {
    tauri::async_runtime::spawn_blocking(move || sensors::service_set(&id, percent))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| sensors::sidecar_failure_reason(&e))
}

/// 预演一路风扇：只算不写。界面在动手前先拿到「会变成什么样」。
#[tauri::command]
pub async fn fan_preview(id: String, percent: f64) -> Result<serde_json::Value, String> {
    tauri::async_runtime::spawn_blocking(move || sensors::service_preview(&id, percent))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| sensors::sidecar_failure_reason(&e))
}

/// 界面还在看：看门狗据此区分「有人管」和「界面没了」。
#[tauri::command]
pub async fn fan_touch() -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(sensors::service_touch)
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| sensors::sidecar_failure_reason(&e))
}

/// 把一路（或全部）交回自动。
#[tauri::command]
pub async fn fan_release(id: String) -> Result<serde_json::Value, String> {
    tauri::async_runtime::spawn_blocking(move || sensors::service_release(&id))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| sensors::sidecar_failure_reason(&e))
}

/// 读全部方案、别名、可选温度源与读档结论。
#[tauri::command]
pub async fn fan_profiles() -> Result<sensors::ProfileState, String> {
    tauri::async_runtime::spawn_blocking(sensors::profile_state)
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| sensors::sidecar_failure_reason(&e))
}

/// 新增或覆盖一个方案。校验在服务侧做，失败原因原样回给界面。
/// 改完顺手重建托盘那栏：菜单条目就是从方案表逐条生成的，入口可以忘记叫刷新，
/// 但不该让菜单和方案对不上。
#[tauri::command]
pub async fn fan_profile_save(
    app: tauri::AppHandle,
    profile: sensors::FanProfile,
) -> Result<serde_json::Value, String> {
    let out = tauri::async_runtime::spawn_blocking(move || sensors::profile_save(&profile))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| sensors::sidecar_failure_reason(&e));
    if out.is_ok() {
        crate::platform::tray::refresh_curves(&app);
    }
    out
}

/// 删一个方案；它占的通道会立刻交回 BIOS。
#[tauri::command]
pub async fn fan_profile_delete(
    app: tauri::AppHandle,
    id: String,
) -> Result<serde_json::Value, String> {
    let out = tauri::async_runtime::spawn_blocking(move || sensors::profile_delete(&id))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| sensors::sidecar_failure_reason(&e));
    if out.is_ok() {
        crate::platform::tray::refresh_curves(&app);
    }
    out
}

/// 启停一个方案。启用即抢占，回执的 `displaced` 说明停用了谁、让出哪几路。
/// 托盘那栏跟着重建，所以「面板里勾掉的」和「托盘里打勾的」不会各说各话。
#[tauri::command]
pub async fn fan_profile_toggle(
    app: tauri::AppHandle,
    id: String,
    enabled: bool,
) -> Result<serde_json::Value, String> {
    let out = tauri::async_runtime::spawn_blocking(move || sensors::profile_toggle(&id, enabled))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| sensors::sidecar_failure_reason(&e));
    if out.is_ok() {
        crate::platform::tray::refresh_curves(&app);
    }
    out
}

/// 全部停用并交回 BIOS。
#[tauri::command]
pub async fn fan_profile_clear(app: tauri::AppHandle) -> Result<serde_json::Value, String> {
    let out = tauri::async_runtime::spawn_blocking(sensors::profile_clear)
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| sensors::sidecar_failure_reason(&e));
    if out.is_ok() {
        crate::platform::tray::refresh_curves(&app);
    }
    out
}

/// 给一路通道起别名（空串 = 清除）。名字存服务侧，界面与托盘共用，
/// 所以改完要让托盘那栏跟着换字。
#[tauri::command]
pub async fn fan_set_alias(
    app: tauri::AppHandle,
    id: String,
    alias: String,
) -> Result<serde_json::Value, String> {
    let out = tauri::async_runtime::spawn_blocking(move || sensors::set_channel_alias(&id, &alias))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| sensors::sidecar_failure_reason(&e));
    if out.is_ok() {
        crate::platform::tray::refresh_curves(&app);
    }
    out
}

/// 托盘那栏再重建一次。上面几个入口已经自己重建了，这个命令留给界面
/// 在只改了别处状态时补一次（幂等）。
#[tauri::command]
pub async fn fan_profile_refresh_tray(app: tauri::AppHandle) {
    crate::platform::tray::refresh_curves(&app);
}

/// sidecar 落在哪：优先安装目录的 resources，其次可执行文件旁的 `sidecars/`，
/// 最后认 `DOCKIO_SENSORS_EXE` 环境变量（开发期与取证时指过去，免去装一遍）。
fn resolve_sidecar_exe(app: &AppHandle) -> std::path::PathBuf {
    use tauri::Manager;

    if let Ok(custom) = std::env::var("DOCKIO_SENSORS_EXE") {
        if !custom.is_empty() {
            return std::path::PathBuf::from(custom);
        }
    }
    if let Ok(dir) = app.path().resource_dir() {
        let candidate = sensors::default_sidecar_path(&dir);
        if candidate.is_file() {
            return candidate;
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let candidate = sensors::default_sidecar_path(dir);
            if candidate.is_file() {
                return candidate;
            }
            return candidate; // 都找不到就报这个位置，便于用户按路径自查
        }
    }
    std::path::PathBuf::from("sidecars").join("Dockio.Sensors.exe")
}

#[derive(Debug, Serialize)]
pub struct AutostartState {
    pub enabled: bool,
}

/// Report whether the OS actually has Dockio registered to run at logon. The
/// settings flag alone is not authoritative: the user can remove the entry.
#[tauri::command]
pub fn get_autostart(app: AppHandle) -> Result<AutostartState, String> {
    use tauri_plugin_autostart::ManagerExt;
    app.autolaunch()
        .is_enabled()
        .map(|enabled| AutostartState { enabled })
        .map_err(|e| e.to_string())
}

/// Register or remove the logon entry. The entry launches the app with
/// `--autostart`, which keeps it in the tray instead of opening a window.
#[tauri::command]
pub fn set_autostart(app: AppHandle, enabled: bool) -> Result<(), String> {
    use tauri_plugin_autostart::ManagerExt;
    let autolaunch = app.autolaunch();
    let result = if enabled {
        autolaunch.enable()
    } else {
        autolaunch.disable()
    };
    result.map_err(|e| e.to_string())
}

/// 单实例闸门的状态：这一份是不是唯一的那个、本次运行合并过几次重复启动。
///
/// 只读。合并本身不弹窗——窗口被叫到前台就是反馈；但界面要有一个能核对的地方，
/// 否则「只允许一个实例」永远只是一句承诺。
#[tauri::command]
pub fn get_instance_state() -> crate::modules::single_instance::InstanceState {
    crate::modules::single_instance::instance_state()
}

/// Start a new copy of this executable through the UAC prompt, carrying
/// command-line arguments into the elevated copy.
///
/// 提权后的进程是另一条启动路径，唯一能带过去的就是命令行：要让它知道
/// 「起来之后替谁补清」，只能把计划 id 拼进参数里。
fn launch_elevated_with(args: &[String]) -> Result<bool, String> {
    use windows::core::HSTRING;
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let verb = HSTRING::from("runas");
    let file = HSTRING::from(exe.as_os_str());
    let directory = exe
        .parent()
        .map(|p| HSTRING::from(p.as_os_str()))
        .unwrap_or_default();
    let params = HSTRING::from(
        args.iter()
            .map(|a| {
                if a.contains(' ') {
                    format!("\"{a}\"")
                } else {
                    a.clone()
                }
            })
            .collect::<Vec<_>>()
            .join(" "),
    );

    let result = unsafe {
        ShellExecuteW(
            None,
            windows::core::PCWSTR::from_raw(verb.as_ptr()),
            windows::core::PCWSTR::from_raw(file.as_ptr()),
            windows::core::PCWSTR::from_raw(params.as_ptr()),
            windows::core::PCWSTR::from_raw(directory.as_ptr()),
            SW_SHOWNORMAL,
        )
    };
    // ShellExecuteW documents a return value > 32 as success; anything else is
    // an error code (5 = ACCESS_DENIED, i.e. the user dismissed the UAC prompt).
    Ok(result.0 as isize > 32)
}

/// Relaunch Dockio elevated so elevation-dependent actions take effect.
/// The current instance exits only after the elevated copy started; a dismissed
/// UAC prompt returns `elevated: false` and leaves the app running as-is.
#[tauri::command]
pub async fn relaunch_elevated(app: AppHandle) -> Result<ElevationResult, String> {
    // 必须带 `--elevated-restart`：提权副本和用户双击长得一样，单实例闸门会
    // 把它当成「第二个用户」直接挡掉，提权后一个窗口都不开。
    let elevated = run_blocking(|| launch_elevated_with(&["--elevated-restart".to_string()])).await?;
    if elevated {
        // 提权副本已经起来了，这一份随即退出：先把结局落盘，否则下次开机看到的是
        // 「上次没正常退出」，用户会以为程序崩了。
        crate::modules::single_instance::note_exit(
            crate::modules::single_instance::ExitKind::Elevated,
        );
        app.exit(0);
    }
    Ok(ElevationResult { elevated })
}

/// 这一轮没清到的那几项，各自差什么、谁占着。
///
/// 只读，不动手：查占用者要走 Restart Manager，给每项一个进程名；没有落点的项
/// （回收站、缩略图缓存）返回空列表并置 `has_path=false`，界面据此说「这一项查不到」，
/// 而不是说「没人占着」。
#[tauri::command]
pub async fn cleanup_plan_blocked_items(
    app: AppHandle,
    id: String,
) -> Result<Vec<crate::modules::cleanup_plan::BlockedItem>, String> {
    let handle = app.clone();
    run_blocking(move || Ok(crate::modules::cleanup_plan::blocked_items_of(&handle, &id))).await
}

/// 所有计划「现在还没清掉」的项：一句汇总 + 逐项明细。
///
/// 只读。单条计划的清单只能回答「这条计划卡在哪」，计划一多就得一条
/// 一条点开；要不要现在动手，靠的就是这一句。这里不去问占用者（那是
/// 单条计划的展开里的事），一条计划也不该因为要出汇总而去扫一遍进程。
#[tauri::command]
pub fn cleanup_plan_blocked_summary(
    app: AppHandle,
) -> crate::modules::cleanup_plan::BlockedSummary {
    crate::modules::cleanup_plan::blocked_summary(&app)
}

/// 批量处置之前先说清楚要结束谁：结束进程可能弄丢别人没保存的东西。
///
/// 只读。返回这几次处置会动到哪些进程、哪几个结束不掉、几项进不了批量。
#[tauri::command]
pub async fn cleanup_plan_blocked_batch_plan(
    app: AppHandle,
    cause: String,
) -> Result<crate::modules::cleanup_plan::BlockedBatchPlan, String> {
    let handle = app.clone();
    run_blocking(move || crate::modules::cleanup_plan::blocked_batch_plan(&handle, &cause)).await
}

/// 同一病根的一批项，一次处置完。
///
/// 汇总条说了「还卡着 7 项被占用」，接着就该能一次做完，而不是让用户回去一条一条
/// 按七次「结束占用并重试」。只开放真有批量出口的那一档：提权一档一次只能带一项
/// （UAC 一个进程一次），硬凑成批量就是七次弹窗。逐项结果照旧各自入账。
#[tauri::command]
pub async fn cleanup_plan_blocked_batch(
    app: AppHandle,
    cause: String,
) -> Result<crate::modules::cleanup_plan::BlockedBatch, String> {
    // 没权限这一档要提权才动得了：一次 UAC 把这一档全部带进去，不再一项一个弹窗。
    if cause == "denied" && !is_elevated() {
        let plan_handle = app.clone();
        let planned = cleanup_blocked_keys(&plan_handle, &cause)?;
        if planned.is_empty() {
            return Ok(crate::modules::cleanup_plan::BlockedBatch {
                cause,
                elevating: false,
                ..Default::default()
            });
        }
        let args: Vec<String> = planned
            .iter()
            .map(|key| format!("--retry-key={key}"))
            .collect();
        let elevated = run_blocking(move || launch_elevated_with(&args)).await?;
        if elevated {
            app.exit(0);
        }
        return Ok(crate::modules::cleanup_plan::BlockedBatch {
            cause,
            elevating: elevated,
            tried: planned.len(),
            more: 0,
            ..Default::default()
        });
    }
    let handle = app.clone();
    run_blocking(move || crate::modules::cleanup_plan::blocked_batch(&handle, &cause)).await
}

/// 回执上「再试这 N 项」：只重做回执里没成的那几条。
///
/// 没权限时仍走一次提权把这几项带进去（这一次只带用户点的，不是整档）；已经是管理员
/// 就直接做，结果当场返回——这一份进程还活着，不需要靠回执回话。
#[tauri::command]
pub async fn cleanup_plan_elevate_retry(
    app: AppHandle,
    keys: Vec<String>,
) -> Result<crate::modules::cleanup_plan::BlockedBatch, String> {
    let wanted: Vec<String> = keys
        .into_iter()
        .map(|k| k.trim().to_string())
        .filter(|k| !k.is_empty())
        .collect();
    if wanted.is_empty() {
        return Ok(crate::modules::cleanup_plan::BlockedBatch {
            cause: "elevate".into(),
            ..Default::default()
        });
    }
    // 先过闸：试满次数的项不再重试。一项都不剩时连 UAC 都不弹——弹了也是白按，
    // 用户还得多输一次密码，最后看到的还是同一句「没成」。
    let (go, manual, more) = crate::modules::cleanup_plan::retry_gate(&app, &wanted);
    if go.is_empty() {
        return Ok(crate::modules::cleanup_plan::BlockedBatch {
            cause: "elevate".into(),
            manual,
            more,
            ..Default::default()
        });
    }
    if !is_elevated() {
        let args: Vec<String> = go
            .iter()
            .map(|key| format!("--retry-key={key}"))
            .collect();
        let tried = go.len();
        let elevated = run_blocking(move || launch_elevated_with(&args)).await?;
        if elevated {
            app.exit(0);
        }
        return Ok(crate::modules::cleanup_plan::BlockedBatch {
            cause: "elevate".into(),
            elevating: elevated,
            tried,
            manual,
            more,
            ..Default::default()
        });
    }
    let handle = app.clone();
    let mut out = run_blocking(move || {
        Ok::<_, String>(crate::modules::cleanup_plan::retry_batch(&handle, &go))
    })
    .await?;
    out.manual.extend(manual);
    out.more = out.more.max(more);
    Ok(out)
}

/// 上一次由管理员那份处理完的结果：只给普通权限的窗口看。
///
/// 提权那一份自己就是干活的那份，不用向自己汇报；读到就删，同一件事不反复报。
#[tauri::command]
pub fn cleanup_plan_elevate_receipt(
    app: AppHandle,
) -> Option<crate::modules::cleanup_plan::ElevateReceipt> {
    if is_elevated() {
        return None;
    }
    crate::modules::cleanup_plan::take_elevate_receipt(&app)
}

/// 这一档这一次要动哪几项：与 `blocked_batch` 用同一份取法，界面看到的和拿到的同一批。
fn cleanup_blocked_keys(app: &AppHandle, cause: &str) -> Result<Vec<String>, String> {
    let plan = crate::modules::cleanup_plan::blocked_batch_plan(app, cause)?;
    Ok(plan.keys)
}

/// 以管理员身份补清一条计划里「缺管理员」的那部分。
///
/// 不装服务、不留常驻任务：用户点一次，UAC 一次，提权后的进程带着计划 id 起来，
/// 只清安全档里刚才被跳过的那几项，清完界面照常可用。谨慎项一律不碰——它们必须
/// 有人看着确认，不能因为「这次有管理员」就顺手删掉。
#[tauri::command]
pub async fn cleanup_plan_topup_admin(app: AppHandle, id: String) -> Result<ElevationResult, String> {
    if is_elevated() {
        // 已经是管理员：不用再开一个进程，就地补清。
        let handle = app.clone();
        let planned = id.clone();
        run_blocking(move || crate::modules::cleanup_plan::topup_admin(&handle, &planned)).await?;
        return Ok(ElevationResult { elevated: true });
    }
    let elevated =
        run_blocking(move || launch_elevated_with(&[format!("--topup-plan={id}")])).await?;
    if elevated {
        app.exit(0);
    }
    Ok(ElevationResult { elevated })
}

/// Return retained metric samples for the Monitor trend charts.
#[tauri::command]
pub fn get_metric_history() -> Result<Vec<MetricSample>, String> {
    Ok(metrics::snapshot())
}

/// Enumerate CLSID icons registered under This PC, annotated with blocklist state.
#[tauri::command]
pub async fn query_namespace_icons(blocklist: Vec<String>) -> Result<Vec<NamespaceIcon>, String> {
    run_blocking(move || namespace_icons::query(&blocklist)).await
}

/// Run the guard pass: remove HKCU entries on the persisted blocklist.
#[tauri::command]
pub async fn apply_namespace_blocklist(app: AppHandle) -> Result<GuardResult, String> {
    run_blocking(move || {
        let settings = settings::load_settings(&app);
        namespace_icons::apply_blocklist(&settings.blocked_namespace)
    })
    .await
}

/// Remove a per-user (HKCU) This PC namespace entry immediately, without
/// changing the blocklist.
#[tauri::command]
pub async fn delete_namespace_icon(clsid: String, scope: String) -> Result<(), String> {
    run_blocking(move || namespace_icons::delete(&clsid, &scope)).await
}

/// List curated everyday policy tweaks and whether each optimization is on.
#[tauri::command]
pub async fn query_policy_tweaks() -> Result<Vec<PolicyTweak>, String> {
    run_blocking(|| policy_tweaks::query()).await
}

/// Apply or clear one policy tweak. Turning off restores the system default.
#[tauri::command]
pub async fn apply_policy_tweak(id: String, enabled: bool) -> Result<(), String> {
    run_blocking(move || policy_tweaks::apply(&id, enabled)).await
}

/// List all autostart entries (Run keys and Startup folders).
#[tauri::command]
pub async fn query_startup_items() -> Result<Vec<StartupItem>, String> {
    run_blocking(|| startup::query()).await
}

/// 启动项逐条对账：每个自启动命令行，在最近一次开机里花了多久。
///
/// 命令行解析与镜像名归一都在 Rust 侧做，前端按返回顺序取用——`cmd /c`、
/// `rundll32`、带引号路径这些形态在前端各写一遍必然走样。返回长度与入参
/// 一一对应，对不上的位置是 `null`（这次开机没记到它，不是 0 秒）。
/// 读不到日志时返回 `elevation_required`，调用方据此给提权出口。
#[tauri::command]
pub async fn startup_boot_costs(
    commands: Vec<String>,
) -> Result<boot_perf::StartupCosts, String> {
    run_blocking(move || {
        let costs = boot_perf::app_costs()?;
        Ok(boot_perf::startup_costs_for(
            &commands,
            &costs.apps,
            &costs.at,
        ))
    })
    .await
}

/// 一键体检：把已经量过的读数聚成一张「哪里不对劲」的清单。
/// 只读、不阻断——单项失败只让那一项退化成「没量过」，不会让整张清单出不来。
#[tauri::command]
pub async fn run_health_checkup(app: AppHandle) -> Result<HealthReport, String> {
    run_blocking(move || Ok(health::checkup(&app))).await
}

/// Remove one autostart entry by its id. Machine-wide entries need elevation.
/// Reports whether a fresh enumeration no longer lists it; refusals carry a code
/// (`denied` / `not_found` / `invalid_id` / `still_present` / `failed`) so the UI
/// can say why in the reader's language instead of shipping Chinese from Rust.
#[tauri::command]
pub async fn remove_startup_item(
    app: AppHandle,
    id: String,
) -> Result<startup::StartupOutcome, startup::StartupFailure> {
    run_blocking(move || {
        // 处置账要记的是「写之前」的现场：写成功后这一行就查不到了。
        let item = startup::query()
            .unwrap_or_default()
            .into_iter()
            .find(|i| i.id == id);
        let costs = boot_perf::app_costs().ok();
        let out = startup::remove(&id)?;
        if out.applied {
            let _ = startup_deed::record(
                &app,
                &out,
                startup_deed::ACT_REMOVE,
                item.as_ref(),
                costs.as_ref(),
            );
        }
        Ok(out)
    })
    .await
}

/// Enable or disable an autostart entry via StartupApproved, retaining it, then
/// report the state StartupApproved reads back.
#[tauri::command]
pub async fn set_startup_enabled(
    app: AppHandle,
    id: String,
    enabled: bool,
) -> Result<startup::StartupOutcome, startup::StartupFailure> {
    run_blocking(move || {
        let item = startup::query()
            .unwrap_or_default()
            .into_iter()
            .find(|i| i.id == id);
        let costs = boot_perf::app_costs().ok();
        let out = startup::set_enabled(&id, enabled)?;
        if out.applied {
            let action = if enabled {
                startup_deed::ACT_ENABLE
            } else {
                startup_deed::ACT_DISABLE
            };
            let _ = startup_deed::record(&app, &out, action, item.as_ref(), costs.as_ref());
        }
        Ok(out)
    })
    .await
}

/// 处置回执：按类把处置账与「当前世界」对账。
///
/// `kind` 决定读哪份现场：启动项要开机耗时表 + 启动项清单；计划任务要任务清单的
/// 启用位；服务要服务清单的启动类型。三类各读各的，一次调用只付自己那份枚举代价
/// ——服务一台上三百条，别人点的回执不该等它。
///
/// 现场全是现读的：清单变了（有人又开回来，或系统把档位改回去）、开机事件换了，
/// 结论就跟着变，所以不留缓存，也不把结论写进账里。
#[tauri::command]
pub async fn disposal_deeds(
    app: AppHandle,
    kind: String,
) -> Result<startup_deed::DeedLedger, String> {
    run_blocking(move || {
        let mut facts = startup_deed::Facts::default();
        match kind.as_str() {
            startup_deed::KIND_TASK => {
                facts.tasks = scheduled_tasks::query()
                    .unwrap_or_default()
                    .into_iter()
                    .map(|t| (t.path.to_lowercase(), t.enabled))
                    .collect();
            }
            startup_deed::KIND_SERVICE => {
                facts.services = service::query()
                    .unwrap_or_default()
                    .into_iter()
                    .map(|s| (s.name.to_lowercase(), s.start_type))
                    .collect();
            }
            _ => {
                // 提权受限时读不到开机事件：这时给空表，回执只能停在「等着看」，
                // 不许把「没读到」说成「省下了」。
                let costs = boot_perf::app_costs().unwrap_or(boot_perf::AppCosts {
                    at: String::new(),
                    apps: Vec::new(),
                });
                facts.boot_at = costs.at;
                facts.apps = costs.apps;
                facts.startup = startup::query()
                    .unwrap_or_default()
                    .into_iter()
                    .map(|i| (i.id, i.disabled))
                    .collect();
            }
        }
        Ok(startup_deed::ledger(&app, &kind, &facts))
    })
    .await
}

/// List all running processes, sorted by working-set size descending.
#[tauri::command]
pub async fn query_processes() -> Result<Vec<ProcessInfo>, String> {
    run_blocking(|| processes::query()).await
}

/// List registered Win32 services with state and config. Read-only.
#[tauri::command]
pub async fn query_services() -> Result<Vec<ServiceInfo>, String> {
    run_blocking(|| service::query()).await
}

/// F-04: Query live CPU / memory / system-disk metrics.
#[tauri::command]
pub async fn query_system_metrics() -> Result<SystemMetrics, String> {
    run_blocking(|| Ok(system::query())).await
}

/// Query static system information (OS, CPU, memory, system disk).
#[tauri::command]
pub async fn query_system_info() -> Result<SystemInfo, String> {
    run_blocking(|| Ok(system_info::query())).await
}

/// List installed programs registered under the Uninstall keys (read-only).
#[tauri::command]
pub async fn query_installed_programs() -> Result<Vec<InstalledProgram>, String> {
    run_blocking(|| Ok(installed_programs::query())).await
}

/// List registered Explorer context menu verbs (read-only).
#[tauri::command]
pub async fn query_context_menu() -> Result<Vec<ContextMenuEntry>, String> {
    run_blocking(|| Ok(context_menu::query())).await
}

/// Probe a TCP host:port for reachability and handshake latency.
#[tauri::command]
pub async fn probe_network_port(host: String, port: u16) -> Result<PortProbe, String> {
    run_blocking(move || Ok(network_check::probe(&host, port, 3000))).await
}

/// Run the whole connectivity diagnosis (gateway/DNS/TCP + egress IP). Read-only,
/// and deliberately serial so each segment's latency means something.
///
/// 每轮结果额外写进 `netdiag.json`（只留最近 20 轮），用于和上一轮对比。
/// 历史写失败不影响本次结果：`previous` 返回 `None`，界面就是不显示对比。
#[tauri::command]
pub async fn run_network_diagnostics(
    app: AppHandle,
    timeout_ms: Option<u64>,
) -> Result<DiagnosticsRun, String> {
    let timeout = std::time::Duration::from_millis(timeout_ms.unwrap_or(2500).clamp(500, 10_000));
    let report: DiagnosticsReport =
        run_blocking(move || Ok::<_, String>(netdiag::run(timeout))).await?;
    let previous = remember_diagnosis(&app, &report).unwrap_or(None);
    Ok(DiagnosticsRun { report, previous })
}

/// 把一份已经渲染好的报告存到用户挑的位置。取消不算错误：返回 `None`，
/// 界面不该为「点了取消」弹一句红字。
///
/// 正文由前端渲染——报告里全是给人读的句子，语言跟着界面走；后端只负责
/// 挑路径、补后缀、落盘。这样报告与页面读的是同一份数据、同一套判读逻辑。
#[tauri::command]
pub async fn export_netdiag_report(
    app: AppHandle,
    file_name: String,
    title: String,
    contents: String,
) -> Result<Option<String>, String> {
    use tauri_plugin_dialog::DialogExt;

    // 原生对话框是阻塞调用，必须离开主线程，否则等它的这段时间窗口会僵住。
    let picked = tauri::async_runtime::spawn_blocking(move || {
        app.dialog()
            .file()
            .set_title(title)
            .set_file_name(file_name)
            .add_filter("Markdown", &["md"])
            .blocking_save_file()
    })
    .await
    .map_err(|err| format!("save dialog failed: {err}"))?;

    let Some(picked) = picked else {
        return Ok(None);
    };
    let mut path = picked.into_path().map_err(|err| err.to_string())?;
    // 用户把后缀删掉时不替他猜格式，直接补回来：没有扩展名的报告文件
    // 在资源管理器里双击是「未知应用」，等于存了个打不开的东西。
    if path.extension().is_none() {
        path.set_extension("md");
    }
    std::fs::write(&path, contents.as_bytes()).map_err(|err| format!("{}: {err}", path.display()))?;
    Ok(Some(path.display().to_string()))
}

/// 执行一个网络修复动作。命令行本身写死在 `netdiag::repair::ACTIONS`，前端只能传
/// 动作 id，传不了任何可执行字符串；需要管理员而当前未提权时返回 `needs_admin`，
/// 由界面提示「以管理员身份重启」，而不是在这里弹一个来路不明的 UAC。
#[tauri::command]
pub async fn run_netdiag_repair(action_id: String) -> Result<RepairOutcome, String> {
    run_blocking(move || {
        let elevated = netdiag::repair::is_elevated();
        netdiag::repair::run(&action_id, elevated)
    })
    .await
}

/// 把这一轮追加进历史，返回上一轮。历史文件坏掉时按「无历史」处理，
/// 不让一条坏记录把诊断本身也拖崩。
fn remember_diagnosis(
    app: &AppHandle,
    report: &netdiag::DiagnosticsReport,
) -> Result<Option<netdiag::DiagnosticsReport>, String> {
    let store = app.store(NETDIAG_STORE).map_err(|e| e.to_string())?;
    let mut runs: Vec<netdiag::DiagnosticsReport> = store
        .get(NETDIAG_KEY)
        .and_then(|value| serde_json::from_value(value.clone()).ok())
        .unwrap_or_default();
    let previous = netdiag::history_after(&mut runs, report.clone());
    let value = serde_json::to_value(&runs).map_err(|e| e.to_string())?;
    store.set(NETDIAG_KEY, value);
    store.save().map_err(|e| e.to_string())?;
    Ok(previous)
}

/// List local TCP/UDP endpoints with their owning process. Read-only.
#[tauri::command]
pub async fn query_port_usage() -> Result<Vec<PortEntry>, String> {
    run_blocking(|| port_usage::query()).await
}

/// End the process that owns a port. The name is passed back so the backend can
/// refuse when the PID has been reused since the table was read.
#[tauri::command]
pub async fn terminate_port_owner(
    pid: u32,
    process: String,
) -> Result<port_usage::TerminateOutcome, String> {
    run_blocking(move || port_usage::terminate_owner(pid, &process)).await
}

/// End a process picked from the process list. The name travels with the PID so
/// the backend can refuse a PID that has been reused since the row was drawn.
#[tauri::command]
pub async fn terminate_process(
    pid: u32,
    process: String,
) -> Result<processes::ProcessTerminateOutcome, String> {
    run_blocking(move || processes::terminate_process(pid, &process)).await
}

/// Switch the active power plan and report which plan Windows says is active
/// afterwards, so a policy-locked machine cannot look like a success.
#[tauri::command]
pub async fn activate_power_scheme(guid: String) -> Result<power_schemes::ActivateOutcome, String> {
    run_blocking(move || power_schemes::activate(&guid)).await
}

/// Start or stop one service, then report the state the SCM reads back. Refusals
/// carry a code (`critical` / `disabled` / `denied` / `same_state` / …) so the UI
/// can say why in the reader's language instead of shipping Chinese from Rust.
#[tauri::command]
pub async fn set_service_state(
    name: String,
    running: bool,
) -> Result<service::ServiceStateOutcome, service::ServiceFailure> {
    run_blocking(move || service::set_state(&name, running)).await
}

/// 改一条服务的启动类型（自动 / 手动 / 禁用），然后读回来定论。
///
/// 这一路是「下次开机还起不起」，与 `set_service_state` 的「现在这一次」分开：
/// 临时停机不记账（它是运维动作，重启就回去了），改启动类型才记账。
#[tauri::command]
pub async fn set_service_start_type(
    app: AppHandle,
    name: String,
    kind: String,
) -> Result<service::ServiceStartTypeOutcome, service::ServiceFailure> {
    run_blocking(move || {
        let out = service::set_start_type(&name, &kind)?;
        if out.applied {
            let action = if kind == service::ST_AUTO {
                startup_deed::ACT_ENABLE
            } else {
                startup_deed::ACT_DISABLE_START
            };
            let _ = startup_deed::append(
                &app,
                startup_deed::Entry {
                    kind: startup_deed::KIND_SERVICE,
                    id: &out.name.to_lowercase(),
                    name: &out.display_name,
                    image: None,
                    action,
                    want: &kind,
                    // 恢复自启要回到原档位：禁用前是自动还是手动，只有这里记得住。
                    from: &out.before,
                    boot_at: String::new(),
                    total_ms: None,
                    extra_ms: None,
                },
            );
        }
        Ok(out)
    })
    .await
}

/// Read every firewall rule, folded into the scopes the page manages. Read-only.
#[tauri::command]
pub async fn query_firewall() -> Result<firewall::FirewallSnapshot, String> {
    run_blocking(|| firewall::query()).await
}

/// Turn every rule in one scope on or off, then report the aggregate read back.
/// Refusals carry a code (`denied` / `not_found` / `same_state` / `failed`) so the
/// UI can word them in the reader's language.
#[tauri::command]
pub async fn set_firewall_scope_enabled(
    scope: String,
    enabled: bool,
) -> Result<firewall::ScopeOutcome, firewall::FirewallFailure> {
    run_blocking(move || firewall::set_scope_enabled(&scope, enabled)).await
}

/// Enable or disable a scheduled task by its full registered path, and log the
/// disposal so the page can say later whether it is still disabled.
#[tauri::command]
pub async fn set_scheduled_task_enabled(
    app: AppHandle,
    path: String,
    enabled: bool,
) -> Result<scheduled_tasks::TaskStateOutcome, scheduled_tasks::TaskWriteFailure> {
    run_blocking(move || {
        // 账上要留的是「这条任务叫什么、拉起哪个镜像」：写完再查也只是同样一份，
        // 但任务可能被同时删掉，所以先取。
        let before = scheduled_tasks::query().ok().and_then(|rows| {
            rows.into_iter()
                .find(|t| t.path.eq_ignore_ascii_case(&path))
        });
        let out = scheduled_tasks::set_enabled(&path, enabled)?;
        if out.applied {
            let name = before
                .as_ref()
                .map(|t| t.name.clone())
                .unwrap_or_else(|| path.clone());
            let _ = startup_deed::append(
                &app,
                startup_deed::Entry {
                    kind: startup_deed::KIND_TASK,
                    id: &path.to_lowercase(),
                    name: &name,
                    image: before.as_ref().and_then(|t| t.exec_image.clone()),
                    action: if enabled {
                        startup_deed::ACT_ENABLE
                    } else {
                        startup_deed::ACT_DISABLE
                    },
                    want: if enabled { "enabled" } else { "disabled" },
                    from: if out.enabled_before { "enabled" } else { "disabled" },
                    boot_at: String::new(),
                    total_ms: None,
                    extra_ms: None,
                },
            );
        }
        Ok(out)
    })
    .await
}

/// Ask the Task Scheduler to start a task immediately.
#[tauri::command]
pub async fn run_scheduled_task(
    path: String,
) -> Result<scheduled_tasks::TaskRunOutcome, scheduled_tasks::TaskWriteFailure> {
    run_blocking(move || scheduled_tasks::run_now(&path)).await
}

/// List local network adapters with addresses, gateway and DNS. Read-only.
#[tauri::command]
pub async fn query_network_adapters() -> Result<Vec<AdapterInfo>, String> {
    run_blocking(|| network_adapters::query()).await
}

/// Turn one network connection on or off, then read its admin state back.
/// The write unit is the connection (NetCfg GUID), never the device: one Wi-Fi
/// card can own several connections, and disabling the device would take the
/// ones the reader did not pick with it.
#[tauri::command]
pub async fn set_network_adapter_enabled(
    guid: String,
    enabled: bool,
) -> Result<network_adapters::AdapterOutcome, network_adapters::AdapterFailure> {
    run_blocking(move || network_adapters::set_enabled(&guid, enabled)).await
}

/// List logical volumes with capacity, file system and drive type. Read-only.
#[tauri::command]
pub async fn query_disk_volumes() -> Result<Vec<VolumeInfo>, String> {
    run_blocking(|| disk_volumes::query()).await
}

/// List persistent user and system environment variables. Read-only.
#[tauri::command]
pub async fn query_env_vars() -> Result<Vec<EnvVar>, String> {
    run_blocking(|| env_vars::query()).await
}

/// List registered system and user fonts. Read-only.
#[tauri::command]
pub async fn query_fonts() -> Result<Vec<FontEntry>, String> {
    run_blocking(|| fonts::query()).await
}

/// List scheduled tasks across the Task Scheduler folder tree. Read-only.
#[tauri::command]
pub async fn query_scheduled_tasks() -> Result<Vec<ScheduledTask>, String> {
    run_blocking(|| scheduled_tasks::query().map_err(|e| e.to_string())).await
}

/// List registered power plans and mark the active one. Read-only.
#[tauri::command]
pub async fn query_power_schemes() -> Result<Vec<PowerScheme>, String> {
    run_blocking(|| Ok(power_schemes::query())).await
}

/// List registered user profiles with resolved account names. Read-only.
#[tauri::command]
pub async fn query_user_profiles() -> Result<Vec<UserProfile>, String> {
    run_blocking(|| Ok(user_profiles::query())).await
}

/// List installed hotfixes via WMI. Read-only.
#[tauri::command]
pub async fn query_installed_updates() -> Result<Vec<InstalledUpdate>, String> {
    run_blocking(|| installed_updates::query().map_err(|e| e.to_string())).await
}

/// List display adapters via WMI. Read-only.
#[tauri::command]
pub async fn query_graphics_adapters() -> Result<Vec<GraphicsAdapter>, String> {
    run_blocking(|| graphics_adapters::query().map_err(|e| e.to_string())).await
}

/// List physical disk drives via WMI. Read-only.
#[tauri::command]
pub async fn query_disk_drives() -> Result<Vec<DiskDrive>, String> {
    run_blocking(|| disk_drives::query().map_err(|e| e.to_string())).await
}

/// List installed memory sticks via WMI. Read-only.
#[tauri::command]
pub async fn query_memory_modules() -> Result<Vec<MemoryModule>, String> {
    run_blocking(|| memory_modules::query().map_err(|e| e.to_string())).await
}

/// List network shares via WMI. Read-only.
#[tauri::command]
pub async fn query_network_shares() -> Result<Vec<NetworkShare>, String> {
    run_blocking(|| network_shares::query().map_err(|e| e.to_string())).await
}

/// List attached monitors via WMI. Read-only.
#[tauri::command]
pub async fn query_monitors() -> Result<Vec<Monitor>, String> {
    run_blocking(|| monitors::query().map_err(|e| e.to_string())).await
}

/// Stream-hash one file (SHA-256). Read-only; the file is not modified.
#[tauri::command]
pub async fn compute_file_hash(path: String, algorithm: String) -> Result<FileHashResult, String> {
    run_blocking(move || Ok(file_hash::compute(&path, &algorithm))).await
}

/// Find duplicate files above a size threshold, matched by size then SHA-256.
/// Read-only; nothing is deleted or moved.
#[tauri::command]
pub async fn find_duplicates(threshold_bytes: u64) -> Result<DuplicatesResult, String> {
    run_blocking(move || Ok(duplicates::find(threshold_bytes))).await
}

/// Read the current Unicode text on the system clipboard.
#[tauri::command]
pub async fn read_clipboard_text() -> Result<ClipboardText, String> {
    run_blocking(|| Ok(clipboard::read_text())).await
}

/// Replace the clipboard Unicode text.
#[tauri::command]
pub async fn write_clipboard_text(text: String) -> Result<(), String> {
    run_blocking(move || clipboard::write_text(&text)).await
}

/// List the direct children of a directory for the rename preview. Read-only.
#[tauri::command]
pub async fn list_directory(dir: String) -> Result<Vec<RenameEntry>, String> {
    run_blocking(move || rename::list_dir(&dir)).await
}

/// Apply the safe subset of planned renames. Only `ok` preview items are sent;
/// the backend re-validates each and never overwrites an existing target.
#[tauri::command]
pub async fn apply_rename(plans: Vec<RenamePlan>) -> Result<RenameOutcome, String> {
    run_blocking(move || rename::apply(&plans)).await
}

/// Enumerate recorded notification-area icons and their visibility state.
/// Read-only.
#[tauri::command]
pub async fn query_tray_toggles() -> Result<Vec<TrayItem>, String> {
    run_blocking(|| tray_toggles::query()).await
}

/// Toggle one tray icon's corner visibility (per-user HKCU write).
#[tauri::command]
pub async fn set_tray_toggle(id: String, promoted: bool) -> Result<(), String> {
    run_blocking(move || tray_toggles::set_promoted(&id, promoted)).await
}

/// 托盘「风扇方案」栏上一次构建出来的样子：界面上看不见那栏，只能靠这份读数
/// 说清「挂了几条、勾在哪条、上次重建成没成」。
#[tauri::command]
pub async fn tray_menu_snapshot() -> Result<serde_json::Value, String> {
    run_blocking(|| Ok(crate::platform::tray::snapshot())).await
}

/// F-05: Return the cached temp-size snapshot without walking the disk.
#[tauri::command]
pub async fn query_temp_files() -> Result<Option<TempFilesInfo>, String> {
    run_blocking(|| Ok(temp_files::cached())).await
}

/// F-05: Refresh the cached temp-size snapshot. A walk over %TEMP% touches
/// hundreds of thousands of files and takes minutes on a real machine, so the
/// scan is TTL-gated: with `force = None/false` a snapshot younger than the TTL
/// is returned as-is and no disk walk happens. Only the user's "recount" action
/// passes `force = true`.
#[tauri::command]
pub async fn scan_temp_files(
    app: tauri::AppHandle,
    force: Option<bool>,
) -> Result<Option<TempFilesInfo>, String> {
    let force = force.unwrap_or(false);
    // 「窗口在不在眼前」由原生窗口裁决，不能信前端：真机 2026-12-21 实测
    // 隐藏启动时 WebView2 的 document.visibilityState 仍是 visible、hasFocus
    // 也仍报 true，DOM 侧的可见性门控形同虚设（当时的 0.16 s 是后端 TTL 挡下
    // 来的，不是前端挡下来的）。这里再问一次真实的窗口状态。
    if !force && !main_window_on_screen(&app) {
        return run_blocking(|| Ok(temp_files::cached())).await;
    }
    run_blocking(move || Ok(temp_files::refresh_if_stale(force))).await
}

/// 主窗口是否真的显示在屏幕上。前端拿不到可靠的 DOM 信号（见上），重活要不要
/// 开跑、什么时候该补一次，都以这个读数为准。
#[tauri::command]
pub async fn window_on_screen(app: tauri::AppHandle) -> Result<bool, String> {
    Ok(main_window_on_screen(&app))
}

/// 主窗口是否真的显示在屏幕上（可见且未最小化）。取不到窗口时按「可见」处理：
/// 宁可多扫一次，也不要因为拿不到状态把正常的刷新功能关死。
fn main_window_on_screen(app: &tauri::AppHandle) -> bool {
    use tauri::Manager;
    let Some(win) = app.get_webview_window("main") else {
        return true;
    };
    match (win.is_visible(), win.is_minimized()) {
        (Ok(visible), Ok(minimized)) => visible && !minimized,
        _ => true,
    }
}

/// F-05: Safely clear eligible temp files (skipping in-use, locked and recent
/// entries), then refresh the cached snapshot.
#[tauri::command]
pub async fn cleanup_temp_files(app: AppHandle) -> Result<TempCleanupResult, String> {
    run_blocking(move || {
        // 分母取缓存快照：这一项真正的总量只有走盘那一刻才有，而界面在按按钮前
        // 已经看过同一个数（卡片上的件数）。快照过期只会让百分比偏保守，不会骗人——
        // 分子是真删掉的个数。快照一个都没有时就给 0，界面只报件数不报百分比。
        let total = temp_files::cached()
            .map(|info| info.file_count as i64)
            .unwrap_or(0);
        let emit_app = app.clone();
        let result = temp_files::cleanup_with_progress(|removed, _locked, freed, dir| {
            let _ = emit_app.emit(
                CLEANUP_PROGRESS_EVENT,
                CleanupProgressEvent {
                    target: "temp",
                    done: removed,
                    total,
                    label: dir.to_string_lossy().to_string(),
                    freed_bytes: freed,
                },
            );
        });
        let note = format!(
            "删除 {} 个，占用中 {} 个，太新跳过 {} 个",
            result.removed_count, result.locked_count, result.skipped_age
        );
        crate::modules::cleanup_log::record_one(&app, "temp_files", result.freed_bytes, true, &note);
        Ok(result)
    })
    .await
}

// ---------------------------------------------------------------- WSL

/// 枚举 WSL 发行版与各自的 vhdx 体积。只读；不调用 `wsl -l -v` 也能出清单
/// （注册表里有身份与路径），CLI 只是用来补真实运行状态的。
#[tauri::command]
pub async fn wsl_list(skip_cli: Option<bool>) -> Result<wsl::WslSnapshot, String> {
    run_blocking(move || Ok(wsl::list(skip_cli.unwrap_or(false)))).await
}

/// 备份导出：选路径这一步用原生保存对话框，导出本身在阻塞线程里跑。
#[tauri::command]
pub async fn wsl_export(app: AppHandle, name: String) -> Result<Option<wsl::WslExport>, String> {
    use tauri_plugin_dialog::DialogExt;

    let distro = name.clone();
    let picked = tauri::async_runtime::spawn_blocking(move || {
        app.dialog()
            .file()
            .set_title(format!("备份 {distro}"))
            .set_file_name(format!("{distro}.tar"))
            .add_filter("WSL 备份", &["tar"])
            .blocking_save_file()
    })
    .await
    .map_err(|err| format!("save dialog failed: {err}"))?;

    let Some(picked) = picked else {
        return Ok(None);
    };
    let mut path = picked.into_path().map_err(|err| err.to_string())?;
    if path.extension().is_none() {
        path.set_extension("tar");
    }
    let target = path.display().to_string();
    // 导出几 GB 要几分钟，必须离开主线程。
    run_blocking(move || wsl::export(&name, &target).map(Some)).await
}

/// 压缩 vhdx（需管理员；会先 `wsl --shutdown`）。
#[tauri::command]
pub async fn wsl_compact(app: AppHandle, name: String) -> Result<wsl::WslCompact, String> {
    run_blocking(move || match wsl::compact(&name) {
        Ok(result) => {
            let note = format!("压缩 {name}：{} → {}", result.before_bytes, result.after_bytes);
            crate::modules::cleanup_log::record_one(&app, "wsl_compact", result.freed_bytes, true, &note);
            Ok(result)
        }
        Err(err) => {
            crate::modules::cleanup_log::record_one(&app, "wsl_compact", 0, false, &err.to_string());
            Err(err)
        }
    })
    .await
}

/// 稀疏模式开关（WSL 2.0+）。返回刷新后的那一行。
#[tauri::command]
pub async fn wsl_set_sparse(name: String, sparse: bool) -> Result<wsl::WslDistro, String> {
    run_blocking(move || wsl::set_sparse(&name, sparse)).await
}

/// 最近一次 wsl / diskpart 失败的原始输出。
#[tauri::command]
pub async fn wsl_last_error() -> Result<String, String> {
    run_blocking(|| Ok(wsl::last_error())).await
}

/// 拉起某个程序自己的卸载程序（交互式，不等待它结束）。
#[tauri::command]
pub async fn program_uninstall(id: String) -> Result<installed_programs::ProgramUninstall, String> {
    run_blocking(move || installed_programs::uninstall(&id)).await
}

/// 扫描某个程序卸载后留下的残留：安装目录、AppData/ProgramData、开始菜单、
/// 桌面快捷方式、还活着的 Uninstall 键。
#[tauri::command]
pub async fn program_residue_scan(
    name: String,
    install_location: String,
    id: String,
) -> Result<ResidueScan, String> {
    run_blocking(move || Ok(program_residue::scan(&name, &install_location, &id))).await
}

/// 真删一条残留（目录 / 文件 / 注册表键），不进回收站。
#[tauri::command]
pub async fn program_residue_erase(
    kind: String,
    path: String,
    program: String,
) -> Result<ResidueErase, String> {
    run_blocking(move || program_residue::erase(&kind, &path, &program)).await
}
// ------------------------------------------------------------------ 清理计划

/// 全部计划，按时间排序。
#[tauri::command]
pub fn cleanup_plan_list(app: AppHandle) -> Vec<cleanup_plan::CleanupPlan> {
    cleanup_plan::list(&app)
}

/// 最近 30 次执行（含试运行）。
#[tauri::command]
pub fn cleanup_plan_history(app: AppHandle) -> Vec<cleanup_plan::CleanupRun> {
    cleanup_plan::history(&app)
}

/// 清理成效：窗口内真实回收量、按动作分布、下次触发。
#[tauri::command]
pub fn cleanup_plan_stats(app: AppHandle, days: Option<u32>) -> cleanup_plan::CleanupStats {
    cleanup_plan::stats(&app, days.unwrap_or(7))
}

/// 按台账给出的调整建议：空转动作、门槛候选。只读，不动计划。
#[tauri::command]
pub fn cleanup_plan_advice(app: AppHandle, weeks: Option<u32>) -> Vec<cleanup_plan::PlanAdvice> {
    cleanup_plan::advice(&app, weeks.unwrap_or(8))
}

/// 每条计划过去这些天到点跑成了什么：真清、被门槛挡住、试运行、失败各几轮。
#[tauri::command]
pub fn cleanup_plan_receipts(
    app: AppHandle,
    days: Option<u32>,
) -> Vec<cleanup_plan::PlanReceipt> {
    cleanup_plan::receipts(&app, days.unwrap_or(30))
}

/// 按建议写回计划。只有用户在界面上点了才会走到这里。
///
/// 写回成功就记一条守候：改完到下一轮到点之间是黑的，这期间的体检行只能报
/// 「配了没跑」；回执把这段明说成「从今天起在等」，到点再给结论。
#[tauri::command]
pub fn cleanup_plan_tune(
    app: AppHandle,
    id: String,
    drop_actions: Vec<String>,
    min_bytes: Option<i64>,
) -> Result<cleanup_plan::CleanupPlan, String> {
    let plan = cleanup_plan::tune(&app, &id, &drop_actions, min_bytes)?;
    cleanup_log::mark_watch(&app, &cleanup_log::plan_watch_key(&plan.id), "tune")?;
    Ok(plan)
}

/// 新建或更新一条计划。
///
/// 与 `tune` 同一条规矩：配置变了就该有人从「改完」认账到「到点真跑」。
#[tauri::command]
pub fn cleanup_plan_save(
    app: AppHandle,
    plan: cleanup_plan::CleanupPlan,
) -> Result<cleanup_plan::CleanupPlan, String> {
    let saved = cleanup_plan::upsert(&app, plan)?;
    cleanup_log::mark_watch(&app, &cleanup_log::plan_watch_key(&saved.id), "save")?;
    Ok(saved)
}

#[tauri::command]
/// 保存前先问一句「这次改的算不算改动」。
///
/// 口径只有一份，在 Rust 里；界面只负责照着说出来。以前这条口径只体现为
/// 「后端不比较名字/时间/星期」，界面上什么都看不到——改个名字保存完，改动账里
/// 一条没有，看着像没记上。
pub fn cleanup_plan_change_keys(
    before: cleanup_plan::CleanupPlan,
    after: cleanup_plan::CleanupPlan,
) -> cleanup_plan::PlanChangeKeys {
    cleanup_plan::change_keys_of(&before, &after)
}

#[tauri::command]
pub fn cleanup_plan_delete(app: AppHandle, id: String) -> Result<(), String> {
    cleanup_plan::remove(&app, &id)
}

#[tauri::command]
pub fn cleanup_plan_set_enabled(
    app: AppHandle,
    id: String,
    enabled: bool,
) -> Result<cleanup_plan::CleanupPlan, String> {
    let plan = cleanup_plan::set_enabled(&app, &id, enabled)?;
    let key = cleanup_log::plan_watch_key(&plan.id);
    // 与固定目标的 enable / 关掉撤守候同一口径：打开了才需要等它动手；
    // 停用后配置已经不会跑，再挂着「N 天没动」就是在报一件不存在的事。
    if enabled {
        cleanup_log::mark_watch(&app, &key, "enable")?;
    } else {
        cleanup_log::clear_watch(&app, &key)?;
    }
    Ok(plan)
}

/// 每条处置过的规则的处置回执：改完到第一次到点之间，后台到底看过它没有。
///
/// 与 `cleanup_log_rule_receipts`（上次执行）分工：那边只说「动过手没有」，
/// 这边回答「我改的那一下生效了没有、它现在被评估到哪一档」。
#[tauri::command]
pub fn rule_watches(app: AppHandle) -> Vec<cleanup_log::RuleWatch> {
    rule_watches_of(&app)
}

/// 归口行的本体。认领命令也要用它取「这一行现在的结论」——结论从这一处来，
/// 认领记的才是同一档，不能靠前端把上一条回包原样回传。
fn union_rows_of(app: &AppHandle) -> Vec<checkup_union::UnionRow> {
    let settings = settings::load_settings(app);
    let mut rows = Vec::new();
    for watch in rule_watches_of(app) {
        let cfg = settings.rules.iter().find(|r| r.id == watch.rule_id);
        rows.push(checkup_union::rule_row(
            &watch,
            cfg.map(|c| c.target.as_str()).unwrap_or(""),
            cfg.map(|c| c.target.as_str()).unwrap_or(""),
            cfg.map(|c| c.enabled).unwrap_or(false),
        ));
    }
    let plans = cleanup_plan::list(app);
    for watch in cleanup_plan::watches(app) {
        let plan = plans.iter().find(|p| p.id == watch.plan_id);
        rows.push(checkup_union::plan_row(
            &watch,
            plan.map(|p| p.name.as_str()).unwrap_or(""),
            plan.map(|p| p.enabled).unwrap_or(false),
        ));
    }
    checkup_union::union(rows)
}

/// 把每条处置回执挂到它真正盯着的那一处：目录按目录键、固定目标按目标名。
///
/// 归属由这一层算，因为目录键要过 `config::resolve_folder`（8.3 短名与长名归一），
/// 界面拿不到也不该自己比字符串（DT-1433）。
fn checkup_docks_of(app: &AppHandle) -> Vec<Dock> {
    let settings = settings::load_settings(app);
    let plans = cleanup_plan::list(app);
    let mut docks: Vec<Dock> = Vec::new();
    for row in union_rows_of(app) {
        if row.kind == checkup_dock::KIND_RULE {
            let Some(cfg) = settings.rules.iter().find(|rule| rule.id == row.id) else {
                continue;
            };
            let folder = if cfg.target == "folder" {
                cfg.path.as_deref()
            } else {
                None
            };
            docks.push(Dock {
                kind: checkup_dock::KIND_RULE.into(),
                id: row.id.clone(),
                label: row.label.clone(),
                owner: checkup_dock::owner_of(&cfg.target, folder),
                outcome: row.outcome.clone(),
                actions: row.actions.clone(),
                enabled: row.enabled,
                ..Default::default()
            });
        } else if let Some(plan) = plans.iter().find(|plan| plan.id == row.id) {
            // 一条计划管三处目录，就在三行里各挂一次：它确实同时管着那三处。
            if plan.targets.is_empty() {
                docks.push(Dock {
                    kind: checkup_dock::KIND_PLAN.into(),
                    id: row.id.clone(),
                    label: row.label.clone(),
                    owner: format!("{}:plan", checkup_dock::OWNER_TARGET),
                    outcome: row.outcome.clone(),
                    actions: row.actions.clone(),
                    enabled: row.enabled,
                    ..Default::default()
                });
            }
            for target in &plan.targets {
                docks.push(Dock {
                    kind: checkup_dock::KIND_PLAN.into(),
                    id: row.id.clone(),
                    label: row.label.clone(),
                    owner: checkup_dock::owner_of("folder", Some(&target.path)),
                    outcome: row.outcome.clone(),
                    actions: row.actions.clone(),
                    enabled: row.enabled,
                    ..Default::default()
                });
            }
        }
    }
    checkup_dock::mark_snoozed(&mut docks, &checkup_snooze::load(app), now_secs());
    docks
}

/// 这一处下面挂着的回执，按归属取一份。取不到就是没有——不是错。
fn docks_at(app: &AppHandle, owner: &str) -> Vec<Dock> {
    checkup_dock::group(checkup_docks_of(app))
        .remove(owner)
        .unwrap_or_default()
}

/// 把这一处下面所有配置一起「先放着」，返回新认下的条数。
///
/// 每一条各按自己**这一刻**的结论认领：一处下面可能一条「在等」、一条「到期没动」，
/// 拿其中一条的结论代表全部，就会让另一半记录挂在错档上、结论一变集体静默失效。
#[tauri::command]
pub fn cleanup_checkup_snooze_at(
    app: AppHandle,
    owner: String,
    days: Option<i64>,
) -> Result<usize, String> {
    let pairs: Vec<(String, String)> = docks_at(&app, &owner)
        .into_iter()
        .map(|dock| (checkup_snooze::key_of(&dock.kind, &dock.id), dock.outcome))
        .collect();
    if pairs.is_empty() {
        return Err(format!("这一处没有任何配置回执：{owner}"));
    }
    checkup_snooze::claim_many(&app, &pairs, now_secs(), days.unwrap_or(0))
}

/// 让这一处下面被放着的配置全部回来，返回放回来几条。
#[tauri::command]
pub fn cleanup_checkup_unsnooze_at(app: AppHandle, owner: String) -> Result<usize, String> {
    let mut released = 0;
    for dock in docks_at(&app, &owner) {
        if checkup_snooze::release(&app, &checkup_snooze::key_of(&dock.kind, &dock.id))? {
            released += 1;
        }
    }
    Ok(released)
}

fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// 把归口表上的一行「先放着」：到点或结论变了自动回来。
///
/// 找不到这一行就报错——认领一个已经不存在的对象，等于给一张空表上的行做标记。
#[tauri::command]
pub fn cleanup_checkup_snooze(
    app: AppHandle,
    kind: String,
    id: String,
    days: Option<i64>,
) -> Result<i64, String> {
    let key = checkup_snooze::key_of(&kind, &id);
    let row = union_rows_of(&app)
        .into_iter()
        .find(|row| checkup_snooze::key_of(&row.kind, &row.id) == key)
        .ok_or_else(|| format!("归口表上没有 {key} 这一行"))?;
    checkup_snooze::claim(&app, &key, &row.outcome, now_secs(), days.unwrap_or(0))
}

/// 让单独一行回来；返回这一行原本是否真被放着。
#[tauri::command]
pub fn cleanup_checkup_unsnooze(app: AppHandle, kind: String, id: String) -> Result<bool, String> {
    checkup_snooze::release(&app, &checkup_snooze::key_of(&kind, &id))
}

/// 上面那个命令的本体。体检表也要按规则认账：同一次处置在规则页和体检页
/// 各记一条守候，只有用同一份计算，两页才不会各说一套。
fn rule_watches_of(app: &AppHandle) -> Vec<cleanup_log::RuleWatch> {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let watch = cleanup_log::watch_map(app);
    let evals = crate::core::rule_eval::all(app);
    let entries = cleanup_log::list(app, 365, Some("rule"), None);
    let mut out = Vec::new();
    for rule in settings::load_settings(app).rules {
        if !rule.enabled {
            continue;
        }
        let key = cleanup_log::rule_watch_key(&rule.id);
        let Some(w) = watch.get(&key) else {
            continue;
        };
        // 处置之后的第一条真动手记录：中途失败的也算，它是这一下的结论。
        let first_hit = entries
            .iter()
            .filter(|e| e.rule_id == rule.id && e.at >= w.at)
            .min_by_key(|e| e.at)
            .map(|e| (e.at, e.ok && !e.skipped && !e.dry_run));
        let mut row = cleanup_log::rule_watch_of(
            &rule.id,
            w.at,
            &w.action,
            first_hit,
            evals.get(&rule.id),
            now,
        );
        if let Some((_, real)) = first_hit {
            if real {
                row.freed_bytes = entries
                    .iter()
                    .filter(|e| e.rule_id == rule.id && e.at == row.at && e.ok && !e.dry_run)
                    .map(|e| e.bytes)
                    .sum();
            }
        }
        out.push(row);
    }
    out.sort_by(|a, b| b.since.cmp(&a.since));
    out
}

/// 每条处置过的计划的回执：从哪天起在等、第一轮到点跑成了什么。
///
/// 与 `cleanup_plan_receipts`（过去 N 天的账）分工：那边回答「这一个月跑成几次」，
/// 这边只回答「我上次改的那一下生效了没有」。
#[tauri::command]
pub fn cleanup_plan_watches(app: AppHandle) -> Vec<cleanup_plan::PlanWatch> {
    cleanup_plan::watches(&app)
}

/// 立即执行一条计划。`dry_run` 只统计不删除。
///
/// 系统占用那一路如果配了谨慎档，界面会先调 `cleanup_plan_run_preview` 把会删的项
/// 摆出来，用户点头后把那份范围带回来；这里验一遍它不比计划配的授权更宽再执行。
#[tauri::command]
pub async fn cleanup_plan_run(
    app: AppHandle,
    id: String,
    dry_run: bool,
    scope: Option<String>,
    exclude: Option<Vec<String>>,
) -> Result<cleanup_plan::CleanupRun, String> {
    let confirm = match scope {
        Some(scope) => {
            let allowed = cleanup_plan::list(&app)
                .into_iter()
                .find(|plan| plan.id == id)
                .map(|plan| plan.junk_grant())
                .ok_or_else(|| format!("没有这个计划：{id}"))?;
            let asked = system_junk::Grant::new(Some(&scope), exclude.as_ref());
            if !asked.within(&allowed) {
                return Err("这次要清的范围比计划里配的更宽，请重新看一眼再确认".to_string());
            }
            Some((scope, exclude.unwrap_or_default()))
        }
        None => None,
    };
    run_blocking(move || cleanup_plan::run_now(&app, &id, dry_run, confirm)).await
}

/// 只补做断掉那一轮剩下的固定动作（半场被打断的收尾）。
///
/// 范围由后端按台账里最近一次中断轮的 `planned - done` 重算，不接受界面传范围：
/// 前端给什么就清什么，等于把「补做」变成第二条授权通道。
#[tauri::command]
pub async fn cleanup_plan_run_left(
    app: AppHandle,
    id: String,
) -> Result<cleanup_plan::CleanupRun, String> {
    run_blocking(move || cleanup_plan::run_left(&app, &id)).await
}

/// 磁盘水位守卫的现状：配置、这块盘此刻剩多少、由两者推出来的那档状态。
///
/// 派生状态（`off` / `no_plan` / `unknown` / `ok` / `short` / `cooling`）在后端定，
/// 界面只查词表——门槛读的是哪一块盘、冷却还剩多久，这两件事前端算不出来。
#[tauri::command]
pub fn disk_guard_status(app: AppHandle) -> disk_guard::GuardStatus {
    disk_guard::status(&app)
}

/// 存守卫配置。范围校验（门槛 1–500 GB、冷却 5–1440 分钟、计划必须存在）在后端做：
/// 界面给的下拉和数字框都能被绕过，而这里存的是「盘见底就自己动手」的授权。
#[tauri::command]
pub fn disk_guard_save(
    app: AppHandle,
    config: disk_guard::GuardConfig,
) -> Result<disk_guard::GuardStatus, String> {
    disk_guard::set_config(&app, config)
}

/// 「现在查一次」：立刻按后台那套判据走一遍，返回走完之后的状态。
///
/// 走的是同一个 `tick`，不是另一条「手动清一遍」的捷径：手动按钮要是能跳过冷却和
/// 门槛，用户就会以为守卫平时也是这么跑的。
#[tauri::command]
pub async fn disk_guard_check(app: AppHandle) -> Result<disk_guard::GuardStatus, String> {
    run_blocking(move || Ok::<_, String>(disk_guard::check_now(&app))).await
}

/// 计划手动执行前的预览：系统占用那一档会删哪些项。
///
/// 无人值守时这些谨慎项本来就按着不动（调度线程只清安全档），只有在场按下
/// 「立即执行」它们才会被删——所以点名这一下只在这个入口出现。
#[tauri::command]
pub fn cleanup_plan_run_preview(app: AppHandle, id: String) -> Option<RunNowPreview> {
    let plan = cleanup_plan::list(&app).into_iter().find(|plan| plan.id == id)?;
    if !plan.actions.system_junk {
        return None;
    }
    let grant = plan.junk_grant();
    if grant.cautious_ids().is_empty() {
        return None;
    }
    Some(junk_preview(&grant, "plan"))
}

/// 把一份授权渲染成预览：清单、谨慎项、字节、需管理员条数。
fn junk_preview(grant: &system_junk::Grant, target: &str) -> RunNowPreview {
    let elevated = is_elevated();
    let scan = system_junk::scan_cached(elevated);
    let ids = grant.ids();
    let (bytes, unknown) = grant.estimate(&scan);
    let items = system_junk::items();
    let spec_of = |id: &str| items.iter().find(|it| it.id == id);
    let needs_admin = ids
        .iter()
        .filter(|id| spec_of(id).map(|it| it.needs_admin).unwrap_or(false))
        .count();
    let cautious: Vec<String> = ids
        .iter()
        .filter(|id| {
            spec_of(id)
                .map(|it| it.risk == system_junk::RISK_CAREFUL)
                .unwrap_or(false)
        })
        .map(|id| id.to_string())
        .collect();
    RunNowPreview {
        target: target.to_string(),
        scope: grant.scope.to_string(),
        excluded: grant.excluded.clone(),
        ids: ids.iter().map(|id| id.to_string()).collect(),
        cautious,
        bytes: bytes.min(i64::MAX as u64) as i64,
        unknown,
        needs_admin,
    }
}

/// 量一个目录现在占多大。规则页填阈值时先看一眼实际占用。
/// `refresh` = true 会先清缓存，得到当场读数（走一遍目录，可能几秒）。
#[tauri::command]
pub async fn folder_usage(path: String, refresh: Option<bool>) -> crate::modules::folder_usage::FolderUsage {
    let probe = path.clone();
    run_blocking(move || -> Result<crate::modules::folder_usage::FolderUsage, String> {
        if refresh.unwrap_or(false) {
            crate::modules::folder_usage::forget(&probe);
        }
        Ok(crate::modules::folder_usage::measure_cached(
            &probe,
            std::time::Duration::from_secs(crate::modules::folder_usage::CACHE_TTL_SECS),
        ))
    })
    .await
    .unwrap_or_else(|err| crate::modules::folder_usage::FolderUsage::failed(&path, err))
}

/// 等确认的目录清理批次。窗口到了没处理，调度线程会自己执行。
#[tauri::command]
pub fn cleanup_plan_pending(app: AppHandle) -> Vec<cleanup_plan::PendingBatch> {
    cleanup_plan::pending_list(&app)
}

/// 撤销一批：一个文件都不会删。
#[tauri::command]
pub fn cleanup_plan_pending_cancel(app: AppHandle, id: String) -> Result<(), String> {
    cleanup_plan::pending_cancel(&app, &id)
}

/// 立即执行一批，不必等窗口走完。
#[tauri::command]
pub async fn cleanup_plan_pending_run(
    app: AppHandle,
    id: String,
) -> Result<cleanup_plan::CleanupRun, String> {
    run_blocking(move || cleanup_plan::pending_run(&app, &id)).await
}
// ---------------------------------------------------------------- 清理台账

/// 台账流水。`days` 默认 30；`source`/`key` 传 `None` 或 `all` 表示不筛。
#[tauri::command]
pub fn cleanup_log_list(
    app: AppHandle,
    days: Option<u32>,
    source: Option<String>,
    key: Option<String>,
) -> Vec<cleanup_log::LogRow> {
    // 交出去的是「一条记录 + 它叫什么」：来源与状态两个词由后端定，界面只查词表。
    cleanup_log::list(&app, days.unwrap_or(30), source.as_deref(), key.as_deref())
        .into_iter()
        .map(cleanup_log::LogRow::of)
        .collect()
}

#[tauri::command]
pub fn cleanup_log_summary(app: AppHandle, days: Option<u32>) -> cleanup_log::LogSummary {
    cleanup_log::summary(&app, days.unwrap_or(30))
}

/// 清理页三张卡各自的「上次清理」：按项取最近一次真删过的记录。
///
/// 不带 `days`：这是「上次是谁、什么时候、腾了多少」，跨重启也要认得出来，
/// 不该被一个时间窗悄悄抹成「从未清理」。
#[tauri::command]
pub fn cleanup_log_last_clears(app: AppHandle) -> Vec<cleanup_log::LastClear> {
    cleanup_log::last_clears_of(&app)
}

/// 一轮一轮的对账：预演 vs 实收，差额能不能落到具体的项上。
///
/// 只收做过预演的轮次（到点那些）；手动点一下的轮次没有预演，不在这里充数。
#[tauri::command]
pub fn cleanup_log_reconcile(
    app: AppHandle,
    days: Option<u32>,
) -> cleanup_log::ReconcileDeck {
    cleanup_log::reconcile(&app, days.unwrap_or(30))
}

/// 最近这些天最常删不掉的是谁：按项聚合，带次数、最近原因、上次成功时间。
///
/// 对账回答「这一轮对不对」，这一条回答「这台机器一直在漏什么」。
/// 排除规则清单：目录 / 扩展名 / 名字片段，计划执行时按它放过。
#[tauri::command]
pub fn cleanup_skip_list(app: AppHandle) -> Vec<crate::modules::cleanup_skip::SkipRule> {
    crate::modules::cleanup_skip::list(&app)
}

#[tauri::command]
pub fn cleanup_skip_add(
    app: AppHandle,
    kind: String,
    value: String,
    note: Option<String>,
) -> Result<crate::modules::cleanup_skip::SkipRule, String> {
    crate::modules::cleanup_skip::add(&app, &kind, &value, note.as_deref().unwrap_or(""))
}

#[tauri::command]
pub fn cleanup_skip_remove(app: AppHandle, id: String) -> Result<bool, String> {
    crate::modules::cleanup_skip::remove(&app, &id)
}

/// 每条排除规则最近实际放过了多少：规则自己会说话，不用等用户点开预演单。
///
/// `days` 缺省 7 天。审计只对「现在还生效的规则」出结论，已删的规则不再回溯。
#[tauri::command]
pub fn cleanup_skip_audit(
    app: AppHandle,
    days: Option<u32>,
) -> crate::modules::cleanup_plan::SkipAudit {
    crate::modules::cleanup_plan::skip_audit(&app, days.unwrap_or(7))
}

/// 把一条规则换成更窄的一条：加新的、删旧的、记一笔账，一次做完。
#[tauri::command]
pub fn cleanup_skip_narrow(
    app: AppHandle,
    rule_id: String,
    kind: String,
    value: String,
) -> Result<crate::modules::cleanup_plan::NarrowOutcome, String> {
    crate::modules::cleanup_plan::begin_narrow(&app, &rule_id, &kind, &value)
}

/// 换规则之后的回执：新规则接下去放过了多少、这几轮一共清掉多少。
#[tauri::command]
pub fn cleanup_skip_narrow_state(
    app: AppHandle,
) -> Vec<crate::modules::cleanup_plan::NarrowOutcome> {
    crate::modules::cleanup_plan::narrow_outcomes(&app)
}

/// 换窄之后反而更糟时的回滚：撤新规则、把旧规则加回来。
#[tauri::command]
pub fn cleanup_skip_narrow_rollback(app: AppHandle, trial_id: String) -> Result<bool, String> {
    crate::modules::cleanup_plan::rollback_narrow(&app, &trial_id)
}

/// 三处改动账合成一张：规则换窄与计划改配置，同样的结论词、同样一个退回出口。
#[tauri::command]
pub fn cleanup_change_rows(app: AppHandle) -> Vec<crate::modules::cleanup_plan::ChangeRow> {
    crate::modules::cleanup_plan::change_rows(&app)
}

/// 全部核对一次：两套连弱退回都跑，只回报这次真退掉的。
#[tauri::command]
pub fn cleanup_change_sweep(app: AppHandle) -> Vec<crate::modules::cleanup_plan::ChangeRow> {
    crate::modules::cleanup_plan::sweep_changes(&app)
}

/// 退回一次改动（`scope` = `skip` / `plan`）。
#[tauri::command]
pub fn cleanup_change_revert(app: AppHandle, scope: String, id: String) -> Result<bool, String> {
    crate::modules::cleanup_plan::revert_change(&app, &scope, &id)
}

/// 计划配置改动的账：改前每轮清多少、改后跑成什么样、认不认。
#[tauri::command]
pub fn cleanup_plan_trials(
    app: AppHandle,
) -> Vec<crate::modules::cleanup_plan::PlanTrialOutcome> {
    crate::modules::cleanup_plan::plan_trials(&app)
}

/// 立刻核对一次：连弱三轮的改动当场退回去，不必等下一个到点。
#[tauri::command]
pub fn cleanup_plan_trial_sweep(
    app: AppHandle,
) -> Vec<crate::modules::cleanup_plan::PlanTrialOutcome> {
    crate::modules::cleanup_plan::revert_plan_trials(&app)
}

/// 手动退回一次改动：用户看出来了就不等三轮。
#[tauri::command]
pub fn cleanup_plan_trial_revert(app: AppHandle, trial_id: String) -> Result<bool, String> {
    crate::modules::cleanup_plan::revert_plan_trial(&app, &trial_id)
}

/// 自动退回的回执：换窄之后连跑几轮都更糟的，已经自己退回去了。
#[tauri::command]
pub fn cleanup_skip_narrow_receipts(
    app: AppHandle,
) -> Vec<crate::modules::cleanup_plan::NarrowReceipt> {
    crate::modules::cleanup_plan::narrow_receipts(&app)
}

/// 立刻核对一次「有没有该退回去的」：不必等下一个到点。
#[tauri::command]
pub fn cleanup_skip_narrow_sweep(
    app: AppHandle,
) -> Vec<crate::modules::cleanup_plan::NarrowReceipt> {
    crate::modules::cleanup_plan::auto_rollback(&app)
}

/// 台账里的一项转成排除规则（只有目录项说得清边界）。
#[tauri::command]
pub fn cleanup_skip_from_key(
    app: AppHandle,
    key: String,
) -> Result<crate::modules::cleanup_skip::SkipRule, String> {
    crate::modules::cleanup_skip::from_log_key(&app, &key)
}

/// 结束占着这一项的进程再重试；「结束了谁」与结果写进同一条流水。
#[tauri::command]
pub async fn cleanup_plan_release_and_retry(
    app: AppHandle,
    key: String,
) -> Result<cleanup_plan::ReleaseOutcome, String> {
    let handle = app.clone();
    run_blocking(move || cleanup_plan::release_and_retry(&handle, &key)).await
}

/// 人看清单上的「结束占用并再试一次」。
///
/// 复用结束占用那条路，只是把次数账一起带上：真结束掉占用者才算换办法，失败史作废；
/// 一个没结束掉就还是老办法，次数照加，别让这个按钮变成新的无限循环。
#[tauri::command]
pub async fn cleanup_plan_manual_release(
    app: AppHandle,
    key: String,
) -> Result<cleanup_plan::ReleaseOutcome, String> {
    let handle = app.clone();
    run_blocking(move || cleanup_plan::release_manual(&handle, &key)).await
}

/// 「结束占用并再试一次」之前先看一眼会结束谁：只读，一个进程都不动。
#[tauri::command]
pub async fn cleanup_plan_manual_release_plan(
    key: String,
) -> Result<cleanup_plan::ManualReleasePlan, String> {
    run_blocking(move || cleanup_plan::manual_release_plan(&key)).await
}

/// 一项「删不掉的」现在被谁占着。
///
/// 空列表有两种含义，界面必须分开说：没人占着（那就是权限或路径问题），或者这一项
/// 根本没有一个可查的路径（回收站、缩略图缓存、WSL 压缩都不是一个文件）。
#[tauri::command]
pub fn cleanup_log_failure_holders(key: String) -> Vec<crate::modules::file_holders::Holder> {
    match cleanup_plan::key_path(&key) {
        Some(path) => crate::modules::file_holders::holders_of(&path),
        None => Vec::new(),
    }
}

/// 重做台账里的某一项（不动计划、不改配置），成功即作为一次正常记录落账。
#[tauri::command]
pub async fn cleanup_plan_retry_key(
    app: AppHandle,
    key: String,
) -> Result<cleanup_plan::RetryOutcome, String> {
    let handle = app.clone();
    run_blocking(move || cleanup_plan::retry_key(&handle, &key)).await
}

/// 以管理员身份重做某一项：UAC 一次，提权后的进程带着 key 起来，只重试这一项。
#[tauri::command]
pub async fn cleanup_plan_retry_key_admin(
    app: AppHandle,
    key: String,
) -> Result<ElevationResult, String> {
    if is_elevated() {
        let handle = app.clone();
        let wanted = key.clone();
        run_blocking(move || cleanup_plan::retry_key(&handle, &wanted)).await?;
        return Ok(ElevationResult { elevated: true });
    }
    let elevated =
        run_blocking(move || launch_elevated_with(&[format!("--retry-key={key}")])).await?;
    if elevated {
        app.exit(0);
    }
    Ok(ElevationResult { elevated })
}

#[tauri::command]
pub fn cleanup_log_failures(app: AppHandle, days: Option<u32>) -> cleanup_log::FailureTally {
    cleanup_log::failure_tally(&app, days.unwrap_or(30))
}

/// 一条规则此刻「到点到底会不会动」，以及支撑这个结论的现场事实。
///
/// 规则列表上原来只有「自动执行 / 只提醒」和一行阈值，用户得自己拼：现在多少、
/// 过没过门槛、上次什么时候动过、是不是还在平静期里、目录还量不量得到。任何一环
/// 拼错，就会以为规则在干活（或以为它坏了）。所以结论由后端一处给，前端只把它
/// 说成人话——与清理计划的 `runs_as` 是同一套做法。
#[derive(Debug, serde::Serialize)]
pub struct RuleFireState {
    pub id: String,
    /// off / blind / under / cooling / waiting / notify / live
    pub fires_as: String,
    /// 这一轮量到的占用；`-1` = 量不到。
    pub metric: i64,
    pub threshold: Option<i64>,
    /// 量不到的原因键：no_path / guarded / missing / unreadable。
    pub why: String,
    /// 平静期还剩多少秒；不在平静期里就是 0。
    pub cooling_secs: i64,
    /// 上次真的触发过的时刻（unix 秒）。进程内记忆，重启后重新计。
    pub last_fire_at: Option<i64>,
    /// 越线记录从什么时候开始（unix 秒）；从没盯着看过是 null。
    pub trail_since: Option<i64>,
    /// 近 30 天被观察到的越线次数。
    pub crossings_30d: u32,
    /// 记录是否真的覆盖满 30 天。为假时「近 30 天 0 次」是假话，只能说「自 X 起」。
    pub covered_30d: bool,
    /// 这一条要说的那句话：键 + 原始参数，界面只翻译。
    pub say: crate::core::say::Say,
}

/// 逐条规则算一遍「会不会动」。会现场量读数（目录与系统占用都带缓存），
/// 所以是 async + 阻塞池；规则页进页面时读一次，规则真动手时收到事件再读。
#[tauri::command]
pub async fn rule_fire_states(app: AppHandle) -> Result<Vec<RuleFireState>, String> {
    run_blocking(move || Ok(fire_states_sync(&app))).await
}

/// 「每条规则会不会动」的同步体。规则页与固定目标体检表都从这里取，
/// 免得同一件事各算一遍、各说一种结论（规则页说在盯着、体检页说一直没跑）。
fn fire_states_sync(app: &AppHandle) -> Vec<RuleFireState> {
    let rules = settings::load_settings(app).rules;
    let rearm_ms = crate::core::scheduler::rearm_ms();
    let now = crate::core::scheduler::now_ms();
    let probes = crate::core::scheduler::probe_all(&rules);
    rules
        .into_iter()
        .zip(probes)
        .map(|(rule, (metric, why))| {
            let last_ms = crate::core::rule_state::last_fire(&rule.id);
            // 「近 30 天越线几次」：窗口起点还在记录开始之前时，这个数只能说成
            // 「自 X 起 N 次」，所以连同 covered 一起交出去，别让界面自己猜。
            let recent = crate::core::rule_history::count_recent(app, &rule.id, now / 1000, 30);
            let waiting = rule.target == "folder"
                && rule
                    .path
                    .as_deref()
                    .map(|path| crate::core::scheduler::folder_waiting_for(&app, path))
                    .unwrap_or(false);
            let verdict = crate::core::rule_state::verdict_of(
                &rule,
                &crate::core::rule_state::Facts {
                    metric,
                    now_ms: now,
                    last_ms,
                    rearm_ms,
                    waiting,
                    auto_ok: rule.action == "auto_execute"
                        && crate::core::scheduler::supports_auto(&rule.target),
                },
            );
            let cooling_secs = crate::core::rule_state::cooling_left(now, last_ms, rearm_ms) / 1000;
            let say = crate::core::say::rule_fires(
                verdict.as_str(),
                why,
                metric,
                rule.threshold_bytes.unwrap_or(0),
                cooling_secs,
                rule.target == "folder",
            );
            RuleFireState {
                id: rule.id.clone(),
                fires_as: verdict.as_str().to_string(),
                metric,
                threshold: rule.threshold_bytes,
                why: why.to_string(),
                cooling_secs,
                last_fire_at: last_ms.map(|ms| ms / 1000),
                trail_since: crate::core::rule_history::trail(app, &rule.id)
                    .map(|t| t.since)
                    .filter(|s| *s > 0),
                crossings_30d: recent.map(|(n, _)| n as u32).unwrap_or(0),
                covered_30d: recent.map(|(_, covered)| covered).unwrap_or(false),
                say,
            }
        })
        .collect()
}

/// 每条规则最近一次动手的结果：什么时候跑的、清了几项、回收多少、按下了几项
/// 谨慎项。规则页靠它把「自动执行」这个徽标背后的实情摆出来——尤其是
/// 「配了宽范围但只清了安全档」这件事，界面必须能指到出口。
#[tauri::command]
pub fn cleanup_log_rule_receipts(app: AppHandle) -> Vec<cleanup_log::RuleReceipt> {
    let all = cleanup_log::list(&app, 3650, Some("rule"), None);
    cleanup_log::rule_receipts(&all)
}

/// 成效趋势：按周汇总 + 逐动作命中率 + 计划门槛试算。
#[tauri::command]
pub fn cleanup_log_trend(app: AppHandle, weeks: Option<u32>) -> cleanup_log::Trend {
    cleanup_log::trend(&app, weeks.unwrap_or(8))
}

/// 一个目录这一段时间被清了几次、回收多少、最后一次是什么时候。
#[tauri::command]
pub fn cleanup_log_folder_history(
    app: AppHandle,
    path: String,
    days: Option<u32>,
) -> cleanup_log::FolderHistory {
    cleanup_log::folder_history(&app, &path, days.unwrap_or(90))
}

/// 台账里清过的每个目录各一行，回收多的在前。台账页「按目录看」用。
#[tauri::command]
pub fn cleanup_log_folder_rollup(
    app: AppHandle,
    days: Option<u32>,
) -> Vec<cleanup_log::FolderHistory> {
    cleanup_log::folder_rollup(&app, days.unwrap_or(90))
}

/// 按目录调整计划：把年龄线改成 `older_days`，或摘掉这处目标（传 null）。
/// 返回改动了几个目标。只动目标，不碰计划的时间、动作与开关。
#[tauri::command]
pub fn cleanup_plan_folder_tune(
    app: AppHandle,
    path: String,
    older_days: Option<u32>,
) -> Result<usize, String> {
    let changed = cleanup_plan::tune_folder(&app, &path, older_days)?;
    // 改了年龄线（没摘掉目标）就记守候：下一次到点前，目录体检不该还拿旧成效说事。
    if changed > 0 && older_days.is_some() {
        cleanup_log::mark_watch(&app, &cleanup_log::folder_watch_key(&path), "tune")?;
    }
    Ok(changed)
}

/// 计划这一轮的预演单：会动哪几项、各自多少、哪几项量不准，动手之前先给账单。
///
/// 和「试运行」分工不同：试运行会真跑一遍并写台账，这张单子只读现有读数。
/// 目录目标要遍历，放阻塞线程里跑。
#[tauri::command]
pub async fn cleanup_plan_preflight(
    app: AppHandle,
    id: String,
) -> Result<cleanup_plan::Preflight, String> {
    run_blocking(move || cleanup_plan::preflight(&app, &id)).await
}

/// 按年龄线预演一个目录：能收多少、收哪些、卡在哪。只读，不写盘也不建批次。
/// 目录可能有几万文件，遍历放阻塞线程里跑，别卡住界面线程。
#[tauri::command]
pub async fn cleanup_plan_folder_preview(
    path: String,
    older_days: u32,
) -> Result<cleanup_plan::FolderPreview, String> {
    run_blocking(move || cleanup_plan::preview_target(&path, older_days)).await
}

/// 把同目录的配置合并成一条种子（路径 + 来源），路径按目录键归一。
fn push_seed(seeds: &mut Vec<(String, Vec<String>)>, path: &str, source: &str) {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return;
    }
    let key = crate::core::config::resolve_folder(trimmed);
    for seed in seeds.iter_mut() {
        if crate::core::config::resolve_folder(&seed.0) == key {
            if !seed.1.iter().any(|s| s == source) {
                seed.1.push(source.to_string());
            }
            return;
        }
    }
    seeds.push((trimmed.to_string(), vec![source.to_string()]));
}

/// 目录体检：凡是规则或计划里配过的目录都过一遍，回答「这个目录到底有没有在干活」。
#[tauri::command]
pub fn cleanup_log_folder_checkup(
    app: AppHandle,
    days: Option<u32>,
) -> Vec<cleanup_log::FolderCheckup> {
    let days = days.unwrap_or(90);
    let mut seeds: Vec<(String, Vec<String>)> = Vec::new();
    // 顺手把「哪条规则、哪份计划的哪个目标指向这处目录」记下来，体检行直接带回去。
    // 界面就不必自己拿字符串比路径——8.3 短名与长名混着写也能对上（DT-1433）。
    let mut rule_keys: Vec<(String, String)> = Vec::new();
    let mut plan_keys: Vec<(String, String)> = Vec::new();
    for rule in settings::load_settings(&app).rules {
        if rule.target == "folder" {
            if let Some(path) = rule.path.as_deref() {
                // 「配了但一直没跑」最常见的原因就是这一处被停用，来源里直接带上，
                // 免得用户点开每个计划去对状态。
                push_seed(&mut seeds, path, if rule.enabled { "rule" } else { "rule-off" });
                rule_keys.push((crate::core::config::resolve_folder(path), rule.id.clone()));
            }
        }
    }
    for plan in cleanup_plan::list(&app) {
        for target in &plan.targets {
            push_seed(&mut seeds, &target.path, if plan.enabled { "plan" } else { "plan-off" });
            plan_keys.push((
                crate::core::config::resolve_folder(&target.path),
                target.path.trim().to_string(),
            ));
        }
    }
    let mut rows = cleanup_log::folder_checkup(&app, &seeds, days);
    for row in rows.iter_mut() {
        let key = crate::core::config::resolve_folder(&row.path);
        row.rule_ids = rule_keys
            .iter()
            .filter(|(k, _)| *k == key)
            .map(|(_, id)| id.clone())
            .collect();
        row.plan_paths = plan_keys
            .iter()
            .filter(|(k, _)| *k == key)
            .map(|(_, path)| path.clone())
            .collect();
    }
    // 哪处目录的哪条计划连着断（连续两轮跑到一半被中断），以及还欠不欠余量。
    // 判据在 `core::run_break`，余量在 `cleanup_log::break_scope_of`，这里只按目录键归口。
    let receipts = cleanup_plan::receipts(&app, days);
    let mut broken: Vec<(String, cleanup_log::BrokenPlan)> = Vec::new();
    for plan in cleanup_plan::list(&app) {
        let Some(receipt) = receipts.iter().find(|receipt| receipt.plan_id == plan.id) else {
            continue;
        };
        if receipt.interrupt_streak < 2 {
            continue;
        }
        // 还欠几项：中断那一轮说好要动、既没做完也还没补上的那些。补过的不再算。
        let left = receipt
            .last_break
            .as_ref()
            .map(|scope| scope.pending().len())
            .unwrap_or(0);
        let settled = receipt
            .last_break
            .as_ref()
            .map(|scope| !scope.settled.is_empty() && left == 0)
            .unwrap_or(false);
        let plan_row = cleanup_log::BrokenPlan {
            plan_id: plan.id.clone(),
            plan_name: plan.name.clone(),
            left,
            settled,
        };
        for target in &plan.targets {
            broken.push((
                crate::core::config::resolve_folder(&target.path),
                plan_row.clone(),
            ));
        }
    }
    for row in rows.iter_mut() {
        let key = crate::core::config::resolve_folder(&row.path);
        row.broken_plans = broken
            .iter()
            .filter(|(k, _)| *k == key)
            .map(|(_, plan)| plan.clone())
            .collect();
        // 一处目录一条都没清到、盯着它的计划连着断、余量还欠着：这一行的结论是「断了」，
        // 不是「一直没跑」。两句话对用户意味着完全不同的下一步。
        //
        // 余量已经补齐的不再判 broken：账还完了，剩下的只是「这计划太长」这件事本身，
        // 那要在计划页调时间，不该挂在目录行的结论上反复吓人。
        if row.broken_plans.iter().any(|plan| !plan.settled) && row.runs == 0 {
            row.verdict = "broken".into();
        }
    }
    // 回执下沉到行内：一处一行，一处一套出口。
    let mut docks = checkup_dock::group(checkup_docks_of(&app));
    for row in rows.iter_mut() {
        let key = crate::core::config::resolve_folder(&row.path);
        row.docks = docks.remove(&format!("folder:{key}")).unwrap_or_default();
    }
    rows
}

/// 「目录归口」的结果：这处目录只留一种配置，另一种被收走。
#[derive(Debug, Clone, Serialize, Default)]
pub struct FolderHandoff {
    /// 被停用的规则条数（`keep = "plan"` 时）。
    pub rules_disabled: usize,
    /// 被摘掉的计划目标处数（`keep = "rule"` 时）。
    pub plans_tuned: usize,
}

/// 把一处目录的配置归到一边：`keep = "plan"` 停掉盯它的目录规则，
/// `keep = "rule"` 把它从所有清理计划里摘掉。
///
/// 为什么要有这个：规则和计划同时盯一处时，先到点的那个备了批，另一个被
/// `folder_waiting` 挡下，用户看到的是「这条规则从来没跑过」。界面能指出来还不够，
/// 得有一个动作能当场收掉一边——但两边都可能是用户想要的，所以只做「二选一」，
/// 不自动替他挑。
#[tauri::command]
pub fn cleanup_folder_handoff(
    app: AppHandle,
    path: String,
    keep: String,
) -> Result<FolderHandoff, String> {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return Err("目录不能为空".into());
    }
    let mut out = FolderHandoff::default();
    match keep.as_str() {
        // 留规则：把目录从计划里摘掉（沿用 tune 的备份与「摘空即停用」）。
        "rule" => {
            out.plans_tuned = cleanup_plan::tune_folder(&app, trimmed, None)?;
        }
        // 留计划：把盯这处目录的规则逐条停用；规则本身保留，随时能再打开。
        "plan" => {
            let rules = settings::load_settings(&app).rules;
            for id in crate::core::config::rules_watching_folder(&rules, trimmed) {
                if settings::set_rule_enabled(&app, &id, false)? {
                    out.rules_disabled += 1;
                }
            }
        }
        other => return Err(format!("未知的归口方向：{other}")),
    }
    // 归口后这处目录只剩一边在管，原来那条「谁在跑」的账全作废，重新守候。
    if out.plans_tuned > 0 || out.rules_disabled > 0 {
        cleanup_log::mark_watch(&app, &cleanup_log::folder_watch_key(trimmed), "handoff")?;
    }
    Ok(out)
}

/// 固定目标体检：回收站 / 缩略图缓存 / 临时文件 / 搜索索引 / 系统占用，各一行。
///
/// 目录体检只覆盖目录目标，这几类一直是盲区：临时文件与搜索索引在后台**根本
/// 不动手**（只提醒），回收站、缩略图与系统占用会动手但只有真记账才看得见。
/// 放进同一张表才能回答「我配的清理到底哪些在干活」。只出**有规则盯着**的目标，
/// 没配的不占行。
///
/// 走 `spawn_blocking`：系统占用的读数是真扫盘（CBS 日志动辄几百 MB），同步命令
/// 跑在主线程上会把整个界面卡住几秒。
#[tauri::command]
pub async fn cleanup_target_checkup(
    app: AppHandle,
    days: Option<u32>,
) -> Vec<cleanup_log::TargetCheckup> {
    let handle = app.clone();
    run_blocking(move || -> Result<Vec<cleanup_log::TargetCheckup>, String> {
        Ok(collect_target_checkup(&handle, days))
    })
    .await
    .unwrap_or_default()
}

fn collect_target_checkup(app: &AppHandle, days: Option<u32>) -> Vec<cleanup_log::TargetCheckup> {
    /// 规则能挂的固定目标。目录目标走 `folder_checkup`，不在这里。
    const FIXED_TARGETS: [&str; 5] = [
        "recycle_bin",
        "thumbnail_cache",
        "temp_files",
        "search_index",
        "system_junk",
    ];
    let days = days.unwrap_or(90);
    let mut seeds: Vec<cleanup_log::TargetSeed> = Vec::new();
    // 这个目标下**启用**规则的 id：问「后台看没看它」只能数启用的那些——
    // 停用的规则本来就不参与轮询，把它算进分母会让「全都没评估」永远不成立。
    let mut enabled_ids: std::collections::BTreeMap<String, Vec<String>> =
        std::collections::BTreeMap::new();
    for rule in settings::load_settings(app).rules {
        if !FIXED_TARGETS.contains(&rule.target.as_str()) {
            continue;
        }
        let auto_exec = rule.action == "auto_execute" && crate::core::scheduler::supports_auto(&rule.target);
        // 目标自身的能力，与这条规则怎么配无关：界面要按它决定给不给「改成自动执行」。
        let supports_auto = crate::core::scheduler::supports_auto(&rule.target);
        match seeds.iter_mut().find(|s| s.target == rule.target) {
            Some(seed) => {
                seed.rules += 1;
                if rule.enabled {
                    seed.enabled += 1;
                    enabled_ids
                        .entry(rule.target.clone())
                        .or_default()
                        .push(rule.id.clone());
                }
                seed.rule_ids.push(rule.id.clone());
                // 「这个目标会不会动手」是目标级的事，与这条规则开没开无关：
                // 回收站规则被停用要报「配了没跑（停用）」，不能谎报成「只提醒」。
                seed.auto_exec = seed.auto_exec || auto_exec;
                // 一条规则带门槛，这个目标就谈得上「门槛比占用高」。
                seed.has_threshold = seed.has_threshold || rule.threshold_bytes.is_some();
                // 多条规则各配一个门槛：谈「够不够得着」时按最低的那条算——
                // 最低那条能响，这个目标至少会动一次手。
                if let Some(t) = rule.threshold_bytes {
                    seed.threshold = Some(seed.threshold.map_or(t, |cur| cur.min(t)));
                }
                // 同一目标下可能有一条「安全档」和一条「安全档+谨慎档」：读数是
                // **自动轮真正会清的那一份**（`junk_metric`），与阈值判断同一口径。
                let used = target_used(app, &rule.target);
                if used > seed.used {
                    seed.used = used;
                }
                seed.held = target_held(app, &rule.target).max(seed.held);
            }
            None => {
                if rule.enabled {
                    enabled_ids
                        .entry(rule.target.clone())
                        .or_default()
                        .push(rule.id.clone());
                }
                seeds.push(cleanup_log::TargetSeed {
                target: rule.target.clone(),
                rules: 1,
                enabled: usize::from(rule.enabled),
                auto_exec,
                supports_auto,
                can_run_now: cleanup_log::can_run_now(&rule.target),
                has_threshold: rule.threshold_bytes.is_some(),
                // 占用在这里现场量：体检表本身不扫盘，量不到就是 -1（不知道），
                // 不能当成 0 去判「门槛越不过」。
                used: target_used(app, &rule.target),
                held: target_held(app, &rule.target),
                threshold: rule.threshold_bytes,
                watching: false,
                eval_seen: 0,
                eval_blind: 0,
                eval_last: 0,
                rule_ids: vec![rule.id.clone()],
                });
            }
        }
    }
    // 「规则到底在不在看」只认 `rule_state` 那一份判定：`under` = 读数量得到、
    // 门槛够得着、只是没到线。`blind` 不算——那是量不到读数，属于另一回事，
    // 不能拿「在等越线」把它盖住。
    let states = fire_states_sync(app);
    for seed in seeds.iter_mut() {
        seed.watching = states
            .iter()
            .any(|s| s.fires_as == "under" && seed.rule_ids.iter().any(|id| id == &s.id));
    }
    // 「后台有没有在看」只认评估证据那一份：有证据和一条都没有是两种结论，
    // 量不到的条数决定这一行该不该报「读不到」。台账的空白在这里不算证据。
    let evals = crate::core::rule_eval::all(app);
    for seed in seeds.iter_mut() {
        let empty: Vec<String> = Vec::new();
        let ids = enabled_ids.get(&seed.target).unwrap_or(&empty);
        let agg = crate::core::rule_eval::agg_of(&evals, ids);
        seed.eval_seen = agg.seen;
        seed.eval_blind = agg.blind;
        seed.eval_last = agg.last_at;
    }
    let mut rows = cleanup_log::target_checkup(app, &seeds, days, &rule_watches_of(app));
    // 回执下沉：这一目标下面盯着的配置与它们的结论，跟行一起回去。
    let mut docks = checkup_dock::group(checkup_docks_of(app));
    for row in rows.iter_mut() {
        row.docks = docks
            .remove(&format!("{}:{}", checkup_dock::OWNER_TARGET, row.target))
            .unwrap_or_default();
    }
    rows
}

/// 目标此刻的占用。`-1` = 量不到。
///
/// 系统占用按规则**这一轮真正会用的那份授权**量（安全档），也就是 `junk_metric`
/// 的口径：门槛是拿这个数判的，阈值对比、建议门槛、降门槛都跟着它走。此前这里取
/// 「最宽规则的完整范围」，于是出现「读到 460 MB、过了门槛、规则实际只清 13 MB」。
/// 「谨慎档占了多少」由 `target_held` 单独给，两个数在界面上一起摆。
fn target_used(app: &AppHandle, target: &str) -> i64 {
    if target != "system_junk" {
        return crate::core::scheduler::current_metric(target);
    }
    let mut best = -1i64;
    for rule in settings::load_settings(app)
        .rules
        .iter()
        .filter(|r| r.target == "system_junk")
    {
        best = best.max(crate::core::scheduler::junk_metric(rule));
    }
    // 计划也在这个目标上动手：只配计划、没配规则时，读数据只看规则会报「量不到」。
    let scan = system_junk::scan_cached(is_elevated());
    for plan in junk_plans(app) {
        let (bytes, _) = crate::modules::cleanup_plan::unattended_junk_grant(&plan).estimate(&scan);
        best = best.max(bytes.min(i64::MAX as u64) as i64);
    }
    best
}

/// 目标里「自动轮不会清」的那部分：系统占用的谨慎档。别的目标天生没分档，一律 0。
///
/// 量法是把规则配置的**完整范围**再量一次，减去自动轮的读数。差值就是摆在磁盘上、
/// 但规则永远不会自己去删的那一块。量不到（-1）时给 0，不编一个数。
fn target_held(app: &AppHandle, target: &str) -> i64 {
    if target != "system_junk" {
        return 0;
    }
    let scan = system_junk::scan_cached(is_elevated());
    let mut wide = -1i64;
    for rule in settings::load_settings(app)
        .rules
        .iter()
        .filter(|r| r.target == "system_junk")
    {
        let grant =
            system_junk::Grant::new(rule.junk_scope.as_deref(), rule.junk_exclude.as_ref());
        let (bytes, _) = grant.estimate(&scan);
        wide = wide.max(bytes.min(i64::MAX as u64) as i64);
    }
    // 计划配的完整范围同样是「自动轮不会清的」那一块，读数不能漏。
    for plan in junk_plans(app) {
        let (bytes, _) =
            crate::modules::cleanup_plan::configured_junk_grant(&plan).estimate(&scan);
        wide = wide.max(bytes.min(i64::MAX as u64) as i64);
    }
    cleanup_log::split_held(wide, target_used(app, target))
}

/// 系统占用这个目标下**最宽的启用规则授权**：体检行「现在清一次」用它。
///
/// 体检行的读数是「最宽规则的读数」，按钮要清也得清到那儿，否则两个数字对不上。
/// 一条启用规则都没有时退回安全档——检查行在那时本来也只是一句「还没配规则」。
/// 会在系统占用上动手的启用计划：点名了范围或排除项的才算，没点名等于用缺省安全档。
fn junk_plans(app: &AppHandle) -> Vec<crate::modules::cleanup_plan::CleanupPlan> {
    crate::modules::cleanup_plan::list(app)
        .into_iter()
        .filter(|p| p.enabled)
        .filter(|p| p.junk_scope.is_some() || !p.junk_exclude.is_empty())
        .collect()
}

fn widest_junk_grant(app: &AppHandle) -> system_junk::Grant {
    let scan = system_junk::scan_cached(is_elevated());
    // 规则与计划一起看：两处都能配「安全档 + 谨慎档」。只看规则的话，只配了
    // 计划的用户会被告知「谨慎档没东西可清」，而计划里明明写着要清它。
    let mut grants: Vec<system_junk::Grant> = Vec::new();
    for rule in settings::load_settings(app)
        .rules
        .iter()
        .filter(|r| r.target == "system_junk" && r.enabled)
    {
        grants.push(system_junk::Grant::new(
            rule.junk_scope.as_deref(),
            rule.junk_exclude.as_ref(),
        ));
    }
    for plan in junk_plans(app) {
        grants.push(crate::modules::cleanup_plan::configured_junk_grant(&plan));
    }
    system_junk::widest_of(&scan, grants)
}

/// 体检行「启用」：把这个目标下所有停用的规则一次打开。返回真的变了的条数。
///
/// 为什么不复用 `cleanup_rule_set_enabled`：体检表里一个目标是**一组**规则，
/// 让用户对着四行去规则页一条条点，就是这一整轮想消掉的那种零碎活。
#[tauri::command]
pub fn cleanup_target_enable(app: AppHandle, target: String) -> Result<usize, String> {
    let changed = settings::set_target_rules_enabled(&app, &target, true)?;
    if changed > 0 {
        cleanup_log::note_target_change(&app, &target, "enable")?;
    }
    Ok(changed)
}

/// 体检行「改成自动执行 / 改回只提醒」。目标没有后台动作时后端直接拒——
/// 存成自动执行只会留一条永远不动的配置，界面还显示「已自动」，比不给按钮更糟。
#[tauri::command]
pub fn cleanup_target_action_set(
    app: AppHandle,
    target: String,
    action: String,
) -> Result<usize, String> {
    let changed = settings::set_target_action(&app, &target, &action)?;
    // 改成自动执行才需要等它动手；改回只提醒是用户的明确选择，不必守候。
    if changed > 0 && action == "auto_execute" {
        cleanup_log::note_target_change(&app, &target, "auto")?;
    }
    Ok(changed)
}

/// 「跑过但没删到东西」的出口：把门槛压到当前占用之下，让下一次一定越线。
///
/// 门槛该给多少取决于**此刻**的占用，而占用只有后端量得准；让用户自己去规则页
/// 填数字，等于把「差多少才够」这道计算丢给他，填高了下一轮还是跳过。
#[derive(Debug, Clone, serde::Serialize)]
pub struct ThresholdRelaxResult {
    /// 真被改到的规则条数。
    pub rules: usize,
    /// 现在的占用。
    pub used: i64,
    /// 原来的门槛（多条取最小）。
    pub from: i64,
    /// 新门槛。
    pub to: i64,
}

#[tauri::command]
pub fn cleanup_target_threshold_relax(
    app: AppHandle,
    target: String,
) -> Result<Option<ThresholdRelaxResult>, String> {
    let used = target_used(&app, &target);
    if used < 0 {
        return Err("这次量不到它现在的占用，等一轮巡检后再试".into());
    }
    let rules = settings::load_settings(&app).rules;
    let current = rules
        .iter()
        .filter(|r| r.target == target)
        .filter_map(|r| r.threshold_bytes)
        .min();
    // `None` 是结论，不是失败：占用本来就是 0，或门槛早就在占用之下——
    // 这两种情况降门槛也没用，问题不在这儿，界面要说这句话而不是给个假成功。
    let Some(to) = cleanup_log::relaxed_threshold(used, current) else {
        return Ok(None);
    };
    let changed = settings::set_target_threshold(&app, &target, to)?;
    if changed > 0 {
        cleanup_log::note_target_change(&app, &target, "threshold")?;
    }
    Ok(Some(ThresholdRelaxResult {
        rules: changed,
        used,
        from: current.unwrap_or(0),
        to,
    }))
}

/// 采纳「建议门槛」：按这台机器的实际水位把门槛定下来（占用 + 20%）。
///
/// 和 `relax` 的区别：relax 是「已经失败过，强行让它下一次一定响」；这里是
/// 「从来没响过，先把线画在这台机器够得着的地方」。同一条规则只用得上其中一个。
#[tauri::command]
pub fn cleanup_target_threshold_apply(
    app: AppHandle,
    target: String,
) -> Result<Option<ThresholdRelaxResult>, String> {
    let used = target_used(&app, &target);
    if used < 0 {
        return Err("这次量不到它现在的占用，等一轮巡检后再试".into());
    }
    let rules = settings::load_settings(&app).rules;
    let current = rules
        .iter()
        .filter(|r| r.target == target)
        .filter_map(|r| r.threshold_bytes)
        .min();
    // `None` 是结论：这点量本来就不值得清，或者门槛早就在占用之下。
    let Some(to) = cleanup_log::suggested_threshold(used, current) else {
        return Ok(None);
    };
    let changed = settings::set_target_threshold(&app, &target, to)?;
    if changed > 0 {
        cleanup_log::note_target_change(&app, &target, "threshold")?;
    }
    Ok(Some(ThresholdRelaxResult {
        rules: changed,
        used,
        from: current.unwrap_or(0),
        to,
    }))
}

/// 系统占用的**清单**（不含读数）：哪些 id、什么档、能不能删、要不要管理员。
///
/// 规则页与计划页的「清理范围 / 排除项」要在没有扫盘结果时也能把选项画出来——
/// 让前端自己维护一份 15 项的字面量，早晚跟后端长歪。只读，不扫盘。
#[tauri::command]
pub fn system_junk_items() -> Vec<system_junk::JunkItem> {
    system_junk::items()
}

/// 系统级占用：扫一遍系统侧的垃圾目录（更新缓存、传递优化、错误报告、
/// 崩溃转储、Windows.old、预读取）与两个只报的大件（休眠文件、页面文件）。
/// 只读，不改任何东西。
#[tauri::command]
pub fn system_junk_scan() -> system_junk::JunkScan {
    system_junk::scan(is_elevated())
}

/// 按 id 清理选中的系统垃圾。**不可逆**：不进回收站。
///
/// 只收 id、不收路径，路径由后端从系统目录推出——能传任意路径的清理接口
/// 早晚会被拿去删别的东西。没提权时需管理员的项整项跳过并如实回报，
/// 不报成失败（那是前提不满足，不是删不掉）。
#[tauri::command]
/// 真删一批并记账。手动勾选与「一次清掉谨慎项」走同一条，免得两处各写一份
/// 台账口径——记错一处，体检行的「上次清了什么」就会和流水对不上。
fn purge_and_record(
    app: &AppHandle,
    ids: Vec<String>,
) -> Result<system_junk::PurgeReport, String> {
    let report = system_junk::delete(&ids, is_elevated())?;
    // 台账是唯一的流水页：这里清了不记账，成效卡上看不见，用户就会以为
    // 「这页的清理没进总账」。计划路径由 execute_with 走 record_run，页面上
    // 手动点的这一下必须自己记。
    let cleanable_left = report.scan.cleanable;
    // 这一下清掉的东西要按风险档分开报：手动清一次很可能只清了安全档，
    // 也可能真把谨慎档动了——两者写成一个「删除 N 项」，体检行就分不清
    // 「谨慎档清过没有」，用户点完出口回来也看不出效果。
    let mut careful = cleanup_log::CarefulClear::default();
    for outcome in &report.outcomes {
        if system_junk::risk_of(&outcome.id) == Some(system_junk::RISK_CAREFUL) {
            careful.bytes += outcome.bytes as i64;
            careful.items += 1;
            careful.ids.push(outcome.id.clone());
        }
    }
    let mut note = format!(
        "删除 {} 项、{} 个条目",
        report.outcomes.len(),
        report.removed
    );
    if careful.items > 0 {
        note.push_str(&format!(
            "，其中谨慎档 {} 项 {}",
            careful.items,
            human_bytes(careful.bytes)
        ));
    }
    if report.failed > 0 {
        note.push_str(&format!("；{} 项没删掉", report.failed));
    }
    if !report.skipped_admin.is_empty() {
        note.push_str(&format!("；{} 项需管理员，跳过", report.skipped_admin.len()));
    }
    note.push_str(&format!(
        "；可清余量 {:.1} MB",
        cleanable_left as f64 / 1024.0 / 1024.0
    ));
    if careful.items > 0 {
        cleanup_log::record_manual_junk(
            app,
            "system_junk",
            report.freed as i64,
            true,
            &note,
            careful,
        );
    } else {
        cleanup_log::record_one(app, "system_junk", report.freed as i64, true, &note);
    }
    Ok(report)
}

/// 按 id 清理（界面点的那一下）。
#[tauri::command]
pub fn system_junk_delete(
    app: AppHandle,
    ids: Vec<String>,
) -> Result<system_junk::PurgeReport, String> {
    purge_and_record(&app, ids)
}

/// 提权后跑的那一下：这一批谨慎项已经在原进程里给用户看过，这里只管删。
///
/// 非 command——它由启动钩子（`--careful-batch`）调，不带界面返回值。
pub fn run_careful_batch(app: &AppHandle) -> Result<system_junk::PurgeReport, String> {
    let scan = system_junk::scan_cached(is_elevated());
    let batch = system_junk::careful_batch(&scan, &widest_junk_grant(app));
    if batch.ids.is_empty() {
        return Err("本机没有可清的谨慎项".into());
    }
    purge_and_record(app, batch.ids)
}

/// 体检行「一次清掉谨慎项」要删的那一批：项、体积、要不要管理员。
///
/// 只读，不动任何文件。界面拿它先摆一句「会删 9 项、446.7 MB」，用户点头才真删；
/// 不先给这一批，用户就得跳去系统占用页自己找自己勾。
#[tauri::command]
pub fn cleanup_careful_batch(
    app: AppHandle,
    target: String,
    plan_id: Option<String>,
) -> system_junk::CarefulBatch {
    if target != "system_junk" {
        // 别的目标没有分档：谨慎档这个概念只存在于系统占用。
        return system_junk::CarefulBatch::default();
    }
    let scan = system_junk::scan_cached(is_elevated());
    // 从某条计划点进来的，就按那条计划自己的范围与排除项算：计划点名不动的项，
    // 不能因为它坐在「清理计划」页上就被当成可清。找不到这条计划时退回最宽授权，
    // 而不是悄悄给一份空的、让人以为没东西可清。
    let grant = plan_id
        .and_then(|id| {
            crate::modules::cleanup_plan::list(&app)
                .into_iter()
                .find(|p| p.id == id)
        })
        .map(|plan| {
            system_junk::Grant::new(plan.junk_scope.as_deref(), Some(&plan.junk_exclude))
        })
        .unwrap_or_else(|| widest_junk_grant(&app));
    system_junk::careful_batch(&scan, &grant)
}
/// 体检行「一次清掉谨慎项」的提权路。
///
/// 本机这九项里能删的那几项（CBS 日志、Windows\Temp、DISM 日志）全在系统目录下，
/// 不提权点下去只会一项项跳过——「说有 446 MB，结果删了 0 字节」。所以全都要
/// 管理员时不再假装能删，直接走这条：UAC 一次，提权后的进程带 `--careful-batch`
/// 起来自己删；不装服务、不留常驻任务。
#[tauri::command]
pub async fn cleanup_careful_batch_admin(app: AppHandle) -> Result<ElevationResult, String> {
    if is_elevated() {
        let handle = app.clone();
        run_blocking(move || run_careful_batch(&handle).map(|_| ())).await?;
        return Ok(ElevationResult { elevated: true });
    }
    let elevated = run_blocking(|| launch_elevated_with(&["--careful-batch".to_string()])).await?;
    if elevated {
        app.exit(0);
    }
    Ok(ElevationResult { elevated })
}
/// 流水文案里给人看的体积，只用于 `note`，不参与任何判断。
fn human_bytes(bytes: i64) -> String {
    let b = bytes.max(0) as f64;
    if b >= 1024.0 * 1024.0 * 1024.0 {
        format!("{:.1} GB", b / 1024.0 / 1024.0 / 1024.0)
    } else if b >= 1024.0 * 1024.0 {
        format!("{:.1} MB", b / 1024.0 / 1024.0)
    } else if b >= 1024.0 {
        format!("{:.1} KB", b / 1024.0)
    } else {
        format!("{b:.0} B")
    }
}

/// 后台心跳：调度线程还活着吗、上次动是什么时候。///
/// 体检表里每一行「一直没跑」都在假定后台是在跑的。这个命令就是那个前提本身，
/// 单独给，让界面能把它摆在所有行之上——前提不成立时，下面的逐行结论全都没意义。
#[tauri::command]
pub fn cleanup_scheduler_health(app: AppHandle) -> crate::core::heartbeat::Health {
    crate::core::heartbeat::health(&app)
}

/// 回执说「这一下没生效」，用户选择不再等：把这个目标下的规则全停用，
/// 并撤掉守候。只看停用、不撤守候的话，那行会继续挂着「N 天没动手」的旧回执，
/// 而配置已经被关掉——界面在报一件已经不存在的事。
#[tauri::command]
pub fn cleanup_target_rules_off(app: AppHandle, target: String) -> Result<usize, String> {
    let changed = settings::set_target_rules_enabled(&app, &target, false)?;
    cleanup_log::clear_watch(&app, &target)?;
    Ok(changed)
}

/// 「现在清一次」动手前的预览：这一档到底会删哪些项、能腾多少、哪些要管理员。
///
/// 体检行那个按钮在系统占用上会清到「最宽启用规则」的档位，可能包含谨慎项
/// （CBS 日志、Windows.old、预读取）。这些项一旦被点掉是不可逆的，光靠一个
/// 红色按钮不够：得先把清单摆出来，用户点头了再动。
#[derive(Debug, Clone, serde::Serialize)]
pub struct RunNowPreview {
    pub target: String,
    /// 实际会用的范围（`safe` / `safe_careful`）。
    pub scope: String,
    pub excluded: Vec<String>,
    /// 会被动的项，按清单顺序。
    pub ids: Vec<String>,
    /// 其中属于谨慎档、值得单独点出来的那些。
    pub cautious: Vec<String>,
    pub bytes: i64,
    /// 需管理员而当前没提权、读不出来的项数（0 不是「没有」，是「看不见」）。
    pub unknown: usize,
    /// 需管理员、未提权时会被整项跳过的条数。
    pub needs_admin: usize,
}

/// 只有系统占用需要预览：别的目标是一个动作对应一个目录，删多删少用户心里有数。
#[tauri::command]
pub fn cleanup_target_run_preview(app: AppHandle, target: String) -> Option<RunNowPreview> {
    if target != "system_junk" {
        return None;
    }
    let grant = widest_junk_grant(&app);
    Some(junk_preview(&grant, &target))
}

/// 回执行「现在跑一次」的结果。
#[derive(Debug, Clone, serde::Serialize)]
pub struct RunNowResult {
    pub freed: i64,
    pub removed: i64,
    /// 没能处理掉的项数（被占用删不掉的），0 表示干净收工。
    pub locked: i64,
    pub note: String,
}

/// 回执行「现在跑一次」：不等调度周期，当场真清一次并记账。
///
/// 为什么这一跳重要：回执刚说完「N 天没动手」，再让用户等下一个周期去验证同一个
/// 东西，等于把「到底行不行」又推后一天。手动跑一次，成败立刻进流水，回执当场结案。
#[tauri::command]
pub async fn cleanup_target_run_now(
    app: AppHandle,
    target: String,
    scope: Option<String>,
    exclude: Option<Vec<String>>,
) -> Result<RunNowResult, String> {
    match target.as_str() {
        "recycle_bin" => {
            let res = empty_recycle_bin(app, None).await?;
            Ok(RunNowResult {
                freed: res.freed_bytes,
                removed: res.freed_items,
                locked: 0,
                note: if res.partial {
                    format!(
                        "清空 {} 项；{} 没清成（多半被安全软件拦了）",
                        res.freed_items,
                        res.blocked_drives.join("、")
                    )
                } else {
                    format!("清空 {} 项", res.freed_items)
                },
            })
        }
        "thumbnail_cache" => {
            let res = cleanup_thumbnail_cache(app).await?;
            Ok(RunNowResult {
                freed: res.freed_bytes,
                removed: res.removed_count as i64,
                locked: res.locked_names.len() as i64,
                note: format!(
                    "删 {} 个，占用中 {} 个",
                    res.removed_count,
                    res.locked_names.len()
                ),
            })
        }
        "temp_files" => {
            let res = cleanup_temp_files(app).await?;
            Ok(RunNowResult {
                freed: res.freed_bytes,
                removed: res.removed_count as i64,
                locked: res.locked_count as i64,
                note: format!(
                    "删 {} 个，占用中 {} 个，太新跳过 {} 个",
                    res.removed_count, res.locked_count, res.skipped_age
                ),
            })
        }
        // 系统占用：按**这个目标下最宽的那条启用规则的授权**清（范围 + 排除项）。
        // 体检行是按目标给的按钮，尺子已经是「最宽规则的读数」；剪刀就得是同一把，
        // 否则按钮报 457 MB、点下去只清 13 MB。真的没有规则时退回安全档。
        // 没提权时需要管理员的那几项会被跳过，这里如实回报，不假装清过。
        "system_junk" => {
            let allowed = widest_junk_grant(&app);
            // 「最宽启用规则的授权」是这一行的上限。界面若把预览里看过的范围带回来，
            // 就按那份清（用户点头的是那一份，不是此刻可能已经改过的配置）；
            // 但只许窄不许宽——参数来自前端，不验就等于把范围交给了字符串。
            let grant = match scope.as_deref() {
                Some(s) => system_junk::Grant::new(Some(s), exclude.as_ref()),
                None => allowed.clone(),
            };
            if !grant.within(&allowed) {
                return Err("这次要清的范围比规则里授权的更宽，请重新看一眼再确认".to_string());
            }
            if grant.is_empty() {
                return Err("这条范围没有可清的项（都被排除了）".to_string());
            }
            let done = grant.clean(is_elevated());
            system_junk::invalidate();
            let skipped = done.skipped_admin.len() as i64;
            if done.touched.is_empty() {
                return Err(if skipped > 0 {
                    format!(
                        "{} 档 {skipped} 项都需要管理员，未提权这一轮什么都没删",
                        grant.describe()
                    )
                } else {
                    "系统占用没有可清的项".to_string()
                });
            }
            let note = if skipped > 0 {
                format!(
                    "范围 {}：删 {} 项 / {} 个条目，需管理员跳过 {} 项",
                    grant.describe(),
                    done.touched.len(),
                    done.removed,
                    skipped
                )
            } else {
                format!(
                    "范围 {}：删 {} 项 / {} 个条目",
                    grant.describe(),
                    done.touched.len(),
                    done.removed
                )
            };
            cleanup_log::record_one(&app, "system_junk", done.freed as i64, true, &note);
            Ok(RunNowResult {
                freed: done.freed as i64,
                removed: done.removed as i64,
                locked: done.failed as i64,
                note,
            })
        }
        other => Err(format!("{other} 没有可以当场跑一次的清理动作")),
    }
}

/// 导出 CSV：选路径用原生保存对话框，写入在阻塞线程里跑。
#[tauri::command]
pub async fn cleanup_log_export(app: AppHandle, days: Option<u32>) -> Result<Option<String>, String> {
    use tauri_plugin_dialog::DialogExt;

    let dialog_app = app.clone();
    let picked = tauri::async_runtime::spawn_blocking(move || {
        dialog_app.dialog()
            .file()
            .set_title("导出清理台账")
            .set_file_name("dockio-cleanup-log.csv")
            .add_filter("CSV", &["csv"])
            .blocking_save_file()
    })
    .await
    .map_err(|err| format!("save dialog failed: {err}"))?;

    let Some(picked) = picked else {
        return Ok(None);
    };
    let mut path = picked.as_path().map(|p| p.to_path_buf()).ok_or("无效路径")?;
    if path.extension().is_none() {
        path.set_extension("csv");
    }
    let target = path.display().to_string();
    run_blocking(move || {
        cleanup_log::export_csv(&app, days.unwrap_or(30), &target).map(|written| Some(written))
    })
    .await
}
