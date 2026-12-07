use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::sse::{Event as SseEvent, KeepAlive, Sse};
use axum::response::{IntoResponse, Json};
use axum::routing::get;
use axum::Router;
use base64::Engine as _;
use firefly_audiocap::{LinearAudioFrame, SpectrumSubscription, LINEAR_SPECTRUM_BINS};
use firefly_core::config::PlayerCapCompatConfig;
use firefly_core::event::EngineEvent;
use firefly_core::model::{PlayerStatus, StageOutputView, StageSnapshot, StageSourceKind};
use firefly_core::FireflyEngine;
use firefly_miaosic::{LyricLine, Lyrics};
use futures_util::{SinkExt, StreamExt};
use parking_lot::RwLock;
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::convert::Infallible;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::oneshot;
use tower_http::cors::{Any, CorsLayer};

pub const PLAYERCAP_COMPAT_VERSION: &str = "4.0.0-firefly";
pub const WATV_MAGIC: u32 = 0x5654_4157; // "WATV" little-endian
pub const WATV_VERSION: u32 = 1;
pub const WATV_HEADER_LEN: u32 = 48;

pub const PLAYER_SUPPORT: &[&str] = &[
    "firefly",
    "wesing",
    "cloudmusicv3",
    "qqmusic",
    "kugou",
    "kuwo",
    "applemusic",
    "spotify",
];

#[derive(Debug, Clone, Serialize)]
pub struct PlayerCapRuntimeStatus {
    pub enabled: bool,
    pub running: bool,
    pub port: u16,
    pub allow_lan: bool,
    pub expose_audio_ws: bool,
    pub ws_clients: usize,
    pub audio_ws_clients: usize,
    pub active_player: String,
    pub error: Option<String>,
}

/// Shared state for the optional standalone PlayerCap v4 compatibility listener.
pub struct PlayerCapRuntime {
    pub engine: Arc<FireflyEngine>,
    config: RwLock<PlayerCapCompatConfig>,
    running: RwLock<bool>,
    last_error: RwLock<Option<String>>,
    /// Lightweight cached active player identifier updated on stage changes (avoids 33 FPS
    /// full `StageSnapshot` deep-clones inside `/audio-ws`).
    cached_active_player: RwLock<String>,
    server_gen: AtomicU64,
    ws_clients: AtomicUsize,
    audio_ws_clients: AtomicUsize,
    audio_epoch: AtomicU32,
    started_at: Instant,
}

impl PlayerCapRuntime {
    pub fn new(engine: Arc<FireflyEngine>) -> Arc<Self> {
        let snap = engine.snapshot();
        let initial_cfg = snap.config.playercap_compat.clone();
        let initial_player = active_stage_view(&snap, None)
            .map(stage_view_to_playercap_player)
            .unwrap_or_else(|| "firefly".to_string());
        Arc::new(Self {
            engine,
            config: RwLock::new(initial_cfg),
            running: RwLock::new(false),
            last_error: RwLock::new(None),
            cached_active_player: RwLock::new(initial_player),
            server_gen: AtomicU64::new(0),
            ws_clients: AtomicUsize::new(0),
            audio_ws_clients: AtomicUsize::new(0),
            audio_epoch: AtomicU32::new(1),
            started_at: Instant::now(),
        })
    }

    pub fn refresh_cached_active_player(&self, snap: &StageSnapshot) {
        let next = active_stage_view(snap, None)
            .map(stage_view_to_playercap_player)
            .unwrap_or_else(|| "firefly".to_string());
        let mut guard = self.cached_active_player.write();
        if *guard != next {
            *guard = next;
        }
    }

    fn cached_player_for_audio(&self, filter: Option<&str>) -> String {
        if let Some(f) = filter {
            if !f.is_empty() {
                return f.to_string();
            }
        }
        let cur = self.cached_active_player.read();
        if cur.is_empty() {
            "firefly".to_string()
        } else {
            cur.clone()
        }
    }

    fn set_running_for_gen(&self, gen: u64, running: bool, error: Option<String>) {
        if self.server_gen.load(Ordering::Acquire) == gen {
            *self.running.write() = running;
            *self.last_error.write() = error;
        }
    }

    pub fn status(&self) -> PlayerCapRuntimeStatus {
        let cfg = self.config.read().clone();
        let snap = self.engine.snapshot();
        let active_player = active_stage_view(&snap, None)
            .map(stage_view_to_playercap_player)
            .unwrap_or_default();
        PlayerCapRuntimeStatus {
            enabled: cfg.enabled,
            running: *self.running.read(),
            port: cfg.port,
            allow_lan: cfg.allow_lan,
            expose_audio_ws: cfg.expose_audio_ws,
            ws_clients: self.ws_clients.load(Ordering::Relaxed),
            audio_ws_clients: self.audio_ws_clients.load(Ordering::Relaxed),
            active_player,
            error: self.last_error.read().clone(),
        }
    }

    fn set_config(&self, cfg: PlayerCapCompatConfig) {
        *self.config.write() = cfg;
    }

    fn monotonic_ms(&self) -> f64 {
        self.started_at.elapsed().as_secs_f64() * 1000.0
    }
}

/// Spawn the background supervisor that dynamically starts/stops/rebinds the standalone
/// PlayerCap v4 compatibility server whenever `config.playercap_compat` changes.
pub fn spawn_playercap_supervisor(runtime: Arc<PlayerCapRuntime>) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut events_rx = runtime.engine.events.subscribe();
        let mut active_cfg: Option<(u16, bool)> = None;
        let mut shutdown_tx: Option<oneshot::Sender<()>> = None;
        let mut server_task: Option<tokio::task::JoinHandle<()>> = None;

        async fn reconcile(
            cfg: PlayerCapCompatConfig,
            active_cfg: &mut Option<(u16, bool)>,
            shutdown_tx: &mut Option<oneshot::Sender<()>>,
            server_task: &mut Option<tokio::task::JoinHandle<()>>,
            runtime: &Arc<PlayerCapRuntime>,
        ) {
            runtime.set_config(cfg.clone());
            let desired = if cfg.enabled {
                Some((cfg.port, cfg.allow_lan))
            } else {
                None
            };
            if desired == *active_cfg {
                return;
            }
            let my_gen = runtime.server_gen.fetch_add(1, Ordering::AcqRel) + 1;
            if let Some(tx) = shutdown_tx.take() {
                let _ = tx.send(());
            }
            // Wait briefly for the previous TcpListener to drop before rebinding the same port
            // (e.g. toggling `allow_lan` between 127.0.0.1 and 0.0.0.0 on port 8765).
            if let Some(handle) = server_task.take() {
                let _ = tokio::time::timeout(Duration::from_millis(1500), handle).await;
            }
            *active_cfg = desired;
            runtime.set_running_for_gen(my_gen, false, None);

            let Some((port, allow_lan)) = desired else {
                tracing::info!("PlayerCap v4 compatibility server stopped");
                return;
            };

            let (tx, rx) = oneshot::channel::<()>();
            *shutdown_tx = Some(tx);
            let rt_clone = Arc::clone(runtime);
            *server_task = Some(tokio::spawn(async move {
                let host = if allow_lan {
                    [0, 0, 0, 0]
                } else {
                    [127, 0, 0, 1]
                };
                let addr = SocketAddr::from((host, port));
                match tokio::net::TcpListener::bind(addr).await {
                    Ok(listener) => {
                        rt_clone.set_running_for_gen(my_gen, true, None);
                        tracing::info!(
                            "FireflyStage PlayerCap v4 compat server listening on http://{addr}"
                        );
                        let app = build_playercap_router(Arc::clone(&rt_clone));
                        let server = axum::serve(listener, app).with_graceful_shutdown(async {
                            let _ = rx.await;
                        });
                        if let Err(err) = server.await {
                            tracing::error!(%err, "PlayerCap compat server exited with error");
                            rt_clone.set_running_for_gen(my_gen, false, Some(err.to_string()));
                        } else {
                            rt_clone.set_running_for_gen(my_gen, false, None);
                        }
                    }
                    Err(err) => {
                        let msg = format!(
                            "端口 {port} 启动失败（{err}），若已运行原版 PlayerCap 请更换端口或关闭其中之一"
                        );
                        tracing::warn!(%err, %addr, "Failed to bind PlayerCap compat port");
                        rt_clone.set_running_for_gen(my_gen, false, Some(msg.clone()));
                        rt_clone.engine.emit_toast(
                            "warning",
                            "PlayerCap 兼容服务端口被占用",
                            msg,
                        );
                    }
                }
            }));
        }

        // Initial reconcile on startup
        let initial_snap = runtime.engine.snapshot();
        runtime.refresh_cached_active_player(&initial_snap);
        reconcile(
            initial_snap.config.playercap_compat,
            &mut active_cfg,
            &mut shutdown_tx,
            &mut server_task,
            &runtime,
        )
        .await;

        loop {
            match events_rx.recv().await {
                Ok(EngineEvent::ConfigUpdated(cfg)) => {
                    reconcile(
                        cfg.playercap_compat,
                        &mut active_cfg,
                        &mut shutdown_tx,
                        &mut server_task,
                        &runtime,
                    )
                    .await;
                }
                Ok(EngineEvent::Snapshot(snap)) => {
                    runtime.refresh_cached_active_player(&snap);
                    reconcile(
                        snap.config.playercap_compat,
                        &mut active_cfg,
                        &mut shutdown_tx,
                        &mut server_task,
                        &runtime,
                    )
                    .await;
                }
                Ok(EngineEvent::StageOutputChanged { auto_view, .. }) => {
                    let next = auto_view
                        .as_ref()
                        .filter(|v| v.status != PlayerStatus::Idle)
                        .map(stage_view_to_playercap_player)
                        .unwrap_or_else(|| "firefly".to_string());
                    let mut guard = runtime.cached_active_player.write();
                    if *guard != next {
                        *guard = next;
                    }
                }
                Ok(_) => {}
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                    let latest = runtime.engine.snapshot();
                    runtime.refresh_cached_active_player(&latest);
                    reconcile(
                        latest.config.playercap_compat,
                        &mut active_cfg,
                        &mut shutdown_tx,
                        &mut server_task,
                        &runtime,
                    )
                    .await;
                }
                Err(tokio::sync::broadcast::error::RecvError::Closed) => {
                    if let Some(tx) = shutdown_tx.take() {
                        let _ = tx.send(());
                    }
                    break;
                }
            }
        }
    })
}

/// Build the standalone Axum router exposing all PlayerCap v4 HTTP, WS, SSE & `/audio-ws` routes.
/// Uses permissive read CORS so online skin editors (e.g. `https://playercap.cfg.vtb.tools`) and
/// OBS CEF browser sources can read `/service-status`, `/ws`, `/sse`, and `/audio-ws` directly.
pub fn build_playercap_router(runtime: Arc<PlayerCapRuntime>) -> Router {
    let cors = CorsLayer::new()
        .allow_origin(Any)
        .allow_methods(Any)
        .allow_headers(Any);

    Router::new()
        .route("/health-check", get(api_health_check))
        .route("/service-status", get(api_service_status))
        .route("/status", get(api_root_status))
        .route("/song_info", get(api_root_song_info))
        .route("/all_lyrics", get(api_root_all_lyrics))
        .route("/lyric", get(api_root_lyric))
        .route("/ws", get(ws_root_handler))
        .route("/sse", get(sse_root_handler))
        .route("/audio-ws", get(audio_ws_root_handler))
        .route("/{player}/status", get(api_player_status))
        .route("/{player}/song_info", get(api_player_song_info))
        .route("/{player}/all_lyrics", get(api_player_all_lyrics))
        .route("/{player}/lyric", get(api_player_lyric))
        .route("/{player}/ws", get(ws_player_handler))
        .route("/{player}/sse", get(sse_player_handler))
        .route("/{player}/audio-ws", get(audio_ws_player_handler))
        .layer(axum::middleware::from_fn(crate::ensure_json_utf8_charset))
        .layer(cors)
        .with_state(runtime)
}

/// Map a FireflyStage `StageOutputView` into the canonical PlayerCap v4 player identifier.
pub fn stage_view_to_playercap_player(view: &StageOutputView) -> String {
    match view.source {
        StageSourceKind::Internal => "firefly".to_string(),
        StageSourceKind::WeSing => "wesing".to_string(),
        StageSourceKind::Gsmtc => {
            let id = view.source_id.to_ascii_lowercase();
            if id.contains("netease") || id.contains("cloudmusic") {
                "cloudmusicv3".to_string()
            } else if id.contains("qqmusic") || id.contains("qq") {
                "qqmusic".to_string()
            } else if id.contains("kugou") {
                "kugou".to_string()
            } else if id.contains("kuwo") {
                "kuwo".to_string()
            } else if id.contains("apple") {
                "applemusic".to_string()
            } else if id.contains("spotify") {
                "spotify".to_string()
            } else {
                "firefly".to_string()
            }
        }
    }
}

fn normalize_player_filter(raw: Option<&str>) -> Option<String> {
    let trimmed = raw?.trim().to_ascii_lowercase();
    if trimmed.is_empty() || trimmed == "auto" || trimmed == "all" {
        None
    } else if trimmed == "cloudmusic" || trimmed == "netease" {
        Some("cloudmusicv3".to_string())
    } else {
        Some(trimmed)
    }
}

fn active_stage_view<'a>(
    snap: &'a StageSnapshot,
    player_filter: Option<&str>,
) -> Option<&'a StageOutputView> {
    let filter = normalize_player_filter(player_filter);
    if let Some(ref wanted) = filter {
        if wanted == "wesing" {
            if let Some(ref w) = snap.wesing_output {
                if w.status != PlayerStatus::Idle {
                    return Some(w);
                }
            }
        }
        if let Some(ref view) = snap.stage_output {
            if view.status != PlayerStatus::Idle && stage_view_to_playercap_player(view) == *wanted
            {
                return Some(view);
            }
        }
        return None;
    }

    snap.stage_output
        .as_ref()
        .filter(|v| v.status != PlayerStatus::Idle)
}

fn live_position_secs(view: &StageOutputView) -> f64 {
    let mut pos = if view.position_secs.is_finite() {
        view.position_secs.max(0.0)
    } else {
        0.0
    };
    if view.status == PlayerStatus::Playing && view.position_at_ms > 0 {
        let now_ms = chrono::Utc::now().timestamp_millis();
        let elapsed_secs = ((now_ms - view.position_at_ms).max(0) as f64) / 1000.0;
        let rate = if view.playback_rate.is_finite() && view.playback_rate > 0.05 {
            view.playback_rate as f64
        } else {
            1.0
        };
        pos += elapsed_secs * rate;
    }
    if view.duration_secs.is_finite() && view.duration_secs > 0.0 {
        pos.min(view.duration_secs)
    } else {
        pos
    }
}

fn progress_ratio(pos: f64, dur: f64) -> f64 {
    if dur.is_finite() && dur > 0.0 {
        (pos / dur).clamp(0.0, 1.0)
    } else {
        0.0
    }
}

fn status_str(status: PlayerStatus) -> &'static str {
    match status {
        PlayerStatus::Playing => "playing",
        PlayerStatus::Paused => "paused",
        PlayerStatus::Loading => "loading",
        PlayerStatus::Error => "error",
        PlayerStatus::Idle => "standby",
    }
}

fn resolve_cover_url(engine: &FireflyEngine, raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if trimmed.starts_with("http://") || trimmed.starts_with("https://") || trimmed.starts_with("data:") {
        return trimmed.to_string();
    }
    if trimmed.starts_with('/') {
        let port = engine.runtime_port();
        return format!("http://127.0.0.1:{port}{trimmed}");
    }
    trimmed.to_string()
}

fn select_lyric_tracks<'a>(
    tracks: &'a [Lyrics],
) -> (Option<&'a [LyricLine]>, &'a [LyricLine], &'a [LyricLine]) {
    let mut main: Option<&'a [LyricLine]> = None;
    let mut trans: &'a [LyricLine] = &[];
    let mut roma: &'a [LyricLine] = &[];
    for t in tracks {
        if t.lines.is_empty() {
            continue;
        }
        let l = t.lang.to_ascii_lowercase();
        if l == "trans" || l == "translation" || l == "tlyric" {
            if trans.is_empty() {
                trans = &t.lines;
            }
        } else if l == "roma" || l == "romanization" || l == "romalrc" {
            if roma.is_empty() {
                roma = &t.lines;
            }
        } else if main.is_none() {
            main = Some(&t.lines);
        }
    }
    if main.is_none() {
        main = tracks.iter().find(|t| !t.lines.is_empty()).map(|t| t.lines.as_slice());
    }
    (main, trans, roma)
}

fn match_aux_line<'a>(lines: &'a [LyricLine], target_time: f64, window: f64) -> Option<&'a LyricLine> {
    let mut best: Option<&'a LyricLine> = None;
    let mut best_dt = window + 1e-6;
    for l in lines {
        let dt = (l.time - target_time).abs();
        if dt < best_dt {
            best_dt = dt;
            best = Some(l);
        }
    }
    best.filter(|l| !l.text.trim().is_empty())
}

fn build_text_detailed(line: &LyricLine, fallback_end: f64) -> Value {
    if line.words.is_empty() {
        return json!({});
    }
    let words: Vec<Value> = line
        .words
        .iter()
        .map(|w| {
            json!({
                "timestamp": w.start,
                "play_time": w.start,
                "duration": w.duration.max(0.01),
                "text": w.text,
            })
        })
        .collect();
    let start = line.display_start();
    let end = line
        .words
        .iter()
        .map(|w| w.start + w.duration.max(0.01))
        .fold(fallback_end.max(start), f64::max);
    json!({
        "timestamp": start,
        "play_time": start,
        "duration": (end - start).max(0.05),
        "words": words,
    })
}

fn build_roma_detailed(line: &LyricLine) -> Value {
    if line.roma_words.is_empty() {
        return json!({});
    }
    let words: Vec<Value> = line
        .roma_words
        .iter()
        .map(|w| {
            json!({
                "timestamp": w.start,
                "play_time": w.start,
                "duration": w.duration.max(0.01),
                "text": w.text,
            })
        })
        .collect();
    let start = line.roma_words.first().map(|w| w.start).unwrap_or(line.time);
    let end = line
        .roma_words
        .iter()
        .map(|w| w.start + w.duration.max(0.01))
        .fold(start, f64::max);
    json!({
        "timestamp": start,
        "play_time": start,
        "duration": (end - start).max(0.05),
        "words": words,
    })
}

fn build_song_info_data(engine: &FireflyEngine, view: &StageOutputView, cover_b64: &str) -> Value {
    let title_str = if view.artist.trim().is_empty() {
        view.title.clone()
    } else {
        format!("{} - {}", view.title, view.artist)
    };
    json!({
        "name": view.title,
        "singer": view.artist,
        "title": title_str,
        "album": view.album,
        "cover": resolve_cover_url(engine, &view.cover_url),
        "cover_base64": cover_b64,
    })
}

fn build_status_data(view: Option<&StageOutputView>) -> Value {
    match view {
        Some(v) => {
            let detail = if v.artist.trim().is_empty() {
                v.title.clone()
            } else {
                format!("{} - {}", v.title, v.artist)
            };
            json!({
                "status": status_str(v.status),
                "detail": detail,
            })
        }
        None => json!({
            "status": "standby",
            "detail": "",
        }),
    }
}

fn build_all_lyrics_data(view: &StageOutputView) -> Value {
    let pos = live_position_secs(view);
    let dur = view.duration_secs.max(0.0);
    let prog = progress_ratio(pos, dur);
    let (main_opt, trans_lines, roma_lines) = select_lyric_tracks(&view.lyrics);
    let mut lyrics_out = Vec::new();
    let mut detailed_out = Vec::new();

    if let Some(main_lines) = main_opt {
        for (idx, line) in main_lines.iter().enumerate() {
            let prev_gap = if idx > 0 {
                (line.time - main_lines[idx - 1].time).max(0.0)
            } else {
                2.0
            };
            let next_start = main_lines.get(idx + 1).map(|n| n.time);
            let next_gap = next_start.map(|ns| (ns - line.time).max(0.0)).unwrap_or(2.0);
            let window = (prev_gap.min(next_gap) * 0.45).clamp(0.15, 0.50);
            let sub_text = match_aux_line(trans_lines, line.time, window)
                .map(|l| l.text.trim().to_string())
                .unwrap_or_default();
            let roma_text = match_aux_line(roma_lines, line.time, window)
                .map(|l| l.text.trim().to_string())
                .unwrap_or_else(|| {
                    if !line.roma_words.is_empty() {
                        line.roma_words.iter().map(|w| w.text.as_str()).collect::<String>()
                    } else {
                        String::new()
                    }
                });
            let fallback_end = line
                .end_time
                .or(next_start)
                .unwrap_or(line.time + 5.0);
            let td = build_text_detailed(line, fallback_end);
            let rtd = build_roma_detailed(line);
            if !line.words.is_empty() {
                if let Some(obj) = td.as_object() {
                    let mut entry = obj.clone();
                    entry.insert("lyric_index".to_string(), json!(idx));
                    detailed_out.push(Value::Object(entry));
                }
            }
            lyrics_out.push(json!({
                "index": idx,
                "timestamp": line.time,
                "play_time": line.time,
                "text": line.text,
                "sub_text": sub_text,
                "roma_text": roma_text,
                "text_detailed": td,
                "roma_text_detailed": rtd,
                "furigana": line.furigana,
            }));
        }
    }

    let title_str = if view.artist.trim().is_empty() {
        view.title.clone()
    } else {
        format!("{} - {}", view.title, view.artist)
    };
    json!({
        "title": title_str,
        "duration": dur,
        "position": pos,
        "progress": prog,
        "count": lyrics_out.len(),
        "lyrics": lyrics_out,
        "lyrics_detailed": detailed_out,
    })
}

fn find_active_lyric_index(view: &StageOutputView, pos: f64) -> Option<usize> {
    let (main_opt, _, _) = select_lyric_tracks(&view.lyrics);
    let lines = main_opt?;
    if lines.is_empty() {
        return None;
    }
    let mut active: Option<usize> = None;
    for (idx, line) in lines.iter().enumerate() {
        if pos + 0.05 >= line.display_start() {
            active = Some(idx);
        } else {
            break;
        }
    }
    active
}

fn build_lyric_update_data(view: &StageOutputView, pos: f64) -> (Option<usize>, Value) {
    let dur = view.duration_secs.max(0.0);
    let prog = progress_ratio(pos, dur);
    let (main_opt, trans_lines, roma_lines) = select_lyric_tracks(&view.lyrics);
    let Some(main_lines) = main_opt else {
        return (
            None,
            json!({
                "index": -1,
                "text": "",
                "sub_text": "",
                "roma_text": "",
                "timestamp": 0.0,
                "play_time": 0.0,
                "position": pos,
                "progress": prog,
                "text_detailed": {},
                "roma_text_detailed": {},
                "furigana": [],
            }),
        );
    };
    let Some(idx) = find_active_lyric_index(view, pos) else {
        return (
            None,
            json!({
                "index": -1,
                "text": "",
                "sub_text": "",
                "roma_text": "",
                "timestamp": 0.0,
                "play_time": 0.0,
                "position": pos,
                "progress": prog,
                "text_detailed": {},
                "roma_text_detailed": {},
                "furigana": [],
            }),
        );
    };
    let line = &main_lines[idx];
    let prev_gap = if idx > 0 {
        (line.time - main_lines[idx - 1].time).max(0.0)
    } else {
        2.0
    };
    let next_start = main_lines.get(idx + 1).map(|n| n.time);
    let next_gap = next_start.map(|ns| (ns - line.time).max(0.0)).unwrap_or(2.0);
    let window = (prev_gap.min(next_gap) * 0.45).clamp(0.15, 0.50);
    let sub_text = match_aux_line(trans_lines, line.time, window)
        .map(|l| l.text.trim().to_string())
        .unwrap_or_default();
    let roma_text = match_aux_line(roma_lines, line.time, window)
        .map(|l| l.text.trim().to_string())
        .unwrap_or_else(|| {
            if !line.roma_words.is_empty() {
                line.roma_words.iter().map(|w| w.text.as_str()).collect::<String>()
            } else {
                String::new()
            }
        });
    let fallback_end = line.end_time.or(next_start).unwrap_or(line.time + 5.0);
    (
        Some(idx),
        json!({
            "index": idx,
            "text": line.text,
            "sub_text": sub_text,
            "roma_text": roma_text,
            "timestamp": line.time,
            "play_time": line.time,
            "position": pos,
            "progress": prog,
            "text_detailed": build_text_detailed(line, fallback_end),
            "roma_text_detailed": build_roma_detailed(line),
            "furigana": line.furigana,
        }),
    )
}

fn make_event(event_type: &str, player: &str, data: Value) -> Value {
    let safe_data = match data {
        Value::Object(_) => data,
        _ => json!({}),
    };
    json!({
        "type": event_type,
        "player": player,
        "data": safe_data,
    })
}

fn try_local_cover_base64(engine: &FireflyEngine, cover_url: &str) -> Option<String> {
    let trimmed = cover_url.trim();
    let token = if let Some(t) = trimmed.strip_prefix("/api/capture/cover/") {
        t
    } else if trimmed.starts_with("http://127.0.0.1:") || trimmed.starts_with("http://localhost:") {
        trimmed.split("/api/capture/cover/").nth(1)?
    } else {
        return None;
    };
    let clean_token = token.split(['?', '#']).next().unwrap_or(token);
    if clean_token.is_empty() {
        return None;
    }
    let (_stored_mime, bytes) = engine.capture_covers.get(clean_token)?;
    let mime = firefly_core::sniff_raster_image_mime(&bytes)?;
    let b64 = base64::engine::general_purpose::STANDARD.encode(&bytes);
    Some(format!("data:{mime};base64,{b64}"))
}

// ============================================================================
// HTTP Endpoints
// ============================================================================

async fn api_health_check() -> Json<Value> {
    let now_time = chrono::Utc::now().to_rfc3339();
    Json(json!({
        "code": 0,
        "msg": "success",
        "player": "internal",
        "data": { "now_time": now_time }
    }))
}

async fn api_service_status(State(rt): State<Arc<PlayerCapRuntime>>) -> Json<Value> {
    let snap = rt.engine.snapshot();
    let cfg = rt.config.read().clone();
    let ws_n = rt.ws_clients.load(Ordering::Relaxed);
    let audio_n = rt.audio_ws_clients.load(Ordering::Relaxed);

    let mut player_status: HashMap<&'static str, String> = HashMap::new();
    let mut player_running: Vec<String> = Vec::new();
    for &p in PLAYER_SUPPORT {
        player_status.insert(p, "standby".to_string());
    }
    if let Some(ref view) = snap.stage_output {
        if view.status != PlayerStatus::Idle {
            let p = stage_view_to_playercap_player(view);
            let st = status_str(view.status).to_string();
            for &sup in PLAYER_SUPPORT {
                if sup == p {
                    player_status.insert(sup, st.clone());
                }
            }
            if !player_running.contains(&p) {
                player_running.push(p);
            }
        }
    }
    if let Some(ref w) = snap.wesing_output {
        if w.status != PlayerStatus::Idle {
            player_status.insert("wesing", status_str(w.status).to_string());
            if !player_running.iter().any(|p| p == "wesing") {
                player_running.push("wesing".to_string());
            }
        }
    }

    let addr = if cfg.allow_lan {
        format!("0.0.0.0:{}", cfg.port)
    } else {
        format!("127.0.0.1:{}", cfg.port)
    };
    Json(json!({
        "code": 0,
        "msg": "success",
        "player": "internal",
        "data": {
            "version": PLAYERCAP_COMPAT_VERSION,
            "config": {
                "addr": addr,
                "offset": snap.config.lyric_offset_ms,
                "poll": 50,
            },
            "config_overwritten": [],
            "player_support": PLAYER_SUPPORT,
            "player_running": player_running,
            "player_status": player_status,
            "endpoints": {
                "health": "/health-check",
                "service_status": "/service-status",
                "status": "/status",
                "song_info": "/song_info",
                "all_lyrics": "/all_lyrics",
                "lyric": "/lyric",
                "ws": "/ws",
                "sse": "/sse",
                "audio_ws": "/audio-ws",
            },
            "client_count": ws_n + audio_n,
            "ws_connected": { "connected": ws_n > 0, "clients": ws_n },
            "audio_ws_connected": { "connected": audio_n > 0, "clients": audio_n },
        }
    }))
}

async fn api_root_status(State(rt): State<Arc<PlayerCapRuntime>>) -> Json<Value> {
    api_status_impl(&rt, None)
}

async fn api_player_status(
    Path(player): Path<String>,
    State(rt): State<Arc<PlayerCapRuntime>>,
) -> Json<Value> {
    api_status_impl(&rt, Some(&player))
}

fn api_status_impl(rt: &PlayerCapRuntime, filter: Option<&str>) -> Json<Value> {
    let snap = rt.engine.snapshot();
    let view = active_stage_view(&snap, filter);
    let player = view
        .map(stage_view_to_playercap_player)
        .unwrap_or_else(|| normalize_player_filter(filter).unwrap_or_default());
    Json(json!({
        "code": 0,
        "msg": "success",
        "player": player,
        "data": build_status_data(view),
    }))
}

async fn api_root_song_info(State(rt): State<Arc<PlayerCapRuntime>>) -> Json<Value> {
    api_song_info_impl(&rt, None)
}

async fn api_player_song_info(
    Path(player): Path<String>,
    State(rt): State<Arc<PlayerCapRuntime>>,
) -> Json<Value> {
    api_song_info_impl(&rt, Some(&player))
}

fn api_song_info_impl(rt: &PlayerCapRuntime, filter: Option<&str>) -> Json<Value> {
    let snap = rt.engine.snapshot();
    let view = active_stage_view(&snap, filter);
    let player = view
        .map(stage_view_to_playercap_player)
        .unwrap_or_else(|| normalize_player_filter(filter).unwrap_or_default());
    let data = match view {
        Some(v) => {
            let b64 = try_local_cover_base64(&rt.engine, &v.cover_url).unwrap_or_default();
            build_song_info_data(&rt.engine, v, &b64)
        }
        None => json!({}),
    };
    Json(json!({
        "code": 0,
        "msg": "success",
        "player": player,
        "data": data,
    }))
}

async fn api_root_all_lyrics(State(rt): State<Arc<PlayerCapRuntime>>) -> Json<Value> {
    api_all_lyrics_impl(&rt, None)
}

async fn api_player_all_lyrics(
    Path(player): Path<String>,
    State(rt): State<Arc<PlayerCapRuntime>>,
) -> Json<Value> {
    api_all_lyrics_impl(&rt, Some(&player))
}

fn api_all_lyrics_impl(rt: &PlayerCapRuntime, filter: Option<&str>) -> Json<Value> {
    let snap = rt.engine.snapshot();
    let view = active_stage_view(&snap, filter);
    let player = view
        .map(stage_view_to_playercap_player)
        .unwrap_or_else(|| normalize_player_filter(filter).unwrap_or_default());
    let data = match view {
        Some(v) => build_all_lyrics_data(v),
        None => json!({
            "title": "",
            "duration": 0.0,
            "position": 0.0,
            "progress": 0.0,
            "count": 0,
            "lyrics": [],
            "lyrics_detailed": [],
        }),
    };
    Json(json!({
        "code": 0,
        "msg": "success",
        "player": player,
        "data": data,
    }))
}

async fn api_root_lyric(State(rt): State<Arc<PlayerCapRuntime>>) -> Json<Value> {
    api_lyric_impl(&rt, None)
}

async fn api_player_lyric(
    Path(player): Path<String>,
    State(rt): State<Arc<PlayerCapRuntime>>,
) -> Json<Value> {
    api_lyric_impl(&rt, Some(&player))
}

fn api_lyric_impl(rt: &PlayerCapRuntime, filter: Option<&str>) -> Json<Value> {
    let snap = rt.engine.snapshot();
    let view = active_stage_view(&snap, filter);
    let player = view
        .map(stage_view_to_playercap_player)
        .unwrap_or_else(|| normalize_player_filter(filter).unwrap_or_default());
    let data = match view {
        Some(v) => {
            let offset_secs = (snap.config.lyric_offset_ms as f64) / 1000.0;
            let pos = (live_position_secs(v) + offset_secs).max(0.0);
            build_lyric_update_data(v, pos).1
        }
        None => json!({
            "index": -1,
            "text": "",
            "sub_text": "",
            "roma_text": "",
            "timestamp": 0.0,
            "play_time": 0.0,
            "position": 0.0,
            "progress": 0.0,
            "text_detailed": {},
            "roma_text_detailed": {},
            "furigana": [],
        }),
    };
    Json(json!({
        "code": 0,
        "msg": "success",
        "player": player,
        "data": data,
    }))
}

// ============================================================================
// Stateful Event Diff Tracker (Shared by WS & SSE)
// ============================================================================

struct SessionDiffState {
    filter: Option<String>,
    last_player: String,
    last_track_key: String,
    last_cover_url: String,
    last_duration_secs: f64,
    last_lyrics_sig: usize,
    last_status: Option<PlayerStatus>,
    last_lyric_idx: Option<Option<usize>>,
    last_pos_secs: f64,
    last_pos_wall: Instant,
    initialized: bool,
}

impl SessionDiffState {
    fn new(filter: Option<String>) -> Self {
        Self {
            filter,
            last_player: String::new(),
            last_track_key: String::new(),
            last_cover_url: String::new(),
            last_duration_secs: 0.0,
            last_lyrics_sig: 0,
            last_status: None,
            last_lyric_idx: None,
            last_pos_secs: 0.0,
            last_pos_wall: Instant::now(),
            initialized: false,
        }
    }

    fn compute_events(&mut self, rt: &PlayerCapRuntime, snap: &StageSnapshot) -> Vec<Value> {
        let mut out = Vec::new();
        let view_opt = active_stage_view(snap, self.filter.as_deref());
        let now = Instant::now();

        let Some(view) = view_opt else {
            if !self.initialized || !self.last_player.is_empty() {
                if !self.last_player.is_empty() && self.filter.is_none() {
                    out.push(make_event(
                        "player_switch",
                        "",
                        json!({ "from": self.last_player, "to": "" }),
                    ));
                }
                if self.filter.is_none() {
                    out.push(make_event("player_clear", "", json!({})));
                }
                let p = self.filter.as_deref().unwrap_or("");
                out.push(make_event("status_update", p, build_status_data(None)));
                self.last_player.clear();
                self.last_track_key.clear();
                self.last_cover_url.clear();
                self.last_duration_secs = 0.0;
                self.last_lyrics_sig = 0;
                self.last_status = Some(PlayerStatus::Idle);
                self.last_lyric_idx = None;
                self.initialized = true;
            }
            return out;
        };

        let player = stage_view_to_playercap_player(view);
        let pos = live_position_secs(view);
        let lyric_pos = (pos + (snap.config.lyric_offset_ms as f64) / 1000.0).max(0.0);
        let dur = view.duration_secs.max(0.0);
        let prog = progress_ratio(pos, dur);
        let lyrics_sig = view
            .lyrics
            .iter()
            .map(|t| {
                t.lines.len() * 31
                    + t.lines
                        .iter()
                        .map(|l| {
                            l.words.len() * 7
                                + l.roma_words.len() * 13
                                + l.furigana.len() * 17
                        })
                        .sum::<usize>()
            })
            .sum::<usize>();

        // 1. Player switch (root endpoint)
        if self.filter.is_none() && player != self.last_player {
            if self.initialized && !self.last_player.is_empty() {
                out.push(make_event(
                    "player_switch",
                    &player,
                    json!({ "from": self.last_player, "to": player }),
                ));
            }
            self.last_player = player.clone();
            self.last_track_key.clear();
            self.last_cover_url.clear();
            self.last_duration_secs = 0.0;
            self.last_status = None;
            self.last_lyric_idx = None;
        } else if self.last_player != player {
            self.last_player = player.clone();
        }

        // 2. Track change / async cover or duration enrichment / async lyric enrichment
        let track_changed = !self.initialized || view.track_key != self.last_track_key;
        let lyrics_enriched = !track_changed && lyrics_sig != self.last_lyrics_sig && lyrics_sig > 0;
        let meta_enriched = !track_changed
            && ((!view.cover_url.is_empty() && view.cover_url != self.last_cover_url)
                || (dur > 0.0 && (dur - self.last_duration_secs).abs() > 1.0));
        if track_changed {
            self.last_track_key = view.track_key.clone();
            self.last_cover_url = view.cover_url.clone();
            self.last_duration_secs = dur;
            self.last_lyrics_sig = lyrics_sig;
            self.last_lyric_idx = None;
            self.last_pos_secs = pos;
            self.last_pos_wall = now;
            out.push(make_event(
                "status_update",
                &player,
                build_status_data(Some(view)),
            ));
            let local_b64 = try_local_cover_base64(&rt.engine, &view.cover_url);
            out.push(make_event(
                "song_info_update",
                &player,
                build_song_info_data(&rt.engine, view, local_b64.as_deref().unwrap_or("")),
            ));
            out.push(make_event(
                "all_lyrics",
                &player,
                build_all_lyrics_data(view),
            ));
            self.last_status = Some(view.status);
        } else {
            if meta_enriched {
                self.last_cover_url = view.cover_url.clone();
                self.last_duration_secs = dur;
                let local_b64 = try_local_cover_base64(&rt.engine, &view.cover_url);
                out.push(make_event(
                    "song_info_update",
                    &player,
                    build_song_info_data(&rt.engine, view, local_b64.as_deref().unwrap_or("")),
                ));
            }
            if lyrics_enriched {
                self.last_lyrics_sig = lyrics_sig;
                self.last_lyric_idx = None;
                out.push(make_event(
                    "all_lyrics",
                    &player,
                    build_all_lyrics_data(view),
                ));
            }
        }

        // 3. Playback status transitions & seek discontinuity detection (both Playing & Paused)
        if !track_changed {
            let prev_status = self.last_status;
            if prev_status != Some(view.status) {
                out.push(make_event(
                    "status_update",
                    &player,
                    build_status_data(Some(view)),
                ));
                match view.status {
                    PlayerStatus::Paused => {
                        out.push(make_event(
                            "playback_pause",
                            &player,
                            json!({ "position": pos, "progress": prog }),
                        ));
                    }
                    PlayerStatus::Playing => {
                        out.push(make_event(
                            "playback_resume",
                            &player,
                            json!({ "position": pos, "progress": prog }),
                        ));
                    }
                    _ => {}
                }
                self.last_status = Some(view.status);
                self.last_pos_secs = pos;
                self.last_pos_wall = now;
            } else if view.status == PlayerStatus::Playing {
                let wall_dt = now.saturating_duration_since(self.last_pos_wall).as_secs_f64();
                let expected = self.last_pos_secs + wall_dt * (view.playback_rate.max(0.1) as f64);
                if (pos - expected).abs() > 0.75 {
                    // Discontinuous seek -> emit playback_resume anchor per PlayerCap v4 spec
                    out.push(make_event(
                        "playback_resume",
                        &player,
                        json!({ "position": pos, "progress": prog }),
                    ));
                }
                self.last_pos_secs = pos;
                self.last_pos_wall = now;
            } else if view.status == PlayerStatus::Paused {
                if (pos - self.last_pos_secs).abs() > 0.5 {
                    out.push(make_event(
                        "playback_pause",
                        &player,
                        json!({ "position": pos, "progress": prog }),
                    ));
                    self.last_pos_secs = pos;
                    self.last_pos_wall = now;
                }
            }
        }

        // 4. Active lyric line transition -> lyric_update / lyric_idle (honors `lyric_offset_ms`)
        let (active_idx, lyric_payload) = build_lyric_update_data(view, lyric_pos);
        if self.last_lyric_idx != Some(active_idx) {
            self.last_lyric_idx = Some(active_idx);
            if active_idx.is_some() {
                out.push(make_event("lyric_update", &player, lyric_payload));
            } else if track_changed {
                out.push(make_event("lyric_update", &player, lyric_payload));
            } else {
                out.push(make_event("lyric_idle", &player, json!({})));
            }
        }

        self.initialized = true;
        out
    }
}

// ============================================================================
// JSON WebSocket (`/ws` & `/{player}/ws`)
// ============================================================================

struct CounterGuard<'a>(&'a AtomicUsize);
impl Drop for CounterGuard<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

async fn ws_root_handler(
    ws: WebSocketUpgrade,
    State(rt): State<Arc<PlayerCapRuntime>>,
) -> impl IntoResponse {
    ws.on_upgrade(move |socket| handle_playercap_ws(socket, rt, None))
}

async fn ws_player_handler(
    Path(player): Path<String>,
    ws: WebSocketUpgrade,
    State(rt): State<Arc<PlayerCapRuntime>>,
) -> impl IntoResponse {
    ws.on_upgrade(move |socket| handle_playercap_ws(socket, rt, Some(player)))
}

async fn handle_playercap_ws(
    socket: WebSocket,
    rt: Arc<PlayerCapRuntime>,
    player_filter: Option<String>,
) {
    rt.ws_clients.fetch_add(1, Ordering::AcqRel);
    let _guard = CounterGuard(&rt.ws_clients);

    let (mut ws_tx, mut ws_rx) = socket.split();
    let send_timeout = Duration::from_secs(5);
    let mut events_rx = rt.engine.events.subscribe();
    let mut diff = SessionDiffState::new(normalize_player_filter(player_filter.as_deref()));

    // Emit initial state snapshot sequence immediately
    let init_snap = rt.engine.snapshot();
    for ev in diff.compute_events(&rt, &init_snap) {
        if let Ok(text) = serde_json::to_string(&ev) {
            if tokio::time::timeout(send_timeout, ws_tx.send(Message::Text(text.into())))
                .await
                .map_or(true, |r| r.is_err())
            {
                return;
            }
        }
    }

    let mut tick = tokio::time::interval(Duration::from_millis(120));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

    loop {
        tokio::select! {
            ev_res = events_rx.recv() => {
                match ev_res {
                    Ok(
                        EngineEvent::Snapshot(_)
                        | EngineEvent::StatusChanged(_)
                        | EngineEvent::NowPlayingChanged(_)
                        | EngineEvent::ProgressTick { .. }
                        | EngineEvent::VideoSeek { .. }
                        | EngineEvent::StageOutputChanged { .. }
                        | EngineEvent::StageProgressTick { .. }
                        | EngineEvent::ConfigUpdated(_),
                    ) => {
                        let snap = rt.engine.snapshot();
                        for ev in diff.compute_events(&rt, &snap) {
                            if let Ok(text) = serde_json::to_string(&ev) {
                                if tokio::time::timeout(send_timeout, ws_tx.send(Message::Text(text.into())))
                                    .await
                                    .map_or(true, |r| r.is_err())
                                {
                                    return;
                                }
                            }
                        }
                    }
                    Ok(_) => {}
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                }
            }
            _ = tick.tick() => {
                let snap = rt.engine.snapshot();
                for ev in diff.compute_events(&rt, &snap) {
                    if let Ok(text) = serde_json::to_string(&ev) {
                        if tokio::time::timeout(send_timeout, ws_tx.send(Message::Text(text.into())))
                            .await
                            .map_or(true, |r| r.is_err())
                        {
                            return;
                        }
                    }
                }
            }
            incoming = ws_rx.next() => {
                match incoming {
                    Some(Ok(Message::Ping(p))) => {
                        let _ = tokio::time::timeout(send_timeout, ws_tx.send(Message::Pong(p))).await;
                    }
                    Some(Ok(Message::Close(_))) | None => break,
                    _ => {}
                }
            }
        }
    }
}

// ============================================================================
// Server-Sent Events (`/sse` & `/{player}/sse`)
// ============================================================================

async fn sse_root_handler(
    State(rt): State<Arc<PlayerCapRuntime>>,
) -> Sse<impl futures_util::Stream<Item = Result<SseEvent, Infallible>>> {
    build_sse_stream(rt, None)
}

async fn sse_player_handler(
    Path(player): Path<String>,
    State(rt): State<Arc<PlayerCapRuntime>>,
) -> Sse<impl futures_util::Stream<Item = Result<SseEvent, Infallible>>> {
    build_sse_stream(rt, Some(player))
}

fn build_sse_stream(
    rt: Arc<PlayerCapRuntime>,
    player_filter: Option<String>,
) -> Sse<impl futures_util::Stream<Item = Result<SseEvent, Infallible>>> {
    let (tx, rx) = tokio::sync::mpsc::channel::<Result<SseEvent, Infallible>>(64);
    tokio::spawn(async move {
        let mut events_rx = rt.engine.events.subscribe();
        let mut diff = SessionDiffState::new(normalize_player_filter(player_filter.as_deref()));

        let push_batch = |events: Vec<Value>, tx: &tokio::sync::mpsc::Sender<Result<SseEvent, Infallible>>| -> bool {
            for ev in events {
                let ev_type = ev
                    .get("type")
                    .and_then(|v| v.as_str())
                    .unwrap_or("message")
                    .to_string();
                if let Ok(json_str) = serde_json::to_string(&ev) {
                    let sse = SseEvent::default().event(ev_type).data(json_str);
                    if tx.try_send(Ok(sse)).is_err() {
                        if tx.is_closed() {
                            return false;
                        }
                    }
                }
            }
            true
        };

        let init = rt.engine.snapshot();
        if !push_batch(diff.compute_events(&rt, &init), &tx) {
            return;
        }

        let mut tick = tokio::time::interval(Duration::from_millis(150));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

        loop {
            tokio::select! {
                _ = tx.closed() => break,
                ev_res = events_rx.recv() => {
                    match ev_res {
                        Ok(_) => {
                            let snap = rt.engine.snapshot();
                            if !push_batch(diff.compute_events(&rt, &snap), &tx) {
                                break;
                            }
                        }
                        Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                        Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                    }
                }
                _ = tick.tick() => {
                    let snap = rt.engine.snapshot();
                    if !push_batch(diff.compute_events(&rt, &snap), &tx) {
                        break;
                    }
                }
            }
        }
    });

    let stream = futures_util::stream::unfold(rx, |mut rx| async move {
        let item = rx.recv().await?;
        Some((item, rx))
    });
    Sse::new(stream).keep_alive(KeepAlive::new().interval(Duration::from_secs(15)))
}

// ============================================================================
// Binary Audio Waveform WebSocket (`WS /audio-ws` & `WS /{player}/audio-ws`)
// ============================================================================

/// Encode a single PlayerCap v4 `WATV` v1 binary audio waveform frame (little-endian).
///
/// Layout:
/// - `0..4`:   magic `0x56544157` (`"WATV"`)
/// - `4..8`:   payloadLen (`total_len - 8`)
/// - `8..12`:  version (`1`)
/// - `12..16`: headerLen (`48`)
/// - `16..20`: flags (`bit 0` = normalized, `bit 1` = active audio)
/// - `20..24`: epoch (active capture session number; `0` when idle)
/// - `24..32`: ts (`f64` monotonic ms)
/// - `32..36`: rms (`f32`)
/// - `36..40`: peakL (`f32`)
/// - `40..44`: peakR (`f32`)
/// - `44..48`: playerLen (`u32`)
/// - `48..2096`: bins (`[f32; 512]` linear amplitude spectrum)
/// - `2096..`: player UTF-8 bytes
pub fn encode_watv_v1_frame(
    frame: &LinearAudioFrame,
    ts_ms: f64,
    epoch: u32,
    player: &str,
) -> Vec<u8> {
    let player_bytes = player.as_bytes();
    let total_len = (WATV_HEADER_LEN as usize) + LINEAR_SPECTRUM_BINS * 4 + player_bytes.len();
    let payload_len = (total_len - 8) as u32;
    let mut buf = Vec::with_capacity(total_len);

    let mut flags: u32 = if frame.normalized { 1 } else { 0 }; // bit 0: normalized 0..1 amplitude scale
    if frame.active {
        flags |= 1 << 1; // bit 1: live audio active
    }
    let eff_epoch = if frame.active { epoch.max(1) } else { 0 };

    buf.extend_from_slice(&WATV_MAGIC.to_le_bytes());
    buf.extend_from_slice(&payload_len.to_le_bytes());
    buf.extend_from_slice(&WATV_VERSION.to_le_bytes());
    buf.extend_from_slice(&WATV_HEADER_LEN.to_le_bytes());
    buf.extend_from_slice(&flags.to_le_bytes());
    buf.extend_from_slice(&eff_epoch.to_le_bytes());
    buf.extend_from_slice(&ts_ms.to_le_bytes());
    buf.extend_from_slice(&frame.rms.to_le_bytes());
    buf.extend_from_slice(&frame.peak_l.to_le_bytes());
    buf.extend_from_slice(&frame.peak_r.to_le_bytes());
    buf.extend_from_slice(&(player_bytes.len() as u32).to_le_bytes());
    for &b in &frame.bins {
        let safe = if b.is_finite() { b.clamp(0.0, 1.0) } else { 0.0 };
        buf.extend_from_slice(&safe.to_le_bytes());
    }
    buf.extend_from_slice(player_bytes);
    buf
}

struct AudioWsDisconnectGuard(Arc<FireflyEngine>);
impl Drop for AudioWsDisconnectGuard {
    fn drop(&mut self) {
        self.0.notify_spectrum_subscribers_changed();
    }
}

async fn audio_ws_root_handler(
    ws: WebSocketUpgrade,
    State(rt): State<Arc<PlayerCapRuntime>>,
) -> impl IntoResponse {
    if !rt.config.read().expose_audio_ws {
        return (StatusCode::FORBIDDEN, "audio-ws disabled in config").into_response();
    }
    ws.on_upgrade(move |socket| handle_audio_ws(socket, rt, None))
}

async fn audio_ws_player_handler(
    Path(player): Path<String>,
    ws: WebSocketUpgrade,
    State(rt): State<Arc<PlayerCapRuntime>>,
) -> impl IntoResponse {
    if !rt.config.read().expose_audio_ws {
        return (StatusCode::FORBIDDEN, "audio-ws disabled in config").into_response();
    }
    ws.on_upgrade(move |socket| handle_audio_ws(socket, rt, Some(player)))
}

async fn handle_audio_ws(
    socket: WebSocket,
    rt: Arc<PlayerCapRuntime>,
    player_filter: Option<String>,
) {
    rt.audio_ws_clients.fetch_add(1, Ordering::AcqRel);
    let _counter_guard = CounterGuard(&rt.audio_ws_clients);
    let _disconnect_guard = AudioWsDisconnectGuard(Arc::clone(&rt.engine));

    let filter = normalize_player_filter(player_filter.as_deref());
    let _auto_guard = match filter.as_deref() {
        None => Some(rt.engine.register_auto_spectrum_watcher()),
        Some("wesing") => Some(rt.engine.register_wesing_spectrum_watcher()),
        _ => None,
    };

    let mut stage_rx = rt.engine.watch_active_stage_source();
    let pick_external = |src: StageSourceKind| -> bool {
        match filter.as_deref() {
            Some("firefly") => false,
            Some("wesing") => src == StageSourceKind::WeSing,
            Some(_) => src == StageSourceKind::Gsmtc,
            None => src != StageSourceKind::Internal,
        }
    };

    let mut using_external = pick_external(*stage_rx.borrow());
    let mut sub: SpectrumSubscription = if using_external {
        let s = rt.engine.external_spectrum.subscribe();
        rt.engine.notify_spectrum_subscribers_changed();
        s
    } else {
        rt.engine.spectrum.subscribe()
    };

    let (mut ws_tx, mut ws_rx) = socket.split();
    let send_timeout = Duration::from_secs(3);
    let mut epoch = rt.audio_epoch.fetch_add(1, Ordering::Relaxed);

    let read_linear = |ext: bool| -> LinearAudioFrame {
        if ext {
            rt.engine.external_spectrum.latest_linear_frame()
        } else {
            rt.engine.spectrum.latest_linear_frame()
        }
    };
    let resolve_player = || -> String { rt.cached_player_for_audio(filter.as_deref()) };

    // Send initial binary frame immediately so skin detects live audio channel
    let init_pkt = encode_watv_v1_frame(&read_linear(using_external), rt.monotonic_ms(), epoch, &resolve_player());
    if tokio::time::timeout(send_timeout, ws_tx.send(Message::Binary(init_pkt.into())))
        .await
        .map_or(true, |r| r.is_err())
    {
        return;
    }

    loop {
        tokio::select! {
            frame_opt = sub.next_frame() => {
                if frame_opt.is_none() {
                    break;
                }
                let linear = read_linear(using_external);
                let pkt = encode_watv_v1_frame(&linear, rt.monotonic_ms(), epoch, &resolve_player());
                if tokio::time::timeout(send_timeout, ws_tx.send(Message::Binary(pkt.into())))
                    .await
                    .map_or(true, |r| r.is_err())
                {
                    break;
                }
            }
            res = stage_rx.changed() => {
                if res.is_err() {
                    break;
                }
                let next_src = *stage_rx.borrow_and_update();
                let next_ext = pick_external(next_src);
                if next_ext != using_external {
                    using_external = next_ext;
                    epoch = rt.audio_epoch.fetch_add(1, Ordering::Relaxed);
                    drop(sub);
                    sub = if using_external {
                        rt.engine.external_spectrum.subscribe()
                    } else {
                        rt.engine.spectrum.subscribe()
                    };
                    rt.engine.notify_spectrum_subscribers_changed();
                }
            }
            incoming = ws_rx.next() => {
                match incoming {
                    Some(Ok(Message::Ping(p))) => {
                        let _ = tokio::time::timeout(send_timeout, ws_tx.send(Message::Pong(p))).await;
                    }
                    Some(Ok(Message::Close(_))) | None => break,
                    _ => {}
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio_tungstenite::tungstenite::Message as TMsg;

    #[test]
    fn watv_v1_binary_frame_matches_playercap_openapi_byte_layout() {
        let mut linear = LinearAudioFrame {
            active: true,
            normalized: true,
            rms: 0.42,
            peak_l: 0.78,
            peak_r: 0.75,
            bins: [0.0; LINEAR_SPECTRUM_BINS],
            ts_ms: 12345,
        };
        linear.bins[0] = 0.125;
        linear.bins[42] = 0.875;
        linear.bins[511] = 0.25;

        let pkt = encode_watv_v1_frame(&linear, 12345.5, 7, "cloudmusicv3");
        let expected_len = 48 + 512 * 4 + "cloudmusicv3".len();
        assert_eq!(pkt.len(), expected_len);

        let magic = u32::from_le_bytes(pkt[0..4].try_into().unwrap());
        let payload_len = u32::from_le_bytes(pkt[4..8].try_into().unwrap());
        let version = u32::from_le_bytes(pkt[8..12].try_into().unwrap());
        let header_len = u32::from_le_bytes(pkt[12..16].try_into().unwrap());
        let flags = u32::from_le_bytes(pkt[16..20].try_into().unwrap());
        let epoch = u32::from_le_bytes(pkt[20..24].try_into().unwrap());
        let ts = f64::from_le_bytes(pkt[24..32].try_into().unwrap());
        let rms = f32::from_le_bytes(pkt[32..36].try_into().unwrap());
        let peak_l = f32::from_le_bytes(pkt[36..40].try_into().unwrap());
        let peak_r = f32::from_le_bytes(pkt[40..44].try_into().unwrap());
        let player_len = u32::from_le_bytes(pkt[44..48].try_into().unwrap());

        assert_eq!(magic, WATV_MAGIC);
        assert_eq!(&pkt[0..4], b"WATV");
        assert_eq!(payload_len as usize, expected_len - 8);
        assert_eq!(version, 1);
        assert_eq!(header_len, 48);
        assert_eq!(flags & 0b11, 0b11);
        assert_eq!(epoch, 7);
        assert!((ts - 12345.5).abs() < 1e-6);
        assert!((rms - 0.42).abs() < 1e-6);
        assert!((peak_l - 0.78).abs() < 1e-6);
        assert!((peak_r - 0.75).abs() < 1e-6);
        assert_eq!(player_len as usize, "cloudmusicv3".len());

        let bin0 = f32::from_le_bytes(pkt[48..52].try_into().unwrap());
        let bin42 = f32::from_le_bytes(pkt[48 + 42 * 4..48 + 43 * 4].try_into().unwrap());
        let bin511 = f32::from_le_bytes(pkt[48 + 511 * 4..48 + 512 * 4].try_into().unwrap());
        assert!((bin0 - 0.125).abs() < 1e-6);
        assert!((bin42 - 0.875).abs() < 1e-6);
        assert!((bin511 - 0.25).abs() < 1e-6);

        let tail = std::str::from_utf8(&pkt[48 + 512 * 4..]).unwrap();
        assert_eq!(tail, "cloudmusicv3");
    }

    #[tokio::test]
    async fn playercap_http_ws_and_binary_audio_ws_work_end_to_end() {
        let tmp_dir = std::env::temp_dir().join(format!(
            "firefly-playercap-test-{}",
            uuid::Uuid::new_v4()
        ));
        let engine = FireflyEngine::new(Some(tmp_dir.clone())).unwrap();
        let rt = PlayerCapRuntime::new(Arc::clone(&engine));
        rt.set_config(PlayerCapCompatConfig {
            enabled: true,
            port: 0,
            allow_lan: false,
            expose_audio_ws: true,
        });

        let app = build_playercap_router(Arc::clone(&rt));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server_task = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let client = reqwest::Client::new();

        // 1. /health-check + open CORS header
        let health = client
            .get(format!("http://{addr}/health-check"))
            .header("Origin", "https://playercap.cfg.vtb.tools")
            .send()
            .await
            .unwrap();
        assert_eq!(health.status(), StatusCode::OK);
        assert_eq!(
            health.headers().get("access-control-allow-origin").and_then(|v| v.to_str().ok()),
            Some("*")
        );
        let health_json: Value = health.json().await.unwrap();
        assert_eq!(health_json["code"], 0);
        assert_eq!(health_json["player"], "internal");
        assert!(health_json["data"]["now_time"].is_string());

        // 2. /service-status contract
        let svc: Value = client
            .get(format!("http://{addr}/service-status"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(svc["code"], 0);
        let support = svc["data"]["player_support"].as_array().unwrap();
        assert!(support.iter().any(|v| v == "firefly"));
        assert!(support.iter().any(|v| v == "wesing"));
        assert!(support.iter().any(|v| v == "cloudmusicv3"));

        // 3. Root /ws idle emits player_clear envelope with object data `{}`
        let (mut ws, _) = tokio_tungstenite::connect_async(format!("ws://{addr}/ws"))
            .await
            .unwrap();
        let first_msg = tokio::time::timeout(Duration::from_secs(2), ws.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        let first_json: Value = serde_json::from_str(first_msg.to_text().unwrap()).unwrap();
        assert_eq!(first_json["type"], "player_clear");
        assert!(first_json["data"].is_object());
        let _ = ws.close(None).await;

        // 4. /audio-ws emits valid WATV v1 binary frame (48B header + 512 f32 bins + UTF-8 player)
        let (mut aws, _) = tokio_tungstenite::connect_async(format!("ws://{addr}/audio-ws"))
            .await
            .unwrap();
        let bin_msg = tokio::time::timeout(Duration::from_secs(2), aws.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        let bytes = match bin_msg {
            TMsg::Binary(b) => b,
            other => panic!("expected binary WATV frame, got {other:?}"),
        };
        assert!(bytes.len() >= 48 + 512 * 4);
        assert_eq!(&bytes[0..4], b"WATV");
        let ver = u32::from_le_bytes(bytes[8..12].try_into().unwrap());
        let hdr = u32::from_le_bytes(bytes[12..16].try_into().unwrap());
        assert_eq!(ver, 1);
        assert_eq!(hdr, 48);
        let _ = aws.close(None).await;

        server_task.abort();
        let _ = std::fs::remove_dir_all(&tmp_dir);
    }

    #[test]
    fn playercap_all_lyrics_and_lyric_update_emit_word_level_detailed_payloads() {
        use firefly_core::model::{StageOutputView, StageRoutingState, StageSourceKind};
        use firefly_miaosic::{FuriganaSegment, LyricLine, LyricWord, Lyrics};

        let main_track = Lyrics {
            lang: "orig".to_string(),
            lines: vec![
                LyricLine {
                    time: 1.0,
                    end_time: Some(4.0),
                    text: "星が降る".to_string(),
                    words: vec![
                        LyricWord {
                            start: 1.0,
                            duration: 0.8,
                            text: "星".to_string(),
                        },
                        LyricWord {
                            start: 1.8,
                            duration: 2.1,
                            text: "が降る".to_string(),
                        },
                    ],
                    roma_words: vec![],
                    furigana: vec![FuriganaSegment {
                        text: "星".to_string(),
                        ruby: Some("ほし".to_string()),
                    }],
                },
                LyricLine::simple(5.0, "夜空の向こう"),
            ],
        };
        let trans_track = Lyrics {
            lang: "trans".to_string(),
            lines: vec![
                LyricLine::simple(1.0, "星辰坠落"),
                LyricLine::simple(5.0, "夜空彼岸"),
            ],
        };
        let roma_track = Lyrics {
            lang: "roma".to_string(),
            lines: vec![LyricLine::simple(1.0, "hoshi ga furu")],
        };

        let view = StageOutputView {
            source: StageSourceKind::Internal,
            source_id: "firefly".to_string(),
            source_label: "萤幕播放器".to_string(),
            routing_state: StageRoutingState::Active,
            status: PlayerStatus::Playing,
            track_key: "firefly:demo-1".to_string(),
            title: "星屑のステージ".to_string(),
            artist: "Test Artist".to_string(),
            album: "Test Album".to_string(),
            cover_url: "https://example.com/cover.jpg".to_string(),
            requester_name: None,
            duration_secs: 180.0,
            position_secs: 1.5,
            position_at_ms: 0,
            playback_rate: 1.0,
            lyrics: vec![main_track, trans_track, roma_track],
            lyric_now: None,
            lyric_trans: None,
            lyric_roma: None,
            audio_pid: None,
        };

        let all = build_all_lyrics_data(&view);
        assert_eq!(all["count"], 2);
        assert_eq!(all["lyrics"][0]["text"], "星が降る");
        assert_eq!(all["lyrics"][0]["sub_text"], "星辰坠落");
        assert_eq!(all["lyrics"][0]["roma_text"], "hoshi ga furu");
        let words = all["lyrics_detailed"][0]["words"].as_array().unwrap();
        assert_eq!(words.len(), 2);
        assert_eq!(words[0]["text"], "星");
        assert!((words[0]["timestamp"].as_f64().unwrap() - 1.0).abs() < 1e-6);
        assert!((words[0]["duration"].as_f64().unwrap() - 0.8).abs() < 1e-6);
        assert_eq!(all["lyrics_detailed"][0]["lyric_index"], 0);
        assert_eq!(
            all["lyrics"][0]["text_detailed"]["words"]
                .as_array()
                .unwrap()
                .len(),
            2
        );

        let (idx, lyric) = build_lyric_update_data(&view, 1.5);
        assert_eq!(idx, Some(0));
        assert_eq!(lyric["index"], 0);
        assert_eq!(lyric["text"], "星が降る");
        assert_eq!(lyric["sub_text"], "星辰坠落");
        assert_eq!(lyric["roma_text"], "hoshi ga furu");
        assert_eq!(lyric["text_detailed"]["words"].as_array().unwrap().len(), 2);
        assert_eq!(lyric["furigana"].as_array().unwrap().len(), 1);
    }
}
