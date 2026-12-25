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
    // 本机验收时用 DOCKIO_UPDATE_BASE 指向本地 http 目录；签名仍然生效，
    // 换源换不掉包体，所以这个开关不降低安全性。
    let base = std::env::var("DOCKIO_UPDATE_BASE").unwrap_or_else(|_| DEFAULT_BASE.to_string());
    Ok(format!(
        "{}/{}/latest-{}.json",
        base.trim_end_matches('/'),
        channel,
        channel
    ))
}

fn build(app: &AppHandle, channel: &str) -> Result<tauri_plugin_updater::Updater, String> {
    let url = tauri::Url::parse(&endpoint(channel)?).map_err(|e| format!("更新地址不合法：{e}"))?;
    app.updater_builder()
        .endpoints(vec![url])
        .map_err(|e| format!("更新地址不合法：{e}"))?
        .build()
        .map_err(|e| e.to_string())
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
    let updater = build(&app, &channel)?;
    let found = updater.check().await.map_err(|e| e.to_string())?;
    Ok(found.map(|u| UpdateInfo {
        version: u.version.to_string(),
        current_version: u.current_version.to_string(),
        notes: u.body.clone(),
        date: u.date.map(|d| d.to_string()),
        channel,
    }))
}

/// 下载并安装目标通道的最新包。成功后由安装器接管并重启本进程，返回值只用于
/// 覆盖"中途失败"的情形。
#[tauri::command]
pub async fn update_install(app: AppHandle, channel: String) -> Result<(), String> {
    let updater = build(&app, &channel)?;
    let Some(update) = updater.check().await.map_err(|e| e.to_string())? else {
        return Err("已是最新版本".into());
    };

    let chunk_handle = app.clone();
    let finish_handle = app.clone();
    let mut downloaded: u64 = 0;

    update
        .download_and_install(
            move |chunk_len, total| {
                downloaded += chunk_len as u64;
                let _ = chunk_handle.emit(
                    EVENT_PROGRESS,
                    Progress {
                        phase: "downloading",
                        downloaded,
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
        .await
        .map_err(|e| e.to_string())?;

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
}
