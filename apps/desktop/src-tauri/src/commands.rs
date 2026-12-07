use base64::Engine as _;
use firefly_core::config::{AppConfig, AutoPlayMode, PlayOrderMode};
use firefly_core::effect_mods::EffectModInfo;
use firefly_core::model::{
    BlacklistEntry, BlacklistKind, FireflyBackupBundle, PlaybackMode, QueueItem, SavedPlaylist,
    StageSnapshot,
};
use firefly_core::mpv::MpvProbeResult;
use firefly_core::obs::{ObsInjectResult, ObsProbeStatus};
use firefly_core::player::AudioDeviceInfo;
use firefly_core::updater::UpdateCheckResult;
use firefly_core::FireflyEngine;
use firefly_liveroom::SavedRoomProfile;
use firefly_miaosic::{MediaInfo, ProviderAuthStatus, QrLoginPollResult, QrLoginSession};
use serde::Serialize;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tauri::{Emitter, Manager, State};

pub const DESKTOP_LYRICS_LABEL: &str = "desktop-lyrics";
pub const DESKTOP_LYRICS_STATE_EVENT: &str = "firefly://desktop-lyrics-state";
/// Must match `tauri.conf.json` `windows[0].additionalBrowserArgs` byte-for-byte so both
/// `"main"` and `"desktop-lyrics"` share the same WebView2 Environment without occlusion/background throttling.
const WEBVIEW2_NO_THROTTLE_ARGS: &str = "--disable-background-timer-throttling --disable-backgrounding-occluded-windows --disable-renderer-backgrounding --disable-features=CalculateNativeWinOcclusion,IntensiveWakeUpThrottling,msWebOOUI,msPdfOOUI,msSmartScreenProtection --autoplay-policy=no-user-gesture-required";

#[derive(Debug, Clone, Copy, Serialize)]
pub struct DesktopLyricsStatus {
    pub visible: bool,
    pub click_through: bool,
}

pub struct AppState {
    pub engine: Arc<FireflyEngine>,
    pub playercap_rt: Arc<firefly_server::playercap::PlayerCapRuntime>,
    pub desktop_lyrics_click_through: Arc<AtomicBool>,
    /// Serializes lazy creation/show/hide/click-through changes so rapid double-clicks
    /// can never race to create two `"desktop-lyrics"` windows simultaneously.
    pub desktop_lyrics_lock: Arc<parking_lot::Mutex<()>>,
    /// Held for the process lifetime and released cleanly before `restart_as_admin` relaunches.
    pub single_instance: parking_lot::Mutex<Option<crate::single_instance::SingleInstanceGuard>>,
}

pub fn current_desktop_lyrics_status(
    app: &tauri::AppHandle,
    click_through: &AtomicBool,
) -> DesktopLyricsStatus {
    let visible = app
        .get_webview_window(DESKTOP_LYRICS_LABEL)
        .and_then(|w| w.is_visible().ok())
        .unwrap_or(false);
    DesktopLyricsStatus {
        visible,
        click_through: click_through.load(Ordering::Relaxed),
    }
}

pub fn toggle_desktop_lyrics_window(
    app: &tauri::AppHandle,
    click_through: &AtomicBool,
    lock: &parking_lot::Mutex<()>,
) -> Result<DesktopLyricsStatus, String> {
    let _guard = lock.lock();
    if let Some(w) = app.get_webview_window(DESKTOP_LYRICS_LABEL) {
        let is_vis = w.is_visible().unwrap_or(false);
        if is_vis {
            tracing::info!("Hiding desktop-lyrics teleprompter window");
            let _ = w.hide();
        } else {
            let ct = click_through.load(Ordering::Relaxed);
            tracing::info!(click_through = ct, "Showing existing desktop-lyrics teleprompter window");
            let _ = w.unminimize();
            let _ = w.show();
            let _ = w.set_always_on_top(true);
            let _ = w.set_ignore_cursor_events(ct);
        }
    } else {
        tracing::info!("Creating new desktop-lyrics teleprompter WebviewWindow off UI thread");
        let (init_w, init_h, init_pos) = if let Ok(Some(mon)) = app.primary_monitor() {
            let scale = mon.scale_factor().max(0.5);
            let mon_w = mon.size().width as f64 / scale;
            let mon_h = mon.size().height as f64 / scale;
            let mon_x = mon.position().x as f64 / scale;
            let mon_y = mon.position().y as f64 / scale;
            let w = (mon_w - 40.0).clamp(440.0, 880.0);
            let h = (mon_h - 80.0).clamp(140.0, 260.0);
            let x = mon_x + ((mon_w - w) / 2.0).max(20.0);
            let y = mon_y + (mon_h - h - 40.0).max(40.0);
            (w, h, Some((x, y)))
        } else {
            (880.0, 260.0, None)
        };

        let mut builder = tauri::WebviewWindowBuilder::new(
            app,
            DESKTOP_LYRICS_LABEL,
            tauri::WebviewUrl::App("desktop-lyrics.html".into()),
        )
        .title("萤幕 · 桌面悬浮提词窗")
        .inner_size(init_w, init_h)
        .min_inner_size(440.0, 140.0)
        .transparent(true)
        .decorations(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .shadow(false)
        .resizable(true)
        .visible(true)
        .additional_browser_args(WEBVIEW2_NO_THROTTLE_ARGS);

        if let Some((x, y)) = init_pos {
            builder = builder.position(x, y);
        } else {
            builder = builder.center();
        }

        let win = builder
            .build()
            .map_err(|e| format!("创建桌面提词窗失败: {e}"))?;
        let ct = click_through.load(Ordering::Relaxed);
        let _ = win.set_always_on_top(true);
        let _ = win.set_ignore_cursor_events(ct);
        let _ = win.show();
    }

    let status = current_desktop_lyrics_status(app, click_through);
    let _ = app.emit(DESKTOP_LYRICS_STATE_EVENT, status);
    Ok(status)
}

pub fn set_desktop_lyrics_click_through_state(
    app: &tauri::AppHandle,
    click_through: &AtomicBool,
    lock: &parking_lot::Mutex<()>,
    ignore: bool,
) -> Result<DesktopLyricsStatus, String> {
    let _guard = lock.lock();
    if let Some(w) = app.get_webview_window(DESKTOP_LYRICS_LABEL) {
        w.set_ignore_cursor_events(ignore)
            .map_err(|e| format!("设置提词窗鼠标穿透失败: {e}"))?;
        if !ignore && w.is_visible().unwrap_or(false) {
            let _ = w.set_always_on_top(true);
        }
    }
    click_through.store(ignore, Ordering::Relaxed);
    let status = current_desktop_lyrics_status(app, click_through);
    let _ = app.emit(DESKTOP_LYRICS_STATE_EVENT, status);
    Ok(status)
}

#[tauri::command]
pub fn get_snapshot(state: State<'_, AppState>) -> StageSnapshot {
    state.engine.snapshot()
}

#[tauri::command]
pub async fn search_media(
    state: State<'_, AppState>,
    provider: String,
    keyword: String,
    page: Option<usize>,
    size: Option<usize>,
) -> Result<Vec<MediaInfo>, String> {
    state
        .engine
        .search(&provider, &keyword, page.unwrap_or(1), size.unwrap_or(15))
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn enqueue_media(
    state: State<'_, AppState>,
    media: MediaInfo,
    mode: PlaybackMode,
    play_now: bool,
) -> Result<QueueItem, String> {
    state
        .engine
        .enqueue_manual(media, mode, play_now)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn play_next(state: State<'_, AppState>) -> Result<(), String> {
    state.engine.play_next().await.map_err(|e| e.to_string())
}

#[tauri::command]
pub fn toggle_pause(state: State<'_, AppState>) {
    state.engine.toggle_pause();
}

#[tauri::command]
pub fn stop_playback(state: State<'_, AppState>) {
    state.engine.stop();
}

#[tauri::command]
pub fn seek_playback(state: State<'_, AppState>, secs: f64) {
    state.engine.seek(secs);
}

#[tauri::command]
pub fn set_video_playback_rate(state: State<'_, AppState>, rate: f32) {
    state.engine.set_video_playback_rate(rate);
}

#[tauri::command]
pub async fn set_video_quality(
    state: State<'_, AppState>,
    quality: String,
) -> Result<(), String> {
    state
        .engine
        .set_video_quality(quality)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn list_system_fonts(state: State<'_, AppState>) -> Result<Vec<String>, String> {
    let eng = Arc::clone(&state.engine);
    tokio::task::spawn_blocking(move || eng.list_system_fonts())
        .await
        .map_err(|e| format!("读取系统字体列表任务异常: {e}"))
}

#[tauri::command]
pub async fn probe_obs(
    state: State<'_, AppState>,
    host: Option<String>,
    port: Option<u16>,
    password: Option<String>,
) -> Result<ObsProbeStatus, String> {
    Ok(state.engine.probe_obs(host, port, password).await)
}

#[tauri::command]
pub async fn inject_obs_sources(
    state: State<'_, AppState>,
    scene_name: Option<String>,
    widgets: Vec<String>,
    host: Option<String>,
    port: Option<u16>,
    password: Option<String>,
    source: Option<String>,
) -> Result<ObsInjectResult, String> {
    state
        .engine
        .inject_obs_sources(scene_name, widgets, host, port, password, source)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn refresh_obs_sources(
    state: State<'_, AppState>,
    host: Option<String>,
    port: Option<u16>,
    password: Option<String>,
) -> Result<Vec<String>, String> {
    state
        .engine
        .refresh_obs_sources(host, port, password)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn set_volume(state: State<'_, AppState>, volume: f32) {
    state.engine.set_volume(volume);
}

#[tauri::command]
pub fn set_muted(state: State<'_, AppState>, muted: bool) {
    state.engine.set_muted(muted);
}

#[tauri::command]
pub async fn set_global_video_enabled(
    state: State<'_, AppState>,
    enabled: bool,
) -> Result<(), String> {
    state
        .engine
        .set_global_video_enabled(enabled)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn toggle_item_mode(state: State<'_, AppState>, item_id: String) -> Result<(), String> {
    state
        .engine
        .toggle_item_playback_mode(&item_id)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn remove_queue_item(state: State<'_, AppState>, item_id: String) {
    state.engine.remove_queue_item(&item_id);
}

#[tauri::command]
pub fn promote_queue_item(state: State<'_, AppState>, item_id: String) {
    state.engine.promote_queue_item(&item_id);
}

#[tauri::command]
pub fn reorder_queue(state: State<'_, AppState>, from: usize, to: usize) {
    state.engine.reorder_queue(from, to);
}

#[tauri::command]
pub fn clear_queue(state: State<'_, AppState>) {
    state.engine.clear_queue();
}

#[tauri::command]
pub async fn import_idle_playlist(
    state: State<'_, AppState>,
    uri: String,
) -> Result<usize, String> {
    state
        .engine
        .import_playlist_to_idle(&uri)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn remove_idle_item(state: State<'_, AppState>, item_id: String) {
    state.engine.remove_idle_item(&item_id);
}

#[tauri::command]
pub fn clear_idle_playlist(state: State<'_, AppState>) {
    state.engine.clear_idle_playlist();
}

#[tauri::command]
pub fn add_blacklist(
    state: State<'_, AppState>,
    kind: BlacklistKind,
    value: String,
    exact: bool,
    reason: String,
) -> Result<BlacklistEntry, String> {
    state
        .engine
        .add_blacklist(kind, value, exact, reason)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn remove_blacklist(state: State<'_, AppState>, id: String) {
    state.engine.remove_blacklist(&id);
}

#[tauri::command]
pub fn update_config(state: State<'_, AppState>, config: AppConfig) -> Result<(), String> {
    state.engine.update_config(config).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn set_lyric_offset_ms(state: State<'_, AppState>, offset_ms: i32) -> Result<i32, String> {
    state
        .engine
        .set_lyric_offset_ms(offset_ms)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn connect_room(state: State<'_, AppState>, room_id: u64, cookie: Option<String>) {
    state.engine.connect_room(room_id, cookie);
}

#[tauri::command]
pub fn disconnect_room(state: State<'_, AppState>) {
    state.engine.disconnect_room();
}

#[tauri::command]
pub fn connect_room_profile(state: State<'_, AppState>, profile: SavedRoomProfile) {
    state.engine.connect_room_profile(profile);
}

#[tauri::command]
pub fn disconnect_room_slot(state: State<'_, AppState>, slot_id: String) {
    state.engine.disconnect_room_slot(&slot_id);
}

#[tauri::command]
pub fn remove_room_profile(state: State<'_, AppState>, slot_id: String) {
    state.engine.remove_room_profile(&slot_id);
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub fn inject_mock_danmaku(
    state: State<'_, AppState>,
    username: String,
    uid: Option<String>,
    is_anchor: Option<bool>,
    is_admin: bool,
    guard_level: u8,
    medal_name: Option<String>,
    medal_level: Option<u32>,
    medal_lighted: Option<bool>,
    text: String,
    sc_price_cny: Option<u64>,
) {
    state.engine.inject_mock_danmaku_full(
        username,
        uid,
        is_anchor.unwrap_or(false),
        is_admin,
        guard_level,
        medal_name,
        medal_level,
        medal_lighted,
        text,
        sc_price_cny,
    );
}

#[tauri::command]
pub async fn get_auth_statuses(state: State<'_, AppState>) -> Result<Vec<ProviderAuthStatus>, String> {
    Ok(state.engine.auth_statuses().await)
}

#[tauri::command]
pub async fn qr_login_start(
    state: State<'_, AppState>,
    provider: String,
    channel: Option<String>,
) -> Result<QrLoginSession, String> {
    state
        .engine
        .qr_login_start_channel(&provider, channel.as_deref())
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn qr_login_poll(
    state: State<'_, AppState>,
    session: QrLoginSession,
) -> Result<QrLoginPollResult, String> {
    state
        .engine
        .qr_login_poll(&session)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn set_provider_cookie(
    state: State<'_, AppState>,
    provider: String,
    cookie: String,
) -> Result<ProviderAuthStatus, String> {
    state
        .engine
        .set_provider_cookie(&provider, &cookie)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn logout_provider(state: State<'_, AppState>, provider: String) -> Result<(), String> {
    state
        .engine
        .logout_provider(&provider)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn report_video_progress(
    state: State<'_, AppState>,
    track_id: String,
    position_secs: f64,
    duration_secs: f64,
) {
    state
        .engine
        .report_video_progress_with_origin(&track_id, position_secs, duration_secs, false);
}

#[tauri::command]
pub async fn report_video_ended(
    state: State<'_, AppState>,
    track_id: String,
) -> Result<(), String> {
    state
        .engine
        .report_video_ended(&track_id)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn list_audio_devices(state: State<'_, AppState>) -> Vec<AudioDeviceInfo> {
    state.engine.list_audio_devices()
}

#[tauri::command]
pub fn set_audio_output_device(state: State<'_, AppState>, device_name: Option<String>) {
    state.engine.set_audio_output_device(device_name);
}

#[tauri::command]
pub async fn rescan_local_library(state: State<'_, AppState>) -> Result<usize, String> {
    let eng = Arc::clone(&state.engine);
    tokio::task::spawn_blocking(move || eng.rescan_local_library())
        .await
        .map_err(|e| format!("扫描本地曲库任务异常: {e}"))
}

#[tauri::command]
pub fn set_play_order_mode(state: State<'_, AppState>, mode: PlayOrderMode) {
    state.engine.set_play_order_mode(mode);
}

#[tauri::command]
pub fn create_playlist(state: State<'_, AppState>, name: String) -> SavedPlaylist {
    state.engine.create_playlist(name)
}

#[tauri::command]
pub fn rename_playlist(state: State<'_, AppState>, playlist_id: String, name: String) {
    state.engine.rename_playlist(&playlist_id, name);
}

#[tauri::command]
pub fn delete_playlist(state: State<'_, AppState>, playlist_id: String) {
    state.engine.delete_playlist(&playlist_id);
}

#[tauri::command]
pub fn set_active_playlist(state: State<'_, AppState>, playlist_id: String) {
    state.engine.set_active_playlist(&playlist_id);
}

#[tauri::command]
pub async fn import_playlist_to(
    state: State<'_, AppState>,
    playlist_id: Option<String>,
    uri: String,
) -> Result<usize, String> {
    state
        .engine
        .import_playlist_to(playlist_id.as_deref(), &uri)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn add_media_to_playlist(
    state: State<'_, AppState>,
    playlist_id: Option<String>,
    media: MediaInfo,
) {
    state
        .engine
        .add_media_to_playlist(playlist_id.as_deref(), media);
}

#[tauri::command]
pub async fn refresh_playlist(
    state: State<'_, AppState>,
    playlist_id: String,
) -> Result<usize, String> {
    state
        .engine
        .refresh_playlist(&playlist_id)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn play_playlist_item(
    state: State<'_, AppState>,
    playlist_id: String,
    item_id: String,
) -> Result<(), String> {
    state
        .engine
        .play_playlist_item(&playlist_id, &item_id)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn remove_playlist_item(state: State<'_, AppState>, playlist_id: String, item_id: String) {
    state
        .engine
        .remove_playlist_item(&playlist_id, &item_id);
}

#[tauri::command]
pub async fn sync_netease_daily(state: State<'_, AppState>) -> Result<usize, String> {
    state
        .engine
        .sync_netease_daily_recommend(true)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn probe_mpv(
    state: State<'_, AppState>,
    path: Option<String>,
) -> Result<MpvProbeResult, String> {
    let eng = Arc::clone(&state.engine);
    tokio::task::spawn_blocking(move || eng.probe_mpv(path.as_deref()))
        .await
        .map_err(|e| format!("检测 mpv 任务异常: {e}"))
}

#[tauri::command]
pub async fn check_for_updates(state: State<'_, AppState>) -> Result<UpdateCheckResult, String> {
    Ok(state.engine.check_for_updates().await)
}

#[tauri::command]
pub async fn download_update(state: State<'_, AppState>) -> Result<UpdateCheckResult, String> {
    state.engine.download_update().await
}

#[tauri::command]
pub fn cancel_update_download(state: State<'_, AppState>) -> bool {
    state.engine.cancel_update_download()
}

/// Live-safe installer launcher: re-verifies SHA-256 on disk (TOCTOU guard), launches the verified
/// NSIS installer with CWD set to the updates folder (never inheriting the install directory handle),
/// cleanly tears down audio/OBS/danmaku & single-instance mutex, and exits FireflyStage.
#[tauri::command]
pub async fn install_downloaded_update(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        use std::ffi::OsStr;
        use std::os::windows::ffi::OsStrExt;

        #[link(name = "shell32")]
        extern "system" {
            fn ShellExecuteW(
                hwnd: *mut std::ffi::c_void,
                lp_operation: *const u16,
                lp_file: *const u16,
                lp_parameters: *const u16,
                lp_directory: *const u16,
                n_show_cmd: i32,
            ) -> isize;
        }

        let eng = Arc::clone(&state.engine);
        let installer_path = tokio::task::spawn_blocking(move || {
            eng.prepare_verified_installer_path()
        })
        .await
        .map_err(|e| format!("校验安装包任务异常: {e}"))??;

        let installer_dir = installer_path
            .parent()
            .ok_or_else(|| "无法解析安装包所在目录".to_string())?;

        let verb: Vec<u16> = OsStr::new("runas")
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let file: Vec<u16> = installer_path
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let dir: Vec<u16> = installer_dir
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();

        // Release single-instance mutex before spawning the installer so the upgraded app can launch cleanly.
        let prev_guard = state.single_instance.lock().take();
        drop(prev_guard);

        let ret = unsafe {
            ShellExecuteW(
                std::ptr::null_mut(),
                verb.as_ptr(),
                file.as_ptr(),
                std::ptr::null(),
                dir.as_ptr(),
                1, // SW_SHOWNORMAL
            )
        };
        if ret <= 32 {
            *state.single_instance.lock() = crate::single_instance::acquire_or_focus_existing();
            return Err("启动安装程序失败或已取消管理员授权弹窗".into());
        }

        if let Some(w) = app.get_webview_window(DESKTOP_LYRICS_LABEL) {
            let _ = w.destroy();
        }
        state.engine.prepare_shutdown();
        app.exit(0);
        Ok(())
    }

    #[cfg(not(target_os = "windows"))]
    {
        let _ = (app, state);
        Err("应用内自动安装目前仅支持 Windows 平台".into())
    }
}

#[tauri::command]
pub fn set_manual_only_mode(state: State<'_, AppState>, enabled: bool) {
    state.engine.set_manual_only_mode(enabled);
}

#[tauri::command]
pub fn set_auto_play_mode(state: State<'_, AppState>, mode: AutoPlayMode) {
    state.engine.set_auto_play_mode(mode);
}

#[tauri::command]
pub async fn play_queue_item(state: State<'_, AppState>, item_id: String) -> Result<(), String> {
    state
        .engine
        .play_queue_item(&item_id)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn open_external_url(app: tauri::AppHandle, url: String) -> Result<(), String> {
    let trimmed = url.trim();
    if !trimmed.starts_with("https://") && !trimmed.starts_with("http://") {
        return Err("仅支持打开 http/https 外部链接".into());
    }
    use tauri_plugin_shell::ShellExt;
    #[allow(deprecated)]
    app.shell()
        .open(trimmed, None)
        .map_err(|e| format!("打开系统浏览器失败: {e}"))
}

#[tauri::command]
pub fn export_backup(state: State<'_, AppState>) -> FireflyBackupBundle {
    state.engine.export_backup()
}

#[tauri::command]
pub fn import_backup(
    state: State<'_, AppState>,
    bundle: FireflyBackupBundle,
) -> Result<String, String> {
    state
        .engine
        .import_backup(bundle)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn open_logs_dir(state: State<'_, AppState>) -> Result<(), String> {
    firefly_core::logging::open_directory_in_os(&state.engine.logs_dir())
        .map_err(|e| format!("打开日志目录失败: {e}"))
}

#[tauri::command]
pub fn open_data_dir(state: State<'_, AppState>) -> Result<(), String> {
    firefly_core::logging::open_directory_in_os(&state.engine.data_dir())
        .map_err(|e| format!("打开数据目录失败: {e}"))
}

/// IMPORTANT: Must be `async` + off the main UI thread on Windows!
/// Calling `WebviewWindowBuilder::build()` synchronously in a Tauri command deadlocks
/// WebView2 COM STA initialization (`wry#583`), leaving a blank transparent HWND that blocks clicks.
#[tauri::command]
pub async fn toggle_desktop_lyrics(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
) -> Result<DesktopLyricsStatus, String> {
    let ct = Arc::clone(&state.desktop_lyrics_click_through);
    let lock = Arc::clone(&state.desktop_lyrics_lock);
    tauri::async_runtime::spawn_blocking(move || toggle_desktop_lyrics_window(&app, &ct, &lock))
        .await
        .map_err(|e| format!("切换桌面提词窗任务异常: {e}"))?
}

#[tauri::command]
pub async fn set_desktop_lyrics_click_through(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    ignore: bool,
) -> Result<DesktopLyricsStatus, String> {
    let ct = Arc::clone(&state.desktop_lyrics_click_through);
    let lock = Arc::clone(&state.desktop_lyrics_lock);
    tauri::async_runtime::spawn_blocking(move || {
        set_desktop_lyrics_click_through_state(&app, &ct, &lock, ignore)
    })
    .await
    .map_err(|e| format!("设置提词窗鼠标穿透任务异常: {e}"))?
}

#[tauri::command]
pub fn get_desktop_lyrics_state(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
) -> DesktopLyricsStatus {
    current_desktop_lyrics_status(&app, &state.desktop_lyrics_click_through)
}

/// Defense-in-depth fallback command: relaunch FireflyStage elevated via Windows `ShellExecuteW("runas")`.
#[tauri::command]
pub async fn restart_as_admin(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        use std::ffi::OsStr;
        use std::os::windows::ffi::OsStrExt;

        #[link(name = "shell32")]
        extern "system" {
            fn ShellExecuteW(
                hwnd: *mut std::ffi::c_void,
                lp_operation: *const u16,
                lp_file: *const u16,
                lp_parameters: *const u16,
                lp_directory: *const u16,
                n_show_cmd: i32,
            ) -> isize;
        }

        let exe = std::env::current_exe().map_err(|e| format!("无法获取当前程序路径: {e}"))?;
        let pid = std::process::id();

        // Release our single-instance mutex BEFORE launching the elevated child; if the user
        // cancels the UAC prompt, re-acquire cleanly without exiting.
        let prev_guard = state.single_instance.lock().take();
        drop(prev_guard);

        let ret = tokio::task::spawn_blocking(move || {
            let verb: Vec<u16> = OsStr::new("runas")
                .encode_wide()
                .chain(std::iter::once(0))
                .collect();
            let file: Vec<u16> = exe
                .as_os_str()
                .encode_wide()
                .chain(std::iter::once(0))
                .collect();
            let params_str = format!("--wait-pid {pid}");
            let params: Vec<u16> = OsStr::new(&params_str)
                .encode_wide()
                .chain(std::iter::once(0))
                .collect();
            unsafe {
                ShellExecuteW(
                    std::ptr::null_mut(),
                    verb.as_ptr(),
                    file.as_ptr(),
                    params.as_ptr(),
                    std::ptr::null(),
                    1, // SW_SHOWNORMAL
                )
            }
        })
        .await
        .map_err(|e| format!("管理员重启任务异常: {e}"))?;

        if ret <= 32 {
            *state.single_instance.lock() = crate::single_instance::acquire_or_focus_existing();
            return Err("未获得管理员权限或用户取消了 UAC 提权弹窗".into());
        }
        if let Some(w) = app.get_webview_window(DESKTOP_LYRICS_LABEL) {
            let _ = w.destroy();
        }
        state.engine.prepare_shutdown();
        app.exit(0);
        Ok(())
    }

    #[cfg(not(target_os = "windows"))]
    {
        let _ = (app, state);
        Err("管理员权限重启仅支持 Windows 平台".into())
    }
}

#[tauri::command]
pub fn get_playercap_status(
    state: State<'_, AppState>,
) -> firefly_server::playercap::PlayerCapRuntimeStatus {
    state.playercap_rt.status()
}

#[tauri::command]
pub fn list_effect_mods(state: State<'_, AppState>) -> Vec<EffectModInfo> {
    state.engine.list_effect_mods()
}

#[tauri::command]
pub async fn import_effect_mod_zip(
    state: State<'_, AppState>,
    zip_base64: String,
) -> Result<EffectModInfo, String> {
    let eng = Arc::clone(&state.engine);
    tokio::task::spawn_blocking(move || {
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(zip_base64.trim())
            .map_err(|_| "无效的 ZIP Base64 数据".to_string())?;
        eng.import_effect_mod_zip(&bytes).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| format!("导入特效模组任务异常: {e}"))?
}

#[tauri::command]
pub fn toggle_effect_mod(
    state: State<'_, AppState>,
    id: String,
    enabled: bool,
) -> Result<EffectModInfo, String> {
    state
        .engine
        .toggle_effect_mod(&id, enabled)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn delete_effect_mod(state: State<'_, AppState>, id: String) -> Result<(), String> {
    state
        .engine
        .delete_effect_mod(&id)
        .map_err(|e| e.to_string())
}
