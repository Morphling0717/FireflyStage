use firefly_miaosic::Lyrics;
use serde::{Deserialize, Serialize};

/// External capture collector family.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum CaptureSourceKind {
    WeSing,
    Gsmtc,
}

/// Lifecycle phase reported by an external player collector.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CapturePhase {
    #[default]
    Idle,
    /// Track is loading accompaniment / metadata and must NOT preempt OBS yet.
    Loading,
    Playing,
    Paused,
}

/// OS permission / capability status for a collector.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum CapturePermissionState {
    #[default]
    Ok,
    NeedsElevation {
        target_exe: String,
    },
    UnsupportedPlatform,
}

/// Live health/status entry surfaced in the desktop UI's Singer Stage status bar.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CaptureSourceStatus {
    pub kind: CaptureSourceKind,
    pub id: String,
    pub label: String,
    pub enabled: bool,
    pub phase: CapturePhase,
    pub permission: CapturePermissionState,
    #[serde(default)]
    pub active_title: Option<String>,
    #[serde(default)]
    pub active_artist: Option<String>,
    #[serde(default)]
    pub audio_pid: Option<u32>,
    #[serde(default)]
    pub message: Option<String>,
}

/// Rich live snapshot emitted by an external player collector into `StageRouter`.
#[derive(Debug, Clone)]
pub struct CapturedMediaFrame {
    pub source_kind: CaptureSourceKind,
    /// Stable identifier such as `"wesing"` or `"gsmtc:qqmusic"`.
    pub source_id: String,
    /// Friendly display label such as `"全民K歌"` or `"QQ音乐"`.
    pub source_label: String,
    pub phase: CapturePhase,
    pub title: String,
    pub artist: String,
    pub album: String,
    /// Optional 14-char QQ/WeSing `songMID` extracted from accompaniment PCM path.
    pub song_mid: Option<String>,
    pub cover_url: Option<String>,
    /// Optional embedded thumbnail bytes `(mime_type, bytes <= 1 MiB)` from GSMTC.
    pub thumbnail_bytes: Option<(String, Vec<u8>)>,
    pub duration_secs: f64,
    pub position_secs: f64,
    /// Epoch milliseconds when `position_secs` was observed.
    pub sampled_at_ms: i64,
    /// Target audio-producing Windows PID for WASAPI Process Loopback isolation.
    pub audio_pid: Option<u32>,
    /// Pre-parsed lyrics (populated directly by WeSing dual-track memory capture; empty for GSMTC pending enrichment).
    pub lyrics: Vec<Lyrics>,
    /// True when the collector itself provided lyrics directly (no need for GSMTC enrichment).
    pub has_native_lyrics: bool,
}

impl CapturedMediaFrame {
    pub fn idle(source_kind: CaptureSourceKind, source_id: impl Into<String>, source_label: impl Into<String>) -> Self {
        Self {
            source_kind,
            source_id: source_id.into(),
            source_label: source_label.into(),
            phase: CapturePhase::Idle,
            title: String::new(),
            artist: String::new(),
            album: String::new(),
            song_mid: None,
            cover_url: None,
            thumbnail_bytes: None,
            duration_secs: 0.0,
            position_secs: 0.0,
            sampled_at_ms: chrono::Utc::now().timestamp_millis(),
            audio_pid: None,
            lyrics: Vec::new(),
            has_native_lyrics: false,
        }
    }
}

/// Event pushed from background collector tasks to the core `StageRouter`.
#[derive(Debug, Clone)]
pub enum CaptureEvent {
    Frame(CapturedMediaFrame),
    Status(CaptureSourceStatus),
}

/// Deterministic 64-bit FNV-1a hash used for content fingerprinting & anti-flicker deduplication.
pub fn fnv1a_64(bytes: &[u8]) -> u64 {
    const OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
    const PRIME: u64 = 0x0100_0000_01b3;
    let mut hash = OFFSET_BASIS;
    for &b in bytes {
        hash ^= b as u64;
        hash = hash.wrapping_mul(PRIME);
    }
    hash
}

/// Runtime filter/toggle settings observed dynamically by collectors without restarts.
#[derive(Debug, Clone)]
pub struct CaptureRuntimeSettings {
    pub enabled: bool,
    pub wesing_enabled: bool,
    pub gsmtc_enabled: bool,
    pub gsmtc_ignore_browsers: bool,
    pub gsmtc_ignored_apps: Vec<String>,
}

impl Default for CaptureRuntimeSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            wesing_enabled: true,
            gsmtc_enabled: true,
            gsmtc_ignore_browsers: true,
            gsmtc_ignored_apps: Vec::new(),
        }
    }
}
