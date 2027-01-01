#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use tauri::Manager;

mod bridge;
mod core;
mod modules;
mod platform;

/// Size the shell in *logical* pixels from the monitor's own logical work area.
///
/// The config width/height are applied as physical pixels on Windows, so on a
/// 200% display the app came up 640x400 CSS wide: every 14px label rendered as
/// a 28px wall of text and the tool grid collapsed to two columns. Deriving the
/// size here keeps the window a desktop window at any scale factor.
fn fit_shell_window(window: &tauri::WebviewWindow) -> tauri::Result<()> {
    let Some(monitor) = window.current_monitor()? else {
        return Ok(());
    };
    let area = monitor.size().to_logical::<f64>(monitor.scale_factor());

    // Leave a margin so the shell never sits flush against the screen edges and
    // the taskbar stays reachable, but never go below the design's floor.
    let width = (area.width * 0.92).clamp(1024.0, 1320.0);
    let height = (area.height * 0.92).clamp(640.0, 860.0);

    window.set_min_size(Some(tauri::LogicalSize::new(
        width.min(960.0),
        height.min(620.0),
    )))?;
    window.set_size(tauri::LogicalSize::new(width, height))?;
    window.center()?;
    Ok(())
}

/// Release 构建里 `panic = "abort"`：任何一处 panic 都直接以 0xC0000409 杀掉整个
/// 进程，光标停在托盘里也不会留话（真机 2026-12-20 崩过一次，业务日志里一个字都
/// 没有）。钩子在 abort 之前仍会执行，所以至少把位置和消息落到 logs\panic.log，
/// 下次崩了能查出是哪一行。
fn install_panic_hook() {
    std::panic::set_hook(Box::new(|info| {
        let line = format!("panic: {info}");
        eprintln!("dockio: {line}");
        // 先记结局再写细节：abort 之前只有这一小段代码会执行，落盘顺序反了就可能
        // 只留下 panic.log 而没有 E 行，下次开机又变成「没记上收尾」。
        modules::single_instance::note_exit(modules::single_instance::ExitKind::Panic);
        let Some(local) = std::env::var_os("LOCALAPPDATA") else {
            return;
        };
        let dir = std::path::PathBuf::from(local)
            .join("com.dockio.desktop")
            .join("logs");
        if std::fs::create_dir_all(&dir).is_err() {
            return;
        }
        if let Ok(mut file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(dir.join("panic.log"))
        {
            use std::io::Write;
            let _ = writeln!(file, "{line}");
        }
    }));
}

fn main() {
    // The autostart plugin launches us with `--autostart`; in that case the app
    // boots into the tray instead of stealing focus at login.
    let launched_at_login = std::env::args().any(|arg| arg == "--autostart");
    // 「以管理员补清」会把计划 id 带进提权后的这一份进程：它起来后自己把那几项补掉。
    let topup_plan = modules::cleanup_plan::topup_plan_arg(std::env::args().skip(1));
    // 「一次清掉谨慎项」提权后的这一份进程：那批 id 在原进程里已经给用户看过，
    // 这里只负责带管理员去删，删完把流水记上。
    let careful_batch = std::env::args().any(|arg| arg == "--careful-batch");
    // 「以管理员重试」提权后的这一份进程：`--retry-key=` 可以重复，一次提权带多项。
    // 上一版只把这几个参数拼进命令行、这里没读，提权后一步没动——参数不认就是假出口。
    let retry_keys = modules::cleanup_plan::retry_keys_arg(std::env::args().skip(1));

    install_panic_hook();

    // 单实例闸门：第二个 Dockio 不许起来。三种「第二个进程」必须分开对待，
    // 分不清就会把提权链路一起焊死，见 single_instance 模块头。
    let intent = modules::single_instance::with_restart_marker(
        modules::single_instance::launch_intent(std::env::args().skip(1)),
        modules::single_instance::restart_marker_set(),
    );
    // 这一份是谁拉起来的：合成放在模块里，判据（更新 > 提权 > 开机 > 手动）才测得到。
    // 「装完更新」有两条来源：同一个进程自己 re-exec（环境变量），以及安装器另起一份
    // （落盘标记）。后者才是 NSIS 更新真正走的路，缺了它启动台账会把更新记成手动打开。
    let updated = modules::single_instance::take_update_handoff()
        || modules::single_instance::restart_marker_set();
    let launch_source = modules::single_instance::pick_launch_source(
        launched_at_login,
        updated,
        std::env::args().any(|arg| arg == "--elevated-restart"),
    );
    let primary_listener = match modules::single_instance::enter(intent, launch_source) {
        // 已经有一个 Dockio 在跑：这一份只负责把那个窗口叫出来，然后退出。
        modules::single_instance::Gate::Merged { reached } => {
            eprintln!("dockio: 已有实例在运行（请求送达={reached}），本次启动不再继续");
            return;
        }
        // 带活来的提权副本：不占闸门，跑完就退。
        modules::single_instance::Gate::Helper => None,
        modules::single_instance::Gate::Primary(primary) => primary.listener,
    };

    tauri::Builder::default()
        .plugin(tauri_plugin_log::Builder::default().build())
        .manage(modules::disk_usage::DiskUsageState::default())
        .manage(modules::large_files::LargeFilesState::default())
        .plugin(tauri_plugin_store::Builder::default().build())
        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            Some(vec!["--autostart"]),
        ))
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        // 报告「另存为」用系统原生对话框，只在 Rust 侧调，前端不直连。
        .plugin(tauri_plugin_dialog::init())
        .setup(move |app| {
            let handle = app.handle();
            let zh = core::settings::load_settings(handle).locale != "en-US";
            // A tray failure must not abort startup: the app is still usable,
            // it just closes like a normal window.
            let _ = platform::tray::init(handle, zh);
            modules::traffic::init_channels(handle, zh);

            // Every Dockio webview runs without WebView2's browser context menu.
            for (label, window) in app.webview_windows() {
                if let Err(err) = platform::webview::disable_default_context_menus(&window) {
                    eprintln!("dockio: could not apply webview policy to {label}: {err}");
                }
            }

            if let Some(window) = app.get_webview_window("main") {
                if launched_at_login {
                    let _ = window.hide();
                } else if let Err(err) = fit_shell_window(&window) {
                    eprintln!("dockio: could not fit the shell window: {err}");
                }
            }

            // 闸门立住之后就开始接「叫窗口」的请求：第二次启动靠它把窗口拿出来。
            if let Some(listener) = primary_listener {
                modules::single_instance::serve(listener, handle.clone());
            }

            core::metrics::load_history(handle);
            // 上一次要是没等到收尾就没了进程（被杀、断电），台账上还挂着
            // `running` 的整轮占位。这一步发生在调度线程起来之前，所以此刻
            // 还挂着的必然是死轮次——原地改成「已中断」，账上才看得出没跑完。
            let swept = modules::cleanup_log::sweep_interrupted(handle);
            if swept > 0 {
                eprintln!("dockio: {swept} run(s) found unfinished at startup");
            }
            // 排除规则要在第一趟清理之前装进内存快照：晚一步，这一轮就会删掉
            // 用户刚说「别碰」的东西。
            modules::cleanup_skip::warm(handle);
            core::scheduler::trace_tid("setup");
            core::scheduler::spawn_scheduler(handle.clone());
            // 回收站的慢卷（真机 E: 一项就要三分钟）先发出去，用户点开仪表盘时
            // 读数已经落在盘上；不阻塞启动，也不占前台。
            modules::recycle_bin::warm_up();

            // 提权进来替计划补清：等窗口先立住，再动那几项。
            if let Some(id) = topup_plan.clone() {
                let handle = handle.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(std::time::Duration::from_millis(1200));
                    match modules::cleanup_plan::topup_admin(&handle, &id) {
                        Ok(run) => eprintln!(
                            "dockio: 补清计划 {id} 完成，回收 {} 字节，还剩 {} 项",
                            run.freed_bytes,
                            run.leftover.total()
                        ),
                        Err(err) => eprintln!("dockio: 补清计划 {id} 没做成：{err}"),
                    }
                });
            }
            // 提权进来重做那几项：等窗口先立住，再逐项动手。
            if !retry_keys.is_empty() {
                let handle = handle.clone();
                let keys = retry_keys.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(std::time::Duration::from_millis(1200));
                    let done = modules::cleanup_plan::retry_keys(&handle, &keys);
                    // 结果落盘：这一份是提权进程，主界面那份早就 exit 了，只能靠回执回话。
                    match modules::cleanup_plan::save_elevate_receipt(&handle, &done) {
                        Ok(()) => eprintln!("dockio: 提权重做 {} 项，回执已留", done.len()),
                        Err(err) => {
                            eprintln!("dockio: 提权重做 {} 项，回执没写成：{err}", done.len())
                        }
                    }
                });
            }
            // 提权进来清谨慎项：等窗口先立住，再动手。
            if careful_batch {
                let handle = handle.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(std::time::Duration::from_millis(1200));
                    match bridge::run_careful_batch(&handle) {
                        Ok(report) => eprintln!(
                            "dockio: 谨慎项清完，回收 {} 字节，删了 {} 项",
                            report.freed,
                            report.outcomes.len()
                        ),
                        Err(err) => eprintln!("dockio: 谨慎项没清成：{err}"),
                    }
                });
            }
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
            bridge::recycle_bin_last,
            bridge::open_system_settings,
            bridge::query_search_index,
            bridge::rebuild_search_index,
            bridge::query_thumbnail_cache,
            bridge::cleanup_thumbnail_cache,
            bridge::get_settings,
            bridge::save_settings,
            bridge::bump_tool_use,
            bridge::set_quick_tools,
            bridge::forget_recent_tool,
            bridge::get_install_scope,
            bridge::is_elevated,
            bridge::query_thermal,
            bridge::fan_service_status,
            bridge::fan_service_install,
            bridge::fan_service_uninstall,
            bridge::fan_channels,
            bridge::fan_set,
            bridge::fan_preview,
            bridge::fan_touch,
            bridge::fan_release,
            bridge::fan_profiles,
            bridge::fan_profile_save,
            bridge::fan_profile_delete,
            bridge::fan_profile_toggle,
            bridge::fan_profile_clear,
            bridge::fan_set_alias,
            bridge::fan_profile_refresh_tray,
            bridge::relaunch_elevated,
            bridge::cleanup_plan_topup_admin,
            bridge::cleanup_plan_blocked_items,
            bridge::cleanup_plan_blocked_summary,
            bridge::cleanup_plan_blocked_batch,
            bridge::cleanup_plan_blocked_batch_plan,
            bridge::cleanup_plan_elevate_receipt,
            bridge::cleanup_plan_elevate_retry,
            bridge::cleanup_plan_manual_release,
            bridge::cleanup_plan_manual_release_plan,
            bridge::get_instance_state,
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
            bridge::startup_boot_costs,
            bridge::disposal_deeds,
            bridge::run_health_checkup,
            bridge::query_processes,
            bridge::query_services,
            bridge::query_system_metrics,
            bridge::query_system_info,
            bridge::query_installed_programs,
            bridge::query_context_menu,
            bridge::probe_network_port,
            bridge::run_network_diagnostics,
            bridge::export_netdiag_report,
            bridge::run_netdiag_repair,
            bridge::query_port_usage,
            bridge::terminate_port_owner,
            bridge::terminate_process,
            bridge::activate_power_scheme,
            bridge::set_service_state,
            bridge::set_service_start_type,
            bridge::query_firewall,
            bridge::set_firewall_scope_enabled,
            bridge::set_scheduled_task_enabled,
            bridge::run_scheduled_task,
            bridge::query_network_adapters,
            bridge::set_network_adapter_enabled,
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
            bridge::find_duplicates,
            bridge::read_clipboard_text,
            bridge::write_clipboard_text,
            bridge::list_directory,
            bridge::apply_rename,
            bridge::query_tray_toggles,
            bridge::set_tray_toggle,
            bridge::tray_menu_snapshot,
            bridge::query_temp_files,
            bridge::scan_temp_files,
            bridge::window_on_screen,
            bridge::cleanup_temp_files,
            bridge::wsl_list,
            bridge::wsl_export,
            bridge::wsl_compact,
            bridge::wsl_set_sparse,
            bridge::wsl_last_error,
            bridge::program_uninstall,
            bridge::program_residue_scan,
            bridge::program_residue_erase,
            bridge::cleanup_plan_list,
            bridge::cleanup_plan_history,
            bridge::cleanup_plan_save,
            bridge::cleanup_plan_change_keys,
            bridge::cleanup_plan_delete,
            bridge::cleanup_plan_set_enabled,
            bridge::cleanup_plan_run,
            bridge::cleanup_plan_run_left,
        bridge::disk_guard_status,
        bridge::disk_guard_save,
        bridge::disk_guard_check,
            bridge::cleanup_plan_run_preview,
            bridge::cleanup_plan_stats,
            bridge::cleanup_plan_advice,
    bridge::cleanup_plan_receipts,
            bridge::cleanup_plan_watches,
            bridge::cleanup_plan_tune,
            bridge::cleanup_plan_pending,
            bridge::cleanup_plan_pending_cancel,
            bridge::cleanup_plan_pending_run,
            bridge::folder_usage,
            bridge::cleanup_log_list,
            bridge::cleanup_log_summary,
            bridge::cleanup_log_last_clears,
            bridge::cleanup_log_reconcile,
    bridge::cleanup_log_failures,
    bridge::cleanup_log_failure_holders,
    bridge::cleanup_plan_retry_key,
    bridge::cleanup_plan_retry_key_admin,
    bridge::cleanup_plan_release_and_retry,
    bridge::cleanup_skip_list,
    bridge::cleanup_skip_add,
    bridge::cleanup_skip_remove,
    bridge::cleanup_skip_from_key,
    bridge::cleanup_skip_audit,
    bridge::cleanup_skip_narrow,
    bridge::cleanup_skip_narrow_state,
    bridge::cleanup_skip_narrow_rollback,
    bridge::cleanup_skip_narrow_receipts,
    bridge::cleanup_skip_narrow_sweep,
    bridge::cleanup_plan_trials,
    bridge::cleanup_change_rows,
    bridge::cleanup_change_sweep,
    bridge::cleanup_change_revert,
    bridge::cleanup_plan_trial_sweep,
    bridge::cleanup_plan_trial_revert,
            bridge::cleanup_log_rule_receipts,
    bridge::rule_watches,
    bridge::cleanup_checkup_snooze,
    bridge::cleanup_checkup_snooze_at,
    bridge::cleanup_checkup_unsnooze_at,
    bridge::cleanup_checkup_unsnooze,
            bridge::rule_fire_states,
            bridge::cleanup_log_trend,
            bridge::cleanup_log_folder_history,
            bridge::cleanup_log_folder_rollup,
            bridge::cleanup_log_folder_checkup,
            bridge::cleanup_target_checkup,
            bridge::cleanup_careful_batch,
            bridge::cleanup_careful_batch_admin,
            bridge::cleanup_plan_folder_tune,
            bridge::cleanup_plan_preflight,
            bridge::cleanup_plan_folder_preview,
            bridge::cleanup_rule_set_enabled,
            bridge::cleanup_folder_handoff,
            bridge::cleanup_target_enable,
            bridge::cleanup_target_action_set,
            bridge::cleanup_target_threshold_relax,
            bridge::cleanup_target_threshold_apply,
            bridge::cleanup_target_rules_off,
            bridge::cleanup_target_run_now,
            bridge::cleanup_target_run_preview,
            bridge::cleanup_scheduler_health,
            bridge::system_junk_scan,
            bridge::system_junk_items,
            bridge::system_junk_delete,
            bridge::cleanup_log_export,
            modules::disk_usage::disk_usage_drives,
            modules::disk_usage::disk_usage_scan,
            modules::disk_usage::disk_usage_level,
            modules::disk_usage::disk_usage_status,
            modules::disk_usage::disk_usage_cancel,
            modules::large_files::large_files_roots,
            modules::large_files::large_files_scan,
            modules::large_files::large_files_status,
            modules::large_files::large_files_cancel,
            modules::large_files::large_files_purge,
            modules::large_files::large_files_reveal,
            modules::large_files::large_files_open_dir,
            core::updater::app_build_info,
            core::updater::update_check,
            core::updater::update_install,
            modules::traffic::traffic_status,
            modules::traffic::traffic_start,
            modules::traffic::traffic_pause,
            modules::traffic::traffic_stop,
            modules::traffic::traffic_snapshot,
            modules::traffic::traffic_connection_detail,
            modules::traffic::traffic_ping,
            modules::traffic::traffic_export_report,
            modules::traffic::traffic_start_pcap,
            modules::traffic::traffic_settings_get,
            modules::traffic::traffic_settings_set_general,
            modules::traffic::traffic_notify_settings_set,
            modules::traffic::traffic_favorites_set,
            modules::traffic::traffic_notify_list,
            modules::traffic::traffic_notify_mark_read,
            modules::traffic::traffic_notify_clear,
            modules::traffic::traffic_pick_pcap_file,
            modules::traffic::traffic_pick_data_file,
            modules::traffic::traffic_pick_directory,
            modules::traffic::traffic_open_npcap_download,
            modules::traffic::traffic_probe_pcap,
        ])
        .build(tauri::generate_context!())
        .expect("failed to build Dockio")
        .run(|_app, event| {
            // 正常关窗口、托盘退出、更新重启、提权重启最后都会汇到 Exit：只有这里
            // 才听得见「这一次结束了」。写盘只写一次，见 `note_exit`。
            if matches!(event, tauri::RunEvent::Exit) {
                modules::single_instance::note_exit(
                    modules::single_instance::ExitKind::Normal,
                );
            }
        });
}
