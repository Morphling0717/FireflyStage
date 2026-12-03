pub mod bilibili;
pub mod protocol;

use serde::{Deserialize, Serialize};
use tokio::sync::{broadcast, watch};
use tokio::task::JoinHandle;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FanMedal {
    pub name: String,
    pub level: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LiveUser {
    pub uid: String,
    pub name: String,
    pub is_admin: bool,
    /// Bilibili guard level: 0 = none, 1 = 总督, 2 = 提督, 3 = 舰长
    pub guard_level: u8,
    pub medal: Option<FanMedal>,
}

impl LiveUser {
    pub fn host() -> Self {
        Self {
            uid: "host".into(),
            name: "主播".into(),
            is_admin: true,
            guard_level: 1,
            medal: None,
        }
    }

    pub fn system() -> Self {
        Self {
            uid: "system".into(),
            name: "空闲歌单".into(),
            is_admin: false,
            guard_level: 0,
            medal: None,
        }
    }

    pub fn is_guard(&self) -> bool {
        self.guard_level > 0
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DanmakuMessage {
    pub room_id: u64,
    pub text: String,
    pub user: LiveUser,
    pub timestamp_ms: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GiftEvent {
    pub room_id: u64,
    pub user: LiveUser,
    pub gift_name: String,
    pub num: u32,
    pub total_coin: u64,
    pub is_paid: bool,
    pub timestamp_ms: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GuardEvent {
    pub room_id: u64,
    pub user: LiveUser,
    pub guard_level: u8,
    pub gift_name: String,
    pub timestamp_ms: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SuperChatEvent {
    pub room_id: u64,
    pub user: LiveUser,
    pub message: String,
    pub price_cny: u64,
    pub timestamp_ms: i64,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ConnectionState {
    #[default]
    Disconnected,
    Connecting,
    Connected,
    Reconnecting,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum LiveRoomEvent {
    Danmaku(DanmakuMessage),
    Gift(GiftEvent),
    GuardBuy(GuardEvent),
    SuperChat(SuperChatEvent),
    StatusChanged {
        room_id: u64,
        state: ConnectionState,
        message: Option<String>,
    },
}

/// High-level handle managing a live room connection + mock danmaku injection for testing.
pub struct LiveRoomManager {
    tx: broadcast::Sender<LiveRoomEvent>,
    stop_tx: Option<watch::Sender<bool>>,
    task: Option<JoinHandle<()>>,
    current_room_id: Option<u64>,
}

impl Default for LiveRoomManager {
    fn default() -> Self {
        Self::new()
    }
}

impl LiveRoomManager {
    pub fn new() -> Self {
        let (tx, _) = broadcast::channel(512);
        Self {
            tx,
            stop_tx: None,
            task: None,
            current_room_id: None,
        }
    }

    pub fn subscribe(&self) -> broadcast::Receiver<LiveRoomEvent> {
        self.tx.subscribe()
    }

    pub fn current_room_id(&self) -> Option<u64> {
        self.current_room_id
    }

    pub fn connect(&mut self, room_id: u64, cookie: Option<String>) {
        self.disconnect();
        let (stop_tx, stop_rx) = watch::channel(false);
        let handle = bilibili::spawn_bilibili_room_task(
            bilibili::BilibiliRoomTarget { room_id, cookie },
            self.tx.clone(),
            stop_rx,
        );
        self.stop_tx = Some(stop_tx);
        self.task = Some(handle);
        self.current_room_id = Some(room_id);
    }

    pub fn disconnect(&mut self) {
        if let Some(stop_tx) = self.stop_tx.take() {
            let _ = stop_tx.send(true);
        }
        if let Some(task) = self.task.take() {
            task.abort();
        }
        if let Some(room_id) = self.current_room_id.take() {
            let _ = self.tx.send(LiveRoomEvent::StatusChanged {
                room_id,
                state: ConnectionState::Disconnected,
                message: Some("已断开直播间".into()),
            });
        }
    }

    /// Inject a simulated danmaku message (super handy for testing commands & OBS preview offline!).
    pub fn inject_mock_danmaku(&self, user: LiveUser, text: impl Into<String>) {
        let room_id = self.current_room_id.unwrap_or(0);
        let _ = self.tx.send(LiveRoomEvent::Danmaku(DanmakuMessage {
            room_id,
            text: text.into(),
            user,
            timestamp_ms: chrono::Utc::now().timestamp_millis(),
        }));
    }
}
