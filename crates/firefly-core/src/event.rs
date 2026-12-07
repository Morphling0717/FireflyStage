use crate::config::AppConfig;
use crate::model::{
    CaptureOverview, NowPlaying, PlayerStatus, QueueItem, StageOutputView, StageSnapshot,
    StageSourceKind, ToastNotice,
};
use crate::updater::UpdateCheckResult;
use firefly_liveroom::{ConnectionState, DanmakuMessage, RoomStatusInfo};
use firefly_miaosic::{LyricContext, LyricLine};
use serde::{Deserialize, Serialize};
use tokio::sync::broadcast;

fn default_playback_rate() -> f32 {
    1.0
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "event", content = "data", rename_all = "snake_case")]
pub enum EngineEvent {
    Snapshot(StageSnapshot),
    StatusChanged(PlayerStatus),
    NowPlayingChanged(Option<NowPlaying>),
    ProgressTick {
        position_secs: f64,
        duration_secs: f64,
        lyric_now: Option<LyricContext>,
        lyric_trans: Option<LyricLine>,
        #[serde(default)]
        lyric_roma: Option<LyricLine>,
        #[serde(default)]
        server_ts_ms: i64,
        #[serde(default)]
        is_paused: bool,
        #[serde(default = "default_playback_rate")]
        playback_rate: f32,
    },
    QueueUpdated(Vec<QueueItem>),
    DanmakuReceived(DanmakuMessage),
    RoomStatusChanged {
        room_id: Option<u64>,
        state: ConnectionState,
        message: Option<String>,
    },
    RoomsUpdated(Vec<RoomStatusInfo>),
    ConfigUpdated(AppConfig),
    UpdateChecked(UpdateCheckResult),
    VideoSeek {
        track_id: String,
        position_secs: f64,
    },
    VideoPlaybackRateChanged(f32),
    StageOutputChanged {
        auto_view: Option<StageOutputView>,
        wesing_view: Option<StageOutputView>,
        capture: CaptureOverview,
    },
    StageProgressTick {
        source: StageSourceKind,
        source_id: String,
        position_secs: f64,
        duration_secs: f64,
        lyric_now: Option<LyricContext>,
        lyric_trans: Option<LyricLine>,
        #[serde(default)]
        lyric_roma: Option<LyricLine>,
        #[serde(default)]
        server_ts_ms: i64,
        #[serde(default)]
        is_paused: bool,
        #[serde(default = "default_playback_rate")]
        playback_rate: f32,
    },
    FocusMainWindow,
    Toast(ToastNotice),
}

#[derive(Clone)]
pub struct EventBus {
    tx: broadcast::Sender<EngineEvent>,
}

impl Default for EventBus {
    fn default() -> Self {
        Self::new(512)
    }
}

impl EventBus {
    pub fn new(capacity: usize) -> Self {
        let (tx, _) = broadcast::channel(capacity);
        Self { tx }
    }

    pub fn publish(&self, event: EngineEvent) {
        let _ = self.tx.send(event);
    }

    pub fn subscribe(&self) -> broadcast::Receiver<EngineEvent> {
        self.tx.subscribe()
    }
}
