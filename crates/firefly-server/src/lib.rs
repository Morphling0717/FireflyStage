pub mod proxy;

use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::response::{Html, IntoResponse, Json};
use axum::routing::{get, post};
use axum::Router;
use firefly_core::config::{AppConfig, AutoPlayMode, PlayOrderMode};
use firefly_core::event::EngineEvent;
use firefly_core::model::{BlacklistKind, FireflyBackupBundle, PlaybackMode};
use firefly_core::FireflyEngine;
use firefly_liveroom::SavedRoomProfile;
use firefly_miaosic::{MediaInfo, QrLoginSession};
use futures_util::{SinkExt, StreamExt};
use serde::Deserialize;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use tower_http::cors::{Any, CorsLayer};
use tower_http::services::ServeDir;

#[derive(Debug, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
enum WsClientCommand {
    PlayNext,
    TogglePause,
    Pause,
    Resume,
    Stop,
    SetVolume { volume: f32 },
    SetMuted { muted: bool },
    Seek { secs: f64 },
    SetGlobalVideoEnabled { enabled: bool },
    VideoProgress {
        track_id: String,
        position_secs: f64,
        duration_secs: f64,
    },
    VideoEnded { track_id: String },
}

#[derive(Debug, Deserialize)]
struct SearchQuery {
    provider: Option<String>,
    q: String,
    page: Option<usize>,
    size: Option<usize>,
}

#[derive(Debug, Deserialize)]
struct EnqueueBody {
    media: MediaInfo,
    mode: Option<PlaybackMode>,
    play_now: Option<bool>,
}

#[derive(Debug, Deserialize)]
struct RoomConnectBody {
    room_id: u64,
    cookie: Option<String>,
}

#[derive(Debug, Deserialize)]
struct MockDanmakuBody {
    username: String,
    #[serde(default)]
    uid: Option<String>,
    #[serde(default)]
    is_anchor: bool,
    #[serde(default)]
    is_admin: bool,
    #[serde(default)]
    guard_level: u8,
    #[serde(default)]
    medal_name: Option<String>,
    #[serde(default)]
    medal_level: Option<u32>,
    #[serde(default)]
    medal_lighted: Option<bool>,
    text: String,
    #[serde(default)]
    sc_price_cny: Option<u64>,
}

#[derive(Debug, Deserialize)]
struct BlacklistBody {
    kind: BlacklistKind,
    value: String,
    exact: bool,
    reason: String,
}

#[derive(Debug, Deserialize)]
struct PlaylistImportBody {
    uri: String,
}

#[derive(Debug, Deserialize)]
struct CookieBody {
    provider: String,
    cookie: String,
}

#[derive(Debug, Deserialize)]
struct ProviderBody {
    provider: String,
    #[serde(default)]
    channel: Option<String>,
}

#[derive(Debug, Deserialize)]
struct ProbeMpvBody {
    #[serde(default)]
    path: Option<String>,
}

#[derive(Debug, Deserialize)]
struct IdBody {
    id: String,
}

#[derive(Debug, Deserialize)]
struct ReorderBody {
    from: usize,
    to: usize,
}

pub fn build_router(engine: Arc<FireflyEngine>, static_dist_dir: Option<PathBuf>) -> Router {
    let cors = CorsLayer::new()
        .allow_origin(Any)
        .allow_methods(Any)
        .allow_headers(Any);

    let mut router = Router::new()
        .route("/ws", get(ws_handler))
        .route("/proxy/media/{token}", get(proxy::proxy_media_handler))
        .route("/api/snapshot", get(api_snapshot))
        .route("/api/search", get(api_search))
        .route("/api/queue/enqueue", post(api_enqueue))
        .route("/api/queue/remove", post(api_remove_queue))
        .route("/api/queue/promote", post(api_promote_queue))
        .route("/api/queue/reorder", post(api_reorder_queue))
        .route("/api/queue/clear", post(api_clear_queue))
        .route("/api/queue/toggle_mode", post(api_toggle_item_mode))
        .route("/api/queue/play_item", post(api_play_queue_item))
        .route("/api/idle/import", post(api_import_idle))
        .route("/api/idle/remove", post(api_remove_idle))
        .route("/api/idle/clear", post(api_clear_idle))
        .route("/api/playlists/create", post(api_create_playlist))
        .route("/api/playlists/rename", post(api_rename_playlist))
        .route("/api/playlists/delete", post(api_delete_playlist))
        .route("/api/playlists/activate", post(api_activate_playlist))
        .route("/api/playlists/import", post(api_import_playlist_to))
        .route("/api/playlists/add_media", post(api_add_media_to_playlist))
        .route("/api/playlists/refresh", post(api_refresh_playlist))
        .route("/api/playlists/play_item", post(api_play_playlist_item))
        .route("/api/playlists/remove_item", post(api_remove_playlist_item))
        .route("/api/playlists/sync_netease_daily", post(api_sync_netease_daily))
        .route("/api/audio/devices", get(api_audio_devices))
        .route("/api/audio/device", post(api_set_audio_device))
        .route("/api/audio/probe_mpv", post(api_probe_mpv))
        .route("/api/system/check_update", get(api_check_update))
        .route("/api/system/fonts", get(api_system_fonts))
        .route("/api/system/backup", get(api_export_backup))
        .route("/api/system/restore", post(api_import_backup))
        .route("/api/system/focus_window", post(api_focus_window))
        .route("/api/system/open_logs_dir", post(api_open_logs_dir))
        .route("/api/system/open_data_dir", post(api_open_data_dir))
        .route("/api/obs/probe", post(api_obs_probe))
        .route("/api/obs/inject", post(api_obs_inject))
        .route("/api/obs/refresh", post(api_obs_refresh))
        .route("/api/local/rescan", post(api_rescan_local))
        .route("/api/player/next", post(api_play_next))
        .route("/api/player/toggle_pause", post(api_toggle_pause))
        .route("/api/player/stop", post(api_stop))
        .route("/api/player/seek", post(api_seek))
        .route("/api/player/volume", post(api_set_volume))
        .route("/api/player/order_mode", post(api_set_order_mode))
        .route("/api/player/video_toggle", post(api_set_video_enabled))
        .route("/api/player/video_rate", post(api_set_video_rate))
        .route("/api/player/video_quality", post(api_set_video_quality))
        .route("/api/player/manual_mode", post(api_set_manual_only_mode))
        .route("/api/player/auto_play_mode", post(api_set_auto_play_mode))
        .route("/api/config", post(api_update_config))
        .route("/api/blacklist/add", post(api_add_blacklist))
        .route("/api/blacklist/remove", post(api_remove_blacklist))
        .route("/api/room/connect", post(api_connect_room))
        .route("/api/room/disconnect", post(api_disconnect_room))
        .route("/api/rooms/connect", post(api_connect_room_profile))
        .route("/api/rooms/disconnect", post(api_disconnect_room_slot))
        .route("/api/rooms/remove", post(api_remove_room_profile))
        .route("/api/room/mock_danmaku", post(api_mock_danmaku))
        .route("/api/auth/statuses", get(api_auth_statuses))
        .route("/api/auth/qr_start", post(api_qr_start))
        .route("/api/auth/qr_poll", post(api_qr_poll))
        .route("/api/auth/cookie", post(api_set_cookie))
        .route("/api/auth/logout", post(api_logout))
        .route("/overlay", get(serve_overlay_fallback));

    if let Some(dir) = static_dist_dir {
        if dir.is_dir() {
            let overlay_html = dir.join("overlay.html");
            let serve_dir = ServeDir::new(dir).append_index_html_on_directories(true);
            router = router
                .route(
                    "/overlay.html",
                    get(move || async move {
                        match tokio::fs::read_to_string(&overlay_html).await {
                            Ok(html) => (
                                [(
                                    axum::http::header::CACHE_CONTROL,
                                    "no-store, no-cache, must-revalidate",
                                )],
                                Html(html),
                            )
                                .into_response(),
                            Err(_) => (StatusCode::NOT_FOUND, "overlay.html not built").into_response(),
                        }
                    }),
                )
                .fallback_service(serve_dir);
        }
    }

    router.layer(cors).with_state(engine)
}

/// Spawn the Axum HTTP + WebSocket + Media Proxy server in the background.
pub fn spawn_server(
    engine: Arc<FireflyEngine>,
    port: u16,
    allow_lan: bool,
    static_dist_dir: Option<PathBuf>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let host = if allow_lan { [0, 0, 0, 0] } else { [127, 0, 0, 1] };
        let addr = SocketAddr::from((host, port));
        let app = build_router(Arc::clone(&engine), static_dist_dir);

        match tokio::net::TcpListener::bind(addr).await {
            Ok(listener) => {
                tracing::info!("FireflyStage local server listening on http://{addr}");
                if let Err(err) = axum::serve(listener, app).await {
                    tracing::error!(%err, "Axum server exited with error");
                }
            }
            Err(err) => {
                tracing::error!(%err, %addr, "Failed to bind FireflyStage server port");
                engine.emit_toast(
                    "error",
                    "本地 OBS / API 服务端口被占用",
                    format!("端口 {port} 启动失败（{err}），请关闭占用该端口的程序后重启萤幕"),
                );
            }
        }
    })
}

async fn serve_overlay_fallback() -> Html<&'static str> {
    Html(
        r#"<!doctype html>
<html lang="zh-CN">
<head>
  <meta charset="utf-8" />
  <meta http-equiv="refresh" content="0; url=/overlay.html" />
  <title>FireflyStage OBS Overlay</title>
</head>
<body style="background:transparent;color:#f5b95f;font-family:sans-serif;padding:16px;">
  正在跳转到 FireflyStage OBS 叠加层...
</body>
</html>"#,
    )
}

async fn ws_handler(
    ws: WebSocketUpgrade,
    State(engine): State<Arc<FireflyEngine>>,
) -> impl IntoResponse {
    ws.on_upgrade(move |socket| handle_ws_connection(socket, engine))
}

async fn handle_ws_connection(socket: WebSocket, engine: Arc<FireflyEngine>) {
    let (mut sender, mut receiver) = socket.split();

    // Send initial full snapshot immediately upon connection
    let init_event = EngineEvent::Snapshot(engine.snapshot());
    if let Ok(txt) = serde_json::to_string(&init_event) {
        if sender.send(Message::Text(txt.into())).await.is_err() {
            return;
        }
    }

    let mut rx = engine.events.subscribe();
    let resync_engine = engine.clone();

    let send_task = tokio::spawn(async move {
        loop {
            match rx.recv().await {
                Ok(ev) => {
                    if let Ok(txt) = serde_json::to_string(&ev) {
                        if sender.send(Message::Text(txt.into())).await.is_err() {
                            break;
                        }
                    }
                }
                Err(tokio::sync::broadcast::error::RecvError::Lagged(skipped)) => {
                    tracing::warn!(skipped, "OBS WebSocket client lagged; resyncing full snapshot");
                    let fresh = EngineEvent::Snapshot(resync_engine.snapshot());
                    if let Ok(txt) = serde_json::to_string(&fresh) {
                        if sender.send(Message::Text(txt.into())).await.is_err() {
                            break;
                        }
                    }
                }
                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
            }
        }
    });

    while let Some(Ok(msg)) = receiver.next().await {
        if let Message::Text(txt) = msg {
            if let Ok(cmd) = serde_json::from_str::<WsClientCommand>(&txt) {
                match cmd {
                    WsClientCommand::PlayNext => {
                        let _ = engine.play_next().await;
                    }
                    WsClientCommand::TogglePause => engine.toggle_pause(),
                    WsClientCommand::Pause => engine.pause(),
                    WsClientCommand::Resume => engine.resume(),
                    WsClientCommand::Stop => engine.stop(),
                    WsClientCommand::SetVolume { volume } => engine.set_volume(volume),
                    WsClientCommand::SetMuted { muted } => engine.set_muted(muted),
                    WsClientCommand::Seek { secs } => engine.seek(secs),
                    WsClientCommand::SetGlobalVideoEnabled { enabled } => {
                        let _ = engine.set_global_video_enabled(enabled).await;
                    }
                    WsClientCommand::VideoProgress {
                        track_id,
                        position_secs,
                        duration_secs,
                    } => {
                        engine.report_video_progress(&track_id, position_secs, duration_secs);
                    }
                    WsClientCommand::VideoEnded { track_id } => {
                        let _ = engine.report_video_ended(&track_id).await;
                    }
                }
            }
        }
    }

    send_task.abort();
}

// ---- REST API handlers (shared by browser dev mode & LAN mobile remote) ----

async fn api_snapshot(State(engine): State<Arc<FireflyEngine>>) -> impl IntoResponse {
    Json(engine.snapshot())
}

async fn api_search(
    State(engine): State<Arc<FireflyEngine>>,
    Query(q): Query<SearchQuery>,
) -> impl IntoResponse {
    let provider = q.provider.as_deref().unwrap_or("all");
    match engine
        .search(provider, &q.q, q.page.unwrap_or(1), q.size.unwrap_or(15))
        .await
    {
        Ok(list) => (StatusCode::OK, Json(serde_json::json!({ "items": list }))).into_response(),
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

async fn api_enqueue(
    State(engine): State<Arc<FireflyEngine>>,
    Json(body): Json<EnqueueBody>,
) -> impl IntoResponse {
    match engine
        .enqueue_manual(
            body.media,
            body.mode.unwrap_or(PlaybackMode::AudioOnly),
            body.play_now.unwrap_or(false),
        )
        .await
    {
        Ok(item) => (StatusCode::OK, Json(item)).into_response(),
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

async fn api_remove_queue(
    State(engine): State<Arc<FireflyEngine>>,
    Json(body): Json<IdBody>,
) -> impl IntoResponse {
    engine.remove_queue_item(&body.id);
    StatusCode::NO_CONTENT
}

async fn api_promote_queue(
    State(engine): State<Arc<FireflyEngine>>,
    Json(body): Json<IdBody>,
) -> impl IntoResponse {
    engine.promote_queue_item(&body.id);
    StatusCode::NO_CONTENT
}

async fn api_reorder_queue(
    State(engine): State<Arc<FireflyEngine>>,
    Json(body): Json<ReorderBody>,
) -> impl IntoResponse {
    engine.reorder_queue(body.from, body.to);
    StatusCode::NO_CONTENT
}

async fn api_clear_queue(State(engine): State<Arc<FireflyEngine>>) -> impl IntoResponse {
    engine.clear_queue();
    StatusCode::NO_CONTENT
}

async fn api_toggle_item_mode(
    State(engine): State<Arc<FireflyEngine>>,
    Json(body): Json<IdBody>,
) -> impl IntoResponse {
    let _ = engine.toggle_item_playback_mode(&body.id).await;
    StatusCode::NO_CONTENT
}

async fn api_play_queue_item(
    State(engine): State<Arc<FireflyEngine>>,
    Json(body): Json<IdBody>,
) -> impl IntoResponse {
    match engine.play_queue_item(&body.id).await {
        Ok(_) => StatusCode::NO_CONTENT.into_response(),
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

async fn api_import_idle(
    State(engine): State<Arc<FireflyEngine>>,
    Json(body): Json<PlaylistImportBody>,
) -> impl IntoResponse {
    match engine.import_playlist_to_idle(&body.uri).await {
        Ok(count) => (StatusCode::OK, Json(serde_json::json!({ "count": count }))).into_response(),
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

async fn api_remove_idle(
    State(engine): State<Arc<FireflyEngine>>,
    Json(body): Json<IdBody>,
) -> impl IntoResponse {
    engine.remove_idle_item(&body.id);
    StatusCode::NO_CONTENT
}

async fn api_clear_idle(State(engine): State<Arc<FireflyEngine>>) -> impl IntoResponse {
    engine.clear_idle_playlist();
    StatusCode::NO_CONTENT
}

#[derive(Deserialize)]
struct NameBody {
    name: String,
}

#[derive(Deserialize)]
struct RenameBody {
    id: String,
    name: String,
}

#[derive(Deserialize)]
struct ImportToBody {
    playlist_id: Option<String>,
    uri: String,
}

#[derive(Deserialize)]
struct AddMediaToPlaylistBody {
    playlist_id: Option<String>,
    media: MediaInfo,
}

#[derive(Deserialize)]
struct AudioDeviceBody {
    device_name: Option<String>,
}

#[derive(Deserialize)]
struct OrderModeBody {
    mode: PlayOrderMode,
}

async fn api_create_playlist(
    State(engine): State<Arc<FireflyEngine>>,
    Json(body): Json<NameBody>,
) -> impl IntoResponse {
    Json(engine.create_playlist(body.name))
}

async fn api_rename_playlist(
    State(engine): State<Arc<FireflyEngine>>,
    Json(body): Json<RenameBody>,
) -> impl IntoResponse {
    engine.rename_playlist(&body.id, body.name);
    StatusCode::NO_CONTENT
}

async fn api_delete_playlist(
    State(engine): State<Arc<FireflyEngine>>,
    Json(body): Json<IdBody>,
) -> impl IntoResponse {
    engine.delete_playlist(&body.id);
    StatusCode::NO_CONTENT
}

async fn api_activate_playlist(
    State(engine): State<Arc<FireflyEngine>>,
    Json(body): Json<IdBody>,
) -> impl IntoResponse {
    engine.set_active_playlist(&body.id);
    StatusCode::NO_CONTENT
}

async fn api_import_playlist_to(
    State(engine): State<Arc<FireflyEngine>>,
    Json(body): Json<ImportToBody>,
) -> impl IntoResponse {
    match engine
        .import_playlist_to(body.playlist_id.as_deref(), &body.uri)
        .await
    {
        Ok(count) => (StatusCode::OK, Json(serde_json::json!({ "count": count }))).into_response(),
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

#[derive(Deserialize)]
struct PlaylistItemBody {
    playlist_id: String,
    item_id: String,
}

async fn api_add_media_to_playlist(
    State(engine): State<Arc<FireflyEngine>>,
    Json(body): Json<AddMediaToPlaylistBody>,
) -> impl IntoResponse {
    engine.add_media_to_playlist(body.playlist_id.as_deref(), body.media);
    StatusCode::NO_CONTENT
}

async fn api_refresh_playlist(
    State(engine): State<Arc<FireflyEngine>>,
    Json(body): Json<IdBody>,
) -> impl IntoResponse {
    match engine.refresh_playlist(&body.id).await {
        Ok(count) => (StatusCode::OK, Json(serde_json::json!({ "count": count }))).into_response(),
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

async fn api_play_playlist_item(
    State(engine): State<Arc<FireflyEngine>>,
    Json(body): Json<PlaylistItemBody>,
) -> impl IntoResponse {
    match engine
        .play_playlist_item(&body.playlist_id, &body.item_id)
        .await
    {
        Ok(_) => StatusCode::NO_CONTENT.into_response(),
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

async fn api_remove_playlist_item(
    State(engine): State<Arc<FireflyEngine>>,
    Json(body): Json<PlaylistItemBody>,
) -> impl IntoResponse {
    engine.remove_playlist_item(&body.playlist_id, &body.item_id);
    StatusCode::NO_CONTENT
}

async fn api_sync_netease_daily(State(engine): State<Arc<FireflyEngine>>) -> impl IntoResponse {
    match engine.sync_netease_daily_recommend(true).await {
        Ok(count) => (StatusCode::OK, Json(serde_json::json!({ "count": count }))).into_response(),
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

async fn api_audio_devices(State(engine): State<Arc<FireflyEngine>>) -> impl IntoResponse {
    Json(engine.list_audio_devices())
}

async fn api_set_audio_device(
    State(engine): State<Arc<FireflyEngine>>,
    Json(body): Json<AudioDeviceBody>,
) -> impl IntoResponse {
    engine.set_audio_output_device(body.device_name);
    StatusCode::NO_CONTENT
}

async fn api_probe_mpv(
    State(engine): State<Arc<FireflyEngine>>,
    Json(body): Json<ProbeMpvBody>,
) -> impl IntoResponse {
    Json(engine.probe_mpv(body.path.as_deref()))
}

async fn api_check_update(State(engine): State<Arc<FireflyEngine>>) -> impl IntoResponse {
    Json(engine.check_for_updates().await)
}

async fn api_system_fonts(State(engine): State<Arc<FireflyEngine>>) -> impl IntoResponse {
    Json(engine.list_system_fonts())
}

#[derive(Deserialize, Default)]
struct ObsConnBody {
    #[serde(default)]
    host: Option<String>,
    #[serde(default)]
    port: Option<u16>,
    #[serde(default)]
    password: Option<String>,
}

#[derive(Deserialize, Default)]
struct ObsInjectBody {
    #[serde(default)]
    scene_name: Option<String>,
    #[serde(default)]
    widgets: Vec<String>,
    #[serde(default)]
    host: Option<String>,
    #[serde(default)]
    port: Option<u16>,
    #[serde(default)]
    password: Option<String>,
}

async fn api_obs_probe(
    State(engine): State<Arc<FireflyEngine>>,
    Json(body): Json<ObsConnBody>,
) -> impl IntoResponse {
    Json(engine.probe_obs(body.host, body.port, body.password).await)
}

async fn api_obs_inject(
    State(engine): State<Arc<FireflyEngine>>,
    Json(body): Json<ObsInjectBody>,
) -> impl IntoResponse {
    match engine
        .inject_obs_sources(
            body.scene_name,
            body.widgets,
            body.host,
            body.port,
            body.password,
        )
        .await
    {
        Ok(res) => (StatusCode::OK, Json(res)).into_response(),
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

async fn api_obs_refresh(
    State(engine): State<Arc<FireflyEngine>>,
    Json(body): Json<ObsConnBody>,
) -> impl IntoResponse {
    match engine
        .refresh_obs_sources(body.host, body.port, body.password)
        .await
    {
        Ok(refreshed) => (
            StatusCode::OK,
            Json(serde_json::json!({ "refreshed": refreshed })),
        )
            .into_response(),
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

async fn api_rescan_local(State(engine): State<Arc<FireflyEngine>>) -> impl IntoResponse {
    let count = engine.rescan_local_library();
    Json(serde_json::json!({ "dirs": count }))
}

async fn api_set_order_mode(
    State(engine): State<Arc<FireflyEngine>>,
    Json(body): Json<OrderModeBody>,
) -> impl IntoResponse {
    engine.set_play_order_mode(body.mode);
    StatusCode::NO_CONTENT
}

async fn api_play_next(State(engine): State<Arc<FireflyEngine>>) -> impl IntoResponse {
    let _ = engine.play_next().await;
    StatusCode::NO_CONTENT
}

async fn api_toggle_pause(State(engine): State<Arc<FireflyEngine>>) -> impl IntoResponse {
    engine.toggle_pause();
    StatusCode::NO_CONTENT
}

async fn api_stop(State(engine): State<Arc<FireflyEngine>>) -> impl IntoResponse {
    engine.stop();
    StatusCode::NO_CONTENT
}

#[derive(Deserialize)]
struct SeekBody {
    secs: f64,
}

async fn api_seek(
    State(engine): State<Arc<FireflyEngine>>,
    Json(body): Json<SeekBody>,
) -> impl IntoResponse {
    engine.seek(body.secs);
    StatusCode::NO_CONTENT
}

#[derive(Deserialize)]
struct VolumeBody {
    volume: Option<f32>,
    muted: Option<bool>,
}

async fn api_set_volume(
    State(engine): State<Arc<FireflyEngine>>,
    Json(body): Json<VolumeBody>,
) -> impl IntoResponse {
    if let Some(v) = body.volume {
        engine.set_volume(v);
    }
    if let Some(m) = body.muted {
        engine.set_muted(m);
    }
    StatusCode::NO_CONTENT
}

#[derive(Deserialize)]
struct VideoToggleBody {
    enabled: bool,
}

async fn api_set_video_enabled(
    State(engine): State<Arc<FireflyEngine>>,
    Json(body): Json<VideoToggleBody>,
) -> impl IntoResponse {
    let _ = engine.set_global_video_enabled(body.enabled).await;
    StatusCode::NO_CONTENT
}

#[derive(Deserialize)]
struct VideoRateBody {
    rate: f32,
}

async fn api_set_video_rate(
    State(engine): State<Arc<FireflyEngine>>,
    Json(body): Json<VideoRateBody>,
) -> impl IntoResponse {
    engine.set_video_playback_rate(body.rate);
    StatusCode::NO_CONTENT
}

#[derive(Deserialize)]
struct VideoQualityBody {
    quality: String,
}

async fn api_set_video_quality(
    State(engine): State<Arc<FireflyEngine>>,
    Json(body): Json<VideoQualityBody>,
) -> impl IntoResponse {
    match engine.set_video_quality(body.quality).await {
        Ok(_) => StatusCode::NO_CONTENT.into_response(),
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

#[derive(Deserialize)]
struct AutoPlayModeBody {
    mode: AutoPlayMode,
}

async fn api_set_manual_only_mode(
    State(engine): State<Arc<FireflyEngine>>,
    Json(body): Json<VideoToggleBody>,
) -> impl IntoResponse {
    engine.set_manual_only_mode(body.enabled);
    StatusCode::NO_CONTENT
}

async fn api_set_auto_play_mode(
    State(engine): State<Arc<FireflyEngine>>,
    Json(body): Json<AutoPlayModeBody>,
) -> impl IntoResponse {
    engine.set_auto_play_mode(body.mode);
    StatusCode::NO_CONTENT
}

async fn api_update_config(
    State(engine): State<Arc<FireflyEngine>>,
    Json(cfg): Json<AppConfig>,
) -> impl IntoResponse {
    match engine.update_config(cfg) {
        Ok(_) => StatusCode::NO_CONTENT.into_response(),
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

async fn api_add_blacklist(
    State(engine): State<Arc<FireflyEngine>>,
    Json(body): Json<BlacklistBody>,
) -> impl IntoResponse {
    let entry = engine.add_blacklist(body.kind, body.value, body.exact, body.reason);
    Json(entry)
}

async fn api_remove_blacklist(
    State(engine): State<Arc<FireflyEngine>>,
    Json(body): Json<IdBody>,
) -> impl IntoResponse {
    engine.remove_blacklist(&body.id);
    StatusCode::NO_CONTENT
}

async fn api_connect_room(
    State(engine): State<Arc<FireflyEngine>>,
    Json(body): Json<RoomConnectBody>,
) -> impl IntoResponse {
    engine.connect_room(body.room_id, body.cookie);
    StatusCode::NO_CONTENT
}

async fn api_disconnect_room(State(engine): State<Arc<FireflyEngine>>) -> impl IntoResponse {
    engine.disconnect_room();
    StatusCode::NO_CONTENT
}

async fn api_connect_room_profile(
    State(engine): State<Arc<FireflyEngine>>,
    Json(profile): Json<SavedRoomProfile>,
) -> impl IntoResponse {
    engine.connect_room_profile(profile);
    StatusCode::NO_CONTENT
}

async fn api_disconnect_room_slot(
    State(engine): State<Arc<FireflyEngine>>,
    Json(body): Json<IdBody>,
) -> impl IntoResponse {
    engine.disconnect_room_slot(&body.id);
    StatusCode::NO_CONTENT
}

async fn api_remove_room_profile(
    State(engine): State<Arc<FireflyEngine>>,
    Json(body): Json<IdBody>,
) -> impl IntoResponse {
    engine.remove_room_profile(&body.id);
    StatusCode::NO_CONTENT
}

async fn api_mock_danmaku(
    State(engine): State<Arc<FireflyEngine>>,
    Json(body): Json<MockDanmakuBody>,
) -> impl IntoResponse {
    engine.inject_mock_danmaku_full(
        body.username,
        body.uid,
        body.is_anchor,
        body.is_admin,
        body.guard_level,
        body.medal_name,
        body.medal_level,
        body.medal_lighted,
        body.text,
        body.sc_price_cny,
    );
    StatusCode::NO_CONTENT
}

async fn api_auth_statuses(State(engine): State<Arc<FireflyEngine>>) -> impl IntoResponse {
    Json(engine.auth_statuses().await)
}

async fn api_qr_start(
    State(engine): State<Arc<FireflyEngine>>,
    Json(body): Json<ProviderBody>,
) -> impl IntoResponse {
    match engine
        .qr_login_start_channel(&body.provider, body.channel.as_deref())
        .await
    {
        Ok(sess) => (StatusCode::OK, Json(sess)).into_response(),
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

async fn api_qr_poll(
    State(engine): State<Arc<FireflyEngine>>,
    Json(sess): Json<QrLoginSession>,
) -> impl IntoResponse {
    match engine.qr_login_poll(&sess).await {
        Ok(res) => (StatusCode::OK, Json(res)).into_response(),
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

async fn api_set_cookie(
    State(engine): State<Arc<FireflyEngine>>,
    Json(body): Json<CookieBody>,
) -> impl IntoResponse {
    match engine.set_provider_cookie(&body.provider, &body.cookie).await {
        Ok(st) => (StatusCode::OK, Json(st)).into_response(),
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

async fn api_logout(
    State(engine): State<Arc<FireflyEngine>>,
    Json(body): Json<ProviderBody>,
) -> impl IntoResponse {
    let _ = engine.logout_provider(&body.provider).await;
    StatusCode::NO_CONTENT
}

async fn api_export_backup(State(engine): State<Arc<FireflyEngine>>) -> impl IntoResponse {
    Json(engine.export_backup())
}

async fn api_import_backup(
    State(engine): State<Arc<FireflyEngine>>,
    Json(bundle): Json<FireflyBackupBundle>,
) -> impl IntoResponse {
    match engine.import_backup(bundle) {
        Ok(msg) => (StatusCode::OK, Json(serde_json::json!({ "message": msg }))).into_response(),
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

async fn api_focus_window(State(engine): State<Arc<FireflyEngine>>) -> impl IntoResponse {
    engine.request_focus_main_window();
    StatusCode::NO_CONTENT
}

async fn api_open_logs_dir(State(engine): State<Arc<FireflyEngine>>) -> impl IntoResponse {
    match firefly_core::logging::open_directory_in_os(&engine.logs_dir()) {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

async fn api_open_data_dir(State(engine): State<Arc<FireflyEngine>>) -> impl IntoResponse {
    match firefly_core::logging::open_directory_in_os(&engine.data_dir()) {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}
