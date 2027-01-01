//! WebView policy shared by every Dockio webview window.

/// Disable WebView2's built-in browser context menu and log the readback value.
///
/// Dockio has no self-drawn context menu, so the browser's Back/Reload/Print
/// menu does not belong in the desktop shell. The closure runs on the main
/// thread after setup; `with_webview` only schedules it, never blocks here.
#[cfg(windows)]
pub fn disable_default_context_menus(window: &tauri::WebviewWindow) -> tauri::Result<()> {
    use tauri_plugin_log::log::{error, info};

    window.with_webview(|webview| {
        let outcome: Result<bool, String> = unsafe {
            (|| -> Result<bool, String> {
                let settings = webview
                    .controller()
                    .CoreWebView2()
                    .and_then(|core| core.Settings())
                    .map_err(|err| format!("WebView2 settings unavailable: {err}"))?;
                settings
                    .SetAreDefaultContextMenusEnabled(false)
                    .map_err(|err| format!("SetAreDefaultContextMenusEnabled(false) failed: {err}"))?;
                let mut enabled = windows_core::BOOL(1);
                settings
                    .AreDefaultContextMenusEnabled(&mut enabled)
                    .map_err(|err| format!("AreDefaultContextMenusEnabled readback failed: {err}"))?;
                Ok(enabled.as_bool())
            })()
        };

        match outcome {
            Ok(false) => info!(
                target: "dockio::webview",
                "default context menu disabled (AreDefaultContextMenusEnabled readback=false)"
            ),
            Ok(true) => error!(
                target: "dockio::webview",
                "default context menu still enabled after SetAreDefaultContextMenusEnabled(false)"
            ),
            Err(err) => error!(target: "dockio::webview", "{err}"),
        }
    })
}
