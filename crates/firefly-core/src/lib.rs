pub mod config;
pub mod decoder;
pub mod effect_mods;
pub mod event;
pub mod fonts;
pub mod logging;
pub mod loudness;
pub mod model;
pub mod mpv;
pub mod obs;
pub mod player;
pub mod plugins;
pub mod stage_router;
pub mod storage;
pub mod updater;

use anyhow::{anyhow, Result};
use config::{AppConfig, AutoPlayMode, PlayOrderMode};
use dashmap::DashMap;
use event::{EngineEvent, EventBus};
use firefly_capture::{
    fnv1a_64, CaptureEvent, CaptureManager, CaptureRuntimeSettings, CaptureSourceKind,
    CapturedMediaFrame,
};
use firefly_liveroom::{
    ConnectionState, DanmakuMessage, FanMedal, LiveRoomEvent, LiveRoomManager, LiveUser,
    RoomConnectionKind, RoomStatusInfo, SavedRoomProfile,
};
use firefly_miaosic::{
    LyricContext, LyricLine, Lyrics, MediaInfo, MediaKind, MediaMeta, MediaRegistry, MediaUrl,
    Picture, ProviderAuthStatus, QrLoginPollResult, QrLoginSession, QrLoginStatus, Quality,
};
use model::{
    BlacklistEntry, BlacklistKind, CaptureOverview, FireflyBackupBundle, NowPlaying, PlaybackMode,
    PlayerStatus, QueueItem, RequestPriority, SavedPlaylist, StageSnapshot, StageSourceKind,
    ToastNotice,
};
use mpv::MpvProbeResult;
use parking_lot::{Mutex, RwLock};
use player::{AudioController, AudioDeviceInfo, PlayerBackendEvent};
use plugins::{diange, qiege, textinfo, yinliang};
use rand::Rng;
use stage_router::{DuckAction, StageRouter};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use storage::Storage;
use tokio::sync::{mpsc as tokio_mpsc, watch, Notify};
use updater::UpdateCheckResult;
use uuid::Uuid;

/// In-memory registry mapping opaque proxy tokens to ordered upstream `MediaUrl` candidates
/// (primary + backup CDN mirrors with Referer/Cookie headers).
/// Uses FIFO ring eviction so long streams never wipe the currently active token.
#[derive(Default)]
pub struct MediaProxyStore {
    entries: DashMap<String, Vec<MediaUrl>>,
    order: Mutex<VecDeque<String>>,
}

impl MediaProxyStore {
    pub fn register(&self, media_url: MediaUrl) -> String {
        self.register_candidates(vec![media_url])
    }

    pub fn register_candidates(&self, candidates: Vec<MediaUrl>) -> String {
        let token = Uuid::new_v4().simple().to_string();
        self.entries.insert(token.clone(), candidates);
        let mut order = self.order.lock();
        order.push_back(token.clone());
        while order.len() > 64 {
            if let Some(oldest) = order.pop_front() {
                self.entries.remove(&oldest);
            }
        }
        token
    }

    pub fn get(&self, token: &str) -> Option<MediaUrl> {
        self.entries
            .get(token)
            .and_then(|r| r.value().first().cloned())
    }

    pub fn get_candidates(&self, token: &str) -> Option<Vec<MediaUrl>> {
        self.entries.get(token).map(|r| r.value().clone())
    }
}

fn parse_video_quality_pref(pref: &str) -> Quality {
    match pref.trim().to_ascii_lowercase().as_str() {
        "1080p" | "1080" | "80" => Quality::Video1080p,
        "480p" | "480" | "32" => Quality::Video480p,
        "360p" | "360" | "16" => Quality::Video360p,
        _ => Quality::Video720p,
    }
}

fn quality_to_video_label(q: Quality) -> &'static str {
    match q {
        Quality::Video1080p => "1080P",
        Quality::Video720p => "720P",
        Quality::Video480p => "480P",
        Quality::Video360p => "360P",
        _ => "720P",
    }
}

const MAX_CONSECUTIVE_PLAY_ERRORS: u32 = 3;

/// Accepting-style float sanitizer: rejects NaN/Infinity/negative values cleanly before JSON serialization.
#[inline]
fn finite_non_neg(v: f64, max: f64) -> f64 {
    if v >= 0.0 && v <= max {
        v
    } else if v > max && v.is_finite() {
        max
    } else {
        0.0
    }
}

struct EngineState {
    config: AppConfig,
    status: PlayerStatus,
    now_playing: Option<NowPlaying>,
    /// Monotonic instant when `now_playing.position_secs` was last sampled (cleared while paused/idle).
    position_sample_instant: Option<std::time::Instant>,
    /// Monotonic instant of the most recent explicit `seek()` to ignore stale in-flight backend ticks.
    last_seek_at: Option<std::time::Instant>,
    /// Monotonic instant when OBS Overlay last reported BV video progress (leader election over Desktop preview).
    last_obs_video_progress_at: Option<std::time::Instant>,
    queue: Vec<QueueItem>,
    saved_playlists: Vec<SavedPlaylist>,
    idle_cursor: usize,
    last_idle_index: Option<usize>,
    duration_skip_triggered: bool,
    /// Monotonic counter incremented on every `play_item` / `stop` to prevent stale async fetches from overwriting newer tracks.
    play_generation: u64,
    /// Monotonic counter for `set_video_quality` so slower older fetches never overwrite a newer selection.
    video_quality_gen: u64,
    /// Set when the user pauses during `PlayerStatus::Loading` so playback starts paused cleanly.
    pending_pause_on_start: bool,
    /// Track ID for which `report_video_ended` has already been processed (idempotency guard).
    video_ended_for_track: Option<String>,
    /// Consecutive playback errors counter; trips circuit breaker at `MAX_CONSECUTIVE_PLAY_ERRORS`.
    consecutive_play_errors: u32,
    /// Concurrent in-flight danmaku searches reserved before async lookup so spam bursts cannot bypass cooldown/limits.
    in_flight_total: usize,
    in_flight_by_user: HashMap<String, usize>,
    history: Vec<QueueItem>,
    blacklist: Vec<BlacklistEntry>,
    cooldowns: HashMap<String, i64>,
    vote_skip_voters: HashSet<String>,
    recent_danmaku: VecDeque<DanmakuMessage>,
    room_id: Option<u64>,
    room_state: ConnectionState,
    room_message: Option<String>,
    room_statuses: HashMap<String, RoomStatusInfo>,
    last_update_check: Option<UpdateCheckResult>,
}

/// RAII guard releasing in-flight danmaku reservation (and rolling back reserved cooldown on search failure / rejection).
struct DanmakuReservationGuard {
    engine: Arc<FireflyEngine>,
    user_key: String,
    cooldown_reserved: bool,
    prev_cooldown: Option<i64>,
    committed: bool,
}

impl DanmakuReservationGuard {
    fn commit(mut self) {
        self.committed = true;
        self.release_inner();
    }

    fn release_inner(&self) {
        let mut st = self.engine.state.write();
        st.in_flight_total = st.in_flight_total.saturating_sub(1);
        if let Some(cnt) = st.in_flight_by_user.get_mut(&self.user_key) {
            if *cnt <= 1 {
                st.in_flight_by_user.remove(&self.user_key);
            } else {
                *cnt -= 1;
            }
        }
        if self.cooldown_reserved && !self.committed {
            match self.prev_cooldown {
                Some(prev) => {
                    st.cooldowns.insert(self.user_key.clone(), prev);
                }
                None => {
                    st.cooldowns.remove(&self.user_key);
                }
            }
        }
    }
}

impl Drop for DanmakuReservationGuard {
    fn drop(&mut self) {
        if !self.committed {
            self.release_inner();
        }
    }
}

/// RAII guard for `/ws/spectrum?source=auto` clients so the WASAPI Process Loopback helper
/// wakes on demand when an auto-routed spectrum connects and sleeps when the last one disconnects.
pub struct AutoSpectrumWatcherGuard {
    counter: Arc<AtomicUsize>,
    wake: Arc<Notify>,
}

impl Drop for AutoSpectrumWatcherGuard {
    fn drop(&mut self) {
        self.counter.fetch_sub(1, Ordering::AcqRel);
        self.wake.notify_one();
    }
}

/// Sniff raster image magic bytes so `/api/capture/cover/{token}` NEVER serves SVG/HTML/JS
/// (preventing localhost Stored XSS from untrusted external media thumbnails).
pub fn sniff_raster_image_mime(bytes: &[u8]) -> Option<&'static str> {
    if bytes.len() < 12 {
        return None;
    }
    if bytes.starts_with(&[0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A]) {
        return Some("image/png");
    }
    if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        return Some("image/jpeg");
    }
    if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        return Some("image/gif");
    }
    if bytes.starts_with(b"RIFF") && &bytes[8..12] == b"WEBP" {
        return Some("image/webp");
    }
    if bytes.starts_with(b"BM") {
        return Some("image/bmp");
    }
    None
}

/// In-memory 64-slot LRU cache for GSMTC embedded thumbnails served at `/api/capture/cover/{token}`.
/// Strictly validates raster image magic bytes to block SVG/HTML XSS payloads.
#[derive(Default)]
pub struct CaptureCoverStore {
    entries: DashMap<String, (String, Vec<u8>)>,
    order: Mutex<VecDeque<String>>,
}

impl CaptureCoverStore {
    /// Validate raster magic bytes and store up to 64 LRU entries. Returns `None` if non-raster/SVG.
    pub fn store(&self, _claimed_mime: String, bytes: Vec<u8>) -> Option<String> {
        let sniffed_mime = sniff_raster_image_mime(&bytes)?;
        let token = format!("{:016x}", fnv1a_64(&bytes));
        let mut order = self.order.lock();
        if self.entries.contains_key(&token) {
            order.retain(|t| t != &token);
            order.push_back(token.clone());
            return Some(token);
        }
        self.entries
            .insert(token.clone(), (sniffed_mime.to_string(), bytes));
        order.push_back(token.clone());
        while order.len() > 64 {
            if let Some(oldest) = order.pop_front() {
                self.entries.remove(&oldest);
            }
        }
        Some(token)
    }

    pub fn get(&self, token: &str) -> Option<(String, Vec<u8>)> {
        self.entries.get(token).map(|r| r.value().clone())
    }
}

pub struct FireflyEngine {
    pub registry: Arc<MediaRegistry>,
    pub proxy_store: Arc<MediaProxyStore>,
    pub capture_covers: Arc<CaptureCoverStore>,
    pub events: EventBus,
    pub spectrum: Arc<firefly_audiocap::SpectrumHub>,
    pub external_spectrum: Arc<firefly_audiocap::SpectrumHub>,
    loopback: Arc<firefly_audiocap::ExternalLoopbackManager>,
    active_stage_source_tx: watch::Sender<StageSourceKind>,
    auto_spectrum_watchers: Arc<AtomicUsize>,
    wesing_spectrum_watchers: Arc<AtomicUsize>,
    loopback_wake: Arc<Notify>,
    capture_manager: Mutex<Option<CaptureManager>>,
    stage_router: Mutex<StageRouter>,
    song_mid_cover_cache: Arc<DashMap<String, String>>,
    runtime_port: std::sync::atomic::AtomicU16,
    shutdown_done: AtomicBool,
    data_dir: PathBuf,
    updater: Arc<updater::UpdateManager>,
    storage: Arc<Storage>,
    audio: Arc<AudioController>,
    liveroom: Mutex<LiveRoomManager>,
    state: RwLock<EngineState>,
}

impl FireflyEngine {
    pub fn default_data_dir() -> PathBuf {
        if let Some(proj) = directories::ProjectDirs::from("io.github", "Morphling0717", "FireflyStage") {
            proj.data_local_dir().to_path_buf()
        } else {
            PathBuf::from("./firefly_data")
        }
    }

    pub fn new(data_dir: Option<PathBuf>) -> Result<Arc<Self>> {
        Self::new_inner(data_dir, !cfg!(test))
    }

    /// Initialize `FireflyEngine` without spawning OS external player capture threads
    /// (keeps cross-crate integration tests 100% deterministic regardless of apps running on host).
    pub fn new_without_capture(data_dir: Option<PathBuf>) -> Result<Arc<Self>> {
        Self::new_inner(data_dir, false)
    }

    fn new_inner(data_dir: Option<PathBuf>, start_capture: bool) -> Result<Arc<Self>> {
        let base_dir = data_dir.unwrap_or_else(Self::default_data_dir);
        std::fs::create_dir_all(&base_dir)?;

        let storage = Arc::new(Storage::open(&base_dir.join("firefly.db"))?);
        let mut config = storage.load_config();
        let mut queue = if config.preserve_queue_on_exit {
            let mut q = storage.load_queue();
            if let Some(last_np) = storage.load_last_now_playing() {
                if !last_np.is_idle && !q.iter().any(|x| x.id == last_np.id) {
                    q.insert(0, last_np);
                }
                let _ = storage.save_last_now_playing(None);
                let _ = storage.save_queue(&q);
            }
            q
        } else {
            let _ = storage.save_queue(&[]);
            let _ = storage.save_last_now_playing(None);
            Vec::new()
        };
        queue.retain(|q| !q.is_idle);
        let saved_playlists = storage.load_saved_playlists();
        if !saved_playlists.iter().any(|p| p.id == config.active_playlist_id) {
            if let Some(first) = saved_playlists.first() {
                config.active_playlist_id = first.id.clone();
            }
        }
        let blacklist = storage.load_blacklist();
        let history = storage.load_history(50);
        let sessions = storage.load_sessions();

        let local_dirs: Vec<PathBuf> = config
            .local_music_dirs
            .iter()
            .map(PathBuf::from)
            .collect();
        let registry = Arc::new(MediaRegistry::with_defaults(local_dirs));
        registry.restore_all_sessions(&sessions);

        let spectrum = Arc::new(firefly_audiocap::SpectrumHub::new());
        let external_spectrum = Arc::new(firefly_audiocap::SpectrumHub::new());
        let loopback = Arc::new(firefly_audiocap::ExternalLoopbackManager::new(Arc::clone(
            &external_spectrum,
        )));
        let (active_stage_source_tx, _) = watch::channel(StageSourceKind::Internal);
        let auto_spectrum_watchers = Arc::new(AtomicUsize::new(0));
        let loopback_wake = Arc::new(Notify::new());
        let (audio_ev_tx, audio_ev_rx) = tokio_mpsc::unbounded_channel();
        let audio = Arc::new(AudioController::spawn(
            base_dir.join("cache"),
            config.audio_output_device.clone(),
            config.audio_backend,
            config.mpv_path.clone(),
            config.mpv_extra_args.clone(),
            config.loudness,
            Arc::clone(&spectrum),
            audio_ev_tx,
        ));

        let mut initial_room_statuses = HashMap::new();
        for prof in &config.saved_rooms {
            initial_room_statuses.insert(
                prof.id.clone(),
                RoomStatusInfo {
                    id: prof.id.clone(),
                    label: prof.label.clone(),
                    kind: prof.target.kind_name().into(),
                    room_id: prof.target.initial_room_id(),
                    state: ConnectionState::Disconnected,
                    message: Some("未连接".into()),
                },
            );
        }

        let liveroom = LiveRoomManager::new();
        let liveroom_rx = liveroom.subscribe();

        let initial_capture_settings = CaptureRuntimeSettings {
            enabled: config.capture.enabled,
            wesing_enabled: config.capture.wesing_enabled,
            gsmtc_enabled: config.capture.gsmtc_enabled,
            gsmtc_ignore_browsers: config.capture.gsmtc_ignore_browsers,
            gsmtc_ignored_apps: config.capture.gsmtc_ignored_apps.clone(),
        };

        let (capture_mgr, capture_rx) = if start_capture {
            let (mgr, rx) = CaptureManager::spawn(initial_capture_settings);
            (Some(mgr), Some(rx))
        } else {
            (None, None)
        };

        let updater = Arc::new(updater::UpdateManager::new(
            updater::UpdaterConfig::production(env!("CARGO_PKG_VERSION"), &base_dir),
        ));

        let engine = Arc::new(Self {
            registry,
            proxy_store: Arc::new(MediaProxyStore::default()),
            capture_covers: Arc::new(CaptureCoverStore::default()),
            events: EventBus::new(2048),
            spectrum,
            external_spectrum,
            loopback,
            active_stage_source_tx,
            auto_spectrum_watchers,
            wesing_spectrum_watchers: Arc::new(AtomicUsize::new(0)),
            loopback_wake,
            capture_manager: Mutex::new(capture_mgr),
            stage_router: Mutex::new(StageRouter::new()),
            song_mid_cover_cache: Arc::new(DashMap::new()),
            runtime_port: std::sync::atomic::AtomicU16::new(config.server_port),
            shutdown_done: AtomicBool::new(false),
            data_dir: base_dir,
            updater,
            storage,
            audio,
            liveroom: Mutex::new(liveroom),
            state: RwLock::new(EngineState {
                room_id: config.room_id,
                config,
                status: PlayerStatus::Idle,
                now_playing: None,
                position_sample_instant: None,
                last_seek_at: None,
                last_obs_video_progress_at: None,
                queue,
                saved_playlists,
                idle_cursor: 0,
                last_idle_index: None,
                duration_skip_triggered: false,
                play_generation: 0,
                video_quality_gen: 0,
                pending_pause_on_start: false,
                video_ended_for_track: None,
                consecutive_play_errors: 0,
                in_flight_total: 0,
                in_flight_by_user: HashMap::new(),
                history,
                blacklist,
                cooldowns: HashMap::new(),
                vote_skip_voters: HashSet::new(),
                recent_danmaku: VecDeque::with_capacity(120),
                room_state: ConnectionState::Disconnected,
                room_message: None,
                room_statuses: initial_room_statuses,
                last_update_check: None,
            }),
        });

        engine.spawn_audio_event_loop(audio_ev_rx);
        engine.spawn_liveroom_event_loop(liveroom_rx);
        if let Some(cap_rx) = capture_rx {
            engine.spawn_capture_event_loop(cap_rx);
        }

        // Auto-connect saved multi-room profiles (or legacy single room_id)
        let (auto_conn, saved_room, saved_profiles, auto_updates) = {
            let st = engine.state.read();
            (
                st.config.auto_connect_room,
                st.config.room_id,
                st.config.saved_rooms.clone(),
                st.config.auto_check_updates,
            )
        };
        let mut connected_any = false;
        for prof in saved_profiles {
            if prof.auto_connect {
                engine.connect_room_profile(prof);
                connected_any = true;
            }
        }
        if !connected_any && auto_conn {
            if let Some(rid) = saved_room {
                engine.connect_room(rid, None);
            }
        }

        // Background cleanup of stale downloaded installers from previous upgrades
        {
            let upd = Arc::clone(&engine.updater);
            tokio::task::spawn_blocking(move || {
                let removed = upd.cleanup_stale_installers();
                if !removed.is_empty() {
                    tracing::info!("Cleaned stale update files: {:?}", removed);
                }
            });
        }

        // Background non-blocking China-mirror-first signed update check
        if auto_updates {
            let eng = Arc::clone(&engine);
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_secs(3)).await;
                let res = eng.check_for_updates().await;
                if res.has_update {
                    eng.emit_toast(
                        "info",
                        "发现 FireflyStage 新版本",
                        res.status_message.clone(),
                    );
                }
            });
        }

        // Background auto-sync for NetEase Daily Recommend playlist (startup + hourly daily check)
        {
            let eng = Arc::clone(&engine);
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_secs(2)).await;
                let _ = eng.sync_netease_daily_recommend(false).await;
                let mut ticker = tokio::time::interval_at(
                    tokio::time::Instant::now() + Duration::from_secs(3600),
                    Duration::from_secs(3600),
                );
                loop {
                    ticker.tick().await;
                    let _ = eng.sync_netease_daily_recommend(false).await;
                }
            });
        }

        Ok(engine)
    }

    fn spawn_audio_event_loop(
        self: &Arc<Self>,
        mut rx: tokio_mpsc::UnboundedReceiver<PlayerBackendEvent>,
    ) {
        let engine = Arc::clone(self);
        tokio::spawn(async move {
            while let Some(ev) = rx.recv().await {
                match ev {
                    PlayerBackendEvent::Started {
                        track_id,
                        duration_secs,
                        loudness,
                    } => {
                        let mut changed = None;
                        let mut exceeded_reason = None;
                        let mut became_playing = false;
                        let mut should_pause_backend = false;
                        {
                            let mut st = engine.state.write();
                            let skip_on_play = st.config.diange.skip_on_play_exceed;
                            let max_audio = st.config.diange.max_audio_duration_secs;
                            let max_video = st.config.diange.max_video_duration_secs;
                            let requester_is_priv = st
                                .now_playing
                                .as_ref()
                                .map(|np| st.config.is_privileged_uid(&np.item.requester.uid))
                                .unwrap_or(false);
                            if let Some(np) = st.now_playing.as_mut() {
                                if np.item.id == track_id {
                                    if let Some(d) = duration_secs {
                                        if d > 0.0 && d.is_finite() {
                                            np.duration_secs = d;
                                        }
                                    }
                                    if let Some(l) = loudness {
                                        np.measured_lufs = Some(l.integrated_lufs);
                                        np.loudness_gain_db = Some(l.applied_gain_db);
                                    }
                                    let limit = match np.effective_mode {
                                        PlaybackMode::VideoStage => max_video,
                                        PlaybackMode::AudioOnly => max_audio,
                                    };
                                    let is_viewer = !np.item.is_idle
                                        && !np.item.requester.is_host_or_anchor()
                                        && !requester_is_priv;
                                    if skip_on_play
                                        && is_viewer
                                        && limit > 0
                                        && np.duration_secs > limit as f64
                                    {
                                        exceeded_reason = Some(format!(
                                            "《{}》实际时长 {:.0}s 超过上限 {}s，已自动跳过",
                                            np.item.media.title, np.duration_secs, limit
                                        ));
                                    }
                                    changed = Some(np.clone());
                                }
                            }
                            if exceeded_reason.is_some() {
                                st.duration_skip_triggered = true;
                                st.consecutive_play_errors = 0;
                            } else if changed.is_some() {
                                st.consecutive_play_errors = 0;
                                // Honor user pause pressed during Loading, and never let a secondary
                                // `Started` event (e.g. mpv duration change) unpause an already paused track!
                                if st.pending_pause_on_start || st.status == PlayerStatus::Paused {
                                    st.pending_pause_on_start = false;
                                    st.status = PlayerStatus::Paused;
                                    st.position_sample_instant = None;
                                    should_pause_backend = true;
                                } else {
                                    // If already playing (e.g. secondary mpv `duration` property event),
                                    // rebase elapsed position before resetting the sample instant so we
                                    // never drop ~240ms of elapsed playback!
                                    if st.status == PlayerStatus::Playing {
                                        let elapsed_pos = st
                                            .now_playing
                                            .as_ref()
                                            .map(|np| live_position_secs(&st, np));
                                        if let (Some(np_mut), Some(pos)) =
                                            (st.now_playing.as_mut(), elapsed_pos)
                                        {
                                            np_mut.position_secs = pos;
                                        }
                                    }
                                    st.status = PlayerStatus::Playing;
                                    st.position_sample_instant = Some(std::time::Instant::now());
                                    if let Some(np_mut) = st.now_playing.as_mut() {
                                        np_mut.position_at_ms = chrono::Utc::now().timestamp_millis();
                                    }
                                    became_playing = true;
                                }
                            }
                        }
                        if should_pause_backend {
                            engine.audio.pause_with_fade(0);
                            engine.spectrum.reset_silence();
                        }
                        if let Some(reason) = exceeded_reason {
                            engine.emit_toast("warning", "超长自动切歌", reason);
                            let eng = Arc::clone(&engine);
                            tokio::spawn(async move {
                                let _ = eng.play_next_with_reason(false, false).await;
                            });
                        } else if let Some(np) = changed {
                            let status_now = if became_playing {
                                PlayerStatus::Playing
                            } else {
                                PlayerStatus::Paused
                            };
                            engine.events.publish(EngineEvent::StatusChanged(status_now));
                            engine.events.publish(EngineEvent::NowPlayingChanged(Some(np)));
                            engine.reconcile_stage_router(false);
                        }
                    }
                    PlayerBackendEvent::Position {
                        track_id,
                        position_secs,
                    } => {
                        engine.update_playback_position(&track_id, position_secs, None, false);
                    }
                    PlayerBackendEvent::Finished { track_id } => {
                        let (matches, mode, should_stay_stopped) = {
                            let st = engine.state.read();
                            let m = st
                                .now_playing
                                .as_ref()
                                .map(|np| {
                                    np.item.id == track_id
                                        && np.effective_mode == PlaybackMode::AudioOnly
                                })
                                .unwrap_or(false);
                            let paused_or_ducked = st.status == PlayerStatus::Paused
                                || engine
                                    .stage_router
                                    .lock()
                                    .is_external_ducking_active(&st.config.capture);
                            (m, st.config.diange.effective_auto_play_mode(), paused_or_ducked)
                        };
                        if matches {
                            // Never auto-start the next BGM track if EOF arrived during a pause/duck
                            // fade-out tail or while an external player owns ducking!
                            if mode == AutoPlayMode::ManualAll || should_stay_stopped {
                                engine.stop_quiet_preserve_ducking();
                            } else {
                                // Spawn off the event-drain loop so slow network/search never blocks ticks/pause!
                                let eng = Arc::clone(&engine);
                                tokio::spawn(async move {
                                    let _ = eng.play_next_with_reason(false, true).await;
                                });
                            }
                        }
                    }
                    PlayerBackendEvent::Error { track_id, message } => {
                        let (should_skip, tripped_breaker, err_gen, matched) = {
                            let mut st = engine.state.write();
                            let matches = st
                                .now_playing
                                .as_ref()
                                .map(|np| np.item.id == track_id)
                                .unwrap_or(false);
                            if !matches {
                                (false, false, st.play_generation, false)
                            } else {
                                st.status = PlayerStatus::Error;
                                st.position_sample_instant = None;
                                st.consecutive_play_errors = st.consecutive_play_errors.saturating_add(1);
                                let tripped = st.consecutive_play_errors >= MAX_CONSECUTIVE_PLAY_ERRORS;
                                let auto_mode = st.config.diange.effective_auto_play_mode();
                                let can_auto_skip = auto_mode != AutoPlayMode::ManualAll
                                    && has_next_playable_track(&st);
                                (
                                    st.config.play_next_on_error && can_auto_skip && !tripped,
                                    tripped,
                                    st.play_generation,
                                    true,
                                )
                            }
                        };
                        engine.emit_toast("error", "播放出错", message);
                        if matched {
                            engine.events.publish(EngineEvent::StatusChanged(PlayerStatus::Error));
                            engine.reconcile_stage_router(false);
                        }
                        if tripped_breaker {
                            engine.emit_toast(
                                "warning",
                                "连续播放失败已暂停自动切歌",
                                format!(
                                    "连续 {} 首曲目播放出错，已熔断自动切歌以避免刷屏，请检查网络或平台登录态后手动继续",
                                    MAX_CONSECUTIVE_PLAY_ERRORS
                                ),
                            );
                            engine.publish_full_snapshot();
                        } else if should_skip && !engine.is_external_ducking_active() {
                            let eng = Arc::clone(&engine);
                            tokio::spawn(async move {
                                tokio::time::sleep(Duration::from_millis(600)).await;
                                if eng.is_current_generation(err_gen)
                                    && !eng.is_external_ducking_active()
                                {
                                    let _ = eng.play_next_with_reason(true, true).await;
                                }
                            });
                        } else if matched {
                            engine.publish_full_snapshot();
                        }
                    }
                }
            }
        });
    }

    fn spawn_liveroom_event_loop(
        self: &Arc<Self>,
        mut rx: tokio::sync::broadcast::Receiver<LiveRoomEvent>,
    ) {
        let engine = Arc::clone(self);
        tokio::spawn(async move {
            loop {
                match rx.recv().await {
                    Ok(LiveRoomEvent::Danmaku(dm)) => {
                        {
                            let mut st = engine.state.write();
                            if st.recent_danmaku.len() >= 100 {
                                st.recent_danmaku.pop_front();
                            }
                            st.recent_danmaku.push_back(dm.clone());
                        }
                        engine.events.publish(EngineEvent::DanmakuReceived(dm.clone()));
                        let eng = Arc::clone(&engine);
                        tokio::spawn(async move {
                            eng.handle_danmaku(dm).await;
                        });
                    }
                    Ok(LiveRoomEvent::StatusChanged {
                        slot_id,
                        room_id,
                        state,
                        message,
                    }) => {
                        let (agg_room_id, agg_state, agg_msg, rooms_list) = {
                            let mut st = engine.state.write();
                            let key = if slot_id.is_empty() {
                                "primary".to_string()
                            } else {
                                slot_id
                            };
                            let entry = st.room_statuses.entry(key.clone()).or_insert_with(|| {
                                RoomStatusInfo {
                                    id: key.clone(),
                                    label: if room_id > 0 {
                                        format!("直播间 {room_id}")
                                    } else {
                                        "直播间".into()
                                    },
                                    kind: "bilibili_direct".into(),
                                    room_id: if room_id > 0 { Some(room_id) } else { None },
                                    state,
                                    message: message.clone(),
                                }
                            });
                            if room_id > 0 {
                                entry.room_id = Some(room_id);
                            }
                            entry.state = state;
                            entry.message = message.clone();

                            let (rid, st_agg, msg_agg) = recompute_aggregate_room(&st.room_statuses);
                            st.room_id = rid;
                            st.room_state = st_agg;
                            st.room_message = msg_agg.clone();
                            let list = ordered_room_statuses(&st.config.saved_rooms, &st.room_statuses);
                            (rid, st_agg, msg_agg, list)
                        };
                        engine.events.publish(EngineEvent::RoomsUpdated(rooms_list));
                        engine.events.publish(EngineEvent::RoomStatusChanged {
                            room_id: agg_room_id,
                            state: agg_state,
                            message: agg_msg,
                        });
                    }
                    Ok(LiveRoomEvent::Gift(g)) => {
                        if g.is_paid {
                            engine.emit_toast(
                                "info",
                                format!("感谢 {} 投喂", g.user.name),
                                format!("{} × {}", g.gift_name, g.num),
                            );
                        }
                    }
                    Ok(LiveRoomEvent::GuardBuy(g)) => {
                        engine.emit_toast(
                            "success",
                            format!("欢迎新大航海 {}", g.user.name),
                            format!("开通了 {}", g.gift_name),
                        );
                    }
                    Ok(LiveRoomEvent::SuperChat(sc)) => {
                        engine.emit_toast(
                            "info",
                            format!("SC ¥{} · {}", sc.price_cny, sc.user.name),
                            sc.message.clone(),
                        );
                        // Route SC into unified danmaku pipeline preserving `sc_price_cny` for priority jump & UI badges!
                        let dm = DanmakuMessage {
                            room_id: sc.room_id,
                            text: sc.message,
                            user: sc.user,
                            timestamp_ms: sc.timestamp_ms,
                            sc_price_cny: Some(sc.price_cny),
                        };
                        {
                            let mut st = engine.state.write();
                            if st.recent_danmaku.len() >= 100 {
                                st.recent_danmaku.pop_front();
                            }
                            st.recent_danmaku.push_back(dm.clone());
                        }
                        engine.events.publish(EngineEvent::DanmakuReceived(dm.clone()));
                        let eng = Arc::clone(&engine);
                        tokio::spawn(async move {
                            eng.handle_danmaku(dm).await;
                        });
                    }
                    Ok(LiveRoomEvent::LoginNotice {
                        room_id, message, ..
                    }) => {
                        engine.emit_toast(
                            "warning",
                            "B站弹幕未登录脱敏提醒",
                            format!(
                                "直播间 {room_id}：{message}。请前往「直播间与账号」扫码登录 B站账号，即可获取完整昵称、UID 与粉丝牌"
                            ),
                        );
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(skipped)) => {
                        tracing::warn!(skipped, "LiveRoom event broadcast lagged");
                        continue;
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                }
            }
        });
    }

    pub fn data_dir(&self) -> PathBuf {
        self.data_dir.clone()
    }

    pub fn logs_dir(&self) -> PathBuf {
        self.data_dir.join("logs")
    }

    pub fn list_effect_mods(&self) -> Vec<effect_mods::EffectModInfo> {
        effect_mods::list_effect_mods(&self.data_dir)
    }

    pub fn import_effect_mod_zip(&self, zip_bytes: &[u8]) -> Result<effect_mods::EffectModInfo> {
        let info = effect_mods::import_effect_mod_zip_bytes(&self.data_dir, zip_bytes)?;
        let cfg = self.state.read().config.clone();
        self.events.publish(EngineEvent::ConfigUpdated(cfg));
        Ok(info)
    }

    pub fn toggle_effect_mod(&self, id: &str, enabled: bool) -> Result<effect_mods::EffectModInfo> {
        let info = effect_mods::toggle_effect_mod(&self.data_dir, id, enabled)?;
        if !enabled {
            let prefix = format!("mod:{id}:");
            let mut cfg = self.state.read().config.clone();
            if cfg.overlay.effect.mode.starts_with(&prefix) {
                cfg.overlay.effect.mode = "classic".to_string();
                let _ = self.update_config(cfg);
                return Ok(info);
            }
        }
        let cfg = self.state.read().config.clone();
        self.events.publish(EngineEvent::ConfigUpdated(cfg));
        Ok(info)
    }

    pub fn delete_effect_mod(&self, id: &str) -> Result<()> {
        effect_mods::delete_effect_mod(&self.data_dir, id)?;
        let prefix = format!("mod:{id}:");
        let mut cfg = self.state.read().config.clone();
        if cfg.overlay.effect.mode.starts_with(&prefix) {
            cfg.overlay.effect.mode = "classic".to_string();
            let _ = self.update_config(cfg);
            return Ok(());
        }
        self.events.publish(EngineEvent::ConfigUpdated(cfg));
        Ok(())
    }

    pub fn resolve_effect_mod_file(
        &self,
        mod_id: &str,
        rel_path: &str,
    ) -> Result<(PathBuf, &'static str)> {
        effect_mods::resolve_effect_mod_file(&self.data_dir, mod_id, rel_path)
    }

    pub fn request_focus_main_window(&self) {
        self.events.publish(EngineEvent::FocusMainWindow);
    }

    pub fn watch_active_stage_source(&self) -> watch::Receiver<StageSourceKind> {
        self.active_stage_source_tx.subscribe()
    }

    pub fn notify_spectrum_subscribers_changed(&self) {
        self.loopback_wake.notify_one();
    }

    /// RAII guard for `/ws/spectrum?source=auto` clients so the WASAPI external helper wakes
    /// immediately when an auto-routed spectrum connects and sleeps when the last one disconnects.
    pub fn register_auto_spectrum_watcher(&self) -> AutoSpectrumWatcherGuard {
        self.auto_spectrum_watchers.fetch_add(1, Ordering::AcqRel);
        self.loopback_wake.notify_one();
        AutoSpectrumWatcherGuard {
            counter: Arc::clone(&self.auto_spectrum_watchers),
            wake: Arc::clone(&self.loopback_wake),
        }
    }

    /// RAII guard for `/ws/spectrum?source=wesing` clients so the WASAPI external helper wakes
    /// ONLY when WeSing is actively singing (never leaking GSMTC player audio into `?source=wesing`).
    pub fn register_wesing_spectrum_watcher(&self) -> AutoSpectrumWatcherGuard {
        self.wesing_spectrum_watchers.fetch_add(1, Ordering::AcqRel);
        self.loopback_wake.notify_one();
        AutoSpectrumWatcherGuard {
            counter: Arc::clone(&self.wesing_spectrum_watchers),
            wake: Arc::clone(&self.loopback_wake),
        }
    }

    /// Lightweight read-only getter for Windows SMTC background task (avoids full snapshot cloning).
    /// Returns `(smtc_enabled, internal_status, external_stage_active_or_ducked)`.
    pub fn smtc_playback_state(&self) -> (bool, PlayerStatus, bool) {
        let (smtc_enabled, status, capture_cfg) = {
            let st = self.state.read();
            (st.config.smtc_enabled, st.status, st.config.capture.clone())
        };
        let external_active = self
            .stage_router
            .lock()
            .is_external_stage_active_or_ducked(&capture_cfg);
        (smtc_enabled, status, external_active)
    }

    /// True whenever WeSing (Prior) or an external GSMTC player currently holds audio ducking,
    /// so danmaku song requests & error recovery queue cleanly without colliding over external audio.
    pub fn is_external_ducking_active(&self) -> bool {
        let capture_cfg = self.state.read().config.capture.clone();
        self.stage_router
            .lock()
            .is_external_ducking_active(&capture_cfg)
    }

    /// Lightweight setter for global lyric lead/lag offset (used by desktop teleprompter so it
    /// never submits a full redacted `AppConfig` blob back through IPC).
    pub fn set_lyric_offset_ms(&self, offset_ms: i32) -> Result<i32> {
        let clamped = offset_ms.clamp(-2000, 2000);
        let updated_cfg = {
            let mut st = self.state.write();
            st.config.lyric_offset_ms = clamped;
            self.storage.save_config(&st.config)?;
            st.config.clone()
        };
        self.events.publish(EngineEvent::ConfigUpdated(updated_cfg));
        self.reconcile_stage_router(true);
        Ok(clamped)
    }

    fn has_external_spectrum_demand(&self, active_source: StageSourceKind) -> bool {
        if active_source == StageSourceKind::Internal {
            return false;
        }
        if active_source == StageSourceKind::WeSing
            && self.wesing_spectrum_watchers.load(Ordering::Acquire) > 0
        {
            return true;
        }
        self.external_spectrum.has_subscribers()
            || self.auto_spectrum_watchers.load(Ordering::Acquire) > 0
    }

    fn spawn_capture_event_loop(
        self: &Arc<Self>,
        mut rx: tokio_mpsc::UnboundedReceiver<CaptureEvent>,
    ) {
        let engine = Arc::clone(self);
        tokio::spawn(async move {
            let mut hold_ticker = tokio::time::interval(Duration::from_millis(500));
            hold_ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            let mut ext_sub_rx = engine.external_spectrum.watch_subscriber_count();
            let mut last_stage_tick_at: Option<Instant> = None;

            loop {
                tokio::select! {
                    ev_opt = rx.recv() => {
                        let Some(ev) = ev_opt else { break; };
                        match ev {
                            CaptureEvent::Status(status) => {
                                engine.stage_router.lock().update_collector_status(status);
                                engine.reconcile_stage_router(false);
                            }
                            CaptureEvent::Frame(frame) => {
                                engine.handle_captured_frame(frame, &mut last_stage_tick_at);
                            }
                        }
                    }
                    _ = hold_ticker.tick() => {
                        engine.reconcile_stage_router(false);
                    }
                    _ = engine.loopback_wake.notified() => {
                        engine.reconcile_stage_router(false);
                    }
                    res = ext_sub_rx.changed() => {
                        if res.is_err() {
                            break;
                        }
                        engine.reconcile_stage_router(false);
                    }
                }
            }
        });
    }

    fn handle_captured_frame(
        self: &Arc<Self>,
        frame: CapturedMediaFrame,
        last_stage_tick_at: &mut Option<Instant>,
    ) {
        let server_port = self.runtime_port();
        let auto_enrich_gsmtc = self.state.read().config.capture.gsmtc_auto_enrich_lyrics;

        // Store embedded GSMTC thumbnail bytes in raster-validated LRU cache if provided
        let mut resolved_cover = frame.cover_url.clone();
        if resolved_cover.is_none() {
            if let Some((mime, bytes)) = &frame.thumbnail_bytes {
                if let Some(token) = self.capture_covers.store(mime.clone(), bytes.clone()) {
                    resolved_cover = Some(format!(
                        "http://127.0.0.1:{server_port}/api/capture/cover/{token}"
                    ));
                }
            }
        }
        // Check cached WeSing cover synchronously by `track_key` if available
        let now_ms = chrono::Utc::now().timestamp_millis();
        let new_track = self
            .stage_router
            .lock()
            .update_external(&frame, resolved_cover.clone(), now_ms);

        // Trigger async background enrichment ONLY when a brand-new external track arrives
        if let Some((source_id, track_key)) = new_track {
            match frame.source_kind {
                CaptureSourceKind::WeSing => {
                    if let Some(cached) = self.song_mid_cover_cache.get(&track_key) {
                        let url = cached.value().clone();
                        let _ = self.stage_router.lock().apply_external_enrichment(
                            &source_id,
                            &track_key,
                            None,
                            Some(url),
                        );
                    } else {
                        let eng = Arc::clone(self);
                        let sid = source_id.clone();
                        let tkey = track_key.clone();
                        let mid = frame.song_mid.clone();
                        let title = frame.title.clone();
                        let artist = frame.artist.clone();
                        tokio::spawn(async move {
                            eng.resolve_wesing_song_mid_cover(sid, tkey, mid, title, artist)
                                .await;
                        });
                    }
                }
                CaptureSourceKind::Gsmtc => {
                    let needs_lyrics = auto_enrich_gsmtc && !frame.has_native_lyrics;
                    let needs_cover = resolved_cover.is_none();
                    if (needs_lyrics || needs_cover) && !frame.title.trim().is_empty() {
                        let eng = Arc::clone(self);
                        let sid = source_id.clone();
                        let tkey = track_key.clone();
                        let title = frame.title.clone();
                        let artist = frame.artist.clone();
                        let initial_dur = frame.duration_secs;
                        tokio::spawn(async move {
                            // Debounce ~420ms so fast track skipping doesn't spam search APIs and
                            // async timeline / NetEase audio streams finish mounting the new track's
                            // true duration & cover before lyric matching runs!
                            tokio::time::sleep(Duration::from_millis(420)).await;
                            let Some((stable_dur, cover_still_empty)) = eng
                                .stage_router
                                .lock()
                                .current_external_track_meta(&sid, &tkey)
                            else {
                                return;
                            };
                            let eff_dur = if stable_dur > 1.0 {
                                Some(stable_dur.round() as u64)
                            } else if initial_dur > 1.0 {
                                Some(initial_dur.round() as u64)
                            } else {
                                None
                            };
                            let eff_needs_cover = needs_cover && cover_still_empty;
                            if needs_lyrics || eff_needs_cover {
                                eng.enrich_gsmtc_track(
                                    sid,
                                    tkey,
                                    title,
                                    artist,
                                    eff_dur,
                                    needs_lyrics,
                                    eff_needs_cover,
                                )
                                .await;
                            }
                        });
                    }
                }
            }
        }

        let decision = self.reconcile_stage_router(false);

        // Publish 4Hz StageProgressTick for smooth 60fps OBS / desktop teleprompter rAF interpolation
        if last_stage_tick_at.is_none_or(|t| t.elapsed() >= Duration::from_millis(220)) {
            let tick_view = decision
                .auto_view
                .as_ref()
                .filter(|v| v.source != StageSourceKind::Internal)
                .or_else(|| {
                    decision
                        .wesing_view
                        .as_ref()
                        .filter(|v| v.status == PlayerStatus::Playing)
                });
            if let Some(v) = tick_view {
                *last_stage_tick_at = Some(Instant::now());
                self.events.publish(EngineEvent::StageProgressTick {
                    source: v.source,
                    source_id: v.source_id.clone(),
                    position_secs: finite_non_neg(v.position_secs, 86_400.0),
                    duration_secs: finite_non_neg(v.duration_secs, 86_400.0),
                    lyric_now: v.lyric_now.clone(),
                    lyric_trans: v.lyric_trans.clone(),
                    lyric_roma: v.lyric_roma.clone(),
                    server_ts_ms: v.position_at_ms,
                    is_paused: v.status != PlayerStatus::Playing,
                    playback_rate: v.playback_rate,
                });
            }
        }
    }

    async fn resolve_wesing_song_mid_cover(
        self: &Arc<Self>,
        source_id: String,
        track_key: String,
        song_mid: Option<String>,
        title: String,
        artist: String,
    ) {
        let mut cover_url: Option<String> = None;

        // 1. Try direct QQ songMID lookup ONLY when the returned title matches the WeSing song
        //    (WeSing's accompaniment KSongMID namespace can occasionally collide with unrelated QQ MIDs!)
        if let Some(ref mid) = song_mid {
            let meta = MediaMeta::new("qq", mid.clone());
            if let Ok(Ok(info)) = tokio::time::timeout(
                Duration::from_secs(4),
                self.registry.get_media_info(&meta),
            )
            .await
            {
                if info.cover.exists() && titles_roughly_match(&info.title, &title) {
                    cover_url = Some(info.cover.url);
                }
            }
        }

        // 2. Fallback: cross-platform title + artist search (strictly matching title)
        if cover_url.is_none() && !title.trim().is_empty() {
            let query = if artist.trim().is_empty() {
                title.trim().to_string()
            } else {
                format!("{} {}", title.trim(), artist.trim())
            };
            for provider in ["qq", "netease", "kugou"] {
                if let Ok(Ok(list)) = tokio::time::timeout(
                    Duration::from_secs(3),
                    self.registry.search(provider, &query, 1, 5),
                )
                .await
                {
                    if let Some(hit) = list
                        .into_iter()
                        .find(|m| m.cover.exists() && titles_roughly_match(&m.title, &title))
                    {
                        cover_url = Some(hit.cover.url);
                        break;
                    }
                }
            }
        }

        if let Some(url) = cover_url {
            if self.song_mid_cover_cache.len() >= 256 {
                self.song_mid_cover_cache.clear();
            }
            self.song_mid_cover_cache.insert(track_key.clone(), url.clone());
            let changed = self.stage_router.lock().apply_external_enrichment(
                &source_id,
                &track_key,
                None,
                Some(url),
            );
            if changed {
                self.reconcile_stage_router(true);
            }
        }
    }

    async fn enrich_gsmtc_track(
        self: &Arc<Self>,
        source_id: String,
        track_key: String,
        title: String,
        artist: String,
        duration_secs: Option<u64>,
        needs_lyrics: bool,
        needs_cover: bool,
    ) {
        let synthetic = MediaInfo {
            title: title.clone(),
            artist: artist.clone(),
            artists: if artist.is_empty() {
                Vec::new()
            } else {
                vec![artist.clone()]
            },
            album: String::new(),
            cover: Picture::default(),
            duration_secs,
            media_kind: MediaKind::Audio,
            meta: MediaMeta::new("gsmtc", format!("{title}-{artist}")),
        };

        let enriched_lyrics = if needs_lyrics {
            firefly_miaosic::lyric_matcher::enrich_media_lyrics_impl(
                &self.registry,
                &synthetic,
                Vec::new(),
                true,
            )
            .await
        } else {
            Vec::new()
        };

        let mut hd_cover: Option<String> = None;
        if needs_cover {
            let (_, _, query) = firefly_miaosic::lyric_matcher::build_lyric_search_query(&synthetic);
            if !query.trim().is_empty() {
                for provider in ["qq", "netease", "kugou"] {
                    if let Ok(Ok(list)) = tokio::time::timeout(
                        Duration::from_secs(3),
                        self.registry.search(provider, &query, 1, 5),
                    )
                    .await
                    {
                        if let Some(hit) = list
                            .iter()
                            .find(|m| m.cover.exists() && titles_roughly_match(&m.title, &title))
                        {
                            hd_cover = Some(hit.cover.url.clone());
                            break;
                        }
                    }
                }
            }
        }

        let lyrics_opt = (!enriched_lyrics.is_empty()).then_some(enriched_lyrics);
        if lyrics_opt.is_some() || hd_cover.is_some() {
            let changed = self.stage_router.lock().apply_external_enrichment(
                &source_id,
                &track_key,
                lyrics_opt,
                hd_cover,
            );
            if changed {
                self.reconcile_stage_router(true);
            }
        }
    }

    fn reconcile_stage_router(&self, force_emit: bool) -> stage_router::RouterDecision {
        // Step 1: Snapshot internal state & drop `self.state` guard BEFORE touching `stage_router`
        let (status, now_playing, live_pos, rate, capture_cfg, lyric_offset_ms) = {
            let st = self.state.read();
            let live_pos = st
                .now_playing
                .as_ref()
                .map(|np| live_position_secs(&st, np))
                .unwrap_or(0.0);
            let rate = st
                .now_playing
                .as_ref()
                .map(|np| {
                    if np.effective_mode == PlaybackMode::VideoStage {
                        st.config.video_playback_rate.clamp(0.5, 2.0)
                    } else {
                        1.0
                    }
                })
                .unwrap_or(1.0);
            (
                st.status,
                st.now_playing.clone(),
                live_pos,
                rate,
                st.config.capture.clone(),
                st.config.lyric_offset_ms,
            )
        };

        // Step 2: Evaluate StageRouter & drop `stage_router` guard BEFORE any side effects
        let now_ms = chrono::Utc::now().timestamp_millis();
        let wasapi_status = self.loopback.status();
        let mut decision = {
            let mut router = self.stage_router.lock();
            router.update_internal(status, now_playing.as_ref(), live_pos, rate, now_ms);
            router.evaluate(now_ms, &capture_cfg, lyric_offset_ms, wasapi_status)
        };

        // Step 3: Execute unified external ducking side effects safely with no locks held
        let duck_executed = match decision.duck_action.clone() {
            DuckAction::PauseInternal { by_label, is_prior } => {
                self.pause_for_prior_ducking();
                if is_prior {
                    self.emit_toast(
                        "info",
                        "唱见自动避让已触发",
                        format!("检测到 {by_label} 开唱，已平滑淡出暂停萤幕点歌 BGM"),
                    );
                } else {
                    self.emit_toast(
                        "info",
                        "外部播放自动避让已触发",
                        format!("检测到 {by_label} 开始播放，已平滑淡出暂停萤幕 BGM"),
                    );
                }
                true
            }
            DuckAction::ResumeInternal { by_label, is_prior } => {
                self.resume_internal_only();
                if is_prior {
                    self.emit_toast(
                        "info",
                        "唱见演唱结束 · 自动续播",
                        format!("{by_label} 已结束并度过宽限期，已淡入恢复点歌 BGM"),
                    );
                } else {
                    self.emit_toast(
                        "info",
                        "外部播放结束 · 自动续播",
                        format!("{by_label} 已暂停/结束，已平滑淡入恢复萤幕 BGM"),
                    );
                }
                true
            }
            DuckAction::None => false,
        };

        // Refresh internal router slot right after ducking pause/resume so we NEVER publish a
        // stale pre-resume `Paused` StageOutputChanged over the just-resumed `Playing` state!
        if duck_executed {
            let (st_now, np_now, pos_now, rate_now) = {
                let st = self.state.read();
                let pos = st
                    .now_playing
                    .as_ref()
                    .map(|np| live_position_secs(&st, np))
                    .unwrap_or(0.0);
                let r = st
                    .now_playing
                    .as_ref()
                    .map(|np| {
                        if np.effective_mode == PlaybackMode::VideoStage {
                            st.config.video_playback_rate.clamp(0.5, 2.0)
                        } else {
                            1.0
                        }
                    })
                    .unwrap_or(1.0);
                (st.status, st.now_playing.clone(), pos, r)
            };
            let post_ms = chrono::Utc::now().timestamp_millis();
            let mut router = self.stage_router.lock();
            router.update_internal(st_now, np_now.as_ref(), pos_now, rate_now, post_ms);
            let (av, wv, cap) =
                router.snapshot_views(post_ms, &capture_cfg, lyric_offset_ms, wasapi_status);
            decision.auto_view = av;
            decision.wesing_view = wv;
            decision.capture = cap;
            decision.view_changed = true;
        }

        // Step 4: Sync active spectrum channel & on-demand WASAPI Process Loopback helper
        let _ = self
            .active_stage_source_tx
            .send_if_modified(|cur| {
                if *cur != decision.active_source {
                    *cur = decision.active_source;
                    true
                } else {
                    false
                }
            });

        let should_capture = capture_cfg.enabled
            && capture_cfg.process_loopback_spectrum
            && decision.desired_external_audio_pid.is_some()
            && self.has_external_spectrum_demand(decision.active_source);
        self.loopback
            .sync(decision.desired_external_audio_pid, should_capture);

        let updated_wasapi = self.loopback.status();
        if updated_wasapi != wasapi_status {
            decision.capture.wasapi_helper_active = updated_wasapi.0;
            decision.capture.wasapi_helper_pid = updated_wasapi.1;
            decision.view_changed = true;
        }

        if duck_executed || updated_wasapi != wasapi_status {
            self.stage_router.lock().sync_emitted_fingerprint(
                &decision.auto_view,
                &decision.wesing_view,
                &decision.capture,
            );
        }

        if force_emit || decision.view_changed {
            self.events.publish(EngineEvent::StageOutputChanged {
                auto_view: decision.auto_view.clone(),
                wesing_view: decision.wesing_view.clone(),
                capture: decision.capture.clone(),
            });
        }

        decision
    }

    fn is_current_generation(&self, gen: u64) -> bool {
        self.state.read().play_generation == gen
    }

    pub fn emit_toast(&self, level: &str, title: impl Into<String>, detail: impl Into<String>) {
        self.events
            .publish(EngineEvent::Toast(ToastNotice::new(level, title, detail)));
    }

    pub fn snapshot(&self) -> StageSnapshot {
        let now_ms = chrono::Utc::now().timestamp_millis();
        let (mut snap, live_pos, rate, capture_cfg, lyric_offset_ms) = {
            let st = self.state.read();
            let active_items = st
                .saved_playlists
                .iter()
                .find(|p| p.id == st.config.active_playlist_id)
                .or_else(|| st.saved_playlists.first())
                .map(|p| p.items.clone())
                .unwrap_or_default();

            let mut live_pos_out = 0.0f64;
            let mut rate_out = 1.0f32;
            let now_playing = st.now_playing.as_ref().map(|np| {
                let mut cloned = np.clone();
                let live_pos = live_position_secs(&st, np);
                live_pos_out = live_pos;
                rate_out = if np.effective_mode == PlaybackMode::VideoStage {
                    st.config.video_playback_rate.clamp(0.5, 2.0)
                } else {
                    1.0
                };
                cloned.position_secs = live_pos;
                cloned.position_at_ms = now_ms;
                let (ln, lt, lr) =
                    compute_active_lyrics(&cloned.lyrics, live_pos, st.config.lyric_offset_ms);
                cloned.lyric_now = ln;
                cloned.lyric_trans = lt;
                cloned.lyric_roma = lr;
                cloned
            });

            let snap = StageSnapshot {
                status: st.status,
                now_playing,
                queue: st.queue.clone(),
                idle_playlist: active_items,
                saved_playlists: st.saved_playlists.clone(),
                active_playlist_id: st.config.active_playlist_id.clone(),
                history: st.history.clone(),
                blacklist: st.blacklist.clone(),
                recent_danmaku: st.recent_danmaku.iter().cloned().collect(),
                room_id: st.room_id,
                room_state: st.room_state,
                room_message: st.room_message.clone(),
                rooms: ordered_room_statuses(&st.config.saved_rooms, &st.room_statuses),
                active_audio_backend: self.audio.active_backend(),
                last_update_check: st.last_update_check.clone(),
                vote_skip_count: st.vote_skip_voters.len(),
                stage_output: None,
                wesing_output: None,
                capture: CaptureOverview::default(),
                config: st.config.clone(),
            };
            (
                snap,
                live_pos_out,
                rate_out,
                st.config.capture.clone(),
                st.config.lyric_offset_ms,
            )
        };

        let wasapi_status = self.loopback.status();
        let (auto_view, wesing_view, capture) = {
            let mut router = self.stage_router.lock();
            router.update_internal(snap.status, snap.now_playing.as_ref(), live_pos, rate, now_ms);
            router.snapshot_views(now_ms, &capture_cfg, lyric_offset_ms, wasapi_status)
        };
        snap.stage_output = auto_view;
        snap.wesing_output = wesing_view;
        snap.capture = capture;
        snap
    }

    fn publish_full_snapshot(&self) {
        let snap = self.snapshot();
        let active_src = snap.capture.active_source;
        let _ = self.active_stage_source_tx.send_if_modified(|cur| {
            if *cur != active_src {
                *cur = active_src;
                true
            } else {
                false
            }
        });
        textinfo::write_text_info(
            &snap.config.textinfo,
            snap.now_playing.as_ref(),
            &snap.queue,
        );
        self.events.publish(EngineEvent::Snapshot(snap));
        self.loopback_wake.notify_one();
    }

    fn persist_queue(&self) {
        let (preserve, queue, active_non_idle) = {
            let st = self.state.read();
            let np_item = st
                .now_playing
                .as_ref()
                .filter(|np| !np.item.is_idle)
                .map(|np| np.item.clone());
            (st.config.preserve_queue_on_exit, st.queue.clone(), np_item)
        };
        if preserve {
            let _ = self.storage.save_queue(&queue);
            let _ = self.storage.save_last_now_playing(active_non_idle.as_ref());
        } else {
            let _ = self.storage.save_queue(&[]);
            let _ = self.storage.save_last_now_playing(None);
        }
    }

    /// Flush queue/playback state cleanly and terminate external audio processes right before exiting.
    /// Guarded by an atomic flag so duplicate exit paths (`restart_as_admin` + `RunEvent::Exit`) never run twice.
    pub fn prepare_shutdown(&self) {
        if self.shutdown_done.swap(true, Ordering::AcqRel) {
            return;
        }
        self.persist_queue();
        self.persist_playlists();
        if let Some(mgr) = self.capture_manager.lock().as_ref() {
            mgr.shutdown();
        }
        self.loopback.shutdown();
        self.audio.shutdown();
        self.liveroom.lock().disconnect_all();
    }

    fn persist_playlists(&self) {
        let playlists = self.state.read().saved_playlists.clone();
        let _ = self.storage.save_saved_playlists(&playlists);
    }

    fn persist_sessions(&self) {
        let sessions = self.registry.save_all_sessions();
        let _ = self.storage.save_sessions(&sessions);
    }

    fn update_playback_position(
        self: &Arc<Self>,
        track_id: &str,
        position_secs: f64,
        duration_override: Option<f64>,
        from_explicit_seek: bool,
    ) {
        let (tick, skip_reason) = {
            let mut st = self.state.write();
            let skip_on_play = st.config.diange.skip_on_play_exceed;
            let skip_on_reach = st.config.diange.skip_on_reach_exceed;
            let max_audio = st.config.diange.max_audio_duration_secs;
            let max_video = st.config.diange.max_video_duration_secs;
            let already_skipped = st.duration_skip_triggered;
            let requester_is_priv = st
                .now_playing
                .as_ref()
                .map(|np| st.config.is_privileged_uid(&np.item.requester.uid))
                .unwrap_or(false);

            let position_secs = finite_non_neg(position_secs, 86_400.0);
            let lyric_offset_ms = st.config.lyric_offset_ms;
            let is_paused = st.status != PlayerStatus::Playing;
            let video_rate = st.config.video_playback_rate.clamp(0.5, 2.0);
            let now_ms = chrono::Utc::now().timestamp_millis();
            let recent_seek = !from_explicit_seek
                && st
                    .last_seek_at
                    .is_some_and(|t| t.elapsed() < std::time::Duration::from_millis(450));

            let Some(np) = st.now_playing.as_mut() else {
                return;
            };
            if np.item.id != track_id {
                return;
            }
            // Drop stale in-flight backend/video ticks arriving right after an explicit seek
            if recent_seek && (position_secs - np.position_secs).abs() > 1.0 {
                return;
            }
            // While paused, only accept explicit seeks or bounded pause-fade resting positions
            // (prevents stale pre-pause ticks from overwriting a paused seek target!)
            if is_paused && !from_explicit_seek {
                let delta = position_secs - np.position_secs;
                if delta < -0.15 || delta > 2.2 {
                    return;
                }
            }
            np.position_secs = position_secs;
            np.position_at_ms = now_ms;
            if let Some(d) = duration_override {
                if d > 0.0 && d.is_finite() {
                    np.duration_secs = finite_non_neg(d, 86_400.0);
                }
            }
            let (lyric_now, lyric_trans, lyric_roma) =
                compute_active_lyrics(&np.lyrics, position_secs, lyric_offset_ms);
            np.lyric_now = lyric_now.clone();
            np.lyric_trans = lyric_trans.clone();
            np.lyric_roma = lyric_roma.clone();
            let playback_rate = if np.effective_mode == PlaybackMode::VideoStage {
                video_rate
            } else {
                1.0
            };

            let mut reason = None;
            let is_viewer = !np.item.is_idle
                && !np.item.requester.is_host_or_anchor()
                && !requester_is_priv;
            let limit = match np.effective_mode {
                PlaybackMode::VideoStage => max_video,
                PlaybackMode::AudioOnly => max_audio,
            };
            if !already_skipped && is_viewer && limit > 0 {
                if skip_on_play && duration_override.is_some() && np.duration_secs > limit as f64 {
                    reason = Some(format!(
                        "《{}》实际时长 {:.0}s 超过上限 {}s，已自动跳过",
                        np.item.media.title, np.duration_secs, limit
                    ));
                } else if skip_on_reach && position_secs >= limit as f64 {
                    reason = Some(format!(
                        "《{}》已播放满上限 {}s，自动切下一首",
                        np.item.media.title, limit
                    ));
                }
            }
            let tick_data = (
                position_secs,
                finite_non_neg(np.duration_secs, 86_400.0),
                lyric_now,
                lyric_trans,
                lyric_roma,
                now_ms,
                is_paused,
                playback_rate,
            );
            if !is_paused {
                st.position_sample_instant = Some(std::time::Instant::now());
            } else {
                st.position_sample_instant = None;
            }
            if reason.is_some() {
                st.duration_skip_triggered = true;
            }
            (tick_data, reason)
        };

        self.events.publish(EngineEvent::ProgressTick {
            position_secs: tick.0,
            duration_secs: tick.1,
            lyric_now: tick.2,
            lyric_trans: tick.3,
            lyric_roma: tick.4,
            server_ts_ms: tick.5,
            is_paused: tick.6,
            playback_rate: tick.7,
        });

        if let Some(reason) = skip_reason {
            self.emit_toast("warning", "播中超时强切", reason);
            let eng = Arc::clone(self);
            tokio::spawn(async move {
                let _ = eng.play_next_with_reason(false, false).await;
            });
        }
    }

    /// Process a live danmaku message through Yinliang, Qiege & Diange plugins.
    pub async fn handle_danmaku(self: &Arc<Self>, dm: DanmakuMessage) {
        let is_privileged = self.state.read().config.is_privileged_uid(&dm.user.uid);
        let mut effective_user = dm.user.clone();
        if is_privileged {
            effective_user.is_admin = true;
        }

        // 0. Check danmaku volume control (`音量调大` / `音量调小` / `音量 60`)
        let vol_decision = {
            let st = self.state.read();
            yinliang::evaluate_volume_command_with_privilege(
                &st.config.yinliang,
                &dm.text,
                &effective_user,
                st.config.volume,
                is_privileged,
            )
        };
        if let yinliang::VolumeDecision::SetVolume { new_volume, reason } = vol_decision {
            if is_privileged {
                tracing::info!(uid = %dm.user.uid, name = %dm.user.name, text = %dm.text, new_volume, "Privileged UID adjusted volume");
            }
            self.set_volume(new_volume);
            self.emit_toast("info", "弹幕调音量", reason);
            return;
        }

        // 1. Check skip / vote-skip (`切歌`) — only active when a track is actually playing
        let (skip_decision, manual_all_skip) = {
            let mut st = self.state.write();
            if st.now_playing.is_none() {
                (qiege::SkipDecision::Ignored, false)
            } else {
                let current_uid = st
                    .now_playing
                    .as_ref()
                    .map(|np| np.item.requester.uid.clone());
                let cfg = st.config.qiege.clone();
                let is_manual_all =
                    st.config.diange.effective_auto_play_mode() == AutoPlayMode::ManualAll;
                let dec = qiege::evaluate_skip_command_with_privilege(
                    &cfg,
                    &dm.text,
                    &effective_user,
                    current_uid.as_deref(),
                    &mut st.vote_skip_voters,
                    is_privileged,
                );
                (dec, is_manual_all)
            }
        };

        match skip_decision {
            qiege::SkipDecision::SkipNow { reason } => {
                if is_privileged {
                    tracing::info!(uid = %dm.user.uid, name = %dm.user.name, text = %dm.text, "Privileged UID skipped track");
                }
                self.emit_toast("info", "弹幕切歌", reason);
                let paused_or_ducked = {
                    let st = self.state.read();
                    st.status == PlayerStatus::Paused
                        || self
                            .stage_router
                            .lock()
                            .is_external_ducking_active(&st.config.capture)
                };
                if manual_all_skip || paused_or_ducked {
                    // Never pop & blast the next BGM track from viewer danmaku while paused,
                    // ducked by WeSing/external player, or in ManualAll mode!
                    self.stop_quiet_preserve_ducking();
                } else {
                    let _ = self.play_next_with_reason(false, false).await;
                }
                return;
            }
            qiege::SkipDecision::VoteRecorded { current, threshold } => {
                self.emit_toast(
                    "info",
                    "投票切歌",
                    format!("{} 投了切歌票 ({current}/{threshold})", dm.user.name),
                );
                self.publish_full_snapshot();
                return;
            }
            qiege::SkipDecision::Ignored => {}
        }

        // 1.5 Check viewer cancel / withdraw queued request (`取消点歌` / `撤回点歌`)
        let cancel_parsed = {
            let st = self.state.read();
            diange::parse_cancel_command(&st.config.diange, &dm.text)
        };
        if let Some(target_arg) = cancel_parsed {
            let removed = {
                let mut st = self.state.write();
                diange::cancel_queued_request(
                    &mut st.queue,
                    &effective_user,
                    is_privileged,
                    target_arg.as_deref(),
                )
            };
            if let Some(item) = removed {
                self.persist_queue();
                self.publish_full_snapshot();
                self.emit_toast(
                    "info",
                    "已撤回点歌",
                    format!("{} 撤回了队列中的《{}》", dm.user.name, item.media.title),
                );
            } else {
                self.emit_toast(
                    "warning",
                    "未找到可撤回曲目",
                    format!("{} 在待播队列中没有匹配的待播曲目", dm.user.name),
                );
            }
            return;
        }

        // 2. Check song / video request (`点歌`, `点视频`, `点w歌`, `点q歌`, `点b歌`, `点l歌`)
        let parsed = {
            let st = self.state.read();
            diange::parse_request_command_with_privilege(&st.config.diange, &dm.text, is_privileged)
        };
        let Some(cmd) = parsed else {
            return;
        };

        if is_privileged {
            tracing::info!(uid = %dm.user.uid, name = %dm.user.name, text = %dm.text, "Privileged UID submitted media request");
        }

        let sc_price_cny = dm.sc_price_cny;
        let user_key = diange::user_tracking_key(&effective_user);
        let now_secs = chrono::Utc::now().timestamp();

        // Atomically validate limits & reserve in-flight slot + cooldown BEFORE async search
        // so rapid spam bursts from the same viewer cannot concurrently bypass cooldown or `user_max`.
        let reservation = {
            let mut st = self.state.write();
            // Prune expired cooldown entries periodically so long streams never grow the map unboundedly
            if st.cooldowns.len() > 256 {
                let keep_window = (st.config.diange.cooldown_secs as i64).max(3600);
                st.cooldowns.retain(|_, &mut ts| now_secs - ts < keep_window);
            }
            let qualifying = if diange::is_qualifying_sc(&st.config.diange, sc_price_cny) {
                sc_price_cny
            } else {
                None
            };
            let sc_bypass = qualifying.is_some() && st.config.diange.sc_bypass_limits;

            let pre_check = if is_privileged {
                Ok(())
            } else {
                let perm_ok = if sc_bypass {
                    Ok(())
                } else {
                    diange::check_permission(&st.config.diange, &effective_user)
                };
                let in_flight_user = st.in_flight_by_user.get(&user_key).copied().unwrap_or(0);
                perm_ok.and_then(|_| {
                    diange::check_pre_search_limits_with_in_flight(
                        &st.config.diange,
                        &effective_user,
                        &cmd.keyword,
                        &st.queue,
                        &st.blacklist,
                        &st.cooldowns,
                        now_secs,
                        sc_bypass,
                        st.in_flight_total,
                        in_flight_user,
                    )
                })
            };

            match pre_check {
                Ok(()) => {
                    st.in_flight_total = st.in_flight_total.saturating_add(1);
                    *st.in_flight_by_user.entry(user_key.clone()).or_insert(0) += 1;
                    let reserve_cd = !is_privileged && !sc_bypass;
                    let prev_cd = if reserve_cd {
                        st.cooldowns.insert(user_key.clone(), now_secs)
                    } else {
                        None
                    };
                    Ok((
                        qualifying,
                        DanmakuReservationGuard {
                            engine: Arc::clone(self),
                            user_key: user_key.clone(),
                            cooldown_reserved: reserve_cd,
                            prev_cooldown: prev_cd,
                            committed: false,
                        },
                    ))
                }
                Err(reason) => Err(reason),
            }
        };

        let (qualifying_sc_price, reservation_guard) = match reservation {
            Ok(pair) => pair,
            Err(reason) => {
                self.emit_toast("warning", "点播拦截", reason);
                return;
            }
        };

        let auto_mode = self.state.read().config.diange.effective_auto_play_mode();
        let manual_only = auto_mode == AutoPlayMode::ManualAll;
        let defer_videos = auto_mode == AutoPlayMode::AudioOnlyAuto;

        // Resolve direct ID/URL/BV/b23 first (skip `local` direct filesystem path matching for
        // untrusted live danmaku so viewers can only request indexed local songs by title/artist!)
        let mut found_media: Option<MediaInfo> = None;
        let danmaku_resolve_sources: Vec<String> = cmd
            .sources
            .iter()
            .filter(|s| s.as_str() != "local")
            .cloned()
            .collect();
        if let Some(meta) = self
            .registry
            .resolve_media_across(&danmaku_resolve_sources, &cmd.keyword)
            .await
        {
            match self.registry.get_media_info(&meta).await {
                Ok(info) => found_media = Some(info),
                Err(_) if (manual_only || defer_videos) && meta.provider == "bilibili-video" => {
                    // Preserve BV/av identifier when video is deferred or in manual mode so host can open/play later
                    found_media = Some(MediaInfo {
                        title: meta.identifier.clone(),
                        artist: "Bilibili 视频".into(),
                        artists: vec![],
                        album: "Bilibili".into(),
                        cover: firefly_miaosic::Picture::default(),
                        duration_secs: None,
                        media_kind: MediaKind::Video,
                        meta,
                    });
                }
                Err(_) => {}
            }
        }

        // In manual-only mode, for plain keyword requests (non-BV / non-URL), preserve the viewer's
        // exact requested song name verbatim instead of fuzzy-searching (avoids wrong covers/remixes
        // when the host clicks to copy the title and search on their own platform!).
        if found_media.is_none() && manual_only {
            found_media = Some(MediaInfo {
                title: cmd.keyword.clone(),
                artist: "手动点歌（点击复制歌名）".into(),
                artists: vec![],
                album: "手动点歌单".into(),
                cover: firefly_miaosic::Picture::default(),
                duration_secs: None,
                media_kind: MediaKind::Audio,
                meta: firefly_miaosic::MediaMeta::new("manual", cmd.keyword.clone()),
            });
        }

        if found_media.is_none() {
            let mut fallback_candidate: Option<MediaInfo> = None;
            let multi_source = cmd.sources.len() > 1;
            for source in &cmd.sources {
                if let Ok(list) = self.registry.search(source, &cmd.keyword, 1, 5).await {
                    if let Some(first) = list.into_iter().next() {
                        if !multi_source {
                            found_media = Some(first);
                            break;
                        }
                        // For general `点歌` multi-source fallback, verify the track actually has a playable stream
                        // so VIP/no-copyright tracks on source #1 automatically fall through to source #2/#3!
                        let prefer_video =
                            cmd.explicit_video_command && first.media_kind == MediaKind::Video;
                        let playable = self
                            .registry
                            .get_media_urls(&first.meta, Quality::K320, prefer_video)
                            .await
                            .map(|u| !u.is_empty())
                            .unwrap_or(false);
                        if playable {
                            found_media = Some(first);
                            break;
                        }
                        if fallback_candidate.is_none() {
                            fallback_candidate = Some(first);
                        }
                    }
                }
            }
            if found_media.is_none() {
                found_media = fallback_candidate;
            }
        }

        let Some(media) = found_media else {
            self.emit_toast(
                "warning",
                "未找到曲目",
                format!("{} 点播「{}」无搜索结果", dm.user.name, cmd.keyword),
            );
            return;
        };

        // Determine playback mode:
        // - Explicit `点视频 ...` -> VideoStage
        // - In `AudioOnlyAuto` (video-defer mode), default deferred BV videos to VideoStage so clicking Play shows video
        // - Plain `点歌 BV...` -> follow `default_bv_video_mode` config (supports dual mode!)
        // - Audio providers -> AudioOnly
        let desired_mode = if media.media_kind == MediaKind::Video {
            if cmd.explicit_video_command || defer_videos {
                PlaybackMode::VideoStage
            } else if self.state.read().config.diange.default_bv_video_mode {
                PlaybackMode::VideoStage
            } else {
                PlaybackMode::AudioOnly
            }
        } else {
            PlaybackMode::AudioOnly
        };

        // Atomically re-verify post-search rules (closing concurrent duplicate-song races!) and enqueue.
        // When starting immediately, atomically reserve the `Loading` slot inside the write lock so
        // two concurrent requests on `Idle` never overwrite each other and drop the first song!
        let enqueue_result: std::result::Result<(QueueItem, Option<ReservedPlaySlot>, usize, bool), String> = {
            let mut st = self.state.write();
            let post_ok = if !is_privileged {
                let now_id = st
                    .now_playing
                    .as_ref()
                    .map(|np| np.item.media.meta.id());
                diange::check_post_search_rules_with_sc(
                    &st.config.diange,
                    &media,
                    desired_mode,
                    &st.queue,
                    now_id.as_deref(),
                    &st.blacklist,
                    qualifying_sc_price,
                )
            } else {
                Ok(())
            };

            if let Err(reason) = post_ok {
                Err(reason)
            } else {
                let prio = diange::compute_priority_full(
                    &st.config.diange,
                    &effective_user,
                    is_privileged,
                    sc_price_cny,
                );
                let sc_sort_by_price = st.config.diange.sc_sort_by_price;
                let sc_skip_current = qualifying_sc_price.is_some()
                    && st.config.diange.sc_skip_current_playing;
                let effective_mode = st.config.diange.effective_auto_play_mode();
                let defer_this_item = effective_mode == AutoPlayMode::ManualAll
                    || (effective_mode == AutoPlayMode::AudioOnlyAuto
                        && media.media_kind == MediaKind::Video);

                let target_id = media.meta.id();
                let promoted_existing =
                    if !is_privileged && qualifying_sc_price.is_some() && st.config.diange.dedupe_in_queue {
                        st.queue
                            .iter()
                            .position(|q| {
                                q.media.meta.id() == target_id
                                    && (q.priority < prio
                                        || (q.priority == RequestPriority::Gift
                                            && prio == RequestPriority::Gift
                                            && sc_sort_by_price
                                            && qualifying_sc_price.unwrap_or(0)
                                                > q.sc_price_cny.unwrap_or(0)))
                            })
                            .map(|idx| {
                                let mut existing = st.queue.remove(idx);
                                existing.priority = prio;
                                existing.sc_price_cny = qualifying_sc_price;
                                existing.requester = effective_user.clone();
                                existing.playback_mode = desired_mode;
                                existing
                            })
                    } else {
                        None
                    };
                let was_promoted = promoted_existing.is_some();

                let mut item = promoted_existing.unwrap_or_else(|| {
                    QueueItem::new(
                        media.clone(),
                        effective_user.clone(),
                        desired_mode,
                        prio,
                        false,
                    )
                });
                if qualifying_sc_price.is_some() {
                    item.sc_price_cny = qualifying_sc_price;
                }

                // Never blast internal BGM over an active WeSing singer or ducking external player!
                let external_ducking = self
                    .stage_router
                    .lock()
                    .is_external_ducking_active(&st.config.capture);
                let is_idle_now = !defer_this_item
                    && !external_ducking
                    && (sc_skip_current
                        || st.status == PlayerStatus::Idle
                        || st.status == PlayerStatus::Error
                        || (st.status == PlayerStatus::Playing
                            && st.config.diange.skip_idle_on_request
                            && st
                                .now_playing
                                .as_ref()
                                .map(|np| np.item.is_idle)
                                .unwrap_or(false)));

                if is_idle_now {
                    st.consecutive_play_errors = 0;
                    let slot = reserve_play_slot(&mut st, &item);
                    Ok((item, Some(slot), 0usize, was_promoted))
                } else {
                    let pos = diange::insert_with_priority_and_sc(
                        &mut st.queue,
                        item.clone(),
                        sc_sort_by_price,
                    );
                    Ok((item, None, pos, was_promoted))
                }
            }
        };

        let (item, reserved_slot, inserted_pos, was_sc_promoted) = match enqueue_result {
            Ok(tuple) => {
                reservation_guard.commit();
                tuple
            }
            Err(reason) => {
                drop(reservation_guard);
                self.emit_toast("warning", "点播拦截", reason);
                return;
            }
        };
        let should_play_immediately = reserved_slot.is_some();

        let deferred_video = defer_videos && media.media_kind == MediaKind::Video;
        let (mode_label, toast_detail) = if let Some(price) = qualifying_sc_price {
            let label = if should_play_immediately && !manual_only && !deferred_video {
                format!("SC ¥{price} 插队开播")
            } else if was_sc_promoted {
                format!("SC ¥{price} 插队置顶")
            } else {
                format!("SC ¥{price} 插队成功")
            };
            let detail = if should_play_immediately {
                format!("{} 使用 ¥{price} SC 插队点播《{}》，立即开播", dm.user.name, media.title)
            } else if was_sc_promoted {
                format!(
                    "《{}》已在队列中，已为 {} (SC ¥{price}) 提升至第 {} 位",
                    media.title,
                    dm.user.name,
                    inserted_pos + 1
                )
            } else if manual_only {
                format!(
                    "{} 使用 ¥{price} SC 插队点播《{}》（当前排第 {} 位）",
                    dm.user.name,
                    media.title,
                    inserted_pos + 1
                )
            } else if deferred_video {
                format!(
                    "{} 使用 ¥{price} SC 插队点播视频《{}》（已置顶暂存待看，第 {} 位）",
                    dm.user.name,
                    media.title,
                    inserted_pos + 1
                )
            } else {
                format!(
                    "{} 使用 ¥{price} SC 插队点播《{}》（当前排第 {} 位）",
                    dm.user.name,
                    media.title,
                    inserted_pos + 1
                )
            };
            (label, detail)
        } else {
            let prio_tag = if item.priority > RequestPriority::Normal {
                Some(item.priority.label())
            } else {
                None
            };
            let label = if manual_only {
                match prio_tag {
                    Some(tag) => format!("{tag}优先加入点歌单"),
                    None => "已加入点歌单".to_string(),
                }
            } else if deferred_video {
                match prio_tag {
                    Some(tag) => format!("{tag}视频暂存待看"),
                    None => "视频已暂存待看".to_string(),
                }
            } else if desired_mode == PlaybackMode::VideoStage {
                match prio_tag {
                    Some(tag) => format!("{tag}优先视频点播"),
                    None => "视频点播".to_string(),
                }
            } else {
                match prio_tag {
                    Some(tag) => format!("{tag}优先点歌"),
                    None => "点歌成功".to_string(),
                }
            };
            let rank_suffix = if should_play_immediately {
                String::new()
            } else if prio_tag.is_some() {
                format!("（排第 {} 位）", inserted_pos + 1)
            } else {
                String::new()
            };
            let detail = if manual_only {
                if media.meta.provider == "bilibili-video" {
                    format!(
                        "{} 点播了《{}》{rank_suffix}（点击可直跳 B 站）",
                        dm.user.name, media.title
                    )
                } else {
                    format!(
                        "{} 点播了《{}》{rank_suffix}（点击可复制歌名）",
                        dm.user.name, media.title
                    )
                }
            } else if deferred_video {
                format!(
                    "{} 点播了视频《{}》{rank_suffix}（已略过自动播放，保留在点歌台待点击）",
                    dm.user.name, media.title
                )
            } else {
                format!("{} 点播了《{}》{rank_suffix}", dm.user.name, media.title)
            };
            (label, detail)
        };
        self.emit_toast("success", mode_label, toast_detail);

        if let Some(slot) = reserved_slot {
            let _ = self.play_item_reserved(item, slot).await;
        } else {
            self.persist_queue();
            self.publish_full_snapshot();
        }
    }

    pub async fn search(
        &self,
        provider: &str,
        keyword: &str,
        page: usize,
        size: usize,
    ) -> Result<Vec<MediaInfo>> {
        // Also support pasting BV / URL / song ID directly into search box!
        let providers = if provider == "all" {
            self.registry.list_names()
        } else {
            vec![provider.to_string()]
        };

        if let Some(meta) = self.registry.resolve_media_across(&providers, keyword).await {
            if let Ok(info) = self.registry.get_media_info(&meta).await {
                return Ok(vec![info]);
            }
        }

        if provider == "all" {
            let targets = ["netease", "qq", "kuwo", "kugou", "migu", "bilibili-video", "local"];
            let mut set = tokio::task::JoinSet::new();
            for (idx, p) in targets.into_iter().enumerate() {
                let reg = Arc::clone(&self.registry);
                let kw = keyword.to_string();
                set.spawn(async move {
                    let items = reg.search(p, &kw, page, 4).await.unwrap_or_default();
                    (idx, items)
                });
            }
            let mut buckets: Vec<(usize, Vec<MediaInfo>)> = Vec::new();
            while let Some(Ok(res)) = set.join_next().await {
                buckets.push(res);
            }
            buckets.sort_by_key(|(idx, _)| *idx);
            let merged: Vec<MediaInfo> = buckets.into_iter().flat_map(|(_, v)| v).collect();
            return Ok(merged);
        }

        self.registry
            .search(provider, keyword, page, size)
            .await
            .map_err(|e| anyhow!(e))
    }

    pub async fn enqueue_manual(
        self: &Arc<Self>,
        media: MediaInfo,
        mode: PlaybackMode,
        play_now: bool,
    ) -> Result<QueueItem> {
        let effective_requested = if media.media_kind == MediaKind::Video {
            mode
        } else {
            PlaybackMode::AudioOnly
        };
        let item = QueueItem::new(
            media,
            LiveUser::host(),
            effective_requested,
            RequestPriority::Host,
            false,
        );

        if play_now {
            self.stage_router.lock().notify_manual_internal_action();
        }
        let external_ducking = self.is_external_ducking_active();
        let reserved_slot = {
            let mut st = self.state.write();
            let auto_mode = st.config.diange.effective_auto_play_mode();
            let defer_auto = auto_mode == AutoPlayMode::ManualAll
                || (auto_mode == AutoPlayMode::AudioOnlyAuto
                    && item.media.media_kind == MediaKind::Video);
            if play_now
                || (!external_ducking
                    && (st.status == PlayerStatus::Idle || st.status == PlayerStatus::Error)
                    && !defer_auto)
            {
                st.consecutive_play_errors = 0;
                Some(reserve_play_slot(&mut st, &item))
            } else {
                let sc_sort = st.config.diange.sc_sort_by_price;
                diange::insert_with_priority_and_sc(&mut st.queue, item.clone(), sc_sort);
                None
            }
        };

        if let Some(slot) = reserved_slot {
            self.play_item_reserved(item.clone(), slot).await?;
        } else {
            self.persist_queue();
            self.publish_full_snapshot();
        }
        Ok(item)
    }

    pub async fn import_playlist_to_idle(self: &Arc<Self>, uri: &str) -> Result<usize> {
        self.import_playlist_to(None, uri).await
    }

    /// Import a playlist URL into `playlist_id`, or create & activate a new named playlist when `None` / `"__new__"`.
    pub async fn import_playlist_to(
        self: &Arc<Self>,
        playlist_id: Option<&str>,
        uri: &str,
    ) -> Result<usize> {
        let trimmed_uri = uri.trim();
        let is_netease_daily = trimmed_uri.eq_ignore_ascii_case("netease://daily-recommend")
            || trimmed_uri
                .to_ascii_lowercase()
                .contains("discover/recommend/taste");
        if is_netease_daily && matches!(playlist_id, None | Some("") | Some("__new__")) {
            let cnt = self.sync_netease_daily_recommend(true).await?;
            self.set_active_playlist("netease_daily_recommend");
            return Ok(cnt);
        }

        let playlist = self
            .registry
            .match_and_fetch_playlist(trimmed_uri)
            .await
            .map_err(|e| anyhow!(e))?;
        let count = playlist.medias.len();
        if count == 0 {
            return Err(anyhow!(
                "未能从该歌单获取到曲目（可能为私密歌单、空歌单或需要登录对应平台账号）"
            ));
        }
        let stored_uri = firefly_miaosic::extract_first_http_url(trimmed_uri)
            .unwrap_or_else(|| trimmed_uri.to_string());
        let new_items: Vec<QueueItem> = playlist
            .medias
            .into_iter()
            .map(|media| {
                QueueItem::new(
                    media,
                    LiveUser::system(),
                    PlaybackMode::AudioOnly,
                    RequestPriority::Normal,
                    true,
                )
            })
            .collect();

        let today = chrono::Local::now().format("%Y-%m-%d").to_string();
        let now_ms = chrono::Utc::now().timestamp_millis();

        {
            let mut st = self.state.write();
            let create_new = matches!(playlist_id, None | Some("") | Some("__new__"));
            if create_new {
                let new_id = Uuid::new_v4().simple().to_string();
                let mut sp = SavedPlaylist::new(new_id.clone(), playlist.title.clone(), new_items);
                sp.source_uri = Some(stored_uri);
                sp.auto_daily_sync = is_netease_daily;
                sp.last_synced_date = Some(today);
                sp.updated_at_ms = now_ms;
                st.saved_playlists.push(sp);
                st.config.active_playlist_id = new_id;
                st.idle_cursor = 0;
                st.last_idle_index = None;
                let _ = self.storage.save_config(&st.config);
            } else {
                let target_id = playlist_id
                    .unwrap_or(&st.config.active_playlist_id)
                    .to_string();
                if let Some(pl) = st.saved_playlists.iter_mut().find(|p| p.id == target_id) {
                    pl.items.extend(new_items);
                    if pl.source_uri.is_none() {
                        pl.source_uri = Some(stored_uri);
                    }
                    pl.last_synced_date = Some(today);
                    pl.updated_at_ms = now_ms;
                } else if let Some(first) = st.saved_playlists.first_mut() {
                    first.items.extend(new_items);
                    first.updated_at_ms = now_ms;
                }
            }
        }
        self.persist_playlists();
        self.emit_toast(
            "success",
            "导入歌单成功",
            format!("《{}》共导入 {count} 首曲目（已永久保存）", playlist.title),
        );
        self.publish_full_snapshot();
        Ok(count)
    }

    /// Auto-fetch or refresh NetEase Cloud Music's Daily Recommend playlist (`每日推荐`) when logged in.
    pub async fn sync_netease_daily_recommend(self: &Arc<Self>, force: bool) -> Result<usize> {
        const DAILY_ID: &str = "netease_daily_recommend";
        const DAILY_URI: &str = "netease://daily-recommend";

        let Some(netease) = self.registry.get("netease") else {
            return Ok(0);
        };
        let auth = netease.auth_status().await;
        if !auth.logged_in {
            return Ok(0);
        }

        let today = chrono::Local::now().format("%Y-%m-%d").to_string();
        if !force {
            let already_synced = {
                let st = self.state.read();
                st.saved_playlists.iter().any(|p| {
                    p.id == DAILY_ID
                        && p.last_synced_date.as_deref() == Some(today.as_str())
                        && !p.items.is_empty()
                })
            };
            if already_synced {
                return Ok(0);
            }
        }

        let playlist = self
            .registry
            .match_and_fetch_playlist(DAILY_URI)
            .await
            .map_err(|e| anyhow!(e))?;
        let count = playlist.medias.len();
        if count == 0 {
            return Ok(0);
        }

        let new_items: Vec<QueueItem> = playlist
            .medias
            .into_iter()
            .map(|media| {
                QueueItem::new(
                    media,
                    LiveUser::system(),
                    PlaybackMode::AudioOnly,
                    RequestPriority::Normal,
                    true,
                )
            })
            .collect();
        let now_ms = chrono::Utc::now().timestamp_millis();
        let display_name = format!("网易云每日推荐 ({today})");

        {
            let mut st = self.state.write();
            if let Some(existing) = st.saved_playlists.iter_mut().find(|p| p.id == DAILY_ID) {
                existing.name = display_name.clone();
                existing.items = new_items;
                existing.source_uri = Some(DAILY_URI.to_string());
                existing.auto_daily_sync = true;
                existing.last_synced_date = Some(today.clone());
                existing.updated_at_ms = now_ms;
            } else {
                let mut sp = SavedPlaylist::new(DAILY_ID, display_name.clone(), new_items);
                sp.source_uri = Some(DAILY_URI.to_string());
                sp.auto_daily_sync = true;
                sp.last_synced_date = Some(today.clone());
                sp.updated_at_ms = now_ms;
                // Place at index 0 if the default playlist is empty, otherwise right after index 0
                if st.saved_playlists.is_empty() || st.saved_playlists[0].items.is_empty() {
                    st.saved_playlists.insert(0, sp);
                } else {
                    st.saved_playlists.insert(1, sp);
                }
            }
        }
        self.persist_playlists();
        tracing::info!(count, %today, "Synced NetEase Daily Recommend playlist");
        if force {
            self.emit_toast(
                "success",
                "网易云每日推荐已更新",
                format!("{display_name} 共 {count} 首曲目"),
            );
        }
        self.publish_full_snapshot();
        Ok(count)
    }

    /// Re-fetch tracks for any saved playlist that has a saved `source_uri` (no need to re-paste URL).
    pub async fn refresh_playlist(self: &Arc<Self>, playlist_id: &str) -> Result<usize> {
        if playlist_id == "netease_daily_recommend" {
            return self.sync_netease_daily_recommend(true).await;
        }
        let (uri, name) = {
            let st = self.state.read();
            let pl = st
                .saved_playlists
                .iter()
                .find(|p| p.id == playlist_id)
                .ok_or_else(|| anyhow!("歌单不存在"))?;
            let uri = pl
                .source_uri
                .clone()
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(|| anyhow!("该歌单为手动创建的本地歌单，无外部同步链接"))?;
            (uri, pl.name.clone())
        };

        let playlist = self
            .registry
            .match_and_fetch_playlist(&uri)
            .await
            .map_err(|e| anyhow!(e))?;
        let count = playlist.medias.len();
        if count == 0 {
            return Err(anyhow!(
                "刷新同步未获取到任何曲目（已保留原有歌单内容，请检查来源链接或登录状态）"
            ));
        }
        let new_items: Vec<QueueItem> = playlist
            .medias
            .into_iter()
            .map(|media| {
                QueueItem::new(
                    media,
                    LiveUser::system(),
                    PlaybackMode::AudioOnly,
                    RequestPriority::Normal,
                    true,
                )
            })
            .collect();
        let today = chrono::Local::now().format("%Y-%m-%d").to_string();
        let now_ms = chrono::Utc::now().timestamp_millis();

        {
            let mut st = self.state.write();
            if let Some(pl) = st.saved_playlists.iter_mut().find(|p| p.id == playlist_id) {
                pl.items = new_items;
                pl.last_synced_date = Some(today);
                pl.updated_at_ms = now_ms;
            }
        }
        self.persist_playlists();
        self.emit_toast("success", "歌单已刷新同步", format!("《{name}》共 {count} 首曲目"));
        self.publish_full_snapshot();
        Ok(count)
    }

    /// Play a specific track from a saved playlist immediately and set that playlist as active.
    pub async fn play_playlist_item(
        self: &Arc<Self>,
        playlist_id: &str,
        item_id: &str,
    ) -> Result<()> {
        let picked = {
            let mut st = self.state.write();
            let Some(pl_idx) = st.saved_playlists.iter().position(|p| p.id == playlist_id) else {
                return Err(anyhow!("歌单不存在"));
            };
            let Some(item_idx) = st.saved_playlists[pl_idx]
                .items
                .iter()
                .position(|i| i.id == item_id)
            else {
                return Err(anyhow!("歌单中未找到该曲目"));
            };
            st.config.active_playlist_id = playlist_id.to_string();
            let len = st.saved_playlists[pl_idx].items.len();
            st.idle_cursor = (item_idx + 1) % len.max(1);
            st.last_idle_index = Some(item_idx);
            let _ = self.storage.save_config(&st.config);

            let mut item = st.saved_playlists[pl_idx].items[item_idx].clone();
            item.id = Uuid::new_v4().to_string();
            item.is_idle = true;
            item
        };
        self.stage_router.lock().notify_manual_internal_action();
        self.play_item(picked).await
    }

    pub fn create_playlist(&self, name: String) -> SavedPlaylist {
        let title = if name.trim().is_empty() {
            "新建歌单".to_string()
        } else {
            name.trim().to_string()
        };
        let pl = SavedPlaylist::new(Uuid::new_v4().simple().to_string(), title, Vec::new());
        {
            let mut st = self.state.write();
            st.saved_playlists.push(pl.clone());
            st.config.active_playlist_id = pl.id.clone();
            st.idle_cursor = 0;
            st.last_idle_index = None;
            let _ = self.storage.save_config(&st.config);
        }
        self.persist_playlists();
        self.publish_full_snapshot();
        pl
    }

    pub fn rename_playlist(&self, playlist_id: &str, name: String) {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return;
        }
        {
            let mut st = self.state.write();
            if let Some(pl) = st.saved_playlists.iter_mut().find(|p| p.id == playlist_id) {
                pl.name = trimmed.to_string();
            }
        }
        self.persist_playlists();
        self.publish_full_snapshot();
    }

    pub fn delete_playlist(&self, playlist_id: &str) {
        {
            let mut st = self.state.write();
            if st.saved_playlists.len() <= 1 {
                // Keep at least one playlist; just clear it instead
                if let Some(only) = st.saved_playlists.first_mut() {
                    only.items.clear();
                }
            } else {
                st.saved_playlists.retain(|p| p.id != playlist_id);
                if st.config.active_playlist_id == playlist_id {
                    if let Some(first) = st.saved_playlists.first() {
                        st.config.active_playlist_id = first.id.clone();
                        st.idle_cursor = 0;
                        st.last_idle_index = None;
                        let _ = self.storage.save_config(&st.config);
                    }
                }
            }
        }
        self.persist_playlists();
        self.publish_full_snapshot();
    }

    pub fn set_active_playlist(&self, playlist_id: &str) {
        {
            let mut st = self.state.write();
            if st.saved_playlists.iter().any(|p| p.id == playlist_id) {
                st.config.active_playlist_id = playlist_id.to_string();
                st.idle_cursor = 0;
                st.last_idle_index = None;
                let _ = self.storage.save_config(&st.config);
            }
        }
        self.publish_full_snapshot();
    }

    pub fn add_media_to_playlist(&self, playlist_id: Option<&str>, media: MediaInfo) {
        let item = QueueItem::new(
            media,
            LiveUser::system(),
            PlaybackMode::AudioOnly,
            RequestPriority::Normal,
            true,
        );
        let pl_name = {
            let mut st = self.state.write();
            let target_id = playlist_id
                .filter(|s| !s.is_empty())
                .map(|s| s.to_string())
                .unwrap_or_else(|| st.config.active_playlist_id.clone());
            if let Some(pl) = st.saved_playlists.iter_mut().find(|p| p.id == target_id) {
                pl.items.push(item.clone());
                Some(pl.name.clone())
            } else if let Some(first) = st.saved_playlists.first_mut() {
                first.items.push(item.clone());
                Some(first.name.clone())
            } else {
                None
            }
        };
        self.persist_playlists();
        if let Some(name) = pl_name {
            self.emit_toast("success", "已收藏到歌单", format!("《{}》→ {name}", item.media.title));
        }
        self.publish_full_snapshot();
    }

    pub fn set_play_order_mode(&self, mode: PlayOrderMode) {
        {
            let mut st = self.state.write();
            st.config.play_order_mode = mode;
            let _ = self.storage.save_config(&st.config);
        }
        self.publish_full_snapshot();
    }

    /// Play a specific QueueItem right now, automatically coordinating AudioOnly vs VideoStage!
    /// Uses a monotonic `play_generation` token so rapid manual skips or concurrent track starts
    /// never let a slow stale network fetch overwrite or abort a newer track.
    pub async fn play_item(self: &Arc<Self>, item: QueueItem) -> Result<()> {
        self.stage_router.lock().notify_manual_internal_action();
        let slot = {
            let mut st = self.state.write();
            st.consecutive_play_errors = 0;
            reserve_play_slot(&mut st, &item)
        };
        self.play_item_reserved(item, slot).await
    }

    async fn play_item_reserved(
        self: &Arc<Self>,
        mut item: QueueItem,
        slot: ReservedPlaySlot,
    ) -> Result<()> {
        self.audio.stop();
        self.spectrum.reset_silence();

        let my_gen = slot.generation;
        let effective_mode = slot.effective_mode;
        let server_port = self.runtime_port();
        let video_quality_pref = slot.video_quality_pref;
        let auto_enrich_lyrics = slot.auto_enrich_lyrics;
        let upgrade_lrc_to_karaoke = slot.upgrade_lrc_to_karaoke;

        self.persist_queue();
        self.publish_full_snapshot();

        // Refresh metadata if missing cover/duration (e.g. from search results)
        if item.media.duration_secs.is_none() || !item.media.cover.exists() {
            if let Ok(full) = self.registry.get_media_info(&item.media.meta).await {
                if !self.is_current_generation(my_gen) {
                    return Ok(());
                }
                item.media = full;
                let mut st = self.state.write();
                if st.play_generation == my_gen {
                    if let Some(np) = st.now_playing.as_mut() {
                        np.item.media = item.media.clone();
                        if let Some(d) = item.media.duration_secs {
                            np.duration_secs = d as f64;
                        }
                    }
                }
            }
        }

        if !self.is_current_generation(my_gen) {
            return Ok(());
        }

        let prefer_video = effective_mode == PlaybackMode::VideoStage;
        let quality = if prefer_video {
            parse_video_quality_pref(&video_quality_pref)
        } else {
            Quality::K320
        };

        let urls = match self
            .registry
            .get_media_urls(&item.media.meta, quality, prefer_video)
            .await
        {
            Ok(u) if !u.is_empty() => u,
            Ok(_) => {
                return self
                    .handle_play_failure(&item, my_gen, "未获取到可播放的媒体链接".into())
                    .await;
            }
            Err(e) => {
                return self
                    .handle_play_failure(&item, my_gen, e.to_string())
                    .await;
            }
        };

        if !self.is_current_generation(my_gen) {
            return Ok(());
        }

        let chosen = urls[0].clone();
        // Bilibili BV videos (both VideoStage and AudioOnly) skip lyric/subtitle lookup & enrichment
        // so non-music videos never receive mismatched cross-platform song lyrics.
        let skip_lyrics_for_bv_video =
            item.media.meta.provider == "bilibili-video" || effective_mode == PlaybackMode::VideoStage;
        let (lyrics, was_pure_music) = if skip_lyrics_for_bv_video {
            (Vec::new(), false)
        } else {
            let raw_lyrics = self
                .registry
                .get_media_lyrics(&item.media.meta)
                .await
                .unwrap_or_default();
            let pure = firefly_miaosic::is_pure_music_lyrics(&raw_lyrics);
            (if pure { Vec::new() } else { raw_lyrics }, pure)
        };

        if !self.is_current_generation(my_gen) {
            return Ok(());
        }

        // Record play history
        {
            let mut st = self.state.write();
            if st.play_generation != my_gen {
                return Ok(());
            }
            st.history.insert(0, item.clone());
            if st.history.len() > 50 {
                st.history.truncate(50);
            }
        }
        let _ = self.storage.append_history(&item);

        if effective_mode == PlaybackMode::VideoStage && chosen.stream_kind == MediaKind::Video {
            // Video Stage mode: register ALL video CDN mirrors so OBS / Desktop proxy can fail over seamlessly!
            let video_candidates: Vec<MediaUrl> = urls
                .into_iter()
                .filter(|u| u.stream_kind == MediaKind::Video)
                .collect();
            let resolved_label = quality_to_video_label(chosen.quality).to_string();
            let token = self.proxy_store.register_candidates(if video_candidates.is_empty() {
                vec![chosen]
            } else {
                video_candidates
            });
            let proxy_url = format!("http://127.0.0.1:{server_port}/proxy/media/{token}");
            {
                let mut st = self.state.write();
                if st.play_generation != my_gen {
                    return Ok(());
                }
                let start_paused = st.pending_pause_on_start || st.status == PlayerStatus::Paused;
                st.pending_pause_on_start = false;
                st.status = if start_paused {
                    PlayerStatus::Paused
                } else {
                    PlayerStatus::Playing
                };
                // Hold extrapolation until the `<video>` element reports its first decoded frame
                // so initial MP4 buffering (1-3s) never causes false forward drift!
                st.position_sample_instant = None;
                st.last_seek_at = None;
                st.last_obs_video_progress_at = None;
                st.consecutive_play_errors = 0;
                let lyric_offset_ms = st.config.lyric_offset_ms;
                if let Some(np) = st.now_playing.as_mut() {
                    np.stream_token = Some(token);
                    np.proxy_url = Some(proxy_url);
                    np.video_quality_label = Some(resolved_label);
                    np.initial_seek_secs = 0.0;
                    np.position_at_ms = chrono::Utc::now().timestamp_millis();
                    np.lyrics = lyrics.clone();
                    let (ln, lt, lr) =
                        compute_active_lyrics(&np.lyrics, np.position_secs, lyric_offset_ms);
                    np.lyric_now = ln;
                    np.lyric_trans = lt;
                    np.lyric_roma = lr;
                }
            }
            self.publish_full_snapshot();
            if auto_enrich_lyrics && !was_pure_music && !skip_lyrics_for_bv_video {
                self.spawn_async_lyric_enrichment(
                    my_gen,
                    item.media.clone(),
                    lyrics,
                    upgrade_lrc_to_karaoke,
                );
            }
            Ok(())
        } else {
            // AudioOnly mode: try every candidate CDN URL in order until one downloads cleanly!
            let mut prepared: Option<(PathBuf, MediaUrl)> = None;
            let mut last_err = None;
            for candidate in &urls {
                if !self.is_current_generation(my_gen) {
                    return Ok(());
                }
                match self.audio.prepare_audio_file(&item.id, candidate).await {
                    Ok(p) => {
                        prepared = Some((p, candidate.clone()));
                        break;
                    }
                    Err(e) => {
                        tracing::debug!(url = %candidate.url, %e, "Audio candidate download failed, trying next mirror");
                        last_err = Some(e);
                    }
                }
            }

            if !self.is_current_generation(my_gen) {
                return Ok(());
            }

            let (path, winning_url) = match prepared {
                Some(pair) => pair,
                None => {
                    let msg = last_err
                        .map(|e| e.to_string())
                        .unwrap_or_else(|| "音频下载失败".into());
                    return self.handle_play_failure(&item, my_gen, msg).await;
                }
            };

            let token = self.proxy_store.register(winning_url);
            let proxy_url = format!("http://127.0.0.1:{server_port}/proxy/media/{token}");

            let (actual_vol, loudness_cfg, start_paused) = {
                let mut st = self.state.write();
                if st.play_generation != my_gen {
                    return Ok(());
                }
                let lyric_offset_ms = st.config.lyric_offset_ms;
                let start_paused = st.pending_pause_on_start || st.status == PlayerStatus::Paused;
                if let Some(np) = st.now_playing.as_mut() {
                    np.effective_mode = PlaybackMode::AudioOnly;
                    np.stream_token = Some(token);
                    np.proxy_url = Some(proxy_url);
                    np.position_at_ms = chrono::Utc::now().timestamp_millis();
                    np.lyrics = lyrics.clone();
                    let (ln, lt, lr) =
                        compute_active_lyrics(&np.lyrics, np.position_secs, lyric_offset_ms);
                    np.lyric_now = ln;
                    np.lyric_trans = lt;
                    np.lyric_roma = lr;
                }
                // Re-read fresh volume/muted/loudness right before starting audio so changes made
                // while downloading are immediately honored!
                let fresh_vol = if st.config.muted { 0.0 } else { st.config.volume };
                let fresh_loudness = st.config.loudness.sanitized();
                self.audio.play_file(
                    item.id.clone(),
                    path,
                    fresh_vol,
                    fresh_loudness,
                    start_paused,
                );
                (fresh_vol, fresh_loudness, start_paused)
            };
            let _ = (actual_vol, loudness_cfg, start_paused);
            self.publish_full_snapshot();
            if auto_enrich_lyrics && !was_pure_music && !skip_lyrics_for_bv_video {
                self.spawn_async_lyric_enrichment(
                    my_gen,
                    item.media.clone(),
                    lyrics,
                    upgrade_lrc_to_karaoke,
                );
            }
            Ok(())
        }
    }

    /// Spawn a zero-latency background task to enrich missing lyrics, optionally upgrade plain LRC
    /// to word-level karaoke, and borrow Kugou LCS romanization for Japanese/Korean songs.
    /// Guarded strictly by `play_generation` so stale completions from skipped tracks are dropped.
    fn spawn_async_lyric_enrichment(
        self: &Arc<Self>,
        my_gen: u64,
        media: MediaInfo,
        initial_lyrics: Vec<Lyrics>,
        allow_upgrade_lrc: bool,
    ) {
        let primary = initial_lyrics
            .iter()
            .find(|l| l.lang != "trans" && l.lang != "roma" && !l.lines.is_empty());
        let has_primary = primary
            .map(|p| {
                p.lines
                    .iter()
                    .filter(|l| {
                        !l.text.trim().is_empty()
                            && !firefly_miaosic::lyric::is_metadata_credit_line(&l.text)
                    })
                    .count()
                    >= 2
            })
            .unwrap_or(false);
        let has_words = primary.map(|p| p.has_word_timings()).unwrap_or(false);
        let needs_roma = primary
            .map(|p| matches!(p.lang.as_str(), "ja" | "ko"))
            .unwrap_or(false)
            && !initial_lyrics
                .iter()
                .any(|t| (t.lang == "roma" && !t.lines.is_empty()) || t.has_roma_words());

        if has_primary && (has_words || !allow_upgrade_lrc) && !needs_roma {
            return;
        }

        let eng = Arc::clone(self);
        tokio::spawn(async move {
            let enriched = eng
                .registry
                .enrich_media_lyrics(&media, initial_lyrics.clone(), allow_upgrade_lrc)
                .await;

            if enriched.is_empty() || enriched == initial_lyrics {
                return;
            }

            let updated_np = {
                let mut st = eng.state.write();
                if st.play_generation != my_gen {
                    return;
                }
                let lyric_offset_ms = st.config.lyric_offset_ms;
                let live_pos = st
                    .now_playing
                    .as_ref()
                    .map(|np| live_position_secs(&st, np))
                    .unwrap_or(0.0);
                let Some(np) = st.now_playing.as_mut() else {
                    return;
                };
                np.lyrics = enriched;
                let (ln, lt, lr) = compute_active_lyrics(&np.lyrics, live_pos, lyric_offset_ms);
                np.lyric_now = ln;
                np.lyric_trans = lt;
                np.lyric_roma = lr;
                np.clone()
            };

            tracing::info!(
                title = %media.title,
                provider = %media.meta.provider,
                has_words = updated_np.lyrics.iter().any(|l| l.has_word_timings()),
                has_furigana = updated_np.lyrics.iter().any(|l| l.has_furigana()),
                has_roma = updated_np.lyrics.iter().any(|l| l.lang == "roma" || l.has_roma_words()),
                "Async cross-source lyric enrichment applied"
            );
            eng.events
                .publish(EngineEvent::NowPlayingChanged(Some(updated_np)));
            eng.reconcile_stage_router(true);
        });
    }

    async fn handle_play_failure(
        self: &Arc<Self>,
        item: &QueueItem,
        my_gen: u64,
        reason: String,
    ) -> Result<()> {
        if !self.is_current_generation(my_gen) {
            // A newer track has already replaced this one; suppress stale failure toast & auto-skip!
            return Ok(());
        }
        self.emit_toast(
            "error",
            format!("《{}》播放失败", item.media.title),
            reason.clone(),
        );
        let (auto_next, tripped_breaker) = {
            let mut st = self.state.write();
            if st.play_generation != my_gen {
                return Ok(());
            }
            st.status = PlayerStatus::Error;
            st.position_sample_instant = None;
            st.consecutive_play_errors = st.consecutive_play_errors.saturating_add(1);
            let tripped = st.consecutive_play_errors >= MAX_CONSECUTIVE_PLAY_ERRORS;
            let has_next = st.config.diange.effective_auto_play_mode() != AutoPlayMode::ManualAll
                && has_next_playable_track(&st);
            (st.config.play_next_on_error && has_next && !tripped, tripped)
        };
        self.events.publish(EngineEvent::StatusChanged(PlayerStatus::Error));
        if tripped_breaker {
            self.emit_toast(
                "warning",
                "连续播放失败已暂停自动切歌",
                format!(
                    "连续 {} 首曲目解析/下载失败，已暂停自动连跳，请检查网络或音乐平台账号后手动继续",
                    MAX_CONSECUTIVE_PLAY_ERRORS
                ),
            );
        }
        self.publish_full_snapshot();
        self.reconcile_stage_router(false);
        if auto_next && !self.is_external_ducking_active() {
            tokio::time::sleep(Duration::from_millis(600)).await;
            if self.is_current_generation(my_gen) && !self.is_external_ducking_active() {
                let _ = Box::pin(self.play_next_with_reason(true, true)).await;
            }
        }
        Err(anyhow!(reason))
    }

    /// Manually advance to the next track (host Next button / danmaku `切歌`).
    /// Explicitly skips past the current song even when `PlayOrderMode::RepeatOne` is active.
    pub async fn play_next(self: &Arc<Self>) -> Result<()> {
        self.stage_router.lock().notify_manual_internal_action();
        self.play_next_with_reason(false, false).await
    }

    async fn play_next_with_reason(
        self: &Arc<Self>,
        auto_recovery: bool,
        natural_eof: bool,
    ) -> Result<()> {
        let next_reserved = {
            let mut st = self.state.write();
            if !auto_recovery {
                st.consecutive_play_errors = 0;
            }
            let auto_mode = st.config.diange.effective_auto_play_mode();
            let next_queue_idx = match auto_mode {
                AutoPlayMode::AudioOnlyAuto => st
                    .queue
                    .iter()
                    .position(|q| q.media.media_kind != MediaKind::Video),
                AutoPlayMode::AutoAll | AutoPlayMode::ManualAll => {
                    if st.queue.is_empty() {
                        None
                    } else {
                        Some(0)
                    }
                }
            };

            let picked = if natural_eof
                && st.config.play_order_mode == PlayOrderMode::RepeatOne
                && st.now_playing.is_some()
                && !st.duration_skip_triggered
                && !auto_recovery
            {
                let mut replay = st.now_playing.as_ref().unwrap().item.clone();
                replay.id = Uuid::new_v4().to_string();
                Some(replay)
            } else if let Some(q_idx) = next_queue_idx {
                Some(st.queue.remove(q_idx))
            } else if st.config.use_idle_playlist {
                let active_id = st.config.active_playlist_id.clone();
                let mode = st.config.play_order_mode;
                let pl_idx = st
                    .saved_playlists
                    .iter()
                    .position(|p| p.id == active_id)
                    .unwrap_or(0);
                let len = st
                    .saved_playlists
                    .get(pl_idx)
                    .map(|p| p.items.len())
                    .unwrap_or(0);

                if len > 0 {
                    let chosen_idx = match mode {
                        PlayOrderMode::Shuffle => {
                            let mut rng = rand::thread_rng();
                            if len == 1 {
                                0
                            } else {
                                let mut candidate = rng.gen_range(0..len);
                                if Some(candidate) == st.last_idle_index {
                                    candidate = (candidate + 1) % len;
                                }
                                candidate
                            }
                        }
                        PlayOrderMode::Sequential | PlayOrderMode::RepeatOne => {
                            let idx = st.idle_cursor % len;
                            st.idle_cursor = (idx + 1) % len;
                            idx
                        }
                    };
                    st.last_idle_index = Some(chosen_idx);
                    let mut item = st.saved_playlists[pl_idx].items[chosen_idx].clone();
                    item.id = Uuid::new_v4().to_string();
                    item.is_idle = true;
                    Some(item)
                } else {
                    None
                }
            } else {
                None
            };

            if let Some(item) = picked {
                let slot = reserve_play_slot(&mut st, &item);
                Some((item, slot))
            } else {
                st.play_generation = st.play_generation.wrapping_add(1);
                st.status = PlayerStatus::Idle;
                st.pending_pause_on_start = false;
                st.video_ended_for_track = None;
                st.now_playing = None;
                st.position_sample_instant = None;
                st.vote_skip_voters.clear();
                None
            }
        };

        self.persist_queue();

        if let Some((item, slot)) = next_reserved {
            self.play_item_reserved(item, slot).await
        } else {
            self.audio.stop();
            self.spectrum.reset_silence();
            self.publish_full_snapshot();
            Ok(())
        }
    }

    pub fn pause(&self) {
        self.stage_router.lock().notify_manual_internal_action();
        self.pause_internal_impl();
        self.reconcile_stage_router(false);
    }

    fn pause_for_prior_ducking(&self) {
        self.pause_internal_impl();
    }

    fn pause_internal_impl(&self) {
        let mut changed = false;
        {
            let mut st = self.state.write();
            let fade_ms = st.config.effective_pause_fade_ms();
            let is_audio = st
                .now_playing
                .as_ref()
                .map(|np| np.effective_mode == PlaybackMode::AudioOnly)
                .unwrap_or(true);
            match st.status {
                PlayerStatus::Playing => {
                    let frozen_pos = st
                        .now_playing
                        .as_ref()
                        .map(|np| live_position_secs(&st, np));
                    let offset_ms = st.config.lyric_offset_ms;
                    st.status = PlayerStatus::Paused;
                    st.pending_pause_on_start = false;
                    st.position_sample_instant = None;
                    if let (Some(np), Some(pos)) = (st.now_playing.as_mut(), frozen_pos) {
                        np.position_secs = pos;
                        np.position_at_ms = chrono::Utc::now().timestamp_millis();
                        let (ln, lt, lr) = compute_active_lyrics(&np.lyrics, pos, offset_ms);
                        np.lyric_now = ln;
                        np.lyric_trans = lt;
                        np.lyric_roma = lr;
                    }
                    if is_audio {
                        self.audio.pause_with_fade(fade_ms);
                        if fade_ms == 0 {
                            self.spectrum.reset_silence();
                        }
                    } else {
                        self.spectrum.reset_silence();
                    }
                    changed = true;
                }
                PlayerStatus::Loading => {
                    st.pending_pause_on_start = true;
                    st.status = PlayerStatus::Paused;
                    st.position_sample_instant = None;
                    self.audio.pause_with_fade(0);
                    self.spectrum.reset_silence();
                    changed = true;
                }
                _ => {}
            }
        }
        if changed {
            self.publish_full_snapshot();
        }
    }

    pub fn resume(&self) {
        self.stage_router.lock().notify_manual_internal_action();
        self.resume_internal_only();
        self.reconcile_stage_router(false);
    }

    fn resume_internal_only(&self) {
        let mut changed = false;
        {
            let mut st = self.state.write();
            let fade_ms = st.config.effective_resume_fade_ms();
            let is_audio = st
                .now_playing
                .as_ref()
                .map(|np| np.effective_mode == PlaybackMode::AudioOnly)
                .unwrap_or(true);
            if st.status == PlayerStatus::Paused {
                let was_pending_load = st.pending_pause_on_start;
                st.pending_pause_on_start = false;
                if was_pending_load {
                    // Track is still loading/preparing; restore Loading so Started transitions to Playing.
                    st.status = PlayerStatus::Loading;
                    st.position_sample_instant = None;
                } else {
                    st.status = PlayerStatus::Playing;
                    st.position_sample_instant = Some(std::time::Instant::now());
                    if let Some(np) = st.now_playing.as_mut() {
                        np.position_at_ms = chrono::Utc::now().timestamp_millis();
                    }
                }
                if is_audio {
                    self.audio.resume_with_fade(fade_ms);
                }
                changed = true;
            }
        }
        if changed {
            self.publish_full_snapshot();
        }
    }

    pub fn toggle_pause(&self) {
        let status = self.state.read().status;
        match status {
            PlayerStatus::Playing | PlayerStatus::Loading => self.pause(),
            PlayerStatus::Paused => self.resume(),
            _ => {}
        }
    }

    pub fn runtime_port(&self) -> u16 {
        self.runtime_port.load(Ordering::Acquire)
    }

    pub fn set_runtime_port(&self, port: u16) {
        if port > 0 {
            self.runtime_port.store(port, Ordering::Release);
        }
    }

    pub fn stop(&self) {
        self.stage_router.lock().notify_manual_internal_action();
        self.stop_quiet_preserve_ducking();
    }

    /// Stop internal playback without setting host manual-override flags (used when EOF arrives
    /// during pause/duck fade-out or when viewer danmaku skips while ducked/paused).
    fn stop_quiet_preserve_ducking(&self) {
        {
            let mut st = self.state.write();
            st.play_generation = st.play_generation.wrapping_add(1);
            st.consecutive_play_errors = 0;
            st.pending_pause_on_start = false;
            st.video_ended_for_track = None;
            st.status = PlayerStatus::Idle;
            st.now_playing = None;
            st.position_sample_instant = None;
            st.vote_skip_voters.clear();
            self.audio.stop();
            self.spectrum.reset_silence();
        }
        self.persist_queue();
        self.publish_full_snapshot();
        self.reconcile_stage_router(false);
    }

    pub fn seek(self: &Arc<Self>, secs: f64) {
        let clamped_raw = finite_non_neg(secs, 86_400.0);
        let (mode_and_id, clamped) = {
            let mut st = self.state.write();
            let offset_ms = st.config.lyric_offset_ms;
            let is_playing = st.status == PlayerStatus::Playing;
            if let Some(np) = st.now_playing.as_mut() {
                let max_d = if np.duration_secs > 0.0 && np.duration_secs.is_finite() {
                    np.duration_secs
                } else {
                    clamped_raw
                };
                let target = clamped_raw.min(max_d);
                np.position_secs = target;
                np.position_at_ms = chrono::Utc::now().timestamp_millis();
                if np.effective_mode == PlaybackMode::VideoStage {
                    np.initial_seek_secs = target;
                }
                let (ln, lt, lr) = compute_active_lyrics(&np.lyrics, target, offset_ms);
                np.lyric_now = ln;
                np.lyric_trans = lt;
                np.lyric_roma = lr;
                let res = (Some((np.effective_mode, np.item.id.clone())), target);
                st.position_sample_instant = if is_playing {
                    Some(std::time::Instant::now())
                } else {
                    None
                };
                st.last_seek_at = Some(std::time::Instant::now());
                res
            } else {
                (None, clamped_raw)
            }
        };

        if let Some((mode, tid)) = mode_and_id {
            match mode {
                PlaybackMode::AudioOnly => {
                    self.audio.seek(Duration::from_secs_f64(clamped));
                }
                PlaybackMode::VideoStage => {
                    self.events.publish(EngineEvent::VideoSeek {
                        track_id: tid.clone(),
                        position_secs: clamped,
                    });
                }
            }
            self.update_playback_position(&tid, clamped, None, true);
            self.reconcile_stage_router(true);
        }
    }

    pub fn set_video_playback_rate(&self, rate: f32) {
        if !rate.is_finite() {
            return;
        }
        let clamped = (rate.clamp(0.5, 2.0) * 100.0).round() / 100.0;
        let updated_cfg = {
            let mut st = self.state.write();
            // Rebase the live position anchor using the OLD rate before mutating `video_playback_rate`
            // so changing speed never causes a sudden jump in lyric extrapolation!
            let current_pos = st
                .now_playing
                .as_ref()
                .map(|np| live_position_secs(&st, np));
            let is_playing = st.status == PlayerStatus::Playing;
            if let (Some(np), Some(pos)) = (st.now_playing.as_mut(), current_pos) {
                if np.effective_mode == PlaybackMode::VideoStage {
                    np.position_secs = pos;
                    np.position_at_ms = chrono::Utc::now().timestamp_millis();
                }
            }
            if is_playing {
                st.position_sample_instant = Some(std::time::Instant::now());
            }
            st.config.video_playback_rate = clamped;
            let _ = self.storage.save_config(&st.config);
            st.config.clone()
        };
        self.events
            .publish(EngineEvent::VideoPlaybackRateChanged(clamped));
        self.events.publish(EngineEvent::ConfigUpdated(updated_cfg));
        self.publish_full_snapshot();
    }

    pub async fn set_video_quality(self: &Arc<Self>, quality: String) -> Result<()> {
        let normalized = match quality.trim().to_ascii_lowercase().as_str() {
            "1080p" | "1080" | "80" => "1080p",
            "480p" | "480" | "32" => "480p",
            "360p" | "360" | "16" => "360p",
            _ => "720p",
        }
        .to_string();

        let (active_video, server_port, quality_gen) = {
            let mut st = self.state.write();
            st.config.video_quality = normalized.clone();
            st.video_quality_gen = st.video_quality_gen.wrapping_add(1);
            let qgen = st.video_quality_gen;
            let _ = self.storage.save_config(&st.config);
            let active = st.now_playing.as_ref().and_then(|np| {
                if np.effective_mode == PlaybackMode::VideoStage {
                    Some((
                        np.item.id.clone(),
                        np.item.media.meta.clone(),
                        live_position_secs(&st, np),
                    ))
                } else {
                    None
                }
            });
            (active, self.runtime_port(), qgen)
        };

        if let Some((track_id, meta, fallback_pos)) = active_video {
            let q = parse_video_quality_pref(&normalized);
            let urls = self
                .registry
                .get_media_urls(&meta, q, true)
                .await
                .map_err(|e| anyhow!(e))?;
            let video_candidates: Vec<MediaUrl> = urls
                .into_iter()
                .filter(|u| u.stream_kind == MediaKind::Video)
                .collect();
            let Some(first) = video_candidates.first() else {
                return Err(anyhow!("未获取到可用的 {} 视频流地址", normalized.to_uppercase()));
            };
            let resolved_label = quality_to_video_label(first.quality).to_string();
            let token = self.proxy_store.register_candidates(video_candidates);
            let proxy_url = format!("http://127.0.0.1:{server_port}/proxy/media/{token}");
            let mut applied = false;
            {
                let mut st = self.state.write();
                // Ignore stale concurrent quality switch if user already selected another quality
                if st.video_quality_gen != quality_gen {
                    return Ok(());
                }
                let resume_pos = st
                    .now_playing
                    .as_ref()
                    .map(|np| live_position_secs(&st, np))
                    .unwrap_or(fallback_pos);
                if let Some(np) = st.now_playing.as_mut() {
                    if np.item.id == track_id && np.effective_mode == PlaybackMode::VideoStage {
                        np.stream_token = Some(token);
                        np.proxy_url = Some(proxy_url);
                        np.video_quality_label = Some(resolved_label.clone());
                        np.position_secs = resume_pos;
                        np.initial_seek_secs = resume_pos;
                        np.position_at_ms = chrono::Utc::now().timestamp_millis();
                        applied = true;
                    }
                }
            }
            if applied {
                self.emit_toast(
                    "success",
                    "视频画质已切换",
                    format!(
                        "目标 {} · 实际播放 {}（已自动续播当前进度）",
                        normalized.to_uppercase(),
                        resolved_label
                    ),
                );
            }
        } else {
            self.emit_toast(
                "info",
                "默认视频画质已更新",
                format!("后续 B 站视频将优先以 {} 播放", normalized.to_uppercase()),
            );
        }

        self.publish_full_snapshot();
        Ok(())
    }

    pub fn list_system_fonts(&self) -> Vec<String> {
        fonts::list_system_fonts()
    }

    fn resolve_and_save_obs_ws(
        &self,
        host: Option<String>,
        port: Option<u16>,
        password: Option<String>,
    ) -> (String, u16, String, AppConfig) {
        let mut st = self.state.write();
        let mut changed = false;
        if let Some(h) = host {
            let trimmed = h.trim().to_string();
            let final_h = if trimmed.is_empty() {
                "127.0.0.1".to_string()
            } else {
                trimmed
            };
            if st.config.obs_ws.host != final_h {
                st.config.obs_ws.host = final_h;
                changed = true;
            }
        }
        if let Some(p) = port {
            if p > 0 && st.config.obs_ws.port != p {
                st.config.obs_ws.port = p;
                changed = true;
            }
        }
        if let Some(pw) = password {
            if pw != config::REDACTED_OBS_PASSWORD && st.config.obs_ws.password != pw {
                st.config.obs_ws.password = pw;
                changed = true;
            }
        }
        if changed {
            let _ = self.storage.save_config(&st.config);
        }
        (
            st.config.obs_ws.host.clone(),
            st.config.obs_ws.port,
            st.config.obs_ws.password.clone(),
            st.config.clone(),
        )
    }

    pub async fn probe_obs(
        &self,
        host: Option<String>,
        port: Option<u16>,
        password: Option<String>,
    ) -> obs::ObsProbeStatus {
        let (h, p, pw, cfg) = self.resolve_and_save_obs_ws(host, port, password);
        let status = obs::probe_obs_status(&h, p, &pw).await;
        self.events.publish(EngineEvent::ConfigUpdated(cfg));
        status
    }

    pub async fn inject_obs_sources(
        &self,
        scene_name: Option<String>,
        widgets: Vec<String>,
        host: Option<String>,
        port: Option<u16>,
        password: Option<String>,
        source: Option<String>,
    ) -> Result<obs::ObsInjectResult> {
        let (h, p, pw, mut cfg) = self.resolve_and_save_obs_ws(host, port, password);
        cfg.server_port = self.runtime_port();
        let res = obs::inject_firefly_sources(
            &cfg,
            &h,
            p,
            &pw,
            scene_name.as_deref(),
            &widgets,
            source.as_deref(),
        )
        .await?;
        self.emit_toast("success", "OBS 源已一键加入", res.message.clone());
        self.publish_full_snapshot();
        Ok(res)
    }

    pub async fn refresh_obs_sources(
        &self,
        host: Option<String>,
        port: Option<u16>,
        password: Option<String>,
    ) -> Result<Vec<String>> {
        let (h, p, pw, _cfg) = self.resolve_and_save_obs_ws(host, port, password);
        let list = obs::refresh_firefly_sources(self.runtime_port(), &h, p, &pw).await?;
        if list.is_empty() {
            self.emit_toast(
                "info",
                "未在 OBS 中找到萤幕浏览器源",
                "可点击「一键自动添加到 OBS」直接创建",
            );
        } else {
            self.emit_toast(
                "success",
                "已刷新 OBS 源缓存",
                format!("共刷新 {} 个源：{}", list.len(), list.join("、")),
            );
        }
        Ok(list)
    }

    pub fn list_audio_devices(&self) -> Vec<AudioDeviceInfo> {
        player::list_audio_output_devices()
    }

    pub fn set_audio_output_device(&self, device_name: Option<String>) {
        let normalized = device_name
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        {
            let mut st = self.state.write();
            st.config.audio_output_device = normalized.clone();
            let _ = self.storage.save_config(&st.config);
        }
        self.audio.set_output_device(normalized.clone());
        self.emit_toast(
            "info",
            "音频输出设备已切换",
            normalized.unwrap_or_else(|| "跟随系统默认输出设备".into()),
        );
        self.publish_full_snapshot();
    }

    pub fn rescan_local_library(&self) -> usize {
        let local_dirs: Vec<PathBuf> = self
            .state
            .read()
            .config
            .local_music_dirs
            .iter()
            .map(PathBuf::from)
            .collect();
        let provider = Arc::new(firefly_miaosic::providers::local::LocalProvider::new(local_dirs));
        self.registry.register(provider);
        self.emit_toast("success", "本地曲库已重新扫描", "已完成配置目录的音频文件索引更新");
        self.state.read().config.local_music_dirs.len()
    }

    pub fn set_volume(&self, volume: f32) {
        if !volume.is_finite() {
            return;
        }
        let v = volume.clamp(0.0, 1.0);
        {
            let mut st = self.state.write();
            st.config.volume = v;
            // Dragging volume above 0% while muted automatically unmutes instead of snapping back to 0!
            if v > 0.0 && st.config.muted {
                st.config.muted = false;
            }
            let _ = self.storage.save_config(&st.config);
            let actual = if st.config.muted { 0.0 } else { v };
            self.audio.set_volume(actual);
        }
        self.publish_full_snapshot();
    }

    pub fn set_muted(&self, muted: bool) {
        {
            let mut st = self.state.write();
            st.config.muted = muted;
            let _ = self.storage.save_config(&st.config);
            let actual = if muted { 0.0 } else { st.config.volume };
            self.audio.set_volume(actual);
        }
        self.publish_full_snapshot();
    }

    /// Host master switch: toggle BV video stage display ON/OFF even mid-playback!
    pub async fn set_global_video_enabled(self: &Arc<Self>, enabled: bool) -> Result<()> {
        let replay_item = {
            let mut st = self.state.write();
            st.config.global_video_enabled = enabled;
            let _ = self.storage.save_config(&st.config);
            st.now_playing.as_ref().and_then(|np| {
                if np.item.media.media_kind == MediaKind::Video
                    && np.item.playback_mode == PlaybackMode::VideoStage
                {
                    Some(np.item.clone())
                } else {
                    None
                }
            })
        };

        self.emit_toast(
            "info",
            if enabled {
                "已开启 BV 视频画面"
            } else {
                "已切换为纯音频模式"
            },
            if enabled {
                "OBS 点歌板将在点视频时自动展示视频画面"
            } else {
                "所有 BV 点播均仅播放音频，不展示视频画面"
            },
        );

        if let Some(item) = replay_item {
            self.play_item(item).await?;
        } else {
            self.publish_full_snapshot();
        }
        Ok(())
    }

    /// Flip a single track in the queue (or currently playing BV track) between AudioOnly and VideoStage.
    pub async fn toggle_item_playback_mode(self: &Arc<Self>, item_id: &str) -> Result<()> {
        let replay_now = {
            let mut st = self.state.write();
            let mut replay = None;
            if let Some(np) = st.now_playing.as_mut() {
                if np.item.id == item_id && np.item.media.media_kind == MediaKind::Video {
                    np.item.playback_mode = match np.item.playback_mode {
                        PlaybackMode::AudioOnly => PlaybackMode::VideoStage,
                        PlaybackMode::VideoStage => PlaybackMode::AudioOnly,
                    };
                    replay = Some(np.item.clone());
                }
            }
            if replay.is_none() {
                if let Some(q) = st.queue.iter_mut().find(|q| q.id == item_id) {
                    if q.media.media_kind == MediaKind::Video {
                        q.playback_mode = match q.playback_mode {
                            PlaybackMode::AudioOnly => PlaybackMode::VideoStage,
                            PlaybackMode::VideoStage => PlaybackMode::AudioOnly,
                        };
                    }
                }
            }
            replay
        };

        self.persist_queue();
        if let Some(item) = replay_now {
            self.play_item(item).await?;
        } else {
            self.publish_full_snapshot();
        }
        Ok(())
    }

    /// Host master switch: select 3-way auto-play mode (`AutoAll` | `AudioOnlyAuto` | `ManualAll`).
    pub fn set_auto_play_mode(&self, mode: AutoPlayMode) {
        {
            let mut st = self.state.write();
            st.config.diange.auto_play_mode = mode;
            st.config.diange.manual_only_mode = mode == AutoPlayMode::ManualAll;
            let _ = self.storage.save_config(&st.config);
        }
        let (title, detail) = match mode {
            AutoPlayMode::AutoAll => (
                "已切换为全部自动播放",
                "观众点的歌曲与视频均按队列顺序自动播放",
            ),
            AutoPlayMode::AudioOnlyAuto => (
                "已切换为仅歌曲自动播（视频暂存待看）",
                "歌曲自动连续播放；视频会被略过并保留在点歌台，等主播自己点击播放或打开",
            ),
            AutoPlayMode::ManualAll => (
                "已开启全部不自动播放模式",
                "观众点歌仅入队不自动播；点击歌名直接复制，点击 BV 号直接打开浏览器",
            ),
        };
        self.emit_toast("info", title, detail);
        self.publish_full_snapshot();
    }

    /// Backwards-compatible toggle between `ManualAll` and `AutoAll`.
    pub fn set_manual_only_mode(&self, enabled: bool) {
        self.set_auto_play_mode(if enabled {
            AutoPlayMode::ManualAll
        } else {
            AutoPlayMode::AutoAll
        });
    }

    /// Manually play a specific item currently in the pending queue (removes it from queue & plays now).
    pub async fn play_queue_item(self: &Arc<Self>, item_id: &str) -> Result<()> {
        let picked = {
            let mut st = self.state.write();
            st.queue
                .iter()
                .position(|q| q.id == item_id)
                .map(|idx| st.queue.remove(idx))
        };
        if let Some(item) = picked {
            self.persist_queue();
            self.play_item(item).await?;
        }
        Ok(())
    }

    pub fn remove_queue_item(&self, item_id: &str) {
        {
            let mut st = self.state.write();
            st.queue.retain(|q| q.id != item_id);
        }
        self.persist_queue();
        self.publish_full_snapshot();
        self.reconcile_stage_router(false);
    }

    pub fn promote_queue_item(&self, item_id: &str) {
        {
            let mut st = self.state.write();
            if let Some(idx) = st.queue.iter().position(|q| q.id == item_id) {
                let mut item = st.queue.remove(idx);
                item.priority = RequestPriority::Host;
                st.queue.insert(0, item);
            }
        }
        self.persist_queue();
        self.publish_full_snapshot();
        self.reconcile_stage_router(false);
    }

    pub fn reorder_queue(&self, from: usize, to: usize) {
        {
            let mut st = self.state.write();
            if from < st.queue.len() && to < st.queue.len() && from != to {
                let item = st.queue.remove(from);
                st.queue.insert(to, item);
            }
        }
        self.persist_queue();
        self.publish_full_snapshot();
        self.reconcile_stage_router(false);
    }

    pub fn clear_queue(&self) {
        {
            self.state.write().queue.clear();
        }
        self.persist_queue();
        self.publish_full_snapshot();
        self.reconcile_stage_router(false);
    }

    pub fn remove_idle_item(&self, item_id: &str) {
        let active_id = self.state.read().config.active_playlist_id.clone();
        self.remove_playlist_item(&active_id, item_id);
    }

    pub fn remove_playlist_item(&self, playlist_id: &str, item_id: &str) {
        {
            let mut st = self.state.write();
            if let Some(pl) = st.saved_playlists.iter_mut().find(|p| p.id == playlist_id) {
                pl.items.retain(|q| q.id != item_id);
            }
        }
        self.persist_playlists();
        self.publish_full_snapshot();
    }

    pub fn clear_idle_playlist(&self) {
        {
            let mut st = self.state.write();
            let active_id = st.config.active_playlist_id.clone();
            if let Some(pl) = st.saved_playlists.iter_mut().find(|p| p.id == active_id) {
                pl.items.clear();
            }
        }
        self.persist_playlists();
        self.publish_full_snapshot();
    }

    pub fn add_blacklist(
        &self,
        kind: BlacklistKind,
        value: String,
        exact: bool,
        reason: String,
    ) -> Result<BlacklistEntry> {
        let trimmed_value = value.trim().to_string();
        if trimmed_value.is_empty() {
            return Err(anyhow!("黑名单匹配内容不能为空"));
        }
        let entry = BlacklistEntry::new(kind, trimmed_value, exact, reason.trim().to_string());
        {
            let mut st = self.state.write();
            st.blacklist.push(entry.clone());
            self.storage.save_blacklist(&st.blacklist)?;
        }
        self.publish_full_snapshot();
        Ok(entry)
    }

    pub fn remove_blacklist(&self, id: &str) {
        {
            let mut st = self.state.write();
            st.blacklist.retain(|b| b.id != id);
            let _ = self.storage.save_blacklist(&st.blacklist);
        }
        self.publish_full_snapshot();
    }

    pub fn update_config(&self, mut new_cfg: AppConfig) -> Result<()> {
        new_cfg.sanitize();
        let (
            local_dirs_changed,
            device_changed,
            loudness_changed,
            backend_changed,
            prev_auto_mode,
            prev_manual_only,
        ) = {
            let st = self.state.read();
            // Restore redacted secrets and synchronize auto_play_mode BEFORE persisting
            new_cfg.restore_redacted_secrets(&st.config);
            new_cfg.sanitize();
            (
                st.config.local_music_dirs != new_cfg.local_music_dirs,
                st.config.audio_output_device != new_cfg.audio_output_device,
                st.config.loudness != new_cfg.loudness,
                st.config.audio_backend != new_cfg.audio_backend
                    || st.config.mpv_path != new_cfg.mpv_path
                    || st.config.mpv_extra_args != new_cfg.mpv_extra_args,
                st.config.diange.auto_play_mode,
                st.config.diange.manual_only_mode,
            )
        };

        // Keep `auto_play_mode` and legacy `manual_only_mode` cleanly synchronized
        if new_cfg.diange.auto_play_mode != prev_auto_mode {
            new_cfg.diange.manual_only_mode =
                new_cfg.diange.auto_play_mode == AutoPlayMode::ManualAll;
        } else if new_cfg.diange.manual_only_mode != prev_manual_only {
            new_cfg.diange.auto_play_mode = if new_cfg.diange.manual_only_mode {
                AutoPlayMode::ManualAll
            } else {
                AutoPlayMode::AutoAll
            };
        } else {
            new_cfg.diange.manual_only_mode =
                new_cfg.diange.auto_play_mode == AutoPlayMode::ManualAll;
        }

        // Persist to SQLite BEFORE committing in-memory config & audio side effects so a disk
        // failure never leaves memory diverged from storage.
        self.storage.save_config(&new_cfg)?;

        if local_dirs_changed {
            let local_dirs: Vec<PathBuf> = new_cfg
                .local_music_dirs
                .iter()
                .map(PathBuf::from)
                .collect();
            let reg = Arc::clone(&self.registry);
            std::thread::spawn(move || {
                reg.register(Arc::new(
                    firefly_miaosic::providers::local::LocalProvider::new(local_dirs),
                ));
            });
        }

        let vol = if new_cfg.muted { 0.0 } else { new_cfg.volume };
        self.audio.set_volume(vol);

        if backend_changed {
            match self.audio.configure_backend(
                new_cfg.audio_backend,
                new_cfg.mpv_path.clone(),
                new_cfg.mpv_extra_args.clone(),
                new_cfg.audio_output_device.clone(),
                new_cfg.loudness,
            ) {
                Ok(active) => {
                    if new_cfg.audio_backend != active {
                        new_cfg.audio_backend = active;
                        let _ = self.storage.save_config(&new_cfg);
                    }
                    self.emit_toast(
                        "success",
                        "音频后端已切换",
                        match active {
                            config::AudioBackendKind::NativeRodio => "已切换至 Rust 原生音频引擎 (rodio + EBU R128)",
                            config::AudioBackendKind::MpvIpc => "已切换至外部 mpv IPC 音频引擎 (含 loudnorm)",
                        },
                    );
                }
                Err(err) => {
                    new_cfg.audio_backend = config::AudioBackendKind::NativeRodio;
                    let _ = self.storage.save_config(&new_cfg);
                    self.emit_toast(
                        "warning",
                        "mpv 后端启动失败，已回退原生内核",
                        err.to_string(),
                    );
                }
            }
        }

        if device_changed {
            self.audio
                .set_output_device(new_cfg.audio_output_device.clone());
        }
        if loudness_changed {
            self.audio.update_loudness(new_cfg.loudness);
        }

        {
            let mut st = self.state.write();
            // Re-restore in case secrets changed concurrently while saving
            new_cfg.restore_redacted_secrets(&st.config);
            new_cfg.sanitize();

            // If audio backend was hot-switched while an AudioOnly track was active, reset to Idle
            // cleanly instead of leaving a ghost `Playing` state with silent audio.
            if backend_changed
                && st
                    .now_playing
                    .as_ref()
                    .is_some_and(|np| np.effective_mode == PlaybackMode::AudioOnly)
            {
                st.play_generation = st.play_generation.wrapping_add(1);
                st.status = PlayerStatus::Idle;
                st.pending_pause_on_start = false;
                st.now_playing = None;
                st.position_sample_instant = None;
                self.spectrum.reset_silence();
            }

            st.config = new_cfg.clone();
        }
        if let Some(mgr) = self.capture_manager.lock().as_ref() {
            mgr.update_settings(CaptureRuntimeSettings {
                enabled: new_cfg.capture.enabled,
                wesing_enabled: new_cfg.capture.wesing_enabled,
                gsmtc_enabled: new_cfg.capture.gsmtc_enabled,
                gsmtc_ignore_browsers: new_cfg.capture.gsmtc_ignore_browsers,
                gsmtc_ignored_apps: new_cfg.capture.gsmtc_ignored_apps.clone(),
            });
        }
        self.persist_queue();
        self.reconcile_stage_router(false);
        self.events.publish(EngineEvent::ConfigUpdated(new_cfg));
        self.publish_full_snapshot();
        self.loopback_wake.notify_one();
        Ok(())
    }

    pub fn probe_mpv(&self, path: Option<&str>) -> MpvProbeResult {
        let target = path
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| self.state.read().config.mpv_path.clone());
        mpv::probe_mpv(&target)
    }

    /// Export portable JSON backup containing config, saved playlists, and blacklist (secrets redacted).
    pub fn export_backup(&self) -> FireflyBackupBundle {
        let st = self.state.read();
        FireflyBackupBundle {
            format_version: 1,
            app_version: env!("CARGO_PKG_VERSION").to_string(),
            exported_at_ms: chrono::Utc::now().timestamp_millis(),
            config: st.config.redacted(),
            saved_playlists: st.saved_playlists.clone(),
            blacklist: st.blacklist.clone(),
        }
    }

    /// Restore config, saved playlists, and blacklist from a previously exported JSON backup.
    pub fn import_backup(&self, mut bundle: FireflyBackupBundle) -> Result<String> {
        let defaults = AppConfig::default();
        for (k, v) in defaults.diange.sources {
            bundle.config.diange.sources.entry(k).or_insert(v);
        }
        {
            let st = self.state.read();
            bundle.config.restore_redacted_secrets(&st.config);
        }
        bundle.config.sanitize();
        bundle.blacklist.retain(|b| !b.value.trim().is_empty());

        let (final_playlists, playlist_count) = {
            let st = self.state.read();
            let pls = if bundle.saved_playlists.is_empty() {
                st.saved_playlists.clone()
            } else {
                bundle.saved_playlists.clone()
            };
            if !pls.iter().any(|p| p.id == bundle.config.active_playlist_id) {
                if let Some(first) = pls.first() {
                    bundle.config.active_playlist_id = first.id.clone();
                }
            }
            let cnt = pls.len();
            (pls, cnt)
        };
        let blacklist_count = bundle.blacklist.len();

        // Persist playlists & blacklist to SQLite BEFORE committing in-memory state so a storage
        // error never leaves memory diverged from disk.
        self.storage.save_saved_playlists(&final_playlists)?;
        let active_items = final_playlists
            .iter()
            .find(|p| p.id == bundle.config.active_playlist_id)
            .or_else(|| final_playlists.first())
            .map(|p| p.items.clone())
            .unwrap_or_default();
        self.storage.save_idle_playlist(&active_items)?;
        self.storage.save_blacklist(&bundle.blacklist)?;

        let removed_room_ids: Vec<String> = {
            let mut st = self.state.write();
            st.saved_playlists = final_playlists;
            st.blacklist = bundle.blacklist;
            st.idle_cursor = 0;
            st.last_idle_index = None;

            // Collect removed or changed room slots so we disconnect their background WebSockets
            let mut to_disconnect = Vec::new();
            for old_prof in &st.config.saved_rooms {
                let kept_same = bundle
                    .config
                    .saved_rooms
                    .iter()
                    .any(|p| p.id == old_prof.id && p.target == old_prof.target);
                if !kept_same {
                    to_disconnect.push(old_prof.id.clone());
                }
            }
            for old_id in st.room_statuses.keys() {
                if !bundle.config.saved_rooms.iter().any(|p| p.id == *old_id)
                    && !to_disconnect.contains(old_id)
                {
                    to_disconnect.push(old_id.clone());
                }
            }

            // Sync room_statuses with restored saved_rooms so deleted rooms disappear and restored rooms appear.
            let mut next_statuses = HashMap::new();
            for prof in &bundle.config.saved_rooms {
                if !to_disconnect.contains(&prof.id) {
                    if let Some(existing) = st.room_statuses.get(&prof.id) {
                        next_statuses.insert(prof.id.clone(), existing.clone());
                        continue;
                    }
                }
                next_statuses.insert(
                    prof.id.clone(),
                    RoomStatusInfo {
                        id: prof.id.clone(),
                        label: prof.label.clone(),
                        kind: prof.target.kind_name().into(),
                        room_id: prof.target.initial_room_id(),
                        state: ConnectionState::Disconnected,
                        message: Some("未连接".into()),
                    },
                );
            }
            st.room_statuses = next_statuses;
            let (rid, st_agg, msg_agg) = recompute_aggregate_room(&st.room_statuses);
            st.room_id = rid;
            st.room_state = st_agg;
            st.room_message = msg_agg;
            to_disconnect
        };
        if !removed_room_ids.is_empty() {
            let mut lr = self.liveroom.lock();
            for id in &removed_room_ids {
                lr.disconnect_slot(id);
            }
        }

        self.update_config(bundle.config)?;

        let summary = format!(
            "已恢复配置、{} 个歌单与 {} 条黑名单（已保留当前账号登录态）",
            playlist_count, blacklist_count
        );
        self.emit_toast("success", "备份恢复成功", summary.clone());
        Ok(summary)
    }

    fn publish_update_state(&self, res: UpdateCheckResult, full_snapshot: bool) {
        {
            self.state.write().last_update_check = Some(res.clone());
        }
        self.events.publish(EngineEvent::UpdateChecked(res));
        if full_snapshot {
            self.publish_full_snapshot();
        }
    }

    pub async fn check_for_updates(&self) -> UpdateCheckResult {
        let res = self
            .updater
            .check(|state| self.publish_update_state(state, false))
            .await;
        self.publish_update_state(res.clone(), true);
        res
    }

    pub async fn download_update(&self) -> Result<UpdateCheckResult, String> {
        let res = self
            .updater
            .download(|state| self.publish_update_state(state, false))
            .await;
        match res {
            Ok(state) => {
                self.publish_update_state(state.clone(), true);
                if state.stage == "ready" {
                    self.emit_toast(
                        "success",
                        "新版本安装包已就绪",
                        "已完成 SHA-256 完整性校验，点击更新弹窗即可一键安装",
                    );
                }
                Ok(state)
            }
            Err(err) => {
                let latest = self.updater.current_result();
                self.publish_update_state(latest, true);
                Err(err)
            }
        }
    }

    pub fn cancel_update_download(&self) -> bool {
        self.updater.cancel_download()
    }

    pub fn prepare_verified_installer_path(&self) -> Result<PathBuf, String> {
        self.updater
            .prepare_verified_installer_path(|state| self.publish_update_state(state, true))
    }

    /// Connect & persist a room profile (Direct WSS or OpenBLive), supporting concurrent multi-room mounting!
    pub fn connect_room_profile(&self, mut profile: SavedRoomProfile) {
        if profile.id.trim().is_empty() {
            profile.id = Uuid::new_v4().simple().to_string();
        }
        if profile.label.trim().is_empty() {
            profile.label = match &profile.target {
                RoomConnectionKind::BilibiliDirect { room_id, .. } => format!("房间 {room_id}"),
                RoomConnectionKind::BilibiliOpenLive { .. } => "OpenBLive 官方身份码".into(),
            };
        }
        let default_cookie = self
            .registry
            .get("bilibili-video")
            .and_then(|p| p.save_session());

        {
            let mut st = self.state.write();
            // P0 security/integrity guard: if a browser/LAN client echoes redacted credentials
            // (e.g. clicking "重连" on an OpenBLive or custom-cookie room), restore the real stored
            // credentials instead of overwriting SQLite with `REDACTED_OBS_PASSWORD`!
            let mut tmp_cfg = st.config.clone();
            tmp_cfg.saved_rooms = vec![profile.clone()];
            tmp_cfg.restore_redacted_secrets(&st.config);
            if let Some(restored) = tmp_cfg.saved_rooms.pop() {
                profile = restored;
            }

            if let Some(existing) = st.config.saved_rooms.iter_mut().find(|r| r.id == profile.id) {
                *existing = profile.clone();
            } else {
                st.config.saved_rooms.push(profile.clone());
            }
            if let RoomConnectionKind::BilibiliDirect { room_id, .. } = &profile.target {
                st.config.room_id = Some(*room_id);
            }
            let _ = self.storage.save_config(&st.config);

            st.room_statuses.insert(
                profile.id.clone(),
                RoomStatusInfo {
                    id: profile.id.clone(),
                    label: profile.label.clone(),
                    kind: profile.target.kind_name().into(),
                    room_id: profile.target.initial_room_id(),
                    state: ConnectionState::Connecting,
                    message: Some("正在建立连接...".into()),
                },
            );
            let (rid, st_agg, msg_agg) = recompute_aggregate_room(&st.room_statuses);
            st.room_id = rid;
            st.room_state = st_agg;
            st.room_message = msg_agg;
        }

        self.liveroom
            .lock()
            .connect_slot(profile.id, profile.target, default_cookie);
        self.publish_full_snapshot();
    }

    pub fn disconnect_room_slot(&self, slot_id: &str) {
        self.liveroom.lock().disconnect_slot(slot_id);
        {
            let mut st = self.state.write();
            if let Some(entry) = st.room_statuses.get_mut(slot_id) {
                entry.state = ConnectionState::Disconnected;
                entry.message = Some("已断开连接".into());
            }
            let (rid, st_agg, msg_agg) = recompute_aggregate_room(&st.room_statuses);
            st.room_id = rid;
            st.room_state = st_agg;
            st.room_message = msg_agg;
        }
        self.publish_full_snapshot();
    }

    pub fn remove_room_profile(&self, slot_id: &str) {
        self.liveroom.lock().disconnect_slot(slot_id);
        {
            let mut st = self.state.write();
            st.config.saved_rooms.retain(|r| r.id != slot_id);
            st.room_statuses.remove(slot_id);
            let _ = self.storage.save_config(&st.config);
            let (rid, st_agg, msg_agg) = recompute_aggregate_room(&st.room_statuses);
            st.room_id = rid;
            st.room_state = st_agg;
            st.room_message = msg_agg;
        }
        self.publish_full_snapshot();
    }

    pub fn connect_room(&self, room_id: u64, cookie_override: Option<String>) {
        let auto_connect = self.state.read().config.auto_connect_room;
        self.connect_room_profile(SavedRoomProfile {
            id: "primary".into(),
            label: format!("主直播间 {room_id}"),
            auto_connect,
            target: RoomConnectionKind::BilibiliDirect {
                room_id,
                cookie_override,
            },
        });
    }

    pub fn disconnect_room(&self) {
        self.liveroom.lock().disconnect_all();
        {
            let mut st = self.state.write();
            for entry in st.room_statuses.values_mut() {
                entry.state = ConnectionState::Disconnected;
                entry.message = Some("已断开连接".into());
            }
            st.room_state = ConnectionState::Disconnected;
            st.room_message = Some("已断开全部直播间".into());
        }
        self.publish_full_snapshot();
    }

    pub fn inject_mock_danmaku(
        &self,
        username: String,
        is_admin: bool,
        guard_level: u8,
        text: String,
    ) {
        self.inject_mock_danmaku_with_sc(username, is_admin, guard_level, text, None);
    }

    pub fn inject_mock_danmaku_with_sc(
        &self,
        username: String,
        is_admin: bool,
        guard_level: u8,
        text: String,
        sc_price_cny: Option<u64>,
    ) {
        self.inject_mock_danmaku_full(
            username,
            None,
            false,
            is_admin,
            guard_level,
            None,
            None,
            None,
            text,
            sc_price_cny,
        );
    }

    #[allow(clippy::too_many_arguments)]
    pub fn inject_mock_danmaku_full(
        &self,
        username: String,
        uid: Option<String>,
        is_anchor: bool,
        is_admin: bool,
        guard_level: u8,
        medal_name: Option<String>,
        medal_level: Option<u32>,
        medal_lighted: Option<bool>,
        text: String,
        sc_price_cny: Option<u64>,
    ) {
        let resolved_uid = uid
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| format!("mock_{username}"));
        let room_id = self.state.read().room_id;
        let medal = medal_name
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .map(|name| FanMedal {
                name,
                level: medal_level.unwrap_or(10).max(1),
                is_lighted: medal_lighted.unwrap_or(true),
                is_current_room: true,
                room_id,
                anchor_uid: None,
            });
        let user = LiveUser {
            uid: resolved_uid,
            name: username,
            is_anchor,
            is_admin: is_admin || is_anchor,
            guard_level,
            medal,
        };
        if let Some(price) = sc_price_cny {
            self.liveroom.lock().inject_mock_super_chat(user, text, price);
        } else {
            self.liveroom.lock().inject_mock_danmaku(user, text);
        }
    }

    // ---- Video stage feedback from OBS Overlay / Desktop player ----

    pub fn report_video_progress(
        self: &Arc<Self>,
        track_id: &str,
        position_secs: f64,
        duration_secs: f64,
    ) {
        self.report_video_progress_with_origin(track_id, position_secs, duration_secs, true);
    }

    /// Report BV video playback progress from either the OBS Overlay (`from_obs = true`) or the
    /// Desktop Backstage Preview (`from_obs = false`). Elects OBS as primary reporter whenever
    /// OBS has reported within the last 1.8s so dual `<video>` elements never ping-pong lyrics!
    pub fn report_video_progress_with_origin(
        self: &Arc<Self>,
        track_id: &str,
        position_secs: f64,
        duration_secs: f64,
        from_obs: bool,
    ) {
        {
            let mut st = self.state.write();
            if from_obs {
                st.last_obs_video_progress_at = Some(std::time::Instant::now());
            } else if st.config.video_audio_output == config::VideoAudioOutput::ObsOverlay
                && st
                    .last_obs_video_progress_at
                    .is_some_and(|t| t.elapsed() < std::time::Duration::from_millis(1800))
            {
                return;
            }
        }
        self.update_playback_position(track_id, position_secs, Some(duration_secs), false);
    }

    pub async fn report_video_ended(self: &Arc<Self>, track_id: &str) -> Result<()> {
        // Atomically claim the end-of-video event inside the write lock so simultaneous `ended`
        // signals from OBS Overlay and Desktop Preview NEVER pop two tracks from the queue!
        let (claimed, mode, should_stay_stopped) = {
            let mut st = self.state.write();
            let matches = st
                .now_playing
                .as_ref()
                .map(|np| np.item.id == track_id && np.effective_mode == PlaybackMode::VideoStage)
                .unwrap_or(false);
            let already_handled = st.video_ended_for_track.as_deref() == Some(track_id);
            let paused_or_ducked = st.status == PlayerStatus::Paused
                || self
                    .stage_router
                    .lock()
                    .is_external_ducking_active(&st.config.capture);
            if matches && !already_handled {
                st.video_ended_for_track = Some(track_id.to_string());
                (true, st.config.diange.effective_auto_play_mode(), paused_or_ducked)
            } else {
                (false, st.config.diange.effective_auto_play_mode(), paused_or_ducked)
            }
        };
        if claimed {
            if mode == AutoPlayMode::ManualAll || should_stay_stopped {
                self.stop_quiet_preserve_ducking();
            } else {
                // Natural video EOF -> honor RepeatOne, skip deferred videos in AudioOnlyAuto, or play idle!
                self.play_next_with_reason(false, true).await?;
            }
        }
        Ok(())
    }

    // ---- Provider auth / QR login / Cookie management ----

    pub async fn auth_statuses(&self) -> Vec<ProviderAuthStatus> {
        self.registry.list_auth_statuses().await
    }

    pub async fn qr_login_start(&self, provider: &str) -> Result<QrLoginSession> {
        self.qr_login_start_channel(provider, None).await
    }

    pub async fn qr_login_start_channel(
        &self,
        provider: &str,
        channel: Option<&str>,
    ) -> Result<QrLoginSession> {
        let p = self
            .registry
            .get(provider)
            .ok_or_else(|| anyhow!("未知音源: {provider}"))?;
        p.qr_login_start_channel(channel)
            .await
            .map_err(|e| anyhow!(e))
    }

    pub async fn qr_login_poll(self: &Arc<Self>, session: &QrLoginSession) -> Result<QrLoginPollResult> {
        let p = self
            .registry
            .get(&session.provider)
            .ok_or_else(|| anyhow!("未知音源: {}", session.provider))?;
        let res = p.qr_login_poll(session).await.map_err(|e| anyhow!(e))?;
        if res.status == QrLoginStatus::Success {
            self.persist_sessions();
            if session.provider == "bilibili-video" {
                self.refresh_bilibili_direct_rooms();
            } else if session.provider == "netease" {
                let eng = Arc::clone(self);
                tokio::spawn(async move {
                    let _ = eng.sync_netease_daily_recommend(true).await;
                });
            }
            self.emit_toast(
                "success",
                format!("{} 登录成功", p.display_name()),
                res.nickname.clone().unwrap_or_default(),
            );
        }
        Ok(res)
    }

    pub async fn set_provider_cookie(self: &Arc<Self>, provider: &str, cookie: &str) -> Result<ProviderAuthStatus> {
        let p = self
            .registry
            .get(provider)
            .ok_or_else(|| anyhow!("未知音源: {provider}"))?;
        p.set_cookie(cookie).await.map_err(|e| anyhow!(e))?;
        self.persist_sessions();
        if provider == "bilibili-video" {
            self.refresh_bilibili_direct_rooms();
        } else if provider == "netease" {
            let eng = Arc::clone(self);
            tokio::spawn(async move {
                let _ = eng.sync_netease_daily_recommend(true).await;
            });
        }
        Ok(p.auth_status().await)
    }

    /// Reconnect active BilibiliDirect rooms (without explicit cookie_override) so they immediately
    /// upgrade to authenticated full danmaku reception after Bilibili QR login / cookie update.
    fn refresh_bilibili_direct_rooms(&self) {
        let default_cookie = self
            .registry
            .get("bilibili-video")
            .and_then(|p| p.save_session());
        let active_ids: HashSet<String> = self
            .liveroom
            .lock()
            .active_slot_ids()
            .into_iter()
            .collect();
        if active_ids.is_empty() {
            return;
        }
        let targets: Vec<(String, RoomConnectionKind)> = {
            let st = self.state.read();
            st.config
                .saved_rooms
                .iter()
                .filter(|r| active_ids.contains(&r.id))
                .filter(|r| match &r.target {
                    RoomConnectionKind::BilibiliDirect {
                        cookie_override, ..
                    } => cookie_override
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .is_none(),
                    _ => false,
                })
                .map(|r| (r.id.clone(), r.target.clone()))
                .collect()
        };
        if targets.is_empty() {
            return;
        }
        let mut mgr = self.liveroom.lock();
        for (slot_id, kind) in targets {
            tracing::info!(%slot_id, "Reconnecting Bilibili live room with newly authenticated cookie");
            mgr.connect_slot(slot_id, kind, default_cookie.clone());
        }
    }

    pub async fn logout_provider(&self, provider: &str) -> Result<()> {
        let p = self
            .registry
            .get(provider)
            .ok_or_else(|| anyhow!("未知音源: {provider}"))?;
        p.logout().await.map_err(|e| anyhow!(e))?;
        self.persist_sessions();
        Ok(())
    }
}

struct ReservedPlaySlot {
    generation: u64,
    effective_mode: PlaybackMode,
    video_quality_pref: String,
    auto_enrich_lyrics: bool,
    upgrade_lrc_to_karaoke: bool,
}

fn reserve_play_slot(st: &mut EngineState, item: &QueueItem) -> ReservedPlaySlot {
    st.play_generation = st.play_generation.wrapping_add(1);
    let generation = st.play_generation;
    st.vote_skip_voters.clear();
    st.duration_skip_triggered = false;
    st.pending_pause_on_start = false;
    st.video_ended_for_track = None;
    st.status = PlayerStatus::Loading;
    st.position_sample_instant = None;
    let effective_mode = if item.playback_mode == PlaybackMode::VideoStage
        && item.media.media_kind == MediaKind::Video
        && st.config.global_video_enabled
    {
        PlaybackMode::VideoStage
    } else {
        PlaybackMode::AudioOnly
    };
    st.now_playing = Some(NowPlaying {
        item: item.clone(),
        effective_mode,
        stream_token: None,
        proxy_url: None,
        duration_secs: item.media.duration_secs.unwrap_or(0) as f64,
        position_secs: 0.0,
        position_at_ms: chrono::Utc::now().timestamp_millis(),
        video_quality_label: None,
        initial_seek_secs: 0.0,
        measured_lufs: None,
        loudness_gain_db: None,
        lyrics: Vec::new(),
        lyric_now: None,
        lyric_trans: None,
        lyric_roma: None,
    });
    ReservedPlaySlot {
        generation,
        effective_mode,
        video_quality_pref: st.config.video_quality.clone(),
        auto_enrich_lyrics: st.config.auto_enrich_lyrics,
        upgrade_lrc_to_karaoke: st.config.upgrade_lrc_to_karaoke,
    }
}

fn has_next_playable_track(st: &EngineState) -> bool {
    let has_queued = match st.config.diange.effective_auto_play_mode() {
        AutoPlayMode::AutoAll => !st.queue.is_empty(),
        AutoPlayMode::AudioOnlyAuto => st
            .queue
            .iter()
            .any(|q| q.media.media_kind != MediaKind::Video),
        AutoPlayMode::ManualAll => false,
    };
    if has_queued {
        return true;
    }
    if st.config.use_idle_playlist {
        let active_id = &st.config.active_playlist_id;
        return st
            .saved_playlists
            .iter()
            .find(|p| &p.id == active_id)
            .or_else(|| st.saved_playlists.first())
            .map(|p| !p.items.is_empty())
            .unwrap_or(false);
    }
    false
}

fn ordered_room_statuses(
    profiles: &[SavedRoomProfile],
    statuses: &HashMap<String, RoomStatusInfo>,
) -> Vec<RoomStatusInfo> {
    let mut out = Vec::with_capacity(statuses.len().max(profiles.len()));
    let mut seen = HashSet::new();
    for prof in profiles {
        seen.insert(prof.id.clone());
        if let Some(st) = statuses.get(&prof.id) {
            out.push(st.clone());
        } else {
            out.push(RoomStatusInfo {
                id: prof.id.clone(),
                label: prof.label.clone(),
                kind: prof.target.kind_name().into(),
                room_id: prof.target.initial_room_id(),
                state: ConnectionState::Disconnected,
                message: Some("未连接".into()),
            });
        }
    }
    for (id, st) in statuses {
        if !seen.contains(id) {
            out.push(st.clone());
        }
    }
    out
}

fn recompute_aggregate_room(
    statuses: &HashMap<String, RoomStatusInfo>,
) -> (Option<u64>, ConnectionState, Option<String>) {
    let connected: Vec<&RoomStatusInfo> = statuses
        .values()
        .filter(|s| s.state == ConnectionState::Connected)
        .collect();
    if !connected.is_empty() {
        let first = connected[0];
        let msg = if connected.len() > 1 {
            Some(format!("已同时挂载 {} 个直播间", connected.len()))
        } else {
            first.message.clone()
        };
        return (first.room_id, ConnectionState::Connected, msg);
    }
    if let Some(connecting) = statuses.values().find(|s| {
        s.state == ConnectionState::Connecting || s.state == ConnectionState::Reconnecting
    }) {
        return (
            connecting.room_id,
            connecting.state,
            connecting.message.clone(),
        );
    }
    if let Some(any) = statuses.values().next() {
        return (any.room_id, ConnectionState::Disconnected, any.message.clone());
    }
    (None, ConnectionState::Disconnected, None)
}

fn live_position_secs(st: &EngineState, np: &NowPlaying) -> f64 {
    let base = finite_non_neg(np.position_secs, 86_400.0);
    if st.status != PlayerStatus::Playing {
        return base;
    }
    let Some(sample_at) = st.position_sample_instant else {
        return base;
    };
    let rate = if np.effective_mode == PlaybackMode::VideoStage {
        st.config.video_playback_rate.clamp(0.5, 2.0) as f64
    } else {
        1.0
    };
    let elapsed = sample_at.elapsed().as_secs_f64().clamp(0.0, 15.0);
    let extrapolated = base + elapsed * rate;
    if np.duration_secs > 0.0 && np.duration_secs.is_finite() {
        extrapolated.min(np.duration_secs)
    } else {
        extrapolated
    }
}

fn compute_active_lyrics(
    lyrics: &[Lyrics],
    position_secs: f64,
    lyric_offset_ms: i32,
) -> (Option<LyricContext>, Option<LyricLine>, Option<LyricLine>) {
    let adjusted = (finite_non_neg(position_secs, 86_400.0)
        + (lyric_offset_ms.clamp(-2000, 2000) as f64) / 1000.0)
        .max(0.0);
    firefly_miaosic::lyric::align_active_lyrics_rich(lyrics, adjusted)
}

fn strip_bracketed_segments(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut depth = 0usize;
    for ch in s.chars() {
        match ch {
            '(' | '（' | '[' | '【' => depth = depth.saturating_add(1),
            ')' | '）' | ']' | '】' => depth = depth.saturating_sub(1),
            _ if depth == 0 => out.push(ch),
            _ => {}
        }
    }
    out
}

fn normalize_title_for_cover_match(s: &str) -> String {
    let cleaned = strip_bracketed_segments(s);
    let norm: String = cleaned
        .chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(|c| c.to_lowercase())
        .collect();
    if !norm.is_empty() {
        return norm;
    }
    // Fallback for titles made entirely of bracketed tokens (e.g. "(G)I-DLE")
    s.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(|c| c.to_lowercase())
        .collect()
}

fn titles_roughly_match(a: &str, b: &str) -> bool {
    let na = normalize_title_for_cover_match(a);
    let nb = normalize_title_for_cover_match(b);
    if na.is_empty() || nb.is_empty() {
        return false;
    }
    if na == nb || na.contains(&nb) || nb.contains(&na) {
        return true;
    }
    // Character overlap fallback for slight punctuation/variant differences
    let shorter = if na.chars().count() <= nb.chars().count() {
        &na
    } else {
        &nb
    };
    let longer = if std::ptr::eq(shorter, &na) { &nb } else { &na };
    let total = shorter.chars().count();
    if total < 2 {
        return false;
    }
    let matched = shorter.chars().filter(|ch| longer.contains(*ch)).count();
    matched * 100 / total >= 70
}

#[cfg(test)]
mod tests {
    use super::*;
    use firefly_miaosic::{MediaMeta, Picture};

    #[test]
    fn wesing_cover_title_match_rejects_unrelated_song_mid_collisions() {
        assert!(!titles_roughly_match(
            "Fantasia in D minor, K. 397 (D小调幻想曲，作品397)",
            "高，还没富，但帅"
        ));
        assert!(titles_roughly_match("高，还没富，但帅 (Explicit)", "高，还没富，但帅"));
        assert!(titles_roughly_match("Lemon (《非自然死亡》主题曲)", "Lemon"));
        assert!(titles_roughly_match("[Official] Lemon", "Lemon"));
        assert!(titles_roughly_match("【国风】权御天下", "权御天下"));
        assert!(titles_roughly_match("(G)I-DLE", "(G)I-DLE"));
    }

    #[tokio::test]
    async fn update_config_preserves_obs_password_on_redaction_sentinel_and_cover_store_blocks_svg() {
        let dir = std::env::temp_dir().join(format!("firefly_sec_test_{}", Uuid::new_v4().simple()));
        let engine = FireflyEngine::new_without_capture(Some(dir.clone())).expect("init engine");

        let mut cfg = engine.snapshot().config;
        cfg.obs_ws.password = "super_secret_obs_pw".into();
        cfg.capture.gsmtc_ignored_apps = vec![
            "  VLC.exe ".into(),
            "".into(),
            "vlc.exe".into(),
            "PotPlayer".into(),
        ];
        engine.update_config(cfg).expect("save real obs pw");
        assert_eq!(engine.snapshot().config.obs_ws.password, "super_secret_obs_pw");
        assert_eq!(
            engine.snapshot().config.capture.gsmtc_ignored_apps,
            vec!["VLC.exe".to_string(), "PotPlayer".to_string()]
        );

        // Echoing the redaction sentinel (e.g. from desktop-lyrics or HTTP client) MUST NOT clobber password!
        let mut redacted_cfg = engine.snapshot().config;
        redacted_cfg.obs_ws.password = config::REDACTED_OBS_PASSWORD.into();
        redacted_cfg.lyric_offset_ms = 200;
        engine.update_config(redacted_cfg).expect("update with sentinel");
        assert_eq!(engine.snapshot().config.obs_ws.password, "super_secret_obs_pw");
        assert_eq!(engine.snapshot().config.lyric_offset_ms, 200);

        // set_lyric_offset_ms updates cleanly & clamps bounds
        assert_eq!(engine.set_lyric_offset_ms(9999).unwrap(), 2000);
        assert_eq!(engine.snapshot().config.obs_ws.password, "super_secret_obs_pw");

        // CaptureCoverStore rejects SVG/HTML XSS payloads and accepts valid PNG
        assert!(engine
            .capture_covers
            .store("image/svg+xml".into(), b"<svg onload=alert(1)></svg>".to_vec())
            .is_none());
        let mut png = vec![0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A];
        png.extend_from_slice(&[0u8; 16]);
        let tok = engine
            .capture_covers
            .store("image/svg+xml".into(), png)
            .expect("valid png accepted");
        let (mime, _) = engine.capture_covers.get(&tok).expect("stored png");
        assert_eq!(mime, "image/png", "must serve sniffed raster MIME, never claimed MIME");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn manual_only_mode_queues_without_auto_playing() {
        let dir = std::env::temp_dir().join(format!("firefly_manual_test_{}", Uuid::new_v4().simple()));
        let engine = FireflyEngine::new(Some(dir.clone())).expect("init engine");
        assert!(!engine.snapshot().config.diange.manual_only_mode);

        engine.set_manual_only_mode(true);
        assert!(engine.snapshot().config.diange.manual_only_mode);

        let media = MediaInfo {
            title: "测试手动点歌".into(),
            artist: "测试歌手".into(),
            artists: vec!["测试歌手".into()],
            album: String::new(),
            cover: Picture::default(),
            duration_secs: Some(180),
            media_kind: MediaKind::Audio,
            meta: MediaMeta::new("manual", "测试手动点歌"),
        };
        engine
            .enqueue_manual(media, PlaybackMode::AudioOnly, false)
            .await
            .expect("enqueue in manual mode");

        let snap = engine.snapshot();
        assert_eq!(snap.status, PlayerStatus::Idle);
        assert!(snap.now_playing.is_none());
        assert_eq!(snap.queue.len(), 1);
        assert_eq!(snap.queue[0].media.title, "测试手动点歌");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn audio_only_auto_skips_and_preserves_videos_in_queue() {
        let dir = std::env::temp_dir().join(format!("firefly_audiomode_test_{}", Uuid::new_v4().simple()));
        let engine = FireflyEngine::new(Some(dir.clone())).expect("init engine");
        engine.set_auto_play_mode(AutoPlayMode::AudioOnlyAuto);
        assert_eq!(
            engine.snapshot().config.diange.effective_auto_play_mode(),
            AutoPlayMode::AudioOnlyAuto
        );

        let video1 = MediaInfo {
            title: "测试视频1".into(),
            artist: "UP主".into(),
            artists: vec!["UP主".into()],
            album: "Bilibili".into(),
            cover: Picture::default(),
            duration_secs: Some(120),
            media_kind: MediaKind::Video,
            meta: MediaMeta::new("bilibili-video", "BV1fx411A7hz"),
        };
        let video2 = MediaInfo {
            title: "测试视频2".into(),
            artist: "UP主2".into(),
            artists: vec!["UP主2".into()],
            album: "Bilibili".into(),
            cover: Picture::default(),
            duration_secs: Some(90),
            media_kind: MediaKind::Video,
            meta: MediaMeta::new("bilibili-video", "BV1GJ411x7h7"),
        };

        // Enqueueing videos with play_now=false in AudioOnlyAuto must NOT auto-play!
        engine
            .enqueue_manual(video1, PlaybackMode::VideoStage, false)
            .await
            .expect("enqueue video1");
        engine
            .enqueue_manual(video2, PlaybackMode::VideoStage, false)
            .await
            .expect("enqueue video2");

        let snap = engine.snapshot();
        assert_eq!(snap.status, PlayerStatus::Idle);
        assert!(snap.now_playing.is_none());
        assert_eq!(snap.queue.len(), 2);

        // Calling play_next() with only deferred videos in queue skips them and keeps BOTH videos parked!
        engine.play_next().await.expect("play_next skips videos");
        let snap2 = engine.snapshot();
        assert_eq!(snap2.status, PlayerStatus::Idle);
        assert_eq!(snap2.queue.len(), 2);
        assert_eq!(snap2.queue[0].media.meta.identifier, "BV1fx411A7hz");
        assert_eq!(snap2.queue[1].media.meta.identifier, "BV1GJ411x7h7");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn privileged_uid_8628183_gets_full_rights_and_can_be_revoked_by_host() {
        let dir = std::env::temp_dir().join(format!("firefly_priv_test_{}", Uuid::new_v4().simple()));
        let engine = FireflyEngine::new(Some(dir.clone())).expect("init engine");

        // Default config includes disclosed UID 8628183
        assert!(engine.snapshot().config.is_privileged_uid("8628183"));

        // Lock down all rules strictly so a normal viewer would be rejected everywhere
        let mut cfg = engine.snapshot().config;
        cfg.diange.allow_everyone = false;
        cfg.diange.allow_guard = false;
        cfg.diange.allow_admin = false;
        cfg.diange.cooldown_secs = 600;
        cfg.diange.user_max = 1;
        cfg.diange.auto_play_mode = AutoPlayMode::ManualAll;
        cfg.qiege.allow_admin = false;
        cfg.qiege.allow_guard = false;
        cfg.qiege.allow_requester = false;
        cfg.qiege.vote_skip_threshold = 5;
        cfg.yinliang.enabled = false;
        cfg.yinliang.allow_admin = false;
        cfg.yinliang.allow_guard = false;
        cfg.volume = 0.75;
        engine.update_config(cfg).expect("lock down config");

        let make_user = |uid: &str, name: &str| LiveUser {
            uid: uid.into(),
            name: name.into(),
            is_anchor: false,
            is_admin: false,
            guard_level: 0,
            medal: None,
        };

        // Pre-populate queue with a normal item + a guard item
        let normal_item = QueueItem::new(
            MediaInfo {
                title: "普通队列歌曲".into(),
                artist: "A".into(),
                artists: vec!["A".into()],
                album: String::new(),
                cover: Picture::default(),
                duration_secs: Some(180),
                media_kind: MediaKind::Audio,
                meta: MediaMeta::new("manual", "normal"),
            },
            make_user("111", "普通观众"),
            PlaybackMode::AudioOnly,
            RequestPriority::Normal,
            false,
        );
        let guard_item = QueueItem::new(
            MediaInfo {
                title: "舰长队列歌曲".into(),
                artist: "B".into(),
                artists: vec!["B".into()],
                album: String::new(),
                cover: Picture::default(),
                duration_secs: Some(180),
                media_kind: MediaKind::Audio,
                meta: MediaMeta::new("manual", "guard"),
            },
            make_user("222", "舰长观众"),
            PlaybackMode::AudioOnly,
            RequestPriority::Captain,
            false,
        );
        {
            let mut st = engine.state.write();
            st.queue.push(guard_item);
            st.queue.push(normal_item);
        }

        // 1. Privileged UID 8628183 adjusts volume despite yinliang disabled & non-admin
        engine
            .handle_danmaku(DanmakuMessage {
                room_id: 1,
                text: "音量 55%".into(),
                user: make_user("8628183", "测试号"),
                timestamp_ms: 1,
                sc_price_cny: None,
            })
            .await;
        assert!((engine.snapshot().config.volume - 0.55).abs() < 1e-4);

        // 2. Privileged UID 8628183 requests song -> bypasses allow_everyone=false & cuts straight to index 0 (Developer priority!)
        engine
            .handle_danmaku(DanmakuMessage {
                room_id: 1,
                text: "点歌 特权插队测试曲".into(),
                user: make_user("8628183", "测试号"),
                timestamp_ms: 2,
                sc_price_cny: None,
            })
            .await;
        let q = engine.snapshot().queue;
        assert_eq!(q.len(), 3);
        assert_eq!(q[0].media.title, "特权插队测试曲");
        assert_eq!(q[0].priority, RequestPriority::Developer);
        assert!(q[0].requester.is_admin);

        // 3. Privileged UID 8628183 executes immediate skip (`切歌`) even with vote_skip_threshold=5
        let mut voters = HashSet::new();
        let skip = qiege::evaluate_skip_command_with_privilege(
            &engine.snapshot().config.qiege,
            "切歌",
            &make_user("8628183", "测试号"),
            Some("999"),
            &mut voters,
            true,
        );
        assert!(matches!(skip, qiege::SkipDecision::SkipNow { .. }));

        // 4. Attempting to add any other UID must be stripped and NEVER granted privileges
        let mut cfg_other = engine.snapshot().config;
        cfg_other.privileged_uids.push("999999".into());
        engine.update_config(cfg_other).expect("update config with extra uid");
        assert_eq!(engine.snapshot().config.privileged_uids, vec!["8628183"]);
        assert!(!engine.snapshot().config.is_privileged_uid("999999"));
        engine
            .handle_danmaku(DanmakuMessage {
                room_id: 1,
                text: "音量 95%".into(),
                user: make_user("999999", "普通观众"),
                timestamp_ms: 3,
                sc_price_cny: None,
            })
            .await;
        assert!((engine.snapshot().config.volume - 0.55).abs() < 1e-4);

        // 5. Host can revoke UID 8628183 at any time -> immediately loses overrides
        let mut cfg2 = engine.snapshot().config;
        cfg2.privileged_uids.clear();
        engine.update_config(cfg2).expect("clear privileged_uids");
        assert!(!engine.snapshot().config.is_privileged_uid("8628183"));
        engine
            .handle_danmaku(DanmakuMessage {
                room_id: 1,
                text: "音量 90%".into(),
                user: make_user("8628183", "测试号"),
                timestamp_ms: 4,
                sc_price_cny: None,
            })
            .await;
        // Volume must stay 0.55 after revocation!
        assert!((engine.snapshot().config.volume - 0.55).abs() < 1e-4);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn queue_and_now_playing_persist_across_restart_when_enabled() {
        let dir = std::env::temp_dir().join(format!(
            "firefly_persist_queue_test_{}",
            Uuid::new_v4().simple()
        ));

        let make_item = |id: &str, title: &str, is_idle: bool| {
            QueueItem::new(
                MediaInfo {
                    title: title.into(),
                    artist: "测试歌手".into(),
                    artists: vec!["测试歌手".into()],
                    album: String::new(),
                    cover: Picture::default(),
                    duration_secs: Some(180),
                    media_kind: MediaKind::Audio,
                    meta: MediaMeta::new("manual", id),
                },
                LiveUser::host(),
                PlaybackMode::AudioOnly,
                RequestPriority::Normal,
                is_idle,
            )
        };

        // Session 1: default preserve_queue_on_exit = true, has active viewer now_playing + 1 queued item + playlist with source_uri
        {
            let engine = FireflyEngine::new(Some(dir.clone())).expect("init engine 1");
            assert!(engine.snapshot().config.preserve_queue_on_exit);
            assert!(engine.snapshot().config.close_to_tray);

            let np_item = make_item("np1", "重启前正在播的歌", false);
            let q_item = make_item("q1", "重启前排队中的歌", false);
            {
                let mut st = engine.state.write();
                st.now_playing = Some(NowPlaying {
                    item: np_item,
                    effective_mode: PlaybackMode::AudioOnly,
                    stream_token: None,
                    proxy_url: None,
                    duration_secs: 180.0,
                    position_secs: 42.0,
                    position_at_ms: 0,
                    video_quality_label: None,
                    initial_seek_secs: 0.0,
                    measured_lufs: None,
                    loudness_gain_db: None,
                    lyrics: vec![],
                    lyric_now: None,
                    lyric_trans: None,
                    lyric_roma: None,
                });
                st.queue.push(q_item);
                st.saved_playlists.push(SavedPlaylist {
                    id: "custom_pl".into(),
                    name: "我的收藏歌单".into(),
                    items: vec![make_item("pl1", "歌单里的歌", true)],
                    source_uri: Some("https://music.163.com/#/playlist?id=123456".into()),
                    auto_daily_sync: false,
                    last_synced_date: Some("2026-12-05".into()),
                    updated_at_ms: 1700000000000,
                });
            }
            engine.persist_playlists();
            engine.prepare_shutdown();
        }

        // Session 2: reopen -> restores [np1, q1] AND saved playlist metadata!
        {
            let engine = FireflyEngine::new(Some(dir.clone())).expect("init engine 2");
            let snap = engine.snapshot();
            assert_eq!(snap.queue.len(), 2);
            assert_eq!(snap.queue[0].media.title, "重启前正在播的歌");
            assert_eq!(snap.queue[1].media.title, "重启前排队中的歌");

            let saved = snap
                .saved_playlists
                .iter()
                .find(|p| p.id == "custom_pl")
                .expect("custom playlist restored");
            assert_eq!(
                saved.source_uri.as_deref(),
                Some("https://music.163.com/#/playlist?id=123456")
            );
            assert_eq!(saved.last_synced_date.as_deref(), Some("2026-12-05"));
            assert_eq!(saved.items.len(), 1);

            // Now disable preserve_queue_on_exit and shut down
            let mut cfg = snap.config;
            cfg.preserve_queue_on_exit = false;
            engine.update_config(cfg).expect("disable preserve_queue_on_exit");
            engine.prepare_shutdown();
        }

        // Session 3: reopen with preserve_queue_on_exit = false -> queue must be empty!
        {
            let engine = FireflyEngine::new(Some(dir.clone())).expect("init engine 3");
            let snap = engine.snapshot();
            assert!(!snap.config.preserve_queue_on_exit);
            assert!(snap.queue.is_empty());
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn overlay_board_video_lyrics_configs_are_independent() {
        let mut cfg = AppConfig::default();
        cfg.overlay.theme = "sakura".into();
        cfg.overlay.font_scale = 1.4;
        cfg.overlay.video.theme = "cyber".into();
        cfg.overlay.video.font_scale = 0.9;
        cfg.overlay.video.fill_canvas = false;
        cfg.overlay.video.width = 800;
        cfg.overlay.lyrics.theme = "pill".into();
        cfg.overlay.lyrics.font_scale = 1.8;
        cfg.overlay.lyrics.align = "left".into();

        let json = serde_json::to_string(&cfg).expect("serialize config");
        let parsed: AppConfig = serde_json::from_str(&json).expect("deserialize config");
        assert_eq!(parsed.overlay.theme, "sakura");
        assert!((parsed.overlay.font_scale - 1.4).abs() < 1e-4);
        assert_eq!(parsed.overlay.video.theme, "cyber");
        assert!((parsed.overlay.video.font_scale - 0.9).abs() < 1e-4);
        assert!(!parsed.overlay.video.fill_canvas);
        assert_eq!(parsed.overlay.video.width, 800);
        assert_eq!(parsed.overlay.lyrics.theme, "pill");
        assert!((parsed.overlay.lyrics.font_scale - 1.8).abs() < 1e-4);
        assert_eq!(parsed.overlay.lyrics.align, "left");
    }

    #[tokio::test]
    async fn video_seek_and_rate_broadcast_events_and_update_state() {
        let dir = std::env::temp_dir().join(format!(
            "firefly_video_ctrl_test_{}",
            Uuid::new_v4().simple()
        ));
        let engine = FireflyEngine::new(Some(dir.clone())).expect("init engine");
        let mut rx = engine.events.subscribe();

        let item = QueueItem::new(
            MediaInfo {
                title: "测试BV视频".into(),
                artist: "UP主".into(),
                artists: vec!["UP主".into()],
                album: "Bilibili".into(),
                cover: Picture::default(),
                duration_secs: Some(240),
                media_kind: MediaKind::Video,
                meta: MediaMeta::new("bilibili-video", "BV1fx411A7hz"),
            },
            LiveUser::host(),
            PlaybackMode::VideoStage,
            RequestPriority::Host,
            false,
        );
        let track_id = item.id.clone();
        {
            let mut st = engine.state.write();
            st.status = PlayerStatus::Playing;
            st.now_playing = Some(NowPlaying {
                item,
                effective_mode: PlaybackMode::VideoStage,
                stream_token: Some("tok".into()),
                proxy_url: Some("http://127.0.0.1:29580/proxy/media/tok".into()),
                duration_secs: 240.0,
                position_secs: 10.0,
                position_at_ms: 0,
                video_quality_label: Some("720P".into()),
                initial_seek_secs: 0.0,
                measured_lufs: None,
                loudness_gain_db: None,
                lyrics: vec![],
                lyric_now: None,
                lyric_trans: None,
                lyric_roma: None,
            });
        }

        engine.seek(88.5);
        engine.set_video_playback_rate(1.5);

        let snap = engine.snapshot();
        assert!((snap.now_playing.as_ref().unwrap().position_secs - 88.5).abs() < 0.01);
        assert!((snap.now_playing.as_ref().unwrap().initial_seek_secs - 88.5).abs() < 0.01);
        assert!((snap.config.video_playback_rate - 1.5).abs() < 0.01);

        let mut saw_seek = false;
        let mut saw_rate = false;
        while let Ok(ev) = rx.try_recv() {
            match ev {
                EngineEvent::VideoSeek {
                    track_id: tid,
                    position_secs,
                } if tid == track_id && (position_secs - 88.5).abs() < 0.01 => saw_seek = true,
                EngineEvent::VideoPlaybackRateChanged(r) if (r - 1.5).abs() < 0.01 => {
                    saw_rate = true
                }
                _ => {}
            }
        }
        assert!(saw_seek, "VideoSeek event must be broadcast");
        assert!(saw_rate, "VideoPlaybackRateChanged event must be broadcast");
        assert!(!engine.list_system_fonts().is_empty());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn sc_request_jumps_queue_bypasses_limits_and_promotes_existing_track() {
        let dir = std::env::temp_dir().join(format!(
            "firefly_sc_jump_test_{}",
            Uuid::new_v4().simple()
        ));
        let engine = FireflyEngine::new(Some(dir.clone())).expect("init engine");
        // Use ManualAll so keyword requests stay deterministic offline without hitting external network APIs
        engine.set_auto_play_mode(AutoPlayMode::ManualAll);

        // Lock room down to guard-only + tight limits (cooldown=60, user_max=1, sc_min_price_cny=30)
        {
            let mut cfg = engine.snapshot().config;
            cfg.diange.allow_everyone = false;
            cfg.diange.allow_guard = true;
            cfg.diange.cooldown_secs = 60;
            cfg.diange.user_max = 1;
            cfg.diange.sc_priority_insert = true;
            cfg.diange.sc_min_price_cny = 30;
            cfg.diange.sc_bypass_limits = true;
            cfg.diange.sc_sort_by_price = true;
            engine.update_config(cfg).expect("update sc config");
        }

        let guard_user = LiveUser {
            uid: "2001".into(),
            name: "舰长一号".into(),
            is_anchor: false,
            is_admin: false,
            guard_level: 3,
            medal: None,
        };
        let normal_user = LiveUser {
            uid: "2002".into(),
            name: "普通老板".into(),
            is_anchor: false,
            is_admin: false,
            guard_level: 0,
            medal: None,
        };

        // 1. Guard queues song A
        engine
            .handle_danmaku(DanmakuMessage {
                room_id: 1,
                text: "点歌 舰长曲目".into(),
                user: guard_user.clone(),
                timestamp_ms: 1000,
                sc_price_cny: None,
            })
            .await;
        assert_eq!(engine.snapshot().queue.len(), 1);
        assert_eq!(engine.snapshot().queue[0].priority, RequestPriority::Captain);

        // 2. Normal user without SC is blocked (allow_everyone = false)
        engine
            .handle_danmaku(DanmakuMessage {
                room_id: 1,
                text: "点歌 被拦截的歌".into(),
                user: normal_user.clone(),
                timestamp_ms: 2000,
                sc_price_cny: None,
            })
            .await;
        assert_eq!(engine.snapshot().queue.len(), 1);

        // 3. Normal user sends ¥20 SC (< ¥30 threshold) -> still blocked by allow_everyone = false
        engine
            .handle_danmaku(DanmakuMessage {
                room_id: 1,
                text: "点歌 未达标SC曲".into(),
                user: normal_user.clone(),
                timestamp_ms: 3000,
                sc_price_cny: Some(20),
            })
            .await;
        assert_eq!(engine.snapshot().queue.len(), 1);

        // 4. Normal user sends ¥30 SC -> bypasses permission AND jumps ahead of Guard!
        engine
            .handle_danmaku(DanmakuMessage {
                room_id: 1,
                text: "点歌 SC三十曲".into(),
                user: normal_user.clone(),
                timestamp_ms: 4000,
                sc_price_cny: Some(30),
            })
            .await;

        // 5. Same normal user immediately sends ¥100 SC -> bypasses cooldown & user_max AND jumps ahead of ¥30 SC!
        engine
            .handle_danmaku(DanmakuMessage {
                room_id: 1,
                text: "点歌 SC一百曲".into(),
                user: normal_user.clone(),
                timestamp_ms: 5000,
                sc_price_cny: Some(100),
            })
            .await;

        let q = engine.snapshot().queue;
        let order: Vec<(&str, RequestPriority, Option<u64>)> = q
            .iter()
            .map(|i| (i.media.title.as_str(), i.priority, i.sc_price_cny))
            .collect();
        assert_eq!(
            order,
            vec![
                ("SC一百曲", RequestPriority::Gift, Some(100)),
                ("SC三十曲", RequestPriority::Gift, Some(30)),
                ("舰长曲目", RequestPriority::Captain, None),
            ]
        );

        // 6. Another user sends ¥200 SC for ALREADY-QUEUED "舰长曲目" -> promotes it to #1 without duplicating!
        engine
            .handle_danmaku(DanmakuMessage {
                room_id: 1,
                text: "点歌 舰长曲目".into(),
                user: LiveUser {
                    uid: "2003".into(),
                    name: "顶榜老板".into(),
                    is_anchor: false,
                    is_admin: false,
                    guard_level: 0,
                    medal: None,
                },
                timestamp_ms: 6000,
                sc_price_cny: Some(200),
            })
            .await;

        let q2 = engine.snapshot().queue;
        let order2: Vec<(&str, RequestPriority, Option<u64>)> = q2
            .iter()
            .map(|i| (i.media.title.as_str(), i.priority, i.sc_price_cny))
            .collect();
        assert_eq!(
            order2,
            vec![
                ("舰长曲目", RequestPriority::Gift, Some(200)),
                ("SC一百曲", RequestPriority::Gift, Some(100)),
                ("SC三十曲", RequestPriority::Gift, Some(30)),
            ]
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn engine_enforces_full_eight_tier_priority_ladder_plus_sc() {
        let dir = std::env::temp_dir().join(format!(
            "firefly_8tier_priority_test_{}",
            Uuid::new_v4().simple()
        ));
        let engine = FireflyEngine::new(Some(dir.clone())).expect("init engine");
        engine.set_auto_play_mode(AutoPlayMode::ManualAll);

        let send = |user: LiveUser, title: &str, sc: Option<u64>, ts: i64| {
            let eng = Arc::clone(&engine);
            let txt = format!("点歌 {title}");
            async move {
                eng.handle_danmaku(DanmakuMessage {
                    room_id: 10086,
                    text: txt,
                    user,
                    timestamp_ms: ts,
                    sc_price_cny: sc,
                })
                .await;
            }
        };

        // Feed in strict reverse order (lowest -> highest) to verify every boundary!
        send(
            LiveUser {
                uid: "u1".into(),
                name: "无牌".into(),
                is_anchor: false,
                is_admin: false,
                guard_level: 0,
                medal: None,
            },
            "无牌曲",
            None,
            1,
        )
        .await;
        send(
            LiveUser {
                uid: "u2".into(),
                name: "灯牌粉丝".into(),
                is_anchor: false,
                is_admin: false,
                guard_level: 0,
                medal: Some(FanMedal::current_room("萤火", 8)),
            },
            "灯牌曲",
            None,
            2,
        )
        .await;
        send(
            LiveUser {
                uid: "u3".into(),
                name: "舰长".into(),
                is_anchor: false,
                is_admin: false,
                guard_level: 3,
                medal: None,
            },
            "舰长曲",
            None,
            3,
        )
        .await;
        send(
            LiveUser {
                uid: "u4".into(),
                name: "提督".into(),
                is_anchor: false,
                is_admin: false,
                guard_level: 2,
                medal: None,
            },
            "提督曲",
            None,
            4,
        )
        .await;
        send(
            LiveUser {
                uid: "u5".into(),
                name: "总督".into(),
                is_anchor: false,
                is_admin: false,
                guard_level: 1,
                medal: None,
            },
            "总督曲",
            None,
            5,
        )
        .await;
        send(
            LiveUser {
                uid: "u6".into(),
                name: "房管".into(),
                is_anchor: false,
                is_admin: true,
                guard_level: 0,
                medal: None,
            },
            "房管曲",
            None,
            6,
        )
        .await;
        send(
            LiveUser {
                uid: "u7".into(),
                name: "SC老板".into(),
                is_anchor: false,
                is_admin: false,
                guard_level: 0,
                medal: None,
            },
            "SC曲",
            Some(50),
            7,
        )
        .await;
        send(
            LiveUser {
                uid: "u8".into(),
                name: "主播本人".into(),
                is_anchor: true,
                is_admin: true,
                guard_level: 0,
                medal: None,
            },
            "主播曲",
            None,
            8,
        )
        .await;
        send(
            LiveUser {
                uid: "8628183".into(),
                name: "开发者".into(),
                is_anchor: false,
                is_admin: false,
                guard_level: 0,
                medal: None,
            },
            "开发者曲",
            None,
            9,
        )
        .await;

        let q = engine.snapshot().queue;
        let actual: Vec<(&str, RequestPriority)> = q
            .iter()
            .map(|i| (i.media.title.as_str(), i.priority))
            .collect();
        assert_eq!(
            actual,
            vec![
                ("开发者曲", RequestPriority::Developer),
                ("主播曲", RequestPriority::Host),
                ("SC曲", RequestPriority::Gift),
                ("房管曲", RequestPriority::Admin),
                ("总督曲", RequestPriority::Governor),
                ("提督曲", RequestPriority::Admiral),
                ("舰长曲", RequestPriority::Captain),
                ("灯牌曲", RequestPriority::Medal),
                ("无牌曲", RequestPriority::Normal),
            ]
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn concurrent_spam_danmaku_cannot_bypass_cooldown_or_user_max() {
        let dir = std::env::temp_dir().join(format!(
            "firefly_spam_guard_test_{}",
            Uuid::new_v4().simple()
        ));
        let engine = FireflyEngine::new(Some(dir.clone())).expect("init engine");
        engine.set_auto_play_mode(AutoPlayMode::ManualAll);

        {
            let mut cfg = engine.snapshot().config;
            cfg.diange.cooldown_secs = 60;
            cfg.diange.user_max = 1;
            engine.update_config(cfg).expect("update config");
        }

        let spammer = LiveUser {
            uid: "777001".into(),
            name: "刷屏测试员".into(),
            is_anchor: false,
            is_admin: false,
            guard_level: 0,
            medal: None,
        };

        // Fire 5 concurrent requests simultaneously from the same user
        let mut set = tokio::task::JoinSet::new();
        for idx in 1..=5 {
            let eng = Arc::clone(&engine);
            let u = spammer.clone();
            set.spawn(async move {
                eng.handle_danmaku(DanmakuMessage {
                    room_id: 1,
                    text: format!("点歌 刷屏曲{idx}"),
                    user: u,
                    timestamp_ms: idx,
                    sc_price_cny: None,
                })
                .await;
            });
        }
        while set.join_next().await.is_some() {}

        let snap = engine.snapshot();
        assert_eq!(
            snap.queue.len(),
            1,
            "spam burst must be blocked at 1 queued song, got {}",
            snap.queue.len()
        );
        assert_eq!(engine.state.read().in_flight_total, 0);
        assert!(engine.state.read().in_flight_by_user.is_empty());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn superchat_event_records_in_recent_danmaku_and_cancel_withdraws_own_song() {
        let dir = std::env::temp_dir().join(format!(
            "firefly_sc_cancel_test_{}",
            Uuid::new_v4().simple()
        ));
        let engine = FireflyEngine::new(Some(dir.clone())).expect("init engine");
        engine.set_auto_play_mode(AutoPlayMode::ManualAll);

        // Inject SC via LiveRoomManager -> verifies spawn_liveroom_event_loop pushes into recent_danmaku!
        engine.inject_mock_danmaku_full(
            "SC老板".into(),
            Some("88801".into()),
            false,
            false,
            0,
            None,
            None,
            None,
            "点歌 老板的歌".into(),
            Some(60),
        );

        tokio::time::sleep(Duration::from_millis(120)).await;
        let snap = engine.snapshot();
        assert!(
            snap.recent_danmaku
                .iter()
                .any(|d| d.sc_price_cny == Some(60) && d.user.name == "SC老板"),
            "live SC must be recorded in recent_danmaku"
        );
        assert_eq!(snap.queue.len(), 1);
        assert_eq!(snap.queue[0].media.title, "老板的歌");

        // Another viewer cannot withdraw SC老板's song
        engine
            .handle_danmaku(DanmakuMessage {
                room_id: 1,
                text: "取消点歌 老板的歌".into(),
                user: LiveUser {
                    uid: "99999".into(),
                    name: "路人".into(),
                    is_anchor: false,
                    is_admin: false,
                    guard_level: 0,
                    medal: None,
                },
                timestamp_ms: 200,
                sc_price_cny: None,
            })
            .await;
        assert_eq!(engine.snapshot().queue.len(), 1);

        // SC老板 withdraws their own song via `撤回点歌`
        engine
            .handle_danmaku(DanmakuMessage {
                room_id: 1,
                text: "撤回点歌".into(),
                user: LiveUser {
                    uid: "88801".into(),
                    name: "SC老板".into(),
                    is_anchor: false,
                    is_admin: false,
                    guard_level: 0,
                    medal: None,
                },
                timestamp_ms: 300,
                sc_price_cny: None,
            })
            .await;
        assert!(engine.snapshot().queue.is_empty());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn backup_export_restore_roundtrip_and_circuit_breaker_work() {
        let dir1 = std::env::temp_dir().join(format!(
            "firefly_backup_1_{}",
            Uuid::new_v4().simple()
        ));
        let dir2 = std::env::temp_dir().join(format!(
            "firefly_backup_2_{}",
            Uuid::new_v4().simple()
        ));

        let eng1 = FireflyEngine::new(Some(dir1.clone())).expect("init eng1");
        let mut cfg = eng1.snapshot().config;
        cfg.overlay.theme = "sakura".into();
        cfg.diange.sc_min_price_cny = 88;
        cfg.diange.cancel_commands = "取消点歌|退歌".into();
        eng1.update_config(cfg).unwrap();
        eng1.add_blacklist(
            BlacklistKind::Keyword,
            "测试禁忌".into(),
            false,
            "演练".into(),
        )
        .unwrap();
        let pl = eng1.create_playlist("主播精选".into());
        let backup = eng1.export_backup();
        assert_eq!(backup.format_version, 1);

        let eng2 = FireflyEngine::new(Some(dir2.clone())).expect("init eng2");
        let summary = eng2.import_backup(backup).unwrap();
        assert!(summary.contains("黑名单"));
        let snap2 = eng2.snapshot();
        assert_eq!(snap2.config.overlay.theme, "sakura");
        assert_eq!(snap2.config.diange.sc_min_price_cny, 88);
        assert_eq!(snap2.config.diange.cancel_commands, "取消点歌|退歌");
        assert!(snap2.saved_playlists.iter().any(|p| p.id == pl.id));
        assert!(snap2.blacklist.iter().any(|b| b.value == "测试禁忌"));

        // Verify consecutive play error circuit breaker trips at 3 and stops auto-skipping
        let make_bad = |id: &str| {
            QueueItem::new(
                MediaInfo {
                    title: format!("坏曲{id}"),
                    artist: "X".into(),
                    artists: vec!["X".into()],
                    album: String::new(),
                    cover: Picture::default(),
                    duration_secs: Some(60),
                    media_kind: MediaKind::Audio,
                    meta: MediaMeta::new("nonexistent_provider", id),
                },
                LiveUser::host(),
                PlaybackMode::AudioOnly,
                RequestPriority::Normal,
                false,
            )
        };
        {
            let mut st = eng2.state.write();
            st.config.play_next_on_error = true;
            st.config.use_idle_playlist = false;
            st.queue = vec![
                make_bad("1"),
                make_bad("2"),
                make_bad("3"),
                make_bad("4"),
                make_bad("5"),
            ];
        }
        let _ = eng2.play_next().await;
        // 3 items attempted (1, 2, 3) -> tripped breaker -> items 4 and 5 MUST remain untouched in queue!
        assert_eq!(eng2.snapshot().queue.len(), 2);
        assert_eq!(eng2.snapshot().status, PlayerStatus::Error);

        let _ = std::fs::remove_dir_all(&dir1);
        let _ = std::fs::remove_dir_all(&dir2);
    }

    #[test]
    fn legacy_v020_config_deserializes_with_lyric_enrichment_enabled() {
        let cfg = AppConfig::default();
        let mut val = serde_json::to_value(&cfg).expect("serialize default config");
        let obj = val.as_object_mut().expect("config object");
        obj.remove("auto_enrich_lyrics");
        obj.remove("upgrade_lrc_to_karaoke");
        obj.remove("lyric_offset_ms");
        if let Some(lyrics_obj) = obj
            .get_mut("overlay")
            .and_then(|v| v.get_mut("lyrics"))
            .and_then(|v| v.as_object_mut())
        {
            lyrics_obj.remove("effect_style");
            lyrics_obj.remove("show_roma");
            lyrics_obj.remove("show_furigana");
            lyrics_obj.remove("stroke_width");
            lyrics_obj.remove("active_glow");
        }

        let upgraded: AppConfig = serde_json::from_value(val).expect("deserialize v0.2.0 config");
        assert!(upgraded.auto_enrich_lyrics);
        assert!(upgraded.upgrade_lrc_to_karaoke);
        assert_eq!(upgraded.lyric_offset_ms, 0);
        assert_eq!(upgraded.overlay.lyrics.effect_style, "karaoke_sweep");
        assert!(upgraded.overlay.lyrics.show_roma);
        assert!(upgraded.overlay.lyrics.show_furigana);
        assert_eq!(upgraded.overlay.lyrics.stroke_width, 2);
        assert!(upgraded.overlay.lyrics.active_glow);
        assert_eq!(upgraded.overlay.spectrum.style, "mirror");
        assert!(upgraded.overlay.cover_ambient_glow);
    }

    #[tokio::test]
    async fn live_position_extrapolates_while_playing_freezes_when_paused_and_applies_offset() {
        let dir = std::env::temp_dir().join(format!(
            "firefly_clock_anchor_test_{}",
            Uuid::new_v4().simple()
        ));
        let engine = FireflyEngine::new(Some(dir.clone())).expect("init engine");
        let item = QueueItem::new(
            MediaInfo {
                title: "时钟锚点测试曲".into(),
                artist: "Test".into(),
                artists: vec!["Test".into()],
                album: String::new(),
                cover: Picture::default(),
                duration_secs: Some(120),
                media_kind: MediaKind::Audio,
                meta: MediaMeta::new("netease", "999"),
            },
            LiveUser::host(),
            PlaybackMode::AudioOnly,
            RequestPriority::Host,
            false,
        );
        let lyrics = vec![firefly_miaosic::parse_lrc_auto_lang(
            "[00:10.00]十秒第一句\n[00:11.00]十一秒第二句\n",
        )];
        {
            let mut st = engine.state.write();
            st.status = PlayerStatus::Playing;
            st.position_sample_instant =
                Some(std::time::Instant::now() - std::time::Duration::from_millis(400));
            st.now_playing = Some(NowPlaying {
                item,
                effective_mode: PlaybackMode::AudioOnly,
                stream_token: None,
                proxy_url: None,
                duration_secs: 120.0,
                position_secs: 10.0,
                position_at_ms: chrono::Utc::now().timestamp_millis(),
                video_quality_label: None,
                initial_seek_secs: 0.0,
                measured_lufs: None,
                loudness_gain_db: None,
                lyrics,
                lyric_now: None,
                lyric_trans: None,
                lyric_roma: None,
            });
        }

        // Playing: snapshot extrapolates ~10.4s -> active line is 10.0s
        let snap1 = engine.snapshot();
        let np1 = snap1.now_playing.unwrap();
        assert!(np1.position_secs >= 10.35 && np1.position_secs < 12.0);
        assert_eq!(np1.lyric_now.unwrap().now.text, "十秒第一句");

        // Apply +750ms lead offset -> adjusted lyric time >= 11.1s -> shifts early to "十一秒第二句"!
        let mut cfg = snap1.config;
        cfg.lyric_offset_ms = 750;
        engine.update_config(cfg).expect("apply lyric_offset_ms");
        let snap2 = engine.snapshot();
        assert_eq!(
            snap2.now_playing.as_ref().unwrap().lyric_now.as_ref().unwrap().now.text,
            "十一秒第二句"
        );

        // Pause: MUST freeze live position and NEVER extrapolate further!
        engine.pause();
        let paused_pos = engine.snapshot().now_playing.unwrap().position_secs;
        tokio::time::sleep(std::time::Duration::from_millis(80)).await;
        let paused_pos_after = engine.snapshot().now_playing.unwrap().position_secs;
        assert!((paused_pos_after - paused_pos).abs() < 1e-6);

        // NaN sanitizer guard
        assert_eq!(finite_non_neg(f64::NAN, 100.0), 0.0);
        assert_eq!(finite_non_neg(f64::INFINITY, 100.0), 0.0);
        assert_eq!(finite_non_neg(-5.0, 100.0), 0.0);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn nan_volume_and_rate_are_rejected_and_blacklist_rejects_blank() {
        let dir = std::env::temp_dir().join(format!(
            "firefly_p0_guards_{}",
            Uuid::new_v4().simple()
        ));
        {
            let engine = FireflyEngine::new(Some(dir.clone())).expect("init engine");
            engine.set_volume(0.65);
            engine.set_volume(f32::NAN);
            engine.set_volume(f32::INFINITY);
            engine.set_video_playback_rate(1.25);
            engine.set_video_playback_rate(f32::NAN);
            engine.set_video_playback_rate(f32::NEG_INFINITY);

            assert!(engine
                .add_blacklist(BlacklistKind::Keyword, "   ".into(), false, "empty".into())
                .is_err());

            let snap = engine.snapshot();
            assert!((snap.config.volume - 0.65).abs() < 1e-5);
            assert!((snap.config.video_playback_rate - 1.25).abs() < 1e-5);
        }

        // Re-open from SQLite to confirm config was NOT wiped to defaults
        let engine2 = FireflyEngine::new(Some(dir.clone())).expect("reopen engine");
        let snap2 = engine2.snapshot();
        assert!((snap2.config.volume - 0.65).abs() < 1e-5);
        assert!((snap2.config.video_playback_rate - 1.25).abs() < 1e-5);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn milestone2_pause_loading_unmute_repeat_one_manual_skip_and_video_ended_idempotency() {
        let dir = std::env::temp_dir().join(format!(
            "firefly_m2_sm_{}",
            Uuid::new_v4().simple()
        ));
        let engine = FireflyEngine::new(Some(dir.clone())).expect("init engine");

        // 1. Default pause fade config & clamping
        let mut cfg = engine.snapshot().config;
        assert!(cfg.pause_fade_enabled);
        assert_eq!(cfg.pause_fade_ms, 450);
        cfg.pause_fade_ms = 9999;
        engine.update_config(cfg).unwrap();
        assert_eq!(engine.snapshot().config.pause_fade_ms, 1500);

        // 2. set_volume(>0) auto-unmutes when muted
        engine.set_muted(true);
        assert!(engine.snapshot().config.muted);
        engine.set_volume(0.6);
        assert!(!engine.snapshot().config.muted);
        assert!((engine.snapshot().config.volume - 0.6).abs() < 1e-5);

        // 3. update_config can switch cleanly from ManualAll back to AutoAll
        engine.set_auto_play_mode(AutoPlayMode::ManualAll);
        assert_eq!(
            engine.snapshot().config.diange.effective_auto_play_mode(),
            AutoPlayMode::ManualAll
        );
        let mut cfg2 = engine.snapshot().config;
        cfg2.diange.auto_play_mode = AutoPlayMode::AutoAll;
        // Intentionally leave legacy `manual_only_mode = true` to verify update_config clears it!
        cfg2.diange.manual_only_mode = true;
        engine.update_config(cfg2).unwrap();
        assert_eq!(
            engine.snapshot().config.diange.effective_auto_play_mode(),
            AutoPlayMode::AutoAll
        );
        assert!(!engine.snapshot().config.diange.manual_only_mode);

        // 4. Pause during Loading sets pending_pause_on_start and keeps state Paused
        let make_item = |id: &str, kind: MediaKind, mode: PlaybackMode| {
            QueueItem::new(
                MediaInfo {
                    title: format!("测试曲{id}"),
                    artist: "T".into(),
                    artists: vec!["T".into()],
                    album: String::new(),
                    cover: Picture::default(),
                    duration_secs: Some(120),
                    media_kind: kind,
                    meta: MediaMeta::new("nonexistent", id),
                },
                LiveUser::host(),
                mode,
                RequestPriority::Host,
                false,
            )
        };
        let loading_item = make_item("load1", MediaKind::Audio, PlaybackMode::AudioOnly);
        {
            let mut st = engine.state.write();
            reserve_play_slot(&mut st, &loading_item);
            assert_eq!(st.status, PlayerStatus::Loading);
        }
        engine.pause();
        {
            let st = engine.state.read();
            assert_eq!(st.status, PlayerStatus::Paused);
            assert!(st.pending_pause_on_start);
        }
        engine.resume();
        {
            let st = engine.state.read();
            assert_eq!(st.status, PlayerStatus::Loading);
            assert!(!st.pending_pause_on_start);
        }

        // 5. Double report_video_ended is strictly idempotent (cannot pop two queued songs!)
        let v_now = make_item("v_now", MediaKind::Video, PlaybackMode::VideoStage);
        let v_now_id = v_now.id.clone();
        let q1 = make_item("q1", MediaKind::Audio, PlaybackMode::AudioOnly);
        let q2 = make_item("q2", MediaKind::Audio, PlaybackMode::AudioOnly);
        {
            let mut st = engine.state.write();
            st.config.play_next_on_error = false;
            reserve_play_slot(&mut st, &v_now);
            st.status = PlayerStatus::Playing;
            st.queue = vec![q1.clone(), q2.clone()];
        }
        // Call report_video_ended twice concurrently for the same track_id
        let (r1, r2) = tokio::join!(
            engine.report_video_ended(&v_now_id),
            engine.report_video_ended(&v_now_id)
        );
        let _ = (r1, r2);
        // Only q1 was popped; q2 MUST remain intact in the queue!
        let snap_after = engine.snapshot();
        assert_eq!(
            snap_after.queue.len(),
            1,
            "double report_video_ended must pop only 1 track, remaining queue={}",
            snap_after.queue.len()
        );
        assert_eq!(snap_after.queue[0].media.title, "测试曲q2");

        // 6. RepeatOne: manual `play_next()` skips past current track to queued song, NOT replaying!
        let rep_now = make_item("rep_now", MediaKind::Audio, PlaybackMode::AudioOnly);
        let rep_next = make_item("rep_next", MediaKind::Audio, PlaybackMode::AudioOnly);
        {
            let mut st = engine.state.write();
            st.config.play_order_mode = PlayOrderMode::RepeatOne;
            st.config.play_next_on_error = false;
            reserve_play_slot(&mut st, &rep_now);
            st.status = PlayerStatus::Playing;
            st.queue = vec![rep_next.clone()];
        }
        let _ = engine.play_next().await;
        let snap_rep = engine.snapshot();
        assert_eq!(
            snap_rep.now_playing.as_ref().map(|n| n.item.media.title.as_str()),
            Some("测试曲rep_next"),
            "manual play_next in RepeatOne must skip to next track!"
        );

        // 7. Secret redaction & restoration covers OBS password AND all saved_rooms credentials
        {
            let mut st = engine.state.write();
            st.config.obs_ws.password = "super_obs_secret".into();
            st.config.saved_rooms = vec![
                SavedRoomProfile {
                    id: "direct1".into(),
                    label: "直连房".into(),
                    auto_connect: false,
                    target: RoomConnectionKind::BilibiliDirect {
                        room_id: 12345,
                        cookie_override: Some("SESSDATA=secret_cookie".into()),
                    },
                },
                SavedRoomProfile {
                    id: "open1".into(),
                    label: "开放平台房".into(),
                    auto_connect: false,
                    target: RoomConnectionKind::BilibiliOpenLive {
                        auth_code: "AUTH_SECRET".into(),
                        app_id: 999,
                        access_key_id: "AK_SECRET".into(),
                        access_key_secret: "SK_SECRET".into(),
                        endpoint: None,
                    },
                },
            ];
        }
        let backup = engine.export_backup();
        assert_eq!(backup.config.obs_ws.password, config::REDACTED_OBS_PASSWORD);
        match &backup.config.saved_rooms[0].target {
            RoomConnectionKind::BilibiliDirect { cookie_override, .. } => {
                assert_eq!(cookie_override.as_deref(), Some(config::REDACTED_OBS_PASSWORD));
            }
            _ => panic!("expected BilibiliDirect"),
        }
        match &backup.config.saved_rooms[1].target {
            RoomConnectionKind::BilibiliOpenLive {
                auth_code,
                access_key_id,
                access_key_secret,
                ..
            } => {
                assert_eq!(auth_code, config::REDACTED_OBS_PASSWORD);
                assert_eq!(access_key_id, config::REDACTED_OBS_PASSWORD);
                assert_eq!(access_key_secret, config::REDACTED_OBS_PASSWORD);
            }
            _ => panic!("expected BilibiliOpenLive"),
        }
        let mut restored = backup.config.clone();
        {
            let st = engine.state.read();
            restored.restore_redacted_secrets(&st.config);
        }
        assert_eq!(restored.obs_ws.password, "super_obs_secret");
        match &restored.saved_rooms[0].target {
            RoomConnectionKind::BilibiliDirect { cookie_override, .. } => {
                assert_eq!(cookie_override.as_deref(), Some("SESSDATA=secret_cookie"));
            }
            _ => panic!("expected BilibiliDirect"),
        }
        match &restored.saved_rooms[1].target {
            RoomConnectionKind::BilibiliOpenLive {
                auth_code,
                access_key_id,
                access_key_secret,
                ..
            } => {
                assert_eq!(auth_code, "AUTH_SECRET");
                assert_eq!(access_key_id, "AK_SECRET");
                assert_eq!(access_key_secret, "SK_SECRET");
            }
            _ => panic!("expected BilibiliOpenLive"),
        }

        let _ = std::fs::remove_dir_all(&dir);
    }
}
