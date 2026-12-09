#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use tauri::Manager;

mod bridge;
mod core;
mod modules;
mod platform;

fn main() {
    // The autostart plugin launches us with `--autostart`; in that case the app
    // boots into the tray instead of stealing focus at login.
    let launched_at_login = std::env::args().any(|arg| arg == "--autostart");

    tauri::Builder::default()
        .plugin(tauri_plugin_log::Builder::default().build())
        .plugin(tauri_plugin_store::Builder::default().build())
        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            Some(vec!["--autostart"]),
        ))
        .plugin(tauri_plugin_notification::init())
        .setup(move |app| {
            let handle = app.handle();
            let zh = core::settings::load_settings(handle).locale != "en-US";
            // A tray failure must not abort startup: the app is still usable,
            // it just closes like a normal window.
            let _ = platform::tray::init(handle, zh);

            if launched_at_login {
                if let Some(window) = app.get_webview_window("main") {
                    let _ = window.hide();
                }
            }

            core::metrics::load_history(handle);
            core::scheduler::spawn_scheduler(handle.clone());
            Ok(())
        })
        .on_window_event(|window, event| {
            // Close means "hide to tray" once the tray exists; quitting goes
            // through the tray menu so the background scheduler keeps running.
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                if platform::tray::is_ready() {
                    api.prevent_close();
                    let _ = window.hide();
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            bridge::query_recycle_bin,
            bridge::empty_recycle_bin,
            bridge::query_search_index,
            bridge::rebuild_search_index,
            bridge::query_thumbnail_cache,
            bridge::cleanup_thumbnail_cache,
            bridge::get_settings,
            bridge::save_settings,
            bridge::get_install_scope,
            bridge::relaunch_elevated,
            bridge::get_autostart,
            bridge::set_autostart,
            bridge::get_metric_history,
            bridge::query_namespace_icons,
            bridge::delete_namespace_icon,
            bridge::apply_namespace_blocklist,
            bridge::query_policy_tweaks,
            bridge::apply_policy_tweak,
            bridge::query_startup_items,
            bridge::remove_startup_item,
            bridge::set_startup_enabled,
            bridge::query_processes,
            bridge::query_services,
            bridge::query_system_metrics,
            bridge::query_system_info,
            bridge::query_installed_programs,
            bridge::query_context_menu,
            bridge::probe_network_port,
            bridge::query_network_adapters,
            bridge::query_disk_volumes,
            bridge::query_env_vars,
            bridge::query_fonts,
            bridge::query_scheduled_tasks,
            bridge::query_power_schemes,
            bridge::query_user_profiles,
            bridge::query_installed_updates,
            bridge::query_graphics_adapters,
            bridge::query_disk_drives,
            bridge::query_memory_modules,
            bridge::query_network_shares,
            bridge::query_monitors,
            bridge::compute_file_hash,
            bridge::scan_large_files,
            bridge::find_duplicates,
            bridge::read_clipboard_text,
            bridge::write_clipboard_text,
            bridge::list_directory,
            bridge::apply_rename,
            bridge::query_tray_toggles,
            bridge::set_tray_toggle,
            bridge::query_temp_files,
            bridge::scan_temp_files,
            bridge::cleanup_temp_files,
        ])
        .run(tauri::generate_context!())
        .expect("failed to run Dockio");
}
