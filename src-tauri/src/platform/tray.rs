// Application tray icon.
//
// Dockio advertises itself as a resident background utility, so closing the
// main window must not end the process: the window hides, the tray stays, and
// only the tray menu's Quit item actually exits. If the tray cannot be created
// we flip `TRAY_READY` to false so the window keeps its normal close behaviour
// instead of trapping the user in an invisible process.

use std::sync::atomic::{AtomicBool, Ordering};

use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem, Submenu};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager};

use crate::modules::sensors;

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
    let menu = build_menu(app, zh)?;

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
    Ok(())
}

/// 重建盘子（曲线增删或启停后由界面叫一次）：托盘里那条「风扇曲线」得跟着动。
/// 服务没在跑时这一栏仍会出现，但下面只有一句「控制服务未运行」。
pub fn refresh_curves(app: &AppHandle) {
    if !is_ready() {
        return;
    }

    let zh = TRAY_ZH.load(Ordering::Relaxed);
    let Ok(menu) = build_menu(app, zh) else {
        return;
    };

    if let Some(tray) = app.tray_by_id("dockio-tray") {
        let _ = tray.set_menu(Some(menu));
    }
}

fn build_menu(app: &AppHandle, zh: bool) -> tauri::Result<Menu<tauri::Wry>> {
    let show_label = if zh { "显示主窗口" } else { "Show Dockio" };
    let quit_label = if zh { "退出 Dockio" } else { "Quit Dockio" };
    let curves_label = if zh { "风扇曲线" } else { "Fan curves" };
    let release_label = if zh { "全部交回 BIOS" } else { "Hand all back to BIOS" };
    let idle_label = if zh { "控制服务未运行" } else { "Control service is not running" };

    let show = MenuItem::with_id(app, "tray-show", show_label, true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "tray-quit", quit_label, true, None::<&str>)?;

    let curves_menu = Submenu::with_id(app, "tray-curves", curves_label, true)?;
    let state = sensors::curve_state().ok();
    match state.as_ref().map(|s| s.curves.as_slice()) {
        Some(curves) if !curves.is_empty() => {
            for curve in curves {
                let label = if curve.name.is_empty() { &curve.id } else { &curve.name };
                let item = CheckMenuItem::with_id(
                    app,
                    format!("tray-curve:{}", curve.id),
                    label,
                    true,
                    curve.enabled,
                    None::<&str>,
                )?;
                curves_menu.append(&item)?;
            }
            curves_menu.append(&PredefinedMenuItem::separator(app)?)?;
            let release = MenuItem::with_id(app, "tray-curves-release", release_label, true, None::<&str>)?;
            curves_menu.append(&release)?;
        }
        Some(_) => {
            let empty = MenuItem::with_id(app, "tray-curves-empty", idle_label, false, None::<&str>)?;
            curves_menu.append(&empty)?;
        }
        None => {
            // 服务没跑（或没装）：这里如实说一句，不放可点的假条目。
            let empty = MenuItem::with_id(app, "tray-curves-empty", idle_label, false, None::<&str>)?;
            curves_menu.append(&empty)?;
        }
    }

    Menu::with_items(app, &[&show, &curves_menu, &quit])
}

fn handle_menu(app: &AppHandle, id: &str) {
    match id {
        "tray-show" => show_main(app),
        "tray-quit" => app.exit(0),
        "tray-curves-release" => {
            let app = app.clone();
            std::thread::spawn(move || {
                let _ = sensors::curve_clear();
                refresh_curves(&app);
            });
        }
        other if other.starts_with("tray-curve:") => {
            let curve_id = other.trim_start_matches("tray-curve:").to_string();
            let app = app.clone();
            std::thread::spawn(move || {
                // 先读一次现值再翻面：托盘只负责「切一下」，判定仍在服务侧。
                if let Ok(state) = sensors::curve_state() {
                    if let Some(curve) = state.curves.iter().find(|c| c.id == curve_id) {
                        let _ = sensors::curve_toggle(&curve.id, !curve.enabled);
                    }
                }
                refresh_curves(&app);
            });
        }
        _ => {}
    }
}