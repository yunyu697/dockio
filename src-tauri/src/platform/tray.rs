// Application tray icon.
//
// Dockio advertises itself as a resident background utility, so closing the
// main window must not end the process: the window hides, the tray stays, and
// only the tray menu's Quit item actually exits. If the tray cannot be created
// we flip `TRAY_READY` to false so the window keeps its normal close behaviour
// instead of trapping the user in an invisible process.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};

use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem, Submenu};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager};

use crate::modules::sensors;

/// 托盘菜单上一次构建出来的样子。菜单本身只有点开才看得见，界面里没有任何
/// 读数能反映「托盘那栏现在有几条、勾在哪条」，所以每次重建都往
/// `%LOCALAPPDATA%\Dockio\tray-menu.json` 落一份，供对账与报障。
struct MenuEntry {
    id: String,
    label: String,
    checked: bool,
}

/// 菜单为什么是空的：服务没跑 / 服务在跑但没有方案。空菜单不能只留一个空数组，
/// 否则「托盘没跟上」和「本来就没有方案」分不开。
fn empty_detail(state: Option<&sensors::ProfileState>) -> &'static str {
    match state {
        None => "service-unavailable",
        Some(s) if s.profiles.is_empty() => "no-profiles",
        Some(_) => "ok",
    }
}

/// 上一份快照原样给界面：托盘那栏只有点开才看得见，界面上至少要能说清
/// 「现在挂了几条、上次重建成没成」。没有快照不算错误，返回 status=missing。
pub fn snapshot() -> serde_json::Value {
    let Some(path) = snapshot_path() else {
        return serde_json::json!({ "status": "unavailable" });
    };
    match std::fs::read_to_string(&path) {
        Ok(text) => serde_json::from_str(&text)
            .unwrap_or_else(|_| serde_json::json!({ "status": "unreadable" })),
        Err(_) => serde_json::json!({ "status": "missing" }),
    }
}

fn snapshot_path() -> Option<PathBuf> {
    let base = std::env::var_os("LOCALAPPDATA")?;
    Some(PathBuf::from(base).join("Dockio").join("tray-menu.json"))
}

/// 落一份快照。写不进去不影响托盘本身：托盘是功能，快照只是读数。
fn write_snapshot(
    entries: &[MenuEntry],
    source: &str,
    status: &str,
    detail: &str,
    error: Option<&str>,
) {
    let Some(path) = snapshot_path() else { return };
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let stamp = time::OffsetDateTime::now_utc()
        .format(&time::format_description::well_known::Rfc3339)
        .unwrap_or_default();
    let items: Vec<serde_json::Value> = entries
        .iter()
        .map(|e| serde_json::json!({ "id": e.id, "label": e.label, "checked": e.checked }))
        .collect();
    let payload = serde_json::json!({
        "generatedAt": stamp,
        "source": source,
        "status": status,
        "detail": detail,
        "error": error,
        "items": items,
    });
    if let Ok(text) = serde_json::to_string_pretty(&payload) {
        if std::fs::write(&path, text).is_err() {
        }
    }
}

/// 32px tray bitmap, inlined so the tray never depends on a loose file next to
/// the executable. Regenerate with `npx @tauri-apps/cli icon source-icon.svg`
/// followed by a plain downscale of `source-icon.svg` to 32px.
const TRAY_ICON_PNG: &[u8] = include_bytes!("../../icons/tray-32.png");

static TRAY_READY: AtomicBool = AtomicBool::new(false);
static TRAY_ZH: AtomicBool = AtomicBool::new(false);

/// Whether the tray icon exists. The window close handler consults this.
pub fn is_ready() -> bool {
    TRAY_READY.load(Ordering::Relaxed)
}

/// 把主窗口拿出来（托盘点一下、以及第二次启动的合并请求都走这里）。
pub fn show_main(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

/// Create the tray icon and menu. `zh` picks the menu language.
pub fn init(app: &AppHandle, zh: bool) -> tauri::Result<()> {
    TRAY_ZH.store(zh, Ordering::Relaxed);
    let (menu, entries, detail) = match build_menu(app, zh) {
        Ok(v) => v,
        Err(e) => {
            write_snapshot(&[], "init", "error", "menu-build-failed", Some(&e.to_string()));
            return Err(e);
        }
    };

    let mut builder = TrayIconBuilder::with_id("dockio-tray")
        .tooltip("Dockio")
        .menu(&menu)
        // Left click opens the window; the menu belongs on right click.
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| handle_menu(app, event.id().as_ref()))
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                show_main(tray.app_handle());
            }
        });

    // The packaged window icon is a multi-resolution .ico; Windows squashes it
    // into a blurry tray square, so hand the tray a dedicated 32px bitmap and
    // keep the app icon only as a fallback.
    match tauri::image::Image::from_bytes(TRAY_ICON_PNG) {
        Ok(image) => builder = builder.icon(image),
        Err(_) => {
            if let Some(icon) = app.default_window_icon() {
                builder = builder.icon(icon.clone());
            }
        }
    }

    builder.build(app)?;
    TRAY_READY.store(true, Ordering::Relaxed);
    write_snapshot(&entries, "init", "ok", detail, None);
    Ok(())
}

/// 重建盘子（方案增删或启停后由界面叫一次）：托盘里那条「风扇方案」得跟着动。
/// 服务没在跑时这一栏仍会出现，但下面只有一句「控制服务未运行」。
/// 任何一步失败都落进快照：这里原本三处都静默 return，界面全绿而托盘没跟上。
pub fn refresh_curves(app: &AppHandle) {
    if !is_ready() {
        write_snapshot(&[], "refresh", "error", "tray-not-ready", None);
        return;
    }

    let zh = TRAY_ZH.load(Ordering::Relaxed);
    let (menu, entries, detail) = match build_menu(app, zh) {
        Ok(v) => v,
        Err(e) => {
            write_snapshot(&[], "refresh", "error", "menu-build-failed", Some(&e.to_string()));
            return;
        }
    };

    let Some(tray) = app.tray_by_id("dockio-tray") else {
        write_snapshot(&entries, "refresh", "error", "tray-icon-missing", None);
        return;
    };

    match tray.set_menu(Some(menu)) {
        Ok(_) => write_snapshot(&entries, "refresh", "ok", detail, None),
        Err(e) => {
            write_snapshot(&entries, "refresh", "error", "menu-attach-failed", Some(&e.to_string()));
        }
    }
}

fn build_menu(app: &AppHandle, zh: bool) -> tauri::Result<(Menu<tauri::Wry>, Vec<MenuEntry>, &'static str)> {
    let show_label = if zh { "显示主窗口" } else { "Show Dockio" };
    let quit_label = if zh { "退出 Dockio" } else { "Quit Dockio" };
    let profiles_label = if zh { "风扇方案" } else { "Fan profiles" };
    let release_label = if zh { "全部停用（交回 BIOS）" } else { "Stop all (back to BIOS)" };
    let idle_label = if zh { "控制服务未运行" } else { "Control service is not running" };

    let show = MenuItem::with_id(app, "tray-show", show_label, true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "tray-quit", quit_label, true, None::<&str>)?;

    let profiles_menu = Submenu::with_id(app, "tray-profiles", profiles_label, true)?;
    let state = sensors::profile_state().ok();
    let detail = empty_detail(state.as_ref());
    let mut entries: Vec<MenuEntry> = Vec::new();
    match state.as_ref().map(|s| s.profiles.as_slice()) {
        Some(profiles) if !profiles.is_empty() => {
            for profile in profiles {
                let label = if profile.name.is_empty() { &profile.id } else { &profile.name };
                let item = CheckMenuItem::with_id(
                    app,
                    format!("tray-profile:{}", profile.id),
                    label,
                    true,
                    profile.enabled,
                    None::<&str>,
                )?;
                entries.push(MenuEntry {
                    id: format!("tray-profile:{}", profile.id),
                    label: label.clone(),
                    checked: profile.enabled,
                });
                profiles_menu.append(&item)?;
            }
            profiles_menu.append(&PredefinedMenuItem::separator(app)?)?;
            let release = MenuItem::with_id(app, "tray-profiles-release", release_label, true, None::<&str>)?;
            profiles_menu.append(&release)?;
        }
        Some(_) => {
            let empty = MenuItem::with_id(app, "tray-profiles-empty", idle_label, false, None::<&str>)?;
            profiles_menu.append(&empty)?;
        }
        None => {
            // 服务没跑（或没装）：这里如实说一句，不放可点的假条目。
            let empty = MenuItem::with_id(app, "tray-profiles-empty", idle_label, false, None::<&str>)?;
            profiles_menu.append(&empty)?;
        }
    }

    let menu = Menu::with_items(app, &[&show, &profiles_menu, &quit])?;
    Ok((menu, entries, detail))
}

fn handle_menu(app: &AppHandle, id: &str) {
    match id {
        "tray-show" => show_main(app),
        "tray-quit" => app.exit(0),
        "tray-profiles-release" => {
            let app = app.clone();
            std::thread::spawn(move || {
                let _ = sensors::profile_clear();
                refresh_curves(&app);
            });
        }
        other if other.starts_with("tray-profile:") => {
            let profile_id = other.trim_start_matches("tray-profile:").to_string();
            let app = app.clone();
            std::thread::spawn(move || {
                // 先读一次现值再翻面：托盘只负责「切一下」，抢占判定仍在服务侧。
                if let Ok(state) = sensors::profile_state() {
                    if let Some(profile) = state.profiles.iter().find(|p| p.id == profile_id) {
                        let _ = sensors::profile_toggle(&profile.id, !profile.enabled);
                    }
                }
                refresh_curves(&app);
            });
        }
        _ => {}
    }
}