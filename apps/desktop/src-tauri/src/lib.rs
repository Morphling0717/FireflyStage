mod commands;
mod single_instance;
mod smtc;

use commands::AppState;
use firefly_core::event::EngineEvent;
use firefly_core::logging::DailyLogWriter;
use firefly_core::FireflyEngine;
use std::path::PathBuf;
use std::sync::Arc;
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{Emitter, Manager};

fn locate_overlay_dist_dir(app: &tauri::App) -> Option<PathBuf> {
    // 1. Dev tree relative to cargo manifest (`apps/desktop/dist`)
    let dev_dist = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../dist");
    if dev_dist.is_dir() {
        return Some(dev_dist);
    }
    // 2. Bundled resource dir (when packaged for Windows/macOS)
    if let Ok(res_dir) = app.path().resource_dir() {
        let bundled = res_dir.join("dist");
        if bundled.is_dir() {
            return Some(bundled);
        }
        if res_dir.join("overlay.html").is_file() {
            return Some(res_dir);
        }
    }
    None
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    // Enforce single running desktop instance (auto-restores existing tray window on duplicate launch)
    let _single_instance = match single_instance::acquire_or_focus_existing() {
        Some(guard) => guard,
        None => return,
    };

    let logs_dir = FireflyEngine::default_data_dir().join("logs");
    let log_writer = DailyLogWriter::new(logs_dir, 7);
    tracing_subscriber::fmt()
        .with_ansi(false)
        .with_writer(move || log_writer.make_guard())
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "firefly_core=info,firefly_server=info,firefly_liveroom=info,firefly_miaosic=info".into()),
        )
        .init();

    tauri::Builder::default()
        .plugin(tauri_plugin_shell::init())
        .setup(|app| {
            let engine = tauri::async_runtime::block_on(async {
                FireflyEngine::new(None).expect("failed to initialize FireflyEngine")
            });

            let snap = engine.snapshot();
            let dist_dir = locate_overlay_dist_dir(app);
            let server_engine = Arc::clone(&engine);
            let port = snap.config.server_port;
            let allow_lan = snap.config.allow_lan_remote;
            let _ = std::fs::write(engine.data_dir().join("runtime_port"), port.to_string());

            tauri::async_runtime::spawn(async move {
                firefly_server::spawn_server(server_engine, port, allow_lan, dist_dir);
            });

            // Forward core EngineEvents directly to the Tauri frontend window
            let app_handle = app.handle().clone();
            let mut ev_rx = engine.events.subscribe();
            tauri::async_runtime::spawn(async move {
                loop {
                    match ev_rx.recv().await {
                        Ok(EngineEvent::FocusMainWindow) => {
                            if let Some(w) = app_handle.get_webview_window("main") {
                                let _ = w.unminimize();
                                let _ = w.show();
                                let _ = w.set_focus();
                            }
                        }
                        Ok(ev) => {
                            let _ = app_handle.emit("firefly://event", &ev);
                        }
                        Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                        Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                    }
                }
            });

            // Setup native system tray for Windows/macOS streamers
            let show_i = MenuItem::with_id(app, "show", "打开萤幕 FireflyStage", true, None::<&str>)?;
            let pause_i = MenuItem::with_id(app, "toggle_pause", "播放 / 暂停", true, None::<&str>)?;
            let next_i = MenuItem::with_id(app, "play_next", "切下一首", true, None::<&str>)?;
            let quit_i = MenuItem::with_id(app, "quit", "退出程序", true, None::<&str>)?;
            let tray_menu = Menu::with_items(app, &[&show_i, &pause_i, &next_i, &quit_i])?;

            let tray_engine = Arc::clone(&engine);
            let mut tray_builder = TrayIconBuilder::new()
                .menu(&tray_menu)
                .tooltip("萤幕 FireflyStage — 左键还原窗口 / 右键快捷控制")
                .on_tray_icon_event(|tray, event| {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } = event
                    {
                        let app = tray.app_handle();
                        if let Some(w) = app.get_webview_window("main") {
                            let _ = w.unminimize();
                            let _ = w.show();
                            let _ = w.set_focus();
                        }
                    }
                })
                .on_menu_event(move |app, event| match event.id.as_ref() {
                    "show" => {
                        if let Some(w) = app.get_webview_window("main") {
                            let _ = w.unminimize();
                            let _ = w.show();
                            let _ = w.set_focus();
                        }
                    }
                    "toggle_pause" => tray_engine.toggle_pause(),
                    "play_next" => {
                        let eng = Arc::clone(&tray_engine);
                        tauri::async_runtime::spawn(async move {
                            let _ = eng.play_next().await;
                        });
                    }
                    "quit" => {
                        tray_engine.prepare_shutdown();
                        app.exit(0);
                    }
                    _ => {}
                });

            if let Some(icon) = app.default_window_icon() {
                tray_builder = tray_builder.icon(icon.clone());
            }
            let _ = tray_builder.build(app);

            // Initialize Windows SMTC / OS Media Transport Controls
            #[cfg(target_os = "windows")]
            let hwnd_ptr = app
                .get_webview_window("main")
                .and_then(|w| w.hwnd().ok())
                .map(|h| h.0 as *mut std::ffi::c_void);
            #[cfg(not(target_os = "windows"))]
            let hwnd_ptr: Option<*mut std::ffi::c_void> = None;

            if let Some(smtc_ctrl) = smtc::SmtcController::init(Arc::clone(&engine), hwnd_ptr) {
                app.manage(smtc_ctrl);
            }

            app.manage(AppState { engine });
            Ok(())
        })
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                let state = window.state::<AppState>();
                if state.engine.snapshot().config.close_to_tray {
                    api.prevent_close();
                    let _ = window.hide();
                } else {
                    state.engine.prepare_shutdown();
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_snapshot,
            commands::search_media,
            commands::enqueue_media,
            commands::play_next,
            commands::toggle_pause,
            commands::stop_playback,
            commands::seek_playback,
            commands::set_volume,
            commands::set_muted,
            commands::set_global_video_enabled,
            commands::toggle_item_mode,
            commands::remove_queue_item,
            commands::promote_queue_item,
            commands::reorder_queue,
            commands::clear_queue,
            commands::import_idle_playlist,
            commands::remove_idle_item,
            commands::clear_idle_playlist,
            commands::add_blacklist,
            commands::remove_blacklist,
            commands::update_config,
            commands::connect_room,
            commands::disconnect_room,
            commands::connect_room_profile,
            commands::disconnect_room_slot,
            commands::remove_room_profile,
            commands::inject_mock_danmaku,
            commands::get_auth_statuses,
            commands::qr_login_start,
            commands::qr_login_poll,
            commands::set_provider_cookie,
            commands::logout_provider,
            commands::report_video_progress,
            commands::report_video_ended,
            commands::list_audio_devices,
            commands::set_audio_output_device,
            commands::rescan_local_library,
            commands::set_play_order_mode,
            commands::create_playlist,
            commands::rename_playlist,
            commands::delete_playlist,
            commands::set_active_playlist,
            commands::import_playlist_to,
            commands::add_media_to_playlist,
            commands::refresh_playlist,
            commands::play_playlist_item,
            commands::remove_playlist_item,
            commands::sync_netease_daily,
            commands::probe_mpv,
            commands::check_for_updates,
            commands::set_manual_only_mode,
            commands::set_auto_play_mode,
            commands::play_queue_item,
            commands::open_external_url,
            commands::set_video_playback_rate,
            commands::set_video_quality,
            commands::list_system_fonts,
            commands::probe_obs,
            commands::inject_obs_sources,
            commands::refresh_obs_sources,
            commands::export_backup,
            commands::import_backup,
            commands::open_logs_dir,
            commands::open_data_dir,
        ])
        .run(tauri::generate_context!())
        .expect("error while running FireflyStage desktop application");
}
