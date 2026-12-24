// Application tray icon.
//
// Dockio advertises itself as a resident background utility, so closing the
// main window must not end the process: the window hides, the tray stays, and
// only the tray menu's Quit item actually exits. If the tray cannot be created
// we flip `TRAY_READY` to false so the window keeps its normal close behaviour
// instead of trapping the user in an invisible process.

use std::sync::atomic::{AtomicBool, Ordering};

use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager};

/// 32px tray bitmap, inlined so the tray never depends on a loose file next to
/// the executable. Regenerate with `npx @tauri-apps/cli icon source-icon.svg`
/// followed by a plain downscale of `source-icon.svg` to 32px.
const TRAY_ICON_PNG: &[u8] = include_bytes!("../../icons/tray-32.png");

static TRAY_READY: AtomicBool = AtomicBool::new(false);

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
    let show_label = if zh { "显示主窗口" } else { "Show Dockio" };
    let quit_label = if zh { "退出 Dockio" } else { "Quit Dockio" };

    let show = MenuItem::with_id(app, "tray-show", show_label, true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "tray-quit", quit_label, true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&show, &quit])?;

    let mut builder = TrayIconBuilder::with_id("dockio-tray")
        .tooltip("Dockio")
        .menu(&menu)
        // Left click opens the window; the menu belongs on right click.
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id().as_ref() {
            "tray-show" => show_main(app),
            "tray-quit" => app.exit(0),
            _ => {}
        })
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