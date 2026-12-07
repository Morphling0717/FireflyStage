use crate::config::{AppConfig, AudioBackendKind};
use crate::updater::UpdateCheckResult;
use firefly_capture::CaptureSourceStatus;
use firefly_liveroom::{ConnectionState, DanmakuMessage, LiveUser, RoomStatusInfo};
use firefly_miaosic::{LyricContext, LyricLine, Lyrics, MediaInfo};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Active stage source family selected by `StageRouter`.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum StageSourceKind {
    #[default]
    Internal,
    WeSing,
    Gsmtc,
}

/// Stage routing phase for the active output view.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum StageRoutingState {
    #[default]
    Idle,
    Active,
    Holding {
        remaining_ms: u64,
    },
}

/// Unified stage payload driving OBS (`?widget=lyrics` / `?widget=spectrum` / `?widget=board`)
/// and the Tauri desktop teleprompter regardless of whether playback comes from FireflyStage,
/// WeSing, or a WinRT GSMTC external player.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StageOutputView {
    pub source: StageSourceKind,
    pub source_id: String,
    pub source_label: String,
    pub routing_state: StageRoutingState,
    pub status: PlayerStatus,
    /// FNV-1a 64-bit hex fingerprint for anti-flicker deduplication
    pub track_key: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub cover_url: String,
    #[serde(default)]
    pub requester_name: Option<String>,
    pub duration_secs: f64,
    pub position_secs: f64,
    #[serde(default)]
    pub position_at_ms: i64,
    #[serde(default = "default_stage_rate")]
    pub playback_rate: f32,
    #[serde(default)]
    pub lyrics: Vec<Lyrics>,
    #[serde(default)]
    pub lyric_now: Option<LyricContext>,
    #[serde(default)]
    pub lyric_trans: Option<LyricLine>,
    #[serde(default)]
    pub lyric_roma: Option<LyricLine>,
    #[serde(default)]
    pub audio_pid: Option<u32>,
}

fn default_stage_rate() -> f32 {
    1.0
}

/// Live external capture & stage router status summary surfaced in the desktop control plane.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CaptureOverview {
    pub active_source: StageSourceKind,
    pub active_source_id: String,
    pub active_source_label: String,
    pub routing_state: StageRoutingState,
    pub internal_ducked_by_prior: bool,
    /// True whenever internal BGM is auto-paused for EITHER WeSing (Prior) OR an external GSMTC player
    #[serde(default)]
    pub internal_ducked_by_external: bool,
    /// Friendly label of the external player that currently holds BGM ducking (e.g. "全民K歌", "Spotify")
    #[serde(default)]
    pub ducked_by_label: Option<String>,
    pub wasapi_helper_active: bool,
    #[serde(default)]
    pub wasapi_helper_pid: Option<u32>,
    #[serde(default)]
    pub sources: Vec<CaptureSourceStatus>,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PlaybackMode {
    #[default]
    AudioOnly,
    VideoStage,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum RequestPriority {
    /// 无粉丝牌用户
    #[default]
    Normal = 0,
    /// 粉丝团灯牌粉丝（本直播间已点亮粉丝牌）
    Medal = 10,
    /// 舰长（兼容旧版序列化值 `"guard"`）
    #[serde(alias = "guard")]
    Captain = 20,
    /// 提督
    Admiral = 30,
    /// 总督
    Governor = 40,
    /// 房管
    Admin = 50,
    /// SC 醒目留言付费插队
    Gift = 60,
    /// 主播
    Host = 70,
    /// 开发者
    Developer = 80,
}

impl RequestPriority {
    pub fn label(self) -> &'static str {
        match self {
            Self::Developer => "开发者",
            Self::Host => "主播",
            Self::Gift => "SC 插队",
            Self::Admin => "房管",
            Self::Governor => "总督",
            Self::Admiral => "提督",
            Self::Captain => "舰长",
            Self::Medal => "灯牌粉丝",
            Self::Normal => "普通观众",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QueueItem {
    pub id: String,
    pub media: MediaInfo,
    pub requester: LiveUser,
    pub playback_mode: PlaybackMode,
    pub priority: RequestPriority,
    pub requested_at_ms: i64,
    pub is_idle: bool,
    /// SuperChat amount in CNY when requested / promoted via SC priority jump.
    #[serde(default)]
    pub sc_price_cny: Option<u64>,
}

impl QueueItem {
    pub fn new(
        media: MediaInfo,
        requester: LiveUser,
        playback_mode: PlaybackMode,
        priority: RequestPriority,
        is_idle: bool,
    ) -> Self {
        Self {
            id: Uuid::new_v4().to_string(),
            media,
            requester,
            playback_mode,
            priority,
            requested_at_ms: chrono::Utc::now().timestamp_millis(),
            is_idle,
            sc_price_cny: None,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum BlacklistKind {
    Keyword,
    Title,
    UserUid,
    Bvid,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BlacklistEntry {
    pub id: String,
    pub kind: BlacklistKind,
    pub value: String,
    pub exact: bool,
    pub reason: String,
}

impl BlacklistEntry {
    pub fn new(kind: BlacklistKind, value: impl Into<String>, exact: bool, reason: impl Into<String>) -> Self {
        Self {
            id: Uuid::new_v4().to_string(),
            kind,
            value: value.into(),
            exact,
            reason: reason.into(),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PlayerStatus {
    #[default]
    Idle,
    Loading,
    Playing,
    Paused,
    Error,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NowPlaying {
    pub item: QueueItem,
    /// Effective playback mode after applying host `global_video_enabled` switch
    pub effective_mode: PlaybackMode,
    /// Local proxy token registered in MediaProxyRegistry
    pub stream_token: Option<String>,
    /// Local HTTP URL (`http://127.0.0.1:{port}/proxy/media/{token}`) playable in OBS & backstage preview
    pub proxy_url: Option<String>,
    pub duration_secs: f64,
    pub position_secs: f64,
    /// Server epoch timestamp (ms) when `position_secs` was last sampled/extrapolated
    #[serde(default)]
    pub position_at_ms: i64,
    /// Actual resolved Bilibili video quality label (e.g. "1080P", "720P", "480P", "360P")
    #[serde(default)]
    pub video_quality_label: Option<String>,
    /// Target resume timestamp when a video element mounts (used by quality switches / seeks)
    #[serde(default)]
    pub initial_seek_secs: f64,
    #[serde(default)]
    pub measured_lufs: Option<f32>,
    #[serde(default)]
    pub loudness_gain_db: Option<f32>,
    pub lyrics: Vec<Lyrics>,
    pub lyric_now: Option<LyricContext>,
    pub lyric_trans: Option<LyricLine>,
    #[serde(default)]
    pub lyric_roma: Option<LyricLine>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToastNotice {
    pub id: String,
    /// "info" | "success" | "warning" | "error"
    pub level: String,
    pub title: String,
    pub detail: String,
    pub timestamp_ms: i64,
}

impl ToastNotice {
    pub fn new(level: &str, title: impl Into<String>, detail: impl Into<String>) -> Self {
        Self {
            id: Uuid::new_v4().to_string(),
            level: level.to_string(),
            title: title.into(),
            detail: detail.into(),
            timestamp_ms: chrono::Utc::now().timestamp_millis(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SavedPlaylist {
    pub id: String,
    pub name: String,
    pub items: Vec<QueueItem>,
    /// Original playlist URL / source identifier for one-click sync/refresh
    #[serde(default)]
    pub source_uri: Option<String>,
    /// Whether this playlist refreshes automatically every calendar day (e.g. NetEase Daily Recommend)
    #[serde(default)]
    pub auto_daily_sync: bool,
    /// Last synced local date (`YYYY-MM-DD`)
    #[serde(default)]
    pub last_synced_date: Option<String>,
    /// Last updated timestamp (epoch ms)
    #[serde(default)]
    pub updated_at_ms: i64,
}

impl SavedPlaylist {
    pub fn new(id: impl Into<String>, name: impl Into<String>, items: Vec<QueueItem>) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            items,
            source_uri: None,
            auto_daily_sync: false,
            last_synced_date: None,
            updated_at_ms: chrono::Utc::now().timestamp_millis(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StageSnapshot {
    pub status: PlayerStatus,
    pub now_playing: Option<NowPlaying>,
    pub queue: Vec<QueueItem>,
    pub idle_playlist: Vec<QueueItem>,
    pub saved_playlists: Vec<SavedPlaylist>,
    pub active_playlist_id: String,
    pub history: Vec<QueueItem>,
    pub blacklist: Vec<BlacklistEntry>,
    pub recent_danmaku: Vec<DanmakuMessage>,
    pub room_id: Option<u64>,
    pub room_state: ConnectionState,
    pub room_message: Option<String>,
    /// Concurrent mounted rooms (Direct WSS & OpenBLive)
    #[serde(default)]
    pub rooms: Vec<RoomStatusInfo>,
    /// Currently active audio backend in use
    #[serde(default)]
    pub active_audio_backend: AudioBackendKind,
    #[serde(default)]
    pub last_update_check: Option<UpdateCheckResult>,
    pub vote_skip_count: usize,
    /// Unified auto-routed stage output (Prior WeSing > Normal Internal / GSMTC)
    #[serde(default)]
    pub stage_output: Option<StageOutputView>,
    /// Dedicated WeSing stage output for OBS `?source=wesing`
    #[serde(default)]
    pub wesing_output: Option<StageOutputView>,
    /// Live capture collectors & StageRouter status overview
    #[serde(default)]
    pub capture: CaptureOverview,
    pub config: AppConfig,
}

/// Portable JSON backup bundle for host configuration, playlists, and blacklist.
/// Deliberately excludes login Cookies / provider sessions so backup files stay safe to store or share.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FireflyBackupBundle {
    #[serde(default = "default_backup_version")]
    pub format_version: u32,
    #[serde(default)]
    pub app_version: String,
    #[serde(default)]
    pub exported_at_ms: i64,
    pub config: AppConfig,
    #[serde(default)]
    pub saved_playlists: Vec<SavedPlaylist>,
    #[serde(default)]
    pub blacklist: Vec<BlacklistEntry>,
}

fn default_backup_version() -> u32 {
    1
}
