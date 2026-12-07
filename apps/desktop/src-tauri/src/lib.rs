mod commands;
mod single_instance;
mod smtc;

use commands::{
    current_desktop_lyrics_status, set_desktop_lyrics_click_through_state,
    toggle_desktop_lyrics_window, AppState, DESKTOP_LYRICS_LABEL, DESKTOP_LYRICS_STATE_EVENT,
};
use firefly_core::event::EngineEvent;
use firefly_core::logging::DailyLogWriter;
use firefly_core::model::PlayerStatus;
use firefly_core::FireflyEngine;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{Emitter, Manager};

fn locate_overlay_dist_dir(app: &tauri::App) -> Option<PathBuf> {
    #[cfg(debug_assertions)]
    {
        // In debug dev builds, prefer live workspace `apps/desktop/dist` first
        let dev_dist = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../dist");
        if dev_dist.is_dir() {
            return Some(dev_dist);
        }
    }
    // In release builds, always prefer bundled resource dir over compile-time manifest path!
    if let Ok(res_dir) = app.path().resource_dir() {
        let bundled = res_dir.join("dist");
        if bundled.is_dir() {
            return Some(bundled);
        }
        if res_dir.join("overlay.html").is_file() {
            return Some(res_dir);
        }
    }
    #[cfg(not(debug_assertions))]
    {
        let dev_dist = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../dist");
        if dev_dist.is_dir() {
            return Some(dev_dist);
        }
    }
    None
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    // If relaunched via `restart_as_admin --wait-pid <PID>`, wait for old instance to exit first
    single_instance::wait_for_parent_exit_if_requested();

    // Enforce single running desktop instance (auto-restores existing tray window on duplicate launch)
    let single_instance_guard = match single_instance::acquire_or_focus_existing() {
        Some(guard) => guard,
        None => return,
    };
    let single_instance_slot = std::sync::Mutex::new(Some(single_instance_guard));

    let logs_dir = FireflyEngine::default_data_dir().join("logs");
    let log_writer = DailyLogWriter::new(logs_dir, 7);
    tracing_subscriber::fmt()
        .with_ansi(false)
        .with_writer(move || log_writer.make_guard())
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| {
                "firefly_core=info,firefly_server=info,firefly_liveroom=info,firefly_miaosic=info,firefly_capture=info,firefly_audiocap=info".into()
            }),
        )
        .init();

    tauri::Builder::default()
        .plugin(tauri_plugin_shell::init())
        .setup(move |app| {
            let engine = tauri::async_runtime::block_on(async {
                FireflyEngine::new(None).expect("failed to initialize FireflyEngine")
            });

            let snap = engine.snapshot();
            let dist_dir = locate_overlay_dist_dir(app);
            let server_engine = Arc::clone(&engine);
            let playercap_rt =
                firefly_server::playercap::PlayerCapRuntime::new(Arc::clone(&engine));
            let server_pc_rt = Arc::clone(&playercap_rt);
            let port = snap.config.server_port;
            engine.set_runtime_port(port);
            let allow_lan = snap.config.allow_lan_remote;

            tauri::async_runtime::spawn(async move {
                firefly_server::spawn_server_with_playercap(
                    server_engine,
                    port,
                    allow_lan,
                    dist_dir,
                    server_pc_rt,
                );
            });

            // Forward core EngineEvents directly to the Tauri frontend window
            let app_handle = app.handle().clone();
            let ev_engine = Arc::clone(&engine);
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
                            // Emit exclusively to `"main"` — `"desktop-lyrics"` consumes events directly
                            // via local WebSocket `/ws` (same zero-stall transport as OBS, avoiding UI-thread
                            // WebView2 ExecuteScript contention across windows!).
                            let _ = app_handle.emit_to("main", "firefly://event", &ev);
                        }
                        Err(tokio::sync::broadcast::error::RecvError::Lagged(skipped)) => {
                            tracing::warn!(
                                skipped,
                                "Tauri event forwarder lagged; pushing fresh Snapshot to resync main UI"
                            );
                            let fresh = EngineEvent::Snapshot(ev_engine.snapshot());
                            let _ = app_handle.emit_to("main", "firefly://event", &fresh);
                        }
                        Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                    }
                }
            });

            let desktop_lyrics_click_through = Arc::new(AtomicBool::new(false));
            let desktop_lyrics_lock = Arc::new(parking_lot::Mutex::new(()));

            // Setup native system tray for Windows/macOS streamers
            let show_i = MenuItem::with_id(app, "show", "打开萤幕 FireflyStage", true, None::<&str>)?;
            let lyrics_i = MenuItem::with_id(
                app,
                "toggle_desktop_lyrics",
                "显示 / 隐藏桌面提词窗",
                true,
                None::<&str>,
            )?;
            let unlock_lyrics_i = MenuItem::with_id(
                app,
                "unlock_desktop_lyrics",
                "解锁提词窗鼠标穿透",
                true,
                None::<&str>,
            )?;
            let pause_i = MenuItem::with_id(app, "toggle_pause", "播放 / 暂停", true, None::<&str>)?;
            let next_i = MenuItem::with_id(app, "play_next", "切下一首", true, None::<&str>)?;
            let quit_i = MenuItem::with_id(app, "quit", "退出程序", true, None::<&str>)?;
            let tray_menu = Menu::with_items(
                app,
                &[
                    &show_i,
                    &lyrics_i,
                    &unlock_lyrics_i,
                    &pause_i,
                    &next_i,
                    &quit_i,
                ],
            )?;

            let tray_engine = Arc::clone(&engine);
            let tray_click_through = Arc::clone(&desktop_lyrics_click_through);
            let tray_lyrics_lock = Arc::clone(&desktop_lyrics_lock);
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
                    "toggle_desktop_lyrics" => {
                        let app_handle = app.clone();
                        let ct = Arc::clone(&tray_click_through);
                        let lock = Arc::clone(&tray_lyrics_lock);
                        std::thread::spawn(move || {
                            if let Err(err) = toggle_desktop_lyrics_window(&app_handle, &ct, &lock)
                            {
                                tracing::warn!(%err, "Tray toggle desktop-lyrics failed");
                            }
                        });
                    }
                    "unlock_desktop_lyrics" => {
                        let app_handle = app.clone();
                        let ct = Arc::clone(&tray_click_through);
                        let lock = Arc::clone(&tray_lyrics_lock);
                        std::thread::spawn(move || {
                            if let Err(err) = set_desktop_lyrics_click_through_state(
                                &app_handle,
                                &ct,
                                &lock,
                                false,
                            ) {
                                tracing::warn!(%err, "Tray unlock desktop-lyrics failed");
                            }
                        });
                    }
                    "toggle_pause" => {
                        let snap = tray_engine.snapshot();
                        let is_manual = snap.config.diange.effective_auto_play_mode()
                            == firefly_core::config::AutoPlayMode::ManualAll;
                        if matches!(snap.status, PlayerStatus::Idle | PlayerStatus::Error) {
                            if !is_manual {
                                let eng = Arc::clone(&tray_engine);
                                tauri::async_runtime::spawn(async move {
                                    let _ = eng.play_next().await;
                                });
                            }
                        } else {
                            tray_engine.toggle_pause();
                        }
                    }
                    "play_next" => {
                        let eng = Arc::clone(&tray_engine);
                        tauri::async_runtime::spawn(async move {
                            let _ = eng.play_next().await;
                        });
                    }
                    "quit" => {
                        if let Some(w) = app.get_webview_window(DESKTOP_LYRICS_LABEL) {
                            let _ = w.destroy();
                        }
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

            let taken_guard = single_instance_slot.lock().ok().and_then(|mut g| g.take());
            app.manage(AppState {
                engine,
                playercap_rt,
                desktop_lyrics_click_through,
                desktop_lyrics_lock,
                single_instance: parking_lot::Mutex::new(taken_guard),
            });
            Ok(())
        })
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                let state = window.state::<AppState>();
                if window.label() == DESKTOP_LYRICS_LABEL {
                    api.prevent_close();
                    let _ = window.hide();
                    let status = current_desktop_lyrics_status(
                        window.app_handle(),
                        &state.desktop_lyrics_click_through,
                    );
                    let _ = window.app_handle().emit(DESKTOP_LYRICS_STATE_EVENT, status);
                    return;
                }
                if state.engine.snapshot().config.close_to_tray {
                    api.prevent_close();
                    let _ = window.hide();
                } else {
                    if let Some(w) = window.app_handle().get_webview_window(DESKTOP_LYRICS_LABEL) {
                        let _ = w.destroy();
                    }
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
            commands::set_lyric_offset_ms,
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
            commands::download_update,
            commands::cancel_update_download,
            commands::install_downloaded_update,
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
            commands::toggle_desktop_lyrics,
            commands::set_desktop_lyrics_click_through,
            commands::get_desktop_lyrics_state,
            commands::restart_as_admin,
            commands::get_playercap_status,
            commands::list_effect_mods,
            commands::import_effect_mod_zip,
            commands::toggle_effect_mod,
            commands::delete_effect_mod,
        ])
        .build(tauri::generate_context!())
        .expect("error while building FireflyStage desktop application")
        .run(|app_handle, event| {
            if let tauri::RunEvent::Exit = event {
                if let Some(w) = app_handle.get_webview_window(DESKTOP_LYRICS_LABEL) {
                    let _ = w.destroy();
                }
                if let Some(state) = app_handle.try_state::<AppState>() {
                    state.engine.prepare_shutdown();
                }
            }
        });
}
