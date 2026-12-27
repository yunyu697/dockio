//! 更新通道：发布侧四条（alpha / beta / rc / stable），客户端两个开关
//! （测试版 test / 正式版 stable）。
//!
//! 发布侧每条通道是一个固定 tag 的 GitHub Release，资产名 `latest-<channel>.json`；
//! 预发布发布时会同步把同一份清单镜像到 `test`，所以订阅"测试版"的客户端永远
//! 拿到最近一次预发布，订阅"正式版"的只拿 stable。规则见 `docs/updates.md`。
//!
//! 包体签名由 tauri-plugin-updater 强制校验：公钥写在 `tauri.conf.json` 的
//! `plugins.updater.pubkey`，私钥只在本机 `D:\dockio-keys`，丢了就无法再给已
//! 发的版本推更新（老客户端只认旧公钥）。

use serde::Serialize;
use tauri::{AppHandle, Emitter};
use tauri_plugin_updater::UpdaterExt;

/// 默认发布源。改这一处就能换源（镜像、自建服务器），清单里的包地址同样是
/// 绝对 URL，换源时两边一起改。
const DEFAULT_BASE: &str = "https://github.com/yunyu697/dockio/releases/download";

/// 客户端可见的两条订阅线。发布侧仍然按 alpha / beta / rc / stable 四条通道
/// 归档，预发布三条在发布时同步镜像到 `test`，所以客户端只需要一个开关：
/// 测试版还是正式版。
pub const CHANNELS: [&str; 2] = ["test", "stable"];

const EVENT_PROGRESS: &str = "update://progress";

/// 检查更新的阶段心跳（`update://check`）：前端据此把「正在连通道…」写成带秒数的
/// 一句话，而不是让按钮一直转。
const EVENT_CHECK: &str = "update://check";

/// 检查更新必须收口的时限。插件 `UpdaterBuilder::timeout` 默认**不设超时**
/// （见 tauri-plugin-updater 2.14 `sets the timeout… When it is not set, the
/// requests do not time out`），这是「点了要等 12 秒、断网就一直转」的根因。
const CHECK_TIMEOUT_SECS: u64 = 20;

/// 外层兜底比插件自身超时多 2 秒：插件先响，外层只在插件没按时回来时收口。
const CHECK_OUTER_SECS: u64 = CHECK_TIMEOUT_SECS + 2;

/// 下载安装是另一件事：28 MB 的包在慢网要几分钟，20 秒的检查超时不能套在它身上，
/// 否则更新永远装不完。
const INSTALL_TIMEOUT_SECS: u64 = 600;

/// 超过这个耗时就不再只说「正在检查」，改口「网络慢，还在等」。
const SLOW_AFTER_MS: u64 = 8_000;

/// 由版本号推出订阅线：预发布（Alpha / Beta / RC）都算 `test`，正式版才是
/// `stable`。发布侧的逐级通道归档由 `scripts/version.py channel` 负责。
pub fn channel_of(version: &str) -> &'static str {
    let v = version.to_ascii_lowercase();
    if v.contains("-alpha") || v.contains("-beta") || v.contains("-rc") {
        "test"
    } else {
        "stable"
    }
}

/// 当前这份二进制默认订阅哪条线：预发布构建默认测试版，正式版默认正式版。
pub fn build_channel() -> &'static str {
    channel_of(env!("CARGO_PKG_VERSION"))
}

fn endpoint(channel: &str) -> Result<String, String> {
    if !CHANNELS.contains(&channel) {
        return Err(format!("未知更新通道：{channel}"));
    }
    // 本机验收可把地址指到 https 端点或镜像；**http 会被插件直接拒**
    // （`InsecureTransportProtocol`：The configured updater endpoint must use a
    // secure protocol），这一点 `docs/updates.md` §3 已写明，注释曾经写成
    // 「指向本地 http 目录」，照着做的人会以为通道坏了。
    // 签名仍然生效，换源换不掉包体，所以这个开关不降低安全性。
    let base = std::env::var("DOCKIO_UPDATE_BASE").unwrap_or_else(|_| DEFAULT_BASE.to_string());
    Ok(format!(
        "{}/{}/latest-{}.json",
        base.trim_end_matches('/'),
        channel,
        channel
    ))
}

fn build(app: &AppHandle, channel: &str, timeout_secs: u64) -> Result<tauri_plugin_updater::Updater, String> {
    let url = tauri::Url::parse(&endpoint(channel)?).map_err(|e| format!("更新地址不合法：{e}"))?;
    app.updater_builder()
        .endpoints(vec![url])
        .map_err(|e| format!("更新地址不合法：{e}"))?
        .timeout(std::time::Duration::from_secs(timeout_secs))
        .build()
        .map_err(|e| e.to_string())
}

/// 下载阶段失败的码：`update_failed_download:<已下字节>:<总字节|0>:<插件原文>`。
///
/// 只有一句「更新失败」对用户没用——28 MB 的包在 GitHub 上断了是常事，用户要知道
/// 断在哪、重试是不是从头来。数字由后端给，因为只有后端看得到下载回调的累计；
/// 前端只负责译成人话。原文可能自带冒号，所以三段定死、其余全归原文。
fn download_failure_code(downloaded: u64, total: u64, msg: &str) -> String {
    format!("update_failed_download:{downloaded}:{total}:{msg}")
}

/// 把插件错误压成前端能翻成人话的稳定码。原文只留在 `update_failed:` 后面的兜底里：
/// 界面上出现 `reqwest error (builder)` 这种串对用户没有意义，但完全丢掉又查不下去。
fn classify_check_error(e: &tauri_plugin_updater::Error) -> String {
    use tauri_plugin_updater::Error as E;
    match e {
        E::Reqwest(err) if err.is_timeout() => "update_timeout".into(),
        E::Reqwest(_) | E::Network(_) => "update_offline".into(),
        E::ReleaseNotFound => "update_manifest_missing".into(),
        E::Serialization(_) | E::InvalidUpdaterFormat => "update_manifest_bad".into(),
        other => format!("update_failed:{other}"),
    }
}

/// 通道预检的时限：只发一次 GET 只为拿状态码，不解析正文。比检查超时短——
/// 这一步只在检查失败之后才做，用户已经等过一轮了。调用方还要再按「检查还剩多少
/// 预算」把它夹一次（见 `refine_code`）：`检查 20 s + 复核 8 s` 会让「20 秒内
/// 收口」这条出口在数上不成立。
const PROBE_TIMEOUT_SECS: u64 = 8;

/// 复核至少给这么多时间：再短就只是把「超时」换个说法，拿不到状态码。
const PROBE_MIN_SECS: u64 = 2;

/// 非 2xx 的状态码 → 稳定码。插件对非 2xx 只写日志、不把状态码带出来，最后统一
/// 报 `ReleaseNotFound`（tauri-plugin-updater 2.14 `updater.rs:641` 起那段），
/// 所以「服务端 503」与「这个版本还没发」在插件层是同一种错误。分开它们：
/// - 404 / 410：清单确实没有 → `update_manifest_missing`
/// - 403 / 429 / 5xx：服务端拒绝或忙（GitHub 限额用尽是 403）→ `update_channel_busy:<status>`
/// - 其它 4xx：地址配错一类 → `update_channel_status:<status>`
fn channel_status_code(status: u16) -> String {
    match status {
        404 | 410 => "update_manifest_missing".to_string(),
        403 | 429 | 500..=599 => format!("update_channel_busy:{status}"),
        _ => format!("update_channel_status:{status}"),
    }
}

/// 自己发请求要先有 TLS provider。插件在第一次 check 时才装（`updater.rs:579`），
/// 而预检可能先跑（失败复核），所以这里也兜一次；装过就是无操作。
///
/// 用的是 ring——与插件同一个 provider。rustls 0.23 把 ring 标了 deprecated
/// （理由是它不支持后量子算法），但一个进程只能装一套 provider：插件装的是 ring，
/// 这里跟着装 aws-lc-rs 只会两边打架，取舍写在这里而不是把警告按掉当没看见。
#[allow(deprecated)]
fn ensure_crypto_provider() {
    if rustls::crypto::CryptoProvider::get_default().is_none() {
        let _ = rustls::crypto::ring::default_provider().install_default();
    }
}

/// 复核一次清单地址的状态码。只在插件报 `ReleaseNotFound` 之后调用，正常路径
/// 不付这次往返。`budget` 是这次复核能用的秒数（由检查的剩余预算夹出来）。
async fn probe_manifest_status(url: &str, budget: u64) -> Result<u16, String> {
    ensure_crypto_provider();
    let secs = budget.clamp(PROBE_MIN_SECS, PROBE_TIMEOUT_SECS);
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(secs))
        .build()
        .map_err(|_| "update_offline".to_string())?;
    let res = match client.get(url).send().await {
        Ok(r) => r,
        Err(e) if e.is_timeout() => return Err("update_timeout".into()),
        Err(_) => return Err("update_offline".into()),
    };
    let status = res.status().as_u16();
    if (200..300).contains(&status) {
        Ok(status)
    } else {
        Err(channel_status_code(status))
    }
}

/// 插件说「没清单」之后再问一次「到底为什么」：拿到的码比 missing 更具体就采信。
/// 2xx 却没有清单，说明正文不是合法清单（CDN 的 HTML 错误页也可能给 200）。
async fn refine_missing(url: &str, budget: u64) -> String {
    match probe_manifest_status(url, budget).await {
        Ok(204) => "update_manifest_missing".into(),
        Ok(_) => "update_manifest_bad".into(),
        Err(code) => code,
    }
}

/// 只有「没清单」这一个码需要复核；其它码直接返回，不额外花一次往返。
/// `budget` 是检查剩下的秒数：复核不能把「20 秒内收口」这条出口拖垮。
async fn refine_code(channel: &str, code: String, budget: u64) -> String {
    if code != "update_manifest_missing" {
        return code;
    }
    match endpoint(channel) {
        Ok(url) => refine_missing(&url, budget).await,
        Err(_) => code,
    }
}

/// 检查更新时的心跳：`phase` 只有 connecting / slow 两档，`done` 表示本轮收口。
#[derive(Clone, Serialize)]
pub struct CheckProgress {
    pub phase: &'static str,
    pub elapsed_ms: u64,
}

/// 清单的发布时间按契约给 RFC3339。`time::OffsetDateTime` 的 Display 是
/// 「2026-12-28 0:12:00.0 +00:00:00」——前端的 `new Date()` 解析不了，
/// 会原样把这段显示到界面上（5.5.1 机侧第一次取证就撞到了）。
fn iso_date(d: time::OffsetDateTime) -> String {
    use time::format_description::well_known::Rfc3339;
    d.format(&Rfc3339).unwrap_or_else(|_| d.to_string())
}

#[derive(Debug, Serialize)]
pub struct UpdateInfo {
    /// 清单里的目标版本，例如 `1.0.8-Alpha9`。
    pub version: String,
    /// 当前运行的版本。
    pub current_version: String,
    pub notes: Option<String>,
    /// ISO-8601 发布时间，清单没写就是 None。
    pub date: Option<String>,
    pub channel: String,
}

/// 当前这份二进制的版本与所属通道。设置页用它显示版本号，并在用户没选过
/// 通道时给出默认订阅（装 Alpha 就默认订 alpha）。
#[derive(Debug, Serialize)]
pub struct BuildInfo {
    pub version: String,
    pub channel: String,
}

#[tauri::command]
pub fn app_build_info() -> BuildInfo {
    BuildInfo {
        version: env!("CARGO_PKG_VERSION").to_string(),
        channel: build_channel().to_string(),
    }
}

#[derive(Clone, Serialize)]
struct Progress {
    /// downloading | installing
    phase: &'static str,
    downloaded: u64,
    /// 服务端没给 Content-Length 时为 None。
    total: Option<u64>,
}

/// 检查目标通道有没有比当前运行的版本更新的包。已是最新返回 None。
#[tauri::command]
pub async fn update_check(app: AppHandle, channel: String) -> Result<Option<UpdateInfo>, String> {
    let updater = build(&app, &channel, CHECK_TIMEOUT_SECS)?;
    let started = std::time::Instant::now();
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));

    // 心跳：先把「正在连通道」交出去，之后每 500 ms 刷新一次耗时。
    {
        let app2 = app.clone();
        let stop2 = stop.clone();
        tauri::async_runtime::spawn(async move {
            loop {
                tokio::time::sleep(std::time::Duration::from_millis(500)).await;
                if stop2.load(std::sync::atomic::Ordering::Relaxed) {
                    break;
                }
                let ms = started.elapsed().as_millis() as u64;
                let phase = if ms >= SLOW_AFTER_MS { "slow" } else { "connecting" };
                let _ = app2.emit(EVENT_CHECK, CheckProgress { phase, elapsed_ms: ms });
            }
        });
    }
    let _ = app.emit(
        EVENT_CHECK,
        CheckProgress {
            phase: "connecting",
            elapsed_ms: 0,
        },
    );

    let outcome = tokio::time::timeout(
        std::time::Duration::from_secs(CHECK_OUTER_SECS),
        updater.check(),
    )
    .await;
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    let elapsed_ms = started.elapsed().as_millis() as u64;
    let _ = app.emit(
        EVENT_CHECK,
        CheckProgress {
            phase: "done",
            elapsed_ms,
        },
    );

    let found = match outcome {
        Err(_) => return Err("update_timeout".into()),
        // 插件把 404 与 5xx 压成同一句，所以「没清单」要去复核一次状态码，
        // 免得把服务端 503 说成「还没发到这个版本」。复核的预算取检查剩余时间。
        Ok(Err(e)) => {
            let budget = CHECK_OUTER_SECS.saturating_sub(started.elapsed().as_secs());
            return Err(refine_code(&channel, classify_check_error(&e), budget).await);
        }
        Ok(Ok(found)) => found,
    };
    Ok(found.map(|u| UpdateInfo {
        version: u.version.to_string(),
        current_version: u.current_version.to_string(),
        notes: u.body.clone(),
        // 契约是 RFC3339（见 `iso_date`）。
        date: u.date.map(iso_date),
        channel,
    }))
}

/// 下载并安装目标通道的最新包。成功后由安装器接管并重启本进程，返回值只用于
/// 覆盖"中途失败"的情形。
#[tauri::command]
pub async fn update_install(app: AppHandle, channel: String) -> Result<(), String> {
    let updater = build(&app, &channel, INSTALL_TIMEOUT_SECS)?;
    // 连清单都读不到时，码要和「检查更新」是同一套——否则用户在两个按钮上看到
    // 两种说法，还以为是两条链路。
    let checked = match updater.check().await {
        Ok(v) => v,
        // 装机链路的检查没有「已等多久」可言，复核直接给满预算。
        Err(e) => return Err(refine_code(&channel, classify_check_error(&e), PROBE_TIMEOUT_SECS).await),
    };
    let Some(update) = checked else {
        return Err("已是最新版本".into());
    };

    let chunk_handle = app.clone();
    let finish_handle = app.clone();
    // 下载回调是 `FnMut` 闭包，累计值必须能被回调之外读到（失败时要报断点），
    // 所以放原子量而不是普通局部变量。
    let done = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
    let total_seen = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
    let done_cb = done.clone();
    let total_cb = total_seen.clone();

    let outcome = update
        .download_and_install(
            move |chunk_len, total| {
                let now = done_cb.fetch_add(chunk_len as u64, std::sync::atomic::Ordering::Relaxed)
                    + chunk_len as u64;
                if let Some(t) = total {
                    total_cb.store(t, std::sync::atomic::Ordering::Relaxed);
                }
                let _ = chunk_handle.emit(
                    EVENT_PROGRESS,
                    Progress {
                        phase: "downloading",
                        downloaded: now,
                        total,
                    },
                );
            },
            move || {
                let _ = finish_handle.emit(
                    EVENT_PROGRESS,
                    Progress {
                        phase: "installing",
                        downloaded: 0,
                        total: None,
                    },
                );
                // 交接必须先落盘，再交给安装器。
                //
                // `.await` 之后那几行**跑不到**：插件在 install 阶段会走
                // `on_before_exit` 钩子并 spawn 安装器（真机日志：
                // `Executing updater "...installer.exe" /P /UPDATE /R /ARGS`），
                // 安装器随即结束本进程，回来的代码已经没有执行者。
                // 于是「装完更新交接上来的那一份」被记成手动打开——2026-12-25 的
                // 2.0.0 真机验收就是这么挂的：日志有 Executing updater、没有 update 行。
                //
                // 下载完成到安装开始之间这个回调是最后一个还归我们执行的时机，
                // 三项副作用只能放这里：
                //   1) 环境变量：本进程自己 re-exec 时新进程才继承得到；
                //   2) 落盘标记：安装器是独立进程，继承不到环境变量，只能靠文件；
                //   3) 旧进程的退场记账：要写成 update，而不是留一块没有收尾的 R。
                std::env::set_var("DOCKIO_HANDOFF", "1");
                crate::modules::single_instance::mark_update_handoff();
                crate::modules::single_instance::note_exit(
                    crate::modules::single_instance::ExitKind::Update,
                );
            },
        )
        .await;

    if let Err(e) = outcome {
        // 失败时必须说清「断在哪」，所以带上回调累计到的字节与总长（服务端没给就是 0）。
        return Err(download_failure_code(
            done.load(std::sync::atomic::Ordering::Relaxed),
            total_seen.load(std::sync::atomic::Ordering::Relaxed),
            &e.to_string(),
        ));
    }

    // 正常路径到不了这里：安装器已经把本进程结束掉了，新版本由安装器拉起。
    // 留着是为了「安装器没结束我们」的分支——那种情况下也得把控制权交出去。
    app.restart();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prerelease_versions_share_the_test_line() {
        assert_eq!(channel_of("1.0.8-Alpha9"), "test");
        assert_eq!(channel_of("1.0.8-Beta1"), "test");
        assert_eq!(channel_of("1.0.8-RC2"), "test");
        assert_eq!(channel_of("1.0.8"), "stable");
    }

    #[test]
    fn endpoint_is_per_channel_manifest() {
        let url = endpoint("test").expect("test is a channel");
        assert!(url.ends_with("/test/latest-test.json"), "{url}");
        assert!(endpoint("alpha").is_err());
    }

    /// 界面要翻成人话的只有这几个码；认不出的必须留原文，不许悄悄说「检查失败」。
    #[test]
    fn check_errors_carry_a_stable_code() {
        use tauri_plugin_updater::Error as E;
        assert_eq!(
            classify_check_error(&E::ReleaseNotFound),
            "update_manifest_missing"
        );
        assert_eq!(
            classify_check_error(&E::InvalidUpdaterFormat),
            "update_manifest_bad"
        );
        assert_eq!(
            classify_check_error(&E::Network("dns lookup failed".into())),
            "update_offline"
        );
        assert!(
            classify_check_error(&E::AuthenticationFailed).starts_with("update_failed:"),
            "认不出的错误必须带原文"
        );
    }

    /// 清单发布时间必须是 RFC3339：`time` 的 Display 带空格分隔与 `+00:00:00`，
    /// 前端 `new Date()` 解析不了会原样显示到界面上。
    #[test]
    fn manifest_date_is_rfc3339() {
        let d = time::OffsetDateTime::from_unix_timestamp(1_800_000_000).expect("valid stamp");
        let s = iso_date(d);
        assert!(!s.contains(' '), "{s}");
        assert!(s.contains('T'), "{s}");
        assert!(s.ends_with('Z') || s.ends_with("+00:00"), "{s}");
    }

    /// 状态码要分得清「没发到这个版本」与「服务端忙」：插件把两者压成同一句，
    /// 界面就会把 503 说成「还没发到这个版本」，指错方向。
    #[test]
    fn channel_status_splits_missing_from_busy() {
        assert_eq!(channel_status_code(404), "update_manifest_missing");
        assert_eq!(channel_status_code(410), "update_manifest_missing");
        assert_eq!(channel_status_code(503), "update_channel_busy:503");
        assert_eq!(channel_status_code(502), "update_channel_busy:502");
        assert_eq!(channel_status_code(429), "update_channel_busy:429");
        // GitHub 限额用尽是 403，不是 404。
        assert_eq!(channel_status_code(403), "update_channel_busy:403");
        assert_eq!(channel_status_code(401), "update_channel_status:401");
    }

    /// 下载失败的码必须同时带出「断点」与「总量」：只给一句话，用户没法判断
    /// 是网慢还是包坏了，也不知道重试会不会从头再来。
    #[test]
    fn download_failure_carries_the_break_point() {
        let code = download_failure_code(9_437_184, 28_505_466, "reqwest error: connection reset");
        let parts: Vec<&str> = code.splitn(4, ':').collect();
        assert_eq!(parts.len(), 4, "{code}");
        assert_eq!(parts[0], "update_failed_download");
        assert_eq!(parts[1], "9437184");
        assert_eq!(parts[2], "28505466");
        assert_eq!(parts[3], "reqwest error: connection reset");

        // 服务端没给 Content-Length 时总量记 0，前端据此只说「断在哪」。
        let no_total = download_failure_code(1_024, 0, "boom");
        assert!(no_total.starts_with("update_failed_download:1024:0:"), "{no_total}");
    }

    /// 三段时限的关系是判据本身：外层兜底必须比插件内超时晚，慢档必须早于收口，
    /// 否则「20 s 内给出可重试错误」这条出口在数上就不成立。
    #[test]
    fn check_deadline_beats_the_slow_notice() {
        assert!(CHECK_OUTER_SECS > CHECK_TIMEOUT_SECS);
        assert!(SLOW_AFTER_MS < CHECK_TIMEOUT_SECS * 1000);
        assert!(INSTALL_TIMEOUT_SECS > CHECK_TIMEOUT_SECS * 10);
        // 复核（拿状态码）不能把收口拖到检查时限之外：它要么被夹进剩余预算，
        // 要么自己就比检查短。`PROBE_MIN_SECS` 是「再短就只等于换个说法」的下限。
        assert!(PROBE_TIMEOUT_SECS <= CHECK_TIMEOUT_SECS);
        assert!(PROBE_MIN_SECS <= PROBE_TIMEOUT_SECS);
    }
}
