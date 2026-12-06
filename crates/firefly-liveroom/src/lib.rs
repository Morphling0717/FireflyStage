pub mod bilibili;
pub mod openblive;
pub mod protocol;

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{broadcast, watch};
use tokio::task::JoinHandle;

fn default_medal_lighted() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FanMedal {
    pub name: String,
    pub level: u32,
    /// Whether the fan medal is currently lighted (灯牌点亮). Defaults to `true` for backwards compat.
    #[serde(default = "default_medal_lighted")]
    pub is_lighted: bool,
    /// Whether this medal belongs to the currently connected live room (vs another streamer's medal).
    #[serde(default)]
    pub is_current_room: bool,
    /// Optional room ID that this medal belongs to.
    #[serde(default)]
    pub room_id: Option<u64>,
    /// Optional anchor UID that this medal belongs to.
    #[serde(default)]
    pub anchor_uid: Option<u64>,
}

impl FanMedal {
    /// Convenience constructor for a lighted medal belonging to the current live room.
    pub fn current_room(name: impl Into<String>, level: u32) -> Self {
        Self {
            name: name.into(),
            level,
            is_lighted: true,
            is_current_room: true,
            room_id: None,
            anchor_uid: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LiveUser {
    pub uid: String,
    pub name: String,
    /// Whether this user is the live room owner / streamer (主播).
    #[serde(default)]
    pub is_anchor: bool,
    /// Whether this user is a room moderator (房管) or streamer.
    pub is_admin: bool,
    /// Bilibili guard level in this room: 0 = none, 1 = 总督, 2 = 提督, 3 = 舰长
    pub guard_level: u8,
    pub medal: Option<FanMedal>,
}

impl LiveUser {
    pub fn host() -> Self {
        Self {
            uid: "host".into(),
            name: "主播".into(),
            is_anchor: true,
            is_admin: true,
            guard_level: 0,
            medal: None,
        }
    }

    pub fn system() -> Self {
        Self {
            uid: "system".into(),
            name: "空闲歌单".into(),
            is_anchor: false,
            is_admin: false,
            guard_level: 0,
            medal: None,
        }
    }

    pub fn is_host_or_anchor(&self) -> bool {
        self.is_anchor || self.uid == "host"
    }

    pub fn is_guard(&self) -> bool {
        matches!(self.guard_level, 1..=3)
    }

    /// Returns true when the user wears a lighted fan medal belonging to this live room
    /// (or matching the host-configured `medal_name` if explicitly specified).
    pub fn has_lighted_fan_medal(&self, configured_medal_name: &str, min_level: u32) -> bool {
        let Some(medal) = &self.medal else {
            return false;
        };
        if medal.name.trim().is_empty() || !medal.is_lighted {
            return false;
        }
        let cfg_name = configured_medal_name.trim();
        if !cfg_name.is_empty() {
            medal.name == cfg_name && medal.level >= min_level
        } else {
            medal.is_current_room && medal.level >= min_level.max(1)
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DanmakuMessage {
    pub room_id: u64,
    pub text: String,
    pub user: LiveUser,
    pub timestamp_ms: i64,
    /// Present when this message originated from a SuperChat (醒目留言), carrying RMB amount.
    #[serde(default)]
    pub sc_price_cny: Option<u64>,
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

/// Connection method for a mounted live room slot (Direct Bilibili WSS or Official OpenBLive).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RoomConnectionKind {
    BilibiliDirect {
        room_id: u64,
        #[serde(default)]
        cookie_override: Option<String>,
    },
    BilibiliOpenLive {
        auth_code: String,
        access_key_id: String,
        access_key_secret: String,
        app_id: i64,
        #[serde(default)]
        endpoint: Option<String>,
    },
}

impl RoomConnectionKind {
    pub fn kind_name(&self) -> &'static str {
        match self {
            Self::BilibiliDirect { .. } => "bilibili_direct",
            Self::BilibiliOpenLive { .. } => "bilibili_open_live",
        }
    }

    pub fn initial_room_id(&self) -> Option<u64> {
        match self {
            Self::BilibiliDirect { room_id, .. } => Some(*room_id),
            Self::BilibiliOpenLive { .. } => None,
        }
    }
}

/// Persisted multi-room profile stored in `AppConfig`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SavedRoomProfile {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub auto_connect: bool,
    pub target: RoomConnectionKind,
}

/// Runtime status of a mounted live room slot exposed to the UI.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RoomStatusInfo {
    pub id: String,
    pub label: String,
    pub kind: String,
    pub room_id: Option<u64>,
    pub state: ConnectionState,
    pub message: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum LiveRoomEvent {
    Danmaku(DanmakuMessage),
    Gift(GiftEvent),
    GuardBuy(GuardEvent),
    SuperChat(SuperChatEvent),
    LoginNotice {
        #[serde(default)]
        slot_id: String,
        room_id: u64,
        message: String,
    },
    StatusChanged {
        #[serde(default)]
        slot_id: String,
        room_id: u64,
        state: ConnectionState,
        message: Option<String>,
    },
}

struct ActiveRoomHandle {
    stop_tx: watch::Sender<bool>,
    task: JoinHandle<()>,
    room_id: Arc<AtomicU64>,
}

/// High-level multi-room manager supporting concurrent Direct WSS & OpenBLive connections
/// plus offline mock danmaku injection for testing.
pub struct LiveRoomManager {
    tx: broadcast::Sender<LiveRoomEvent>,
    slots: HashMap<String, ActiveRoomHandle>,
    slot_gens: HashMap<String, Arc<AtomicU64>>,
}

impl Default for LiveRoomManager {
    fn default() -> Self {
        Self::new()
    }
}

impl LiveRoomManager {
    pub fn new() -> Self {
        let (tx, _) = broadcast::channel(2048);
        Self {
            tx,
            slots: HashMap::new(),
            slot_gens: HashMap::new(),
        }
    }

    pub fn subscribe(&self) -> broadcast::Receiver<LiveRoomEvent> {
        self.tx.subscribe()
    }

    pub fn current_room_id(&self) -> Option<u64> {
        self.slots
            .get("primary")
            .or_else(|| self.slots.values().next())
            .map(|h| h.room_id.load(Ordering::Acquire))
            .filter(|&id| id > 0)
    }

    pub fn active_slot_ids(&self) -> Vec<String> {
        self.slots.keys().cloned().collect()
    }

    /// Connect or replace a specific room slot (supports concurrent multi-room mounting!).
    pub fn connect_slot(
        &mut self,
        slot_id: String,
        kind: RoomConnectionKind,
        default_cookie: Option<String>,
    ) {
        self.disconnect_slot_inner(&slot_id, false);
        let (stop_tx, stop_rx) = watch::channel(false);
        let initial_room_id = kind.initial_room_id().unwrap_or(0);
        let shared_room_id = Arc::new(AtomicU64::new(initial_room_id));
        let gen_counter = self
            .slot_gens
            .entry(slot_id.clone())
            .or_insert_with(|| Arc::new(AtomicU64::new(0)))
            .clone();
        let my_gen = gen_counter.fetch_add(1, Ordering::AcqRel) + 1;

        let handle = match kind {
            RoomConnectionKind::BilibiliDirect {
                room_id,
                cookie_override,
            } => bilibili::spawn_bilibili_room_task_with_meta(
                bilibili::BilibiliRoomTarget {
                    slot_id: slot_id.clone(),
                    room_id,
                    cookie: cookie_override
                        .filter(|s| !s.trim().is_empty())
                        .or(default_cookie),
                },
                self.tx.clone(),
                stop_rx,
                gen_counter,
                my_gen,
                Arc::clone(&shared_room_id),
            ),
            RoomConnectionKind::BilibiliOpenLive {
                auth_code,
                access_key_id,
                access_key_secret,
                app_id,
                endpoint,
            } => openblive::spawn_openblive_room_task_with_meta(
                openblive::OpenBLiveTarget {
                    slot_id: slot_id.clone(),
                    auth_code,
                    access_key_id,
                    access_key_secret,
                    app_id,
                    endpoint,
                },
                self.tx.clone(),
                stop_rx,
                gen_counter,
                my_gen,
                Arc::clone(&shared_room_id),
            ),
        };

        self.slots.insert(
            slot_id,
            ActiveRoomHandle {
                stop_tx,
                task: handle,
                room_id: shared_room_id,
            },
        );
    }

    pub fn disconnect_slot(&mut self, slot_id: &str) {
        self.disconnect_slot_inner(slot_id, true);
    }

    fn disconnect_slot_inner(&mut self, slot_id: &str, emit_status: bool) {
        // Bump per-slot generation immediately so any lingering exiting task can NEVER overwrite status.
        if let Some(gen_counter) = self.slot_gens.get(slot_id) {
            gen_counter.fetch_add(1, Ordering::AcqRel);
        }
        if let Some(handle) = self.slots.remove(slot_id) {
            let room_id = handle.room_id.load(Ordering::Acquire);
            let _ = handle.stop_tx.send(true);
            // Allow 2.5s graceful shutdown window for OpenBLive `/v2/app/end` HTTP completion before aborting
            let task = handle.task;
            if tokio::runtime::Handle::try_current().is_ok() {
                tokio::spawn(async move {
                    tokio::time::sleep(Duration::from_millis(2500)).await;
                    task.abort();
                });
            } else {
                task.abort();
            }
            if emit_status {
                let _ = self.tx.send(LiveRoomEvent::StatusChanged {
                    slot_id: slot_id.to_string(),
                    room_id,
                    state: ConnectionState::Disconnected,
                    message: Some("已断开直播间".into()),
                });
            }
        }
    }

    pub fn disconnect_all(&mut self) {
        let keys: Vec<String> = self.slots.keys().cloned().collect();
        for k in keys {
            self.disconnect_slot(&k);
        }
    }

    /// Legacy single-room connect helper (mounts onto `"primary"` slot).
    pub fn connect(&mut self, room_id: u64, cookie: Option<String>) {
        self.connect_slot(
            "primary".into(),
            RoomConnectionKind::BilibiliDirect {
                room_id,
                cookie_override: cookie,
            },
            None,
        );
    }

    /// Legacy single-room disconnect helper (disconnects `"primary"`, or all if no primary).
    pub fn disconnect(&mut self) {
        if self.slots.contains_key("primary") {
            self.disconnect_slot("primary");
        } else {
            self.disconnect_all();
        }
    }

    /// Inject a simulated danmaku message (super handy for testing commands & OBS preview offline!).
    pub fn inject_mock_danmaku(&self, user: LiveUser, text: impl Into<String>) {
        let room_id = self.current_room_id().unwrap_or(0);
        let _ = self.tx.send(LiveRoomEvent::Danmaku(DanmakuMessage {
            room_id,
            text: text.into(),
            user,
            timestamp_ms: chrono::Utc::now().timestamp_millis(),
            sc_price_cny: None,
        }));
    }

    /// Inject a simulated SuperChat (醒目留言) event through the exact live SC pipeline.
    pub fn inject_mock_super_chat(&self, user: LiveUser, message: impl Into<String>, price_cny: u64) {
        let room_id = self.current_room_id().unwrap_or(0);
        let _ = self.tx.send(LiveRoomEvent::SuperChat(SuperChatEvent {
            room_id,
            user,
            message: message.into(),
            price_cny,
            timestamp_ms: chrono::Utc::now().timestamp_millis(),
        }));
    }
}
