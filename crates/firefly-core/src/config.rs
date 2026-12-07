use firefly_liveroom::SavedRoomProfile;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AudioBackendKind {
    #[default]
    NativeRodio,
    MpvIpc,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
pub struct LoudnessConfig {
    pub enabled: bool,
    /// Target integrated loudness in LUFS (streaming standard: -14.0 LUFS)
    pub target_lufs: f32,
    /// Minimum attenuation floor in dB
    pub min_gain_db: f32,
    /// Maximum boost ceiling in dB
    pub max_gain_db: f32,
}

impl LoudnessConfig {
    /// Normalize any non-finite or inverted gain bounds so EBU R128 clamping can never panic.
    pub fn sanitized(self) -> Self {
        let def = Self::default();
        let target_lufs = if self.target_lufs.is_finite() {
            self.target_lufs.clamp(-36.0, -5.0)
        } else {
            def.target_lufs
        };
        let min_raw = if self.min_gain_db.is_finite() {
            self.min_gain_db.clamp(-30.0, 12.0)
        } else {
            def.min_gain_db
        };
        let max_raw = if self.max_gain_db.is_finite() {
            self.max_gain_db.clamp(-30.0, 24.0)
        } else {
            def.max_gain_db
        };
        let min_gain_db = min_raw.min(max_raw);
        let max_gain_db = min_raw.max(max_raw);
        Self {
            enabled: self.enabled,
            target_lufs,
            min_gain_db,
            max_gain_db,
        }
    }
}

impl Default for LoudnessConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            target_lufs: -14.0,
            min_gain_db: -12.0,
            max_gain_db: 6.0,
        }
    }
}

fn default_mpv_path() -> String {
    "mpv".to_string()
}

fn default_font_scale() -> f32 {
    1.15
}

fn default_board_title() -> String {
    "直播间点歌台".to_string()
}

fn default_title_font_scale() -> f32 {
    1.35
}

fn default_card_width() -> u16 {
    540
}

fn default_marquee_speed() -> u16 {
    26
}

fn default_lyrics_mode() -> String {
    "embedded".to_string()
}

fn default_lyrics_width() -> u16 {
    780
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum VideoAudioOutput {
    /// OBS Browser Source outputs video audio (recommended when OBS is open)
    ObsOverlay,
    /// Desktop backstage preview outputs video audio (handy for testing without OBS)
    DesktopPreview,
}

impl Default for VideoAudioOutput {
    fn default() -> Self {
        Self::ObsOverlay
    }
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PlayOrderMode {
    #[default]
    Sequential,
    Shuffle,
    RepeatOne,
}

/// Controls how viewer song & video requests auto-play from the queue.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AutoPlayMode {
    /// Default: both songs and BV videos auto-play in queue order.
    #[default]
    AutoAll,
    /// Songs auto-play continuously; BV videos are skipped and kept parked in the queue for the host to click later.
    AudioOnlyAuto,
    /// Nothing auto-plays; host clicks songs to copy title or clicks BV videos to open directly in browser.
    ManualAll,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct YinliangConfig {
    pub enabled: bool,
    pub allow_admin: bool,
    pub allow_guard: bool,
    pub volume_up_cmd: String,
    pub volume_down_cmd: String,
    pub volume_set_cmd: String,
    pub step: f32,
    pub min_volume: f32,
    pub max_volume: f32,
}

impl Default for YinliangConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            allow_admin: true,
            allow_guard: false,
            volume_up_cmd: "音量调大|大声点".into(),
            volume_down_cmd: "音量调小|小声点".into(),
            volume_set_cmd: "音量".into(),
            step: 0.1,
            min_volume: 0.05,
            max_volume: 1.0,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SourceRule {
    pub enable: bool,
    pub command: String,
    pub priority: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiangeConfig {
    pub enabled: bool,
    /// General song request commands separated by '|' (e.g. "点歌|点播")
    pub song_commands: String,
    /// Video stage request commands separated by '|' (e.g. "点视频|点播视频")
    pub video_commands: String,
    /// Viewer cancel / withdraw queued request commands separated by '|' (e.g. "取消点歌|撤回点歌")
    #[serde(default = "default_cancel_commands")]
    pub cancel_commands: String,
    pub allow_everyone: bool,
    pub allow_guard: bool,
    pub allow_admin: bool,
    pub medal_name: String,
    pub medal_min_level: u32,
    pub queue_max: usize,
    pub user_max: usize,
    pub cooldown_secs: u64,
    pub guard_priority_insert: bool,
    /// Enable SuperChat (SC 醒目留言) song/video request priority jump
    #[serde(default = "default_true")]
    pub sc_priority_insert: bool,
    /// Minimum SC amount in CNY required to qualify for priority jump (default ¥30)
    #[serde(default = "default_sc_min_price")]
    pub sc_min_price_cny: u64,
    /// Allow qualifying SCs to bypass viewer permission, per-user limit, cooldown, and queue cap
    #[serde(default = "default_true")]
    pub sc_bypass_limits: bool,
    /// Rank multiple queued SCs by higher CNY amount first (FIFO on equal amounts)
    #[serde(default = "default_true")]
    pub sc_sort_by_price: bool,
    /// Immediately cut the currently playing song and start playing a qualifying SC request
    #[serde(default)]
    pub sc_skip_current_playing: bool,
    pub skip_idle_on_request: bool,
    pub dedupe_in_queue: bool,
    /// Max allowed audio duration in seconds (0 = unlimited)
    pub max_audio_duration_secs: u64,
    /// Max allowed video duration in seconds (0 = unlimited)
    pub max_video_duration_secs: u64,
    /// Skip immediately once actual decoded duration exceeds max limit
    #[serde(default = "default_true")]
    pub skip_on_play_exceed: bool,
    /// Skip automatically if playback position reaches max limit mid-song
    #[serde(default = "default_true")]
    pub skip_on_reach_exceed: bool,
    /// Default playback mode when someone requests a BV via plain `点歌 BV...`
    pub default_bv_video_mode: bool,
    /// Legacy boolean mirror of `auto_play_mode == ManualAll` kept for backwards compatibility
    #[serde(default)]
    pub manual_only_mode: bool,
    /// 3-way request auto-play policy (`auto_all` | `audio_only_auto` | `manual_all`)
    #[serde(default)]
    pub auto_play_mode: AutoPlayMode,
    pub sources: HashMap<String, SourceRule>,
}

impl DiangeConfig {
    /// Effective auto-play mode (honors legacy `manual_only_mode = true` if `auto_play_mode` wasn't saved yet).
    pub fn effective_auto_play_mode(&self) -> AutoPlayMode {
        if self.auto_play_mode != AutoPlayMode::AutoAll {
            self.auto_play_mode
        } else if self.manual_only_mode {
            AutoPlayMode::ManualAll
        } else {
            AutoPlayMode::AutoAll
        }
    }
}

/// Default author Bilibili UID for real-world live-room testing & inspection.
/// Explicitly disclosed in both the Windows installer notice and the in-app UI,
/// and freely editable/removable by the host at any time.
pub const DEFAULT_PRIVILEGED_UID: &str = "8628183";

pub fn default_privileged_uids() -> Vec<String> {
    vec![DEFAULT_PRIVILEGED_UID.to_string()]
}

fn default_pause_fade_ms() -> u32 {
    450
}

fn default_true() -> bool {
    true
}

fn default_sc_min_price() -> u64 {
    30
}

fn default_cancel_commands() -> String {
    "取消点歌|撤回点歌".to_string()
}

fn default_playlist_id() -> String {
    "default".to_string()
}

impl Default for DiangeConfig {
    fn default() -> Self {
        let mut sources = HashMap::new();
        sources.insert(
            "netease".into(),
            SourceRule {
                enable: true,
                command: "点w歌".into(),
                priority: 1,
            },
        );
        sources.insert(
            "kuwo".into(),
            SourceRule {
                enable: true,
                command: "点k歌".into(),
                priority: 2,
            },
        );
        sources.insert(
            "bilibili-video".into(),
            SourceRule {
                enable: true,
                command: "点b歌".into(),
                priority: 3,
            },
        );
        sources.insert(
            "qq".into(),
            SourceRule {
                enable: true,
                command: "点q歌".into(),
                priority: 4,
            },
        );
        sources.insert(
            "kugou".into(),
            SourceRule {
                enable: true,
                command: "点kg歌".into(),
                priority: 5,
            },
        );
        sources.insert(
            "migu".into(),
            SourceRule {
                enable: true,
                command: "点m歌".into(),
                priority: 6,
            },
        );
        sources.insert(
            "bilibili".into(),
            SourceRule {
                enable: true,
                command: "点au歌".into(),
                priority: 7,
            },
        );
        sources.insert(
            "local".into(),
            SourceRule {
                enable: true,
                command: "点l歌".into(),
                priority: 8,
            },
        );
        sources.insert(
            "kugou-instr".into(),
            SourceRule {
                enable: false,
                command: "点伴奏".into(),
                priority: 9,
            },
        );

        Self {
            enabled: true,
            song_commands: "点歌|点播".into(),
            video_commands: "点视频|点播视频".into(),
            cancel_commands: default_cancel_commands(),
            allow_everyone: true,
            allow_guard: true,
            allow_admin: true,
            medal_name: String::new(),
            medal_min_level: 0,
            queue_max: 64,
            user_max: 5,
            cooldown_secs: 15,
            guard_priority_insert: true,
            sc_priority_insert: true,
            sc_min_price_cny: 30,
            sc_bypass_limits: true,
            sc_sort_by_price: true,
            sc_skip_current_playing: false,
            skip_idle_on_request: true,
            dedupe_in_queue: true,
            max_audio_duration_secs: 600,
            max_video_duration_secs: 480,
            skip_on_play_exceed: true,
            skip_on_reach_exceed: true,
            default_bv_video_mode: false,
            manual_only_mode: false,
            auto_play_mode: AutoPlayMode::AutoAll,
            sources,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QiegeConfig {
    pub enabled: bool,
    pub commands: String,
    pub allow_requester: bool,
    pub allow_guard: bool,
    pub allow_admin: bool,
    /// Number of unique normal viewers voting to skip current item (0 = disabled)
    pub vote_skip_threshold: usize,
}

impl Default for QiegeConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            commands: "切歌|下一首".into(),
            allow_requester: true,
            allow_guard: true,
            allow_admin: true,
            vote_skip_threshold: 3,
        }
    }
}

/// Independent style & layout config for the standalone BV Video OBS source (`?widget=video`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VideoWidgetConfig {
    /// Theme skin: "minimal" | "firefly" | "glass" | "vinyl" | "cyber" | "sakura"
    #[serde(default = "default_video_theme")]
    pub theme: String,
    #[serde(default = "default_video_accent")]
    pub accent_color: String,
    /// Stretch to fill the OBS browser source canvas (recommended 1280x720) vs use explicit `width`
    #[serde(default = "default_true")]
    pub fill_canvas: bool,
    /// Fixed width in px when `fill_canvas` is false (480..1920)
    #[serde(default = "default_video_width")]
    pub width: u16,
    #[serde(default = "default_scale")]
    pub scale: f32,
    #[serde(default = "default_video_font_scale")]
    pub font_scale: f32,
    #[serde(default = "default_video_opacity")]
    pub opacity: f32,
    #[serde(default = "default_video_radius")]
    pub corner_radius: u16,
    #[serde(default = "default_true")]
    pub show_hud: bool,
    #[serde(default = "default_true")]
    pub show_requester: bool,
    #[serde(default = "default_true")]
    pub show_progress: bool,
    #[serde(default = "default_true")]
    pub enable_animations: bool,
    /// Custom system installed font family for the video HUD (empty = default system stack)
    #[serde(default)]
    pub font_family: String,
}

fn default_video_theme() -> String {
    "firefly".into()
}
fn default_video_accent() -> String {
    "#38bdf8".into()
}
fn default_video_width() -> u16 {
    960
}
fn default_scale() -> f32 {
    1.0
}
fn default_video_font_scale() -> f32 {
    1.1
}
fn default_video_opacity() -> f32 {
    1.0
}
fn default_video_radius() -> u16 {
    16
}

impl Default for VideoWidgetConfig {
    fn default() -> Self {
        Self {
            theme: default_video_theme(),
            accent_color: default_video_accent(),
            fill_canvas: true,
            width: default_video_width(),
            scale: default_scale(),
            font_scale: default_video_font_scale(),
            opacity: default_video_opacity(),
            corner_radius: default_video_radius(),
            show_hud: true,
            show_requester: true,
            show_progress: true,
            enable_animations: true,
            font_family: String::new(),
        }
    }
}

/// Independent style & layout config for the standalone Scrolling Lyrics OBS source (`?widget=lyrics`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LyricsWidgetConfig {
    /// Theme skin: "transparent" | "pill" | "firefly" | "glass" | "vinyl" | "cyber" | "sakura"
    #[serde(default = "default_lyrics_theme")]
    pub theme: String,
    #[serde(default = "default_lyrics_accent")]
    pub accent_color: String,
    #[serde(default = "default_lyrics_text_color")]
    pub text_color: String,
    #[serde(default = "default_lyrics_width")]
    pub width: u16,
    #[serde(default = "default_scale")]
    pub scale: f32,
    #[serde(default = "default_lyrics_font_scale")]
    pub font_scale: f32,
    #[serde(default = "default_lyrics_opacity")]
    pub opacity: f32,
    #[serde(default = "default_lyrics_radius")]
    pub corner_radius: u16,
    /// Horizontal alignment: "left" | "center" | "right"
    #[serde(default = "default_lyrics_align")]
    pub align: String,
    #[serde(default = "default_true")]
    pub show_prev_next: bool,
    #[serde(default = "default_true")]
    pub show_translation: bool,
    #[serde(default = "default_true")]
    pub enable_animations: bool,
    /// Custom system installed font family for standalone lyrics (empty = default system stack)
    #[serde(default)]
    pub font_family: String,
    /// Visual effect preset: "karaoke_sweep" | "spring_glow" | "apple_depth" | "neon_stroke" | "clean_broadcast"
    #[serde(default = "default_lyrics_effect_style")]
    pub effect_style: String,
    /// Show romanization / pronunciation line (supports word-level karaoke sweep when available)
    #[serde(default = "default_true")]
    pub show_roma: bool,
    /// Show Japanese `<ruby>` furigana annotations above kanji (from QQ QRC `[kana:]`)
    #[serde(default = "default_true")]
    pub show_furigana: bool,
    /// Text outline / stroke width in px (`0..=6`)
    #[serde(default = "default_lyrics_stroke_width")]
    pub stroke_width: u8,
    /// Enable active-line / active-word soft glow halo
    #[serde(default = "default_true")]
    pub active_glow: bool,
}

fn default_lyrics_effect_style() -> String {
    "karaoke_sweep".into()
}
fn default_lyrics_stroke_width() -> u8 {
    2
}

fn default_lyrics_theme() -> String {
    "transparent".into()
}
fn default_lyrics_accent() -> String {
    "#f5b95f".into()
}
fn default_lyrics_text_color() -> String {
    "#ffffff".into()
}
fn default_lyrics_font_scale() -> f32 {
    1.2
}
fn default_lyrics_opacity() -> f32 {
    0.98
}
fn default_lyrics_radius() -> u16 {
    18
}
fn default_lyrics_align() -> String {
    "center".into()
}

impl Default for LyricsWidgetConfig {
    fn default() -> Self {
        Self {
            theme: default_lyrics_theme(),
            accent_color: default_lyrics_accent(),
            text_color: default_lyrics_text_color(),
            width: default_lyrics_width(),
            scale: default_scale(),
            font_scale: default_lyrics_font_scale(),
            opacity: default_lyrics_opacity(),
            corner_radius: default_lyrics_radius(),
            align: default_lyrics_align(),
            show_prev_next: true,
            show_translation: true,
            enable_animations: true,
            font_family: String::new(),
            effect_style: default_lyrics_effect_style(),
            show_roma: true,
            show_furigana: true,
            stroke_width: default_lyrics_stroke_width(),
            active_glow: true,
        }
    }
}

/// Independent style & layout config for the standalone Audio Spectrum OBS source (`?widget=spectrum`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SpectrumWidgetConfig {
    /// Visual style: "mirror" (default) | "bars" | "wave" | "ring"
    #[serde(default = "default_spectrum_style")]
    pub style: String,
    /// Card surface skin: "transparent" | "firefly" | "glass" | "cyber" | "sakura"
    #[serde(default = "default_lyrics_theme")]
    pub theme: String,
    #[serde(default = "default_spectrum_width")]
    pub width: u16,
    #[serde(default = "default_spectrum_height")]
    pub height: u16,
    #[serde(default = "default_spectrum_bar_count")]
    pub bar_count: u8,
    /// Palette mode: "accent" | "cover_auto" | "rainbow"
    #[serde(default = "default_spectrum_color_mode")]
    pub color_mode: String,
    #[serde(default = "default_lyrics_accent")]
    pub accent_color: String,
    #[serde(default = "default_video_accent")]
    pub secondary_color: String,
    #[serde(default = "default_spectrum_opacity")]
    pub opacity: f32,
    #[serde(default = "default_scale")]
    pub scale: f32,
    #[serde(default = "default_spectrum_sensitivity")]
    pub sensitivity: f32,
    #[serde(default = "default_true")]
    pub glow: bool,
    #[serde(default = "default_video_radius")]
    pub corner_radius: u16,
}

fn default_spectrum_style() -> String {
    "mirror".into()
}
fn default_spectrum_width() -> u16 {
    760
}
fn default_spectrum_height() -> u16 {
    120
}
fn default_spectrum_bar_count() -> u8 {
    32
}
fn default_spectrum_color_mode() -> String {
    "accent".into()
}
fn default_spectrum_opacity() -> f32 {
    0.95
}
fn default_spectrum_sensitivity() -> f32 {
    1.0
}

impl Default for SpectrumWidgetConfig {
    fn default() -> Self {
        Self {
            style: default_spectrum_style(),
            theme: default_lyrics_theme(),
            width: default_spectrum_width(),
            height: default_spectrum_height(),
            bar_count: default_spectrum_bar_count(),
            color_mode: default_spectrum_color_mode(),
            accent_color: default_lyrics_accent(),
            secondary_color: default_video_accent(),
            opacity: default_spectrum_opacity(),
            scale: default_scale(),
            sensitivity: default_spectrum_sensitivity(),
            glow: true,
            corner_radius: default_video_radius(),
        }
    }
}

/// Independent style & layout config for the standalone Effect Lyrics OBS source (`/effect.html`),
/// physically decoupled from the lightweight regular lyrics source (`/overlay.html?widget=lyrics`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EffectWidgetConfig {
    /// Active kinetic-typography visualizer mode (`"fume"` | `"lumiere"` | `"sonnet"` | ... or `"mod:..."`)
    #[serde(default = "default_effect_mode")]
    pub mode: String,
    /// Transparent OBS canvas (default `true` so live gameplay / VTuber avatar shows through)
    #[serde(default = "default_true")]
    pub transparent: bool,
    /// Background renderer used when `transparent == false` (`"latent"` | `"common"` | `"monet"` | `"nomand"` | `"sora"`)
    #[serde(default = "default_effect_bg_mode")]
    pub background_mode: String,
    /// Light / dark theme polarity (default `false` = dark)
    #[serde(default)]
    pub is_daylight: bool,
    /// Palette mode: `"cover_auto"` (extract 5 colors via `/proxy/image`) | `"custom"`
    #[serde(default = "default_effect_color_mode")]
    pub color_mode: String,
    #[serde(default = "default_effect_primary_color")]
    pub primary_color: String,
    #[serde(default = "default_lyrics_accent")]
    pub accent_color: String,
    #[serde(default = "default_video_accent")]
    pub secondary_color: String,
    #[serde(default = "default_effect_bg_color")]
    pub background_color: String,
    /// Installed local system font family (empty = default font stack)
    #[serde(default)]
    pub font_family: String,
    /// Font weight (`300..=900`, default `600`)
    #[serde(default = "default_effect_font_weight")]
    pub font_weight: u16,
    /// Main lyric scale (`0.5..=2.0`, default `1.0`)
    #[serde(default = "default_scale")]
    pub lyrics_font_scale: f32,
    /// Subtitle (translation/romanization) scale (`0.5..=2.0`, default `1.0`)
    #[serde(default = "default_scale")]
    pub subtitle_font_scale: f32,
    /// Overall visualizer opacity (`0.1..=1.0`, default `1.0`)
    #[serde(default = "default_scale")]
    pub opacity: f32,
    /// Subtitle content mode: `"translation"` | `"romanization"` | `"both"` | `"none"`
    #[serde(default = "default_effect_subtitle_mode")]
    pub subtitle_content_mode: String,
    /// Show soft backdrop pill behind bottom subtitles
    #[serde(default)]
    pub subtitle_overlay_background: bool,
    /// Drive `audioPower`, 5 `audioBands`, and `beatImpact` live from pure-Rust `firefly-audiocap`
    #[serde(default = "default_true")]
    pub audio_reactive: bool,
    /// Real-time beat & downbeat impact multiplier (`0.0..=2.0`, default `1.0`)
    #[serde(default = "default_scale")]
    pub beat_strength: f32,
    /// Canvas render resolution scale (`0.5` | `0.75` | `1.0` | `1.5` | `2.0`, default `1.0`)
    #[serde(default = "default_scale")]
    pub render_scale: f32,
    /// Canvas antialias override (`"auto"` | `"on"` | `"off"`)
    #[serde(default = "default_effect_aa")]
    pub antialias: String,
    /// Freeze dynamic animations for ultra-low GPU load
    #[serde(default)]
    pub static_mode: bool,
    /// Show optional corner now-playing card inside the effect canvas
    #[serde(default)]
    pub show_now_playing_card: bool,
    /// Recommended OBS Browser Source width (`640..=3840`, default `1920`)
    #[serde(default = "default_effect_width")]
    pub width: u16,
    /// Recommended OBS Browser Source height (`360..=2160`, default `1080`)
    #[serde(default = "default_effect_height")]
    pub height: u16,
    /// Per-mode fine tuning map (transparent JSON passthrough for builtin & imported mod styles)
    #[serde(default = "default_effect_mode_tunings")]
    pub mode_tunings: serde_json::Value,
}

fn default_effect_mode() -> String {
    "fume".into()
}
fn default_effect_bg_mode() -> String {
    "latent".into()
}
fn default_effect_color_mode() -> String {
    "cover_auto".into()
}
fn default_effect_primary_color() -> String {
    "#f8fafc".into()
}
fn default_effect_bg_color() -> String {
    "#090d1a".into()
}
fn default_effect_font_weight() -> u16 {
    600
}
fn default_effect_subtitle_mode() -> String {
    "translation".into()
}
fn default_effect_aa() -> String {
    "auto".into()
}
fn default_effect_width() -> u16 {
    1920
}
fn default_effect_height() -> u16 {
    1080
}
fn default_effect_mode_tunings() -> serde_json::Value {
    serde_json::json!({})
}

impl Default for EffectWidgetConfig {
    fn default() -> Self {
        Self {
            mode: default_effect_mode(),
            transparent: true,
            background_mode: default_effect_bg_mode(),
            is_daylight: false,
            color_mode: default_effect_color_mode(),
            primary_color: default_effect_primary_color(),
            accent_color: default_lyrics_accent(),
            secondary_color: default_video_accent(),
            background_color: default_effect_bg_color(),
            font_family: String::new(),
            font_weight: default_effect_font_weight(),
            lyrics_font_scale: default_scale(),
            subtitle_font_scale: default_scale(),
            opacity: default_scale(),
            subtitle_content_mode: default_effect_subtitle_mode(),
            subtitle_overlay_background: false,
            audio_reactive: true,
            beat_strength: default_scale(),
            render_scale: default_scale(),
            antialias: default_effect_aa(),
            static_mode: false,
            show_now_playing_card: false,
            width: default_effect_width(),
            height: default_effect_height(),
            mode_tunings: default_effect_mode_tunings(),
        }
    }
}

impl EffectWidgetConfig {
    pub fn sanitize(&mut self) {
        let mode_trimmed = self.mode.trim();
        let is_valid_builtin = matches!(
            mode_trimmed,
            "cadenza"
                | "cappella"
                | "claddagh"
                | "classic"
                | "diorama"
                | "fume"
                | "hanabi"
                | "lumiere"
                | "machi"
                | "metaphor"
                | "monet"
                | "nebbia"
                | "partita"
                | "pendolo"
                | "sonnet"
                | "still"
                | "tempera"
                | "tilt"
        );
        let is_mod = mode_trimmed.starts_with("mod:") && mode_trimmed.len() <= 96;
        if !is_valid_builtin && !is_mod {
            self.mode = default_effect_mode();
        } else {
            self.mode = mode_trimmed.to_string();
        }
        if !matches!(
            self.background_mode.as_str(),
            "latent" | "common" | "monet" | "nomand" | "sora" | "url"
        ) {
            self.background_mode = default_effect_bg_mode();
        }
        if !matches!(self.color_mode.as_str(), "cover_auto" | "custom") {
            self.color_mode = default_effect_color_mode();
        }
        if !matches!(
            self.subtitle_content_mode.as_str(),
            "translation" | "romanization" | "both" | "none"
        ) {
            self.subtitle_content_mode = default_effect_subtitle_mode();
        }
        if !matches!(self.antialias.as_str(), "auto" | "on" | "off") {
            self.antialias = default_effect_aa();
        }
        self.font_weight = self.font_weight.clamp(300, 900);
        self.lyrics_font_scale = if self.lyrics_font_scale.is_finite() {
            self.lyrics_font_scale.clamp(0.5, 2.0)
        } else {
            1.0
        };
        self.subtitle_font_scale = if self.subtitle_font_scale.is_finite() {
            self.subtitle_font_scale.clamp(0.5, 2.0)
        } else {
            1.0
        };
        self.opacity = if self.opacity.is_finite() {
            self.opacity.clamp(0.1, 1.0)
        } else {
            1.0
        };
        self.beat_strength = if self.beat_strength.is_finite() {
            self.beat_strength.clamp(0.0, 2.0)
        } else {
            1.0
        };
        self.render_scale = if self.render_scale.is_finite() {
            // Snap to closest supported Folia LyricRenderScale tier
            const TIERS: [f32; 5] = [0.5, 0.75, 1.0, 1.5, 2.0];
            let clamped = self.render_scale.clamp(0.5, 2.0);
            *TIERS
                .iter()
                .min_by(|a, b| (*a - clamped).abs().total_cmp(&(*b - clamped).abs()))
                .unwrap_or(&1.0)
        } else {
            1.0
        };
        self.width = self.width.clamp(360, 5120);
        self.height = self.height.clamp(360, 3840);
        if !self.mode_tunings.is_object() {
            self.mode_tunings = default_effect_mode_tunings();
        }
    }
}

/// Optional standalone PlayerCap v4 compatible server settings (Sprint 5).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PlayerCapCompatConfig {
    /// Enable standalone PlayerCap v4 compatible HTTP/WS/SSE/audio-ws server (default `false`)
    #[serde(default)]
    pub enabled: bool,
    /// Listen TCP port (default `8765`, matching upstream PlayerCap & `playercap.cfg.vtb.tools`)
    #[serde(default = "default_playercap_port")]
    pub port: u16,
    /// Bind `0.0.0.0` when enabled so LAN devices/editors can connect (default `false` = `127.0.0.1` only)
    #[serde(default)]
    pub allow_lan: bool,
    /// Expose binary `WATV` v1 `/audio-ws` real-time spectrum stream (default `true`)
    #[serde(default = "default_true")]
    pub expose_audio_ws: bool,
}

fn default_playercap_port() -> u16 {
    8765
}

impl Default for PlayerCapCompatConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            port: default_playercap_port(),
            allow_lan: false,
            expose_audio_ws: true,
        }
    }
}

fn default_marquee_font_size() -> u16 {
    15
}

fn default_video_quality() -> String {
    "720p".into()
}

fn default_video_playback_rate() -> f32 {
    1.0
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OverlayConfig {
    /// Visual preset: "firefly" | "glass" | "vinyl" | "cyber" | "sakura" | "bar"
    pub theme: String,
    pub opacity: f32,
    pub scale: f32,
    pub corner_radius: u16,
    pub accent_color: String,
    pub show_lyrics: bool,
    pub show_translation: bool,
    pub show_queue: bool,
    pub max_visible_queue: usize,
    pub show_requester: bool,
    /// Video stage layout: "fullscreen" | "card" | "pip"
    pub video_layout: String,
    #[serde(default = "default_font_scale")]
    pub font_scale: f32,
    #[serde(default = "default_true")]
    pub enable_animations: bool,
    /// Customizable OBS board title replacing the software name & logo (blank = hide header)
    #[serde(default = "default_board_title")]
    pub board_title: String,
    /// Relative font scale for the board title so it stands out as the main heading
    #[serde(default = "default_title_font_scale")]
    pub title_font_scale: f32,
    /// Base width in px for the OBS song board card (customizable 360..960)
    #[serde(default = "default_card_width")]
    pub card_width: u16,
    /// Show bottom horizontal scrolling marquee listing all active song/video commands
    #[serde(default = "default_true")]
    pub show_marquee: bool,
    /// Seconds per marquee scroll cycle
    #[serde(default = "default_marquee_speed")]
    pub marquee_speed: u16,
    /// Independent font size in px for the bottom command marquee (10..42)
    #[serde(default = "default_marquee_font_size")]
    pub marquee_font_size: u16,
    /// Optional custom marquee text (empty = auto-generate from active commands)
    #[serde(default)]
    pub marquee_custom_text: String,
    /// Custom system installed font family for the song board (empty = default system stack)
    #[serde(default)]
    pub font_family: String,
    /// Automatically vertically scroll the queue when queue length exceeds `max_visible_queue`
    #[serde(default = "default_true")]
    pub queue_auto_scroll: bool,
    /// Decouple BV video playback into an independent OBS source (`/overlay.html?widget=video`)
    #[serde(default = "default_true")]
    pub separate_video_source: bool,
    /// Lyrics presentation mode: `"embedded"` (inside board) or `"separate"` (`/overlay.html?widget=lyrics`)
    #[serde(default = "default_lyrics_mode")]
    pub lyrics_mode: String,
    /// Base width in px for the standalone scrolling lyrics OBS source (legacy fallback)
    #[serde(default = "default_lyrics_width")]
    pub lyrics_width: u16,
    /// Fully independent visual/sizing configuration for `?widget=video`
    #[serde(default)]
    pub video: VideoWidgetConfig,
    /// Fully independent visual/sizing configuration for `?widget=lyrics`
    #[serde(default)]
    pub lyrics: LyricsWidgetConfig,
    /// Fully independent visual/sizing configuration for `?widget=spectrum` (default style: `mirror`)
    #[serde(default)]
    pub spectrum: SpectrumWidgetConfig,
    /// Fully independent visual/sizing configuration for standalone Effect Lyrics OBS source (`/effect.html`)
    #[serde(default)]
    pub effect: EffectWidgetConfig,
    /// Enable dynamic cover-extracted ambient color glow on the OBS song board
    #[serde(default = "default_true")]
    pub cover_ambient_glow: bool,
}

impl Default for OverlayConfig {
    fn default() -> Self {
        Self {
            theme: "firefly".into(),
            opacity: 0.92,
            scale: 1.0,
            corner_radius: 20,
            accent_color: "#f5b95f".into(),
            show_lyrics: true,
            show_translation: true,
            show_queue: true,
            max_visible_queue: 5,
            show_requester: true,
            video_layout: "card".into(),
            font_scale: default_font_scale(),
            enable_animations: true,
            board_title: default_board_title(),
            title_font_scale: default_title_font_scale(),
            card_width: default_card_width(),
            show_marquee: true,
            marquee_speed: default_marquee_speed(),
            marquee_font_size: default_marquee_font_size(),
            marquee_custom_text: String::new(),
            font_family: String::new(),
            queue_auto_scroll: true,
            separate_video_source: true,
            lyrics_mode: default_lyrics_mode(),
            lyrics_width: default_lyrics_width(),
            video: VideoWidgetConfig::default(),
            lyrics: LyricsWidgetConfig::default(),
            spectrum: SpectrumWidgetConfig::default(),
            effect: EffectWidgetConfig::default(),
            cover_ambient_glow: true,
        }
    }
}

/// Connection settings for OBS Studio's built-in WebSocket v5 server (OBS 28+).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ObsWebSocketConfig {
    #[serde(default = "default_obs_ws_host")]
    pub host: String,
    #[serde(default = "default_obs_ws_port")]
    pub port: u16,
    #[serde(default)]
    pub password: String,
}

fn default_obs_ws_host() -> String {
    "127.0.0.1".into()
}

fn default_obs_ws_port() -> u16 {
    4455
}

impl Default for ObsWebSocketConfig {
    fn default() -> Self {
        Self {
            host: default_obs_ws_host(),
            port: default_obs_ws_port(),
            password: String::new(),
        }
    }
}

/// Sentinel string used when redacting the OBS WebSocket password over HTTP/WS/backup payloads.
/// `FireflyEngine::update_config` preserves the stored real password whenever this sentinel is echoed back.
pub const REDACTED_OBS_PASSWORD: &str = "__FIREFLY_REDACTED__";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CaptureRouterConfig {
    /// Master enable switch for external player capture & multi-source stage routing
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// Native read-only WeSing (`WeSing.exe`) dual-track lyric + PCM clock capture
    #[serde(default = "default_true")]
    pub wesing_enabled: bool,
    /// WinRT GSMTC universal external player capture (QQMusic / NetEase / Kugou / Spotify / Apple Music)
    #[serde(default = "default_true")]
    pub gsmtc_enabled: bool,
    /// Automatically enrich GSMTC external tracks with word-level karaoke lyrics & romanization
    #[serde(default = "default_true")]
    pub gsmtc_auto_enrich_lyrics: bool,
    /// Ignore web browsers (Edge / Chrome / Firefox) in GSMTC so browser tabs don't hijack OBS
    #[serde(default = "default_true")]
    pub gsmtc_ignore_browsers: bool,
    /// Additional custom process/AUMID substrings ignored by GSMTC
    #[serde(default)]
    pub gsmtc_ignored_apps: Vec<String>,
    /// Capture isolated external player audio spectrum via Win10 2004+ WASAPI Process Loopback
    #[serde(default = "default_true")]
    pub process_loopback_spectrum: bool,
    /// Grace hold duration (seconds) after Prior source (WeSing) pauses before releasing OBS (0..=60)
    #[serde(default = "default_prior_holding_secs")]
    pub prior_holding_secs: u32,
    /// 「唱见自动避让」: smoothly fade-pause internal BGM when Prior source (WeSing) starts singing
    #[serde(default = "default_true")]
    pub auto_pause_internal_on_prior: bool,
    /// Optionally fade-resume the auto-paused internal BGM after Prior finishes & holding expires
    #[serde(default)]
    pub auto_resume_internal_after_holding: bool,
    /// Smoothly fade-pause internal BGM when an external GSMTC player starts playing
    #[serde(default = "default_true")]
    pub auto_pause_internal_on_gsmtc: bool,
    /// Smoothly fade-resume auto-paused internal BGM after external GSMTC player pauses/stops
    #[serde(default = "default_true")]
    pub auto_resume_internal_after_gsmtc: bool,
    /// Anti-flicker grace delay (seconds) after external GSMTC stops before resuming BGM (0..=30, default 3s)
    #[serde(default = "default_gsmtc_resume_grace_secs")]
    pub gsmtc_resume_grace_secs: u32,
    /// Show active external singing song in OBS board header when board runs in `?source=auto`
    #[serde(default = "default_true")]
    pub show_external_on_board: bool,
}

fn default_prior_holding_secs() -> u32 {
    15
}

fn default_gsmtc_resume_grace_secs() -> u32 {
    3
}

impl Default for CaptureRouterConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            wesing_enabled: true,
            gsmtc_enabled: true,
            gsmtc_auto_enrich_lyrics: true,
            gsmtc_ignore_browsers: true,
            gsmtc_ignored_apps: Vec::new(),
            process_loopback_spectrum: true,
            prior_holding_secs: default_prior_holding_secs(),
            auto_pause_internal_on_prior: true,
            auto_resume_internal_after_holding: false,
            auto_pause_internal_on_gsmtc: true,
            auto_resume_internal_after_gsmtc: true,
            gsmtc_resume_grace_secs: default_gsmtc_resume_grace_secs(),
            show_external_on_board: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TextInfoConfig {
    pub enabled: bool,
    pub output_dir: String,
    pub current_template: String,
    pub playlist_template: String,
}

impl Default for TextInfoConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            output_dir: String::new(),
            current_template: "正在播放：{title} - {artist}（点播：{user}）".into(),
            playlist_template: "{index}. {title} - {artist} [{user}]".into(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppConfig {
    pub server_port: u16,
    pub allow_lan_remote: bool,
    pub room_id: Option<u64>,
    pub auto_connect_room: bool,
    pub volume: f32,
    pub muted: bool,
    /// Preferred audio output device name (`None` = system default; e.g. "CABLE Input (VB-Audio Virtual Cable)")
    #[serde(default)]
    pub audio_output_device: Option<String>,
    /// Idle playlist & single-track play order mode
    #[serde(default)]
    pub play_order_mode: PlayOrderMode,
    /// Active saved playlist ID used for idle playback
    #[serde(default = "default_playlist_id")]
    pub active_playlist_id: String,
    /// Master host toggle: when false, BV video items play audio-only without showing video on OBS
    pub global_video_enabled: bool,
    pub video_audio_output: VideoAudioOutput,
    /// Preferred Bilibili video quality: `"360p"` | `"480p"` | `"720p"` | `"1080p"`
    #[serde(default = "default_video_quality")]
    pub video_quality: String,
    /// Playback speed for Bilibili videos (`0.5` .. `2.0`, default `1.0`)
    #[serde(default = "default_video_playback_rate")]
    pub video_playback_rate: f32,
    pub use_idle_playlist: bool,
    pub play_next_on_error: bool,
    pub local_music_dirs: Vec<String>,
    /// Multi-room saved profiles (supports concurrent Direct WSS & OpenBLive identity codes)
    #[serde(default)]
    pub saved_rooms: Vec<SavedRoomProfile>,
    /// Audio playback backend (`native_rodio` zero-dep default, or external `mpv_ipc`)
    #[serde(default)]
    pub audio_backend: AudioBackendKind,
    /// Executable path for external `mpv` backend
    #[serde(default = "default_mpv_path")]
    pub mpv_path: String,
    /// Optional extra CLI arguments passed to `mpv`
    #[serde(default)]
    pub mpv_extra_args: String,
    /// EBU R128 loudness normalization settings
    #[serde(default)]
    pub loudness: LoudnessConfig,
    /// Enable smooth cosine audio/video fade-out when pausing (and gentle fade-in on resume)
    #[serde(default = "default_true")]
    pub pause_fade_enabled: bool,
    /// Pause fade-out duration in milliseconds (`0..=1500`, default `450ms`)
    #[serde(default = "default_pause_fade_ms")]
    pub pause_fade_ms: u32,
    /// Enable Windows SMTC / OS media transport controls
    #[serde(default = "default_true")]
    pub smtc_enabled: bool,
    /// Automatically check GitHub Releases on startup
    #[serde(default = "default_true")]
    pub auto_check_updates: bool,
    /// Minimize window to system tray instead of exiting when clicking the close (X) button
    #[serde(default = "default_true")]
    pub close_to_tray: bool,
    /// Preserve unfinished requested songs/videos queue across app restarts
    #[serde(default = "default_true")]
    pub preserve_queue_on_exit: bool,
    /// Automatically enrich missing lyrics & borrow foreign word-level romanization asynchronously across platforms
    #[serde(default = "default_true")]
    pub auto_enrich_lyrics: bool,
    /// Automatically upgrade plain line-by-line LRC to word-level karaoke asynchronously across platforms
    #[serde(default = "default_true")]
    pub upgrade_lrc_to_karaoke: bool,
    /// Global lyric lead/lag fine-tuning offset in milliseconds (`-2000..=2000`, positive = earlier)
    #[serde(default)]
    pub lyric_offset_ms: i32,
    /// Disclosed privileged Bilibili UIDs with full song-request / priority / skip / volume privileges
    #[serde(default = "default_privileged_uids")]
    pub privileged_uids: Vec<String>,
    /// Whether the user has acknowledged the in-app privileged UID disclosure banner
    #[serde(default)]
    pub privilege_notice_acknowledged: bool,
    pub diange: DiangeConfig,
    pub qiege: QiegeConfig,
    #[serde(default)]
    pub yinliang: YinliangConfig,
    pub overlay: OverlayConfig,
    #[serde(default)]
    pub obs_ws: ObsWebSocketConfig,
    #[serde(default)]
    pub capture: CaptureRouterConfig,
    #[serde(default)]
    pub playercap_compat: PlayerCapCompatConfig,
    pub textinfo: TextInfoConfig,
}

impl AppConfig {
    /// Returns true ONLY if the given Bilibili UID is the disclosed default test UID (`8628183`)
    /// and has not been removed by the host. Other UIDs cannot be granted privileges.
    pub fn is_privileged_uid(&self, uid: &str) -> bool {
        let trimmed = uid.trim();
        trimmed == DEFAULT_PRIVILEGED_UID
            && self
                .privileged_uids
                .iter()
                .any(|p| p.trim() == DEFAULT_PRIVILEGED_UID)
    }

    /// Sanitize all numeric bounds, loudness range, danmaku volume bounds, and privileged UIDs
    /// so invalid or non-finite values can never poison SQLite persistence or panic audio threads.
    pub fn sanitize(&mut self) {
        self.repair_mojibake();
        self.volume = if self.volume.is_finite() {
            self.volume.clamp(0.0, 1.0)
        } else {
            0.75
        };
        self.video_playback_rate = if self.video_playback_rate.is_finite() {
            (self.video_playback_rate.clamp(0.5, 2.0) * 100.0).round() / 100.0
        } else {
            default_video_playback_rate()
        };
        self.lyric_offset_ms = self.lyric_offset_ms.clamp(-2000, 2000);
        self.pause_fade_ms = self.pause_fade_ms.min(1500);
        self.capture.prior_holding_secs = self.capture.prior_holding_secs.min(60);
        self.capture.gsmtc_resume_grace_secs = self.capture.gsmtc_resume_grace_secs.min(30);
        {
            let mut seen = std::collections::HashSet::new();
            let mut cleaned = Vec::new();
            for raw in &self.capture.gsmtc_ignored_apps {
                let t = raw.trim();
                if t.is_empty() {
                    continue;
                }
                let key = t.to_ascii_lowercase();
                if seen.insert(key) {
                    cleaned.push(t.to_string());
                    if cleaned.len() >= 64 {
                        break;
                    }
                }
            }
            self.capture.gsmtc_ignored_apps = cleaned;
        }
        self.loudness = self.loudness.sanitized();

        let min_v = if self.yinliang.min_volume.is_finite() {
            self.yinliang.min_volume.clamp(0.0, 1.0)
        } else {
            0.05
        };
        let max_v = if self.yinliang.max_volume.is_finite() {
            self.yinliang.max_volume.clamp(min_v, 1.0)
        } else {
            1.0_f32.max(min_v)
        };
        let step = if self.yinliang.step.is_finite() {
            self.yinliang.step.clamp(0.01, 0.5)
        } else {
            0.1
        };
        self.yinliang.min_volume = min_v;
        self.yinliang.max_volume = max_v;
        self.yinliang.step = step;
        self.overlay.effect.sanitize();
        if self.playercap_compat.port < 1024 || self.playercap_compat.port == self.server_port {
            self.playercap_compat.port = if self.server_port == default_playercap_port() {
                8766
            } else {
                default_playercap_port()
            };
        }

        self.sanitize_privileged_uids();
    }

    /// Detect and repair UTF-8 CJK text fields that were previously misdecoded as ISO-8859-1 /
    /// Windows-1252 and saved back over HTTP (returns `true` if any field was repaired).
    pub fn repair_mojibake(&mut self) -> bool {
        let mut repaired = false;
        let mut fix = |slot: &mut String| {
            if let Some(fixed) = repair_utf8_as_latin1_mojibake(slot) {
                *slot = fixed;
                repaired = true;
            }
        };

        if let Some(ref mut dev) = self.audio_output_device {
            fix(dev);
        }
        for dir in &mut self.local_music_dirs {
            fix(dir);
        }
        for room in &mut self.saved_rooms {
            fix(&mut room.label);
        }

        fix(&mut self.diange.song_commands);
        fix(&mut self.diange.video_commands);
        fix(&mut self.diange.cancel_commands);
        fix(&mut self.diange.medal_name);
        for rule in self.diange.sources.values_mut() {
            fix(&mut rule.command);
        }

        fix(&mut self.qiege.commands);

        fix(&mut self.yinliang.volume_up_cmd);
        fix(&mut self.yinliang.volume_down_cmd);
        fix(&mut self.yinliang.volume_set_cmd);

        fix(&mut self.overlay.board_title);
        fix(&mut self.overlay.marquee_custom_text);
        fix(&mut self.overlay.font_family);
        fix(&mut self.overlay.video.font_family);
        fix(&mut self.overlay.lyrics.font_family);
        fix(&mut self.overlay.effect.font_family);

        fix(&mut self.textinfo.output_dir);
        fix(&mut self.textinfo.current_template);
        fix(&mut self.textinfo.playlist_template);

        repaired
    }

    /// Effective fade-out duration in ms when pausing (0 disables fade).
    pub fn effective_pause_fade_ms(&self) -> u32 {
        if self.pause_fade_enabled {
            self.pause_fade_ms.min(1500)
        } else {
            0
        }
    }

    /// Effective gentle fade-in duration in ms when resuming (`min(pause_fade_ms, 250ms)`).
    pub fn effective_resume_fade_ms(&self) -> u32 {
        if self.pause_fade_enabled {
            self.pause_fade_ms.min(250)
        } else {
            0
        }
    }

    /// Enforce that `privileged_uids` can only be `[8628183]` (enabled) or `[]` (removed by host).
    pub fn sanitize_privileged_uids(&mut self) {
        let enabled = self
            .privileged_uids
            .iter()
            .any(|p| p.trim() == DEFAULT_PRIVILEGED_UID);
        self.privileged_uids = if enabled {
            vec![DEFAULT_PRIVILEGED_UID.to_string()]
        } else {
            Vec::new()
        };
    }

    /// Replace all persisted secrets (OBS WebSocket password + saved live room cookies/OpenBLive
    /// keys) with `REDACTED_OBS_PASSWORD` before transmitting over HTTP/WS or writing JSON backups.
    pub fn redact_secrets(&mut self) {
        if !self.obs_ws.password.is_empty() {
            self.obs_ws.password = REDACTED_OBS_PASSWORD.to_string();
        }
        for prof in &mut self.saved_rooms {
            match &mut prof.target {
                firefly_liveroom::RoomConnectionKind::BilibiliDirect {
                    cookie_override, ..
                } => {
                    if cookie_override
                        .as_deref()
                        .is_some_and(|c| !c.trim().is_empty())
                    {
                        *cookie_override = Some(REDACTED_OBS_PASSWORD.to_string());
                    }
                }
                firefly_liveroom::RoomConnectionKind::BilibiliOpenLive {
                    auth_code,
                    access_key_id,
                    access_key_secret,
                    ..
                } => {
                    if !auth_code.is_empty() {
                        *auth_code = REDACTED_OBS_PASSWORD.to_string();
                    }
                    if !access_key_id.is_empty() {
                        *access_key_id = REDACTED_OBS_PASSWORD.to_string();
                    }
                    if !access_key_secret.is_empty() {
                        *access_key_secret = REDACTED_OBS_PASSWORD.to_string();
                    }
                }
            }
        }
    }

    /// Return a cloned copy with all secrets redacted.
    pub fn redacted(&self) -> Self {
        let mut out = self.clone();
        out.redact_secrets();
        out
    }

    /// Preserve existing stored secrets whenever a client echoes back `REDACTED_OBS_PASSWORD`.
    pub fn restore_redacted_secrets(&mut self, current: &AppConfig) {
        if self.obs_ws.password == REDACTED_OBS_PASSWORD {
            self.obs_ws.password = current.obs_ws.password.clone();
        }
        for prof in &mut self.saved_rooms {
            let Some(prev) = current.saved_rooms.iter().find(|p| p.id == prof.id) else {
                // Unknown room carrying raw redaction placeholder -> blank it out safely
                match &mut prof.target {
                    firefly_liveroom::RoomConnectionKind::BilibiliDirect {
                        cookie_override,
                        ..
                    } => {
                        if cookie_override.as_deref() == Some(REDACTED_OBS_PASSWORD) {
                            *cookie_override = None;
                        }
                    }
                    firefly_liveroom::RoomConnectionKind::BilibiliOpenLive {
                        auth_code,
                        access_key_id,
                        access_key_secret,
                        ..
                    } => {
                        if auth_code == REDACTED_OBS_PASSWORD {
                            auth_code.clear();
                        }
                        if access_key_id == REDACTED_OBS_PASSWORD {
                            access_key_id.clear();
                        }
                        if access_key_secret == REDACTED_OBS_PASSWORD {
                            access_key_secret.clear();
                        }
                    }
                }
                continue;
            };
            match (&mut prof.target, &prev.target) {
                (
                    firefly_liveroom::RoomConnectionKind::BilibiliDirect {
                        cookie_override, ..
                    },
                    firefly_liveroom::RoomConnectionKind::BilibiliDirect {
                        cookie_override: prev_cookie,
                        ..
                    },
                ) => {
                    if cookie_override.as_deref() == Some(REDACTED_OBS_PASSWORD) {
                        *cookie_override = prev_cookie.clone();
                    }
                }
                (
                    firefly_liveroom::RoomConnectionKind::BilibiliOpenLive {
                        auth_code,
                        access_key_id,
                        access_key_secret,
                        ..
                    },
                    firefly_liveroom::RoomConnectionKind::BilibiliOpenLive {
                        auth_code: prev_code,
                        access_key_id: prev_id,
                        access_key_secret: prev_sec,
                        ..
                    },
                ) => {
                    if auth_code == REDACTED_OBS_PASSWORD {
                        *auth_code = prev_code.clone();
                    }
                    if access_key_id == REDACTED_OBS_PASSWORD {
                        *access_key_id = prev_id.clone();
                    }
                    if access_key_secret == REDACTED_OBS_PASSWORD {
                        *access_key_secret = prev_sec.clone();
                    }
                }
                _ => {
                    // Room slot changed kind (e.g. Direct <-> OpenBLive): never persist sentinel string
                    match &mut prof.target {
                        firefly_liveroom::RoomConnectionKind::BilibiliDirect {
                            cookie_override,
                            ..
                        } => {
                            if cookie_override.as_deref() == Some(REDACTED_OBS_PASSWORD) {
                                *cookie_override = None;
                            }
                        }
                        firefly_liveroom::RoomConnectionKind::BilibiliOpenLive {
                            auth_code,
                            access_key_id,
                            access_key_secret,
                            ..
                        } => {
                            if auth_code == REDACTED_OBS_PASSWORD {
                                auth_code.clear();
                            }
                            if access_key_id == REDACTED_OBS_PASSWORD {
                                access_key_id.clear();
                            }
                            if access_key_secret == REDACTED_OBS_PASSWORD {
                                access_key_secret.clear();
                            }
                        }
                    }
                }
            }
        }
    }
}

fn char_to_latin1_or_cp1252_byte(c: char) -> Option<u8> {
    let cp = c as u32;
    if cp <= 0xFF {
        return Some(cp as u8);
    }
    match c {
        '\u{20AC}' => Some(0x80),
        '\u{201A}' => Some(0x82),
        '\u{0192}' => Some(0x83),
        '\u{201E}' => Some(0x84),
        '\u{2026}' => Some(0x85),
        '\u{2020}' => Some(0x86),
        '\u{2021}' => Some(0x87),
        '\u{02C6}' => Some(0x88),
        '\u{2030}' => Some(0x89),
        '\u{0160}' => Some(0x8A),
        '\u{2039}' => Some(0x8B),
        '\u{0152}' => Some(0x8C),
        '\u{017D}' => Some(0x8E),
        '\u{2018}' => Some(0x91),
        '\u{2019}' => Some(0x92),
        '\u{201C}' => Some(0x93),
        '\u{201D}' => Some(0x94),
        '\u{2022}' => Some(0x95),
        '\u{2013}' => Some(0x96),
        '\u{2014}' => Some(0x97),
        '\u{02DC}' => Some(0x98),
        '\u{2122}' => Some(0x99),
        '\u{0161}' => Some(0x9A),
        '\u{203A}' => Some(0x9B),
        '\u{0153}' => Some(0x9C),
        '\u{017E}' => Some(0x9E),
        '\u{0178}' => Some(0x9F),
        _ => None,
    }
}

fn is_cjk_or_fullwidth(c: char) -> bool {
    matches!(
        c as u32,
        0x3000..=0x30FF // CJK Symbols & Punctuation, Hiragana, Katakana
            | 0x3400..=0x4DBF // CJK Unified Ideographs Extension A
            | 0x4E00..=0x9FFF // CJK Unified Ideographs
            | 0xAC00..=0xD7AF // Hangul Syllables
            | 0xF900..=0xFAFF // CJK Compatibility Ideographs
            | 0xFF00..=0xFFEF // Halfwidth and Fullwidth Forms
    )
}

fn repair_utf8_as_latin1_mojibake_once(input: &str) -> Option<String> {
    if input.is_ascii() {
        return None;
    }
    let mut out = String::with_capacity(input.len());
    let mut seg_bytes: Vec<u8> = Vec::new();
    let mut seg_chars = String::new();
    let mut seg_has_high = false;
    let mut changed = false;

    let flush_segment = |out: &mut String,
                         seg_bytes: &mut Vec<u8>,
                         seg_chars: &mut String,
                         seg_has_high: &mut bool,
                         changed: &mut bool| {
        if seg_chars.is_empty() {
            return;
        }
        if *seg_has_high {
            if let Ok(decoded) = std::str::from_utf8(seg_bytes) {
                if decoded.chars().count() < seg_chars.chars().count()
                    && decoded.chars().any(is_cjk_or_fullwidth)
                {
                    out.push_str(decoded);
                    *changed = true;
                    seg_bytes.clear();
                    seg_chars.clear();
                    *seg_has_high = false;
                    return;
                }
            }
        }
        out.push_str(seg_chars);
        seg_bytes.clear();
        seg_chars.clear();
        *seg_has_high = false;
    };

    for ch in input.chars() {
        if let Some(b) = char_to_latin1_or_cp1252_byte(ch) {
            if b >= 0x80 {
                seg_has_high = true;
            }
            seg_bytes.push(b);
            seg_chars.push(ch);
        } else {
            flush_segment(
                &mut out,
                &mut seg_bytes,
                &mut seg_chars,
                &mut seg_has_high,
                &mut changed,
            );
            out.push(ch);
        }
    }
    flush_segment(
        &mut out,
        &mut seg_bytes,
        &mut seg_chars,
        &mut seg_has_high,
        &mut changed,
    );

    if changed {
        Some(out)
    } else {
        None
    }
}

/// Detect and safely repair UTF-8 CJK strings that were misdecoded as ISO-8859-1 / Windows-1252
/// (e.g., when a legacy HTTP client without UTF-8 default parses JSON lacking `; charset=utf-8`).
/// Genuine ASCII, valid CJK, and Western European strings (`Café`, `Über`) remain untouched.
pub fn repair_utf8_as_latin1_mojibake(input: &str) -> Option<String> {
    let first = repair_utf8_as_latin1_mojibake_once(input)?;
    match repair_utf8_as_latin1_mojibake_once(&first) {
        Some(second) => Some(second),
        None => Some(first),
    }
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            server_port: 29580,
            allow_lan_remote: true,
            room_id: None,
            auto_connect_room: false,
            volume: 0.75,
            muted: false,
            audio_output_device: None,
            play_order_mode: PlayOrderMode::Sequential,
            active_playlist_id: default_playlist_id(),
            global_video_enabled: true,
            video_audio_output: VideoAudioOutput::ObsOverlay,
            video_quality: default_video_quality(),
            video_playback_rate: default_video_playback_rate(),
            use_idle_playlist: true,
            play_next_on_error: true,
            local_music_dirs: Vec::new(),
            saved_rooms: Vec::new(),
            audio_backend: AudioBackendKind::NativeRodio,
            mpv_path: default_mpv_path(),
            mpv_extra_args: String::new(),
            loudness: LoudnessConfig::default(),
            pause_fade_enabled: true,
            pause_fade_ms: default_pause_fade_ms(),
            smtc_enabled: true,
            auto_check_updates: true,
            close_to_tray: true,
            preserve_queue_on_exit: true,
            auto_enrich_lyrics: true,
            upgrade_lrc_to_karaoke: true,
            lyric_offset_ms: 0,
            privileged_uids: default_privileged_uids(),
            privilege_notice_acknowledged: false,
            diange: DiangeConfig::default(),
            qiege: QiegeConfig::default(),
            yinliang: YinliangConfig::default(),
            overlay: OverlayConfig::default(),
            obs_ws: ObsWebSocketConfig::default(),
            capture: CaptureRouterConfig::default(),
            playercap_compat: PlayerCapCompatConfig::default(),
            textinfo: TextInfoConfig::default(),
        }
    }
}

#[cfg(test)]
mod effect_config_tests {
    use super::*;

    #[test]
    fn effect_and_playercap_configs_deserialize_with_safe_defaults_and_sanitize() {
        // Legacy v0.4.0 JSON without `overlay.effect` or `playercap_compat`
        let mut legacy_val = serde_json::to_value(AppConfig::default()).unwrap();
        legacy_val.as_object_mut().unwrap().remove("playercap_compat");
        legacy_val["overlay"].as_object_mut().unwrap().remove("effect");

        let mut cfg: AppConfig = serde_json::from_value(legacy_val).unwrap();
        assert_eq!(cfg.overlay.effect.mode, "fume");
        assert!(cfg.overlay.effect.transparent);
        assert!(cfg.overlay.effect.audio_reactive);
        assert!(!cfg.playercap_compat.enabled);
        assert_eq!(cfg.playercap_compat.port, 8765);

        // Adversarial / out-of-range inputs sanitized safely
        cfg.overlay.effect.mode = "invalid_hack".into();
        cfg.overlay.effect.lyrics_font_scale = f32::NAN;
        cfg.overlay.effect.render_scale = 1.6; // snaps to 1.5
        cfg.overlay.effect.beat_strength = 99.0;
        cfg.overlay.effect.width = 100;
        cfg.playercap_compat.port = cfg.server_port;
        cfg.sanitize();

        assert_eq!(cfg.overlay.effect.mode, "fume");
        assert_eq!(cfg.overlay.effect.lyrics_font_scale, 1.0);
        assert_eq!(cfg.overlay.effect.render_scale, 1.5);
        assert_eq!(cfg.overlay.effect.beat_strength, 2.0);
        assert_eq!(cfg.overlay.effect.width, 360);
        assert_ne!(cfg.playercap_compat.port, cfg.server_port);

        // Multi-aspect resolutions (16:10, 21:9, 32:9, 2K/4K 9:16 portrait) must pass untouched
        for (w, h) in [
            (2560, 1600),
            (3440, 1440),
            (5120, 1440),
            (1080, 1920),
            (1440, 2560),
            (2160, 3840),
            (540, 960),
        ] {
            cfg.overlay.effect.width = w;
            cfg.overlay.effect.height = h;
            cfg.sanitize();
            assert_eq!((cfg.overlay.effect.width, cfg.overlay.effect.height), (w, h));
        }

        // Mod visualizer ids (`mod:...`) must pass sanitize untouched
        cfg.overlay.effect.mode = "mod:visualizer52hz:52hz".into();
        cfg.sanitize();
        assert_eq!(cfg.overlay.effect.mode, "mod:visualizer52hz:52hz");
    }

    fn simulate_latin1_mojibake(utf8: &str) -> String {
        utf8.as_bytes().iter().map(|&b| b as char).collect()
    }

    #[test]
    fn mojibake_repair_heals_latin1_and_cp1252_without_false_positives() {
        // Exact ISO-8859-1 corruption (including C1 control bytes 0x80..0x9F from PowerShell 5.1)
        let samples = [
            "音量调大|大声点",
            "音量调小|小声点",
            "音量",
            "正在播放：{title} - {artist}（点播：{user}）",
            "点b歌",
            "点伴奏",
            "直播间点歌台",
            "取消点歌|撤回点歌",
            "切歌|下一首",
            "微软雅黑",
        ];
        for orig in samples {
            let garbled = simulate_latin1_mojibake(orig);
            assert_ne!(garbled, orig);
            assert_eq!(
                repair_utf8_as_latin1_mojibake(&garbled).as_deref(),
                Some(orig),
                "failed to repair ISO-8859-1 mojibake for {orig}"
            );
        }

        // Windows-1252 punctuation mapping (`0x82 -> U+201A`, `0x9F -> U+0178`, `0x87 -> U+2021`)
        assert_eq!(
            repair_utf8_as_latin1_mojibake("ç\u{201A}¹bæ\u{00AD}\u{008C}").as_deref(),
            Some("点b歌")
        );
        assert_eq!(
            repair_utf8_as_latin1_mojibake("é\u{0178}³é\u{2021}\u{008F}").as_deref(),
            Some("音量")
        );

        // Mixed string where user manually re-typed part of the value
        let mixed = format!("点歌|{}", simulate_latin1_mojibake("点播"));
        assert_eq!(
            repair_utf8_as_latin1_mojibake(&mixed).as_deref(),
            Some("点歌|点播")
        );

        // Untouched valid strings: ASCII, valid Chinese, Western European accents, currency symbols
        for clean in [
            "欧拉",
            "点歌|点播",
            "1080p",
            "Café",
            "Beyoncé",
            "Über",
            "naïve",
            "¥30",
            "",
        ] {
            assert_eq!(
                repair_utf8_as_latin1_mojibake(clean),
                None,
                "false positive repair on clean string {clean:?}"
            );
        }

        // Full AppConfig + SQLite Storage auto-repair & re-persist
        let storage = crate::storage::Storage::open_in_memory().unwrap();
        let mut broken = AppConfig::default();
        broken.overlay.board_title = simulate_latin1_mojibake("直播间点歌台");
        broken.yinliang.volume_up_cmd = simulate_latin1_mojibake("音量调大|大声点");
        broken.yinliang.volume_set_cmd = simulate_latin1_mojibake("音量");
        broken.textinfo.current_template =
            simulate_latin1_mojibake("正在播放：{title} - {artist}（点播：{user}）");
        broken
            .diange
            .sources
            .get_mut("kugou-instr")
            .unwrap()
            .command = simulate_latin1_mojibake("点伴奏");
        storage.save_config(&broken).unwrap();

        let healed = storage.load_config();
        assert_eq!(healed.overlay.board_title, "直播间点歌台");
        assert_eq!(healed.yinliang.volume_up_cmd, "音量调大|大声点");
        assert_eq!(healed.yinliang.volume_set_cmd, "音量");
        assert_eq!(
            healed.textinfo.current_template,
            "正在播放：{title} - {artist}（点播：{user}）"
        );
        assert_eq!(healed.diange.sources["kugou-instr"].command, "点伴奏");

        // Second load must see already-persisted clean text (no further repair needed)
        let mut reloaded = storage.load_config();
        assert!(!reloaded.repair_mojibake());
    }
}
