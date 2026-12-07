export type MediaKind = "audio" | "video";
export type PlaybackMode = "audio_only" | "video_stage";
export type RequestPriority =
  | "normal"
  | "medal"
  | "captain"
  | "guard"
  | "admiral"
  | "governor"
  | "admin"
  | "gift"
  | "host"
  | "developer";

export interface PriorityBadgeMeta {
  label: string;
  shortLabel: string;
  className: string;
}

export function getPriorityBadge(
  priority: RequestPriority | string | undefined,
  scPriceCny?: number | null,
): PriorityBadgeMeta | null {
  switch (priority) {
    case "developer":
      return {
        label: "开发者优先",
        shortLabel: "开发者",
        className:
          "border-violet-300/55 bg-gradient-to-r from-violet-500/35 to-fuchsia-500/30 font-semibold text-violet-100",
      };
    case "host":
      return {
        label: "主播优先",
        shortLabel: "主播",
        className: "border-amber-300/50 bg-amber-500/25 font-semibold text-amber-100",
      };
    case "gift":
      return {
        label: scPriceCny ? `SC ¥${scPriceCny} 插队` : "SC 插队",
        shortLabel: scPriceCny ? `SC ¥${scPriceCny}` : "SC",
        className:
          "border-amber-300/55 bg-gradient-to-r from-amber-500/35 to-orange-500/30 font-semibold text-amber-100",
      };
    case "admin":
      return {
        label: "房管优先",
        shortLabel: "房管",
        className: "border-sky-400/45 bg-sky-500/25 font-medium text-sky-100",
      };
    case "governor":
      return {
        label: "总督优先",
        shortLabel: "总督",
        className:
          "border-rose-400/55 bg-gradient-to-r from-rose-500/35 to-amber-500/25 font-semibold text-rose-100",
      };
    case "admiral":
      return {
        label: "提督优先",
        shortLabel: "提督",
        className: "border-fuchsia-400/45 bg-fuchsia-500/25 font-medium text-fuchsia-100",
      };
    case "captain":
    case "guard":
      return {
        label: "舰长优先",
        shortLabel: "舰长",
        className: "border-pink-400/40 bg-pink-500/20 font-medium text-pink-200",
      };
    case "medal":
      return {
        label: "灯牌优先",
        shortLabel: "灯牌",
        className: "border-emerald-400/40 bg-emerald-500/20 font-medium text-emerald-200",
      };
    default:
      return null;
  }
}

export function getGuardBadge(guardLevel: number): { label: string; className: string } | null {
  if (guardLevel === 1) {
    return {
      label: "总督",
      className: "border-rose-400/50 bg-rose-500/25 text-rose-100",
    };
  }
  if (guardLevel === 2) {
    return {
      label: "提督",
      className: "border-fuchsia-400/45 bg-fuchsia-500/25 text-fuchsia-100",
    };
  }
  if (guardLevel === 3) {
    return {
      label: "舰长",
      className: "border-pink-400/40 bg-pink-500/20 text-pink-200",
    };
  }
  return null;
}
export type PlayerStatus = "idle" | "loading" | "playing" | "paused" | "error";
export type ConnectionState = "disconnected" | "connecting" | "connected" | "reconnecting";
export type BlacklistKind = "keyword" | "title" | "user_uid" | "bvid";
export type VideoAudioOutput = "obs_overlay" | "desktop_preview";
export type PlayOrderMode = "sequential" | "shuffle" | "repeat_one";
export type AutoPlayMode = "auto_all" | "audio_only_auto" | "manual_all";
export type AudioBackendKind = "native_rodio" | "mpv_ipc";

export interface LoudnessConfig {
  enabled: boolean;
  target_lufs: number;
  min_gain_db: number;
  max_gain_db: number;
}

export interface MpvProbeResult {
  available: boolean;
  version?: string | null;
  path: string;
  message: string;
}

export type UpdateStage =
  | "idle"
  | "checking"
  | "available"
  | "downloading"
  | "verifying"
  | "ready"
  | "error";

export interface UpdateCheckResult {
  current_version: string;
  latest_version?: string | null;
  has_update: boolean;
  release_name?: string | null;
  release_notes?: string | null;
  html_url?: string | null;
  asset_download_url?: string | null;
  published_at?: string | null;
  checked_at_ms: number;
  status_message: string;
  source?: "china_mirror" | "github" | string;
  verified?: boolean;
  can_download?: boolean;
  stage?: UpdateStage;
  installer_file_name?: string | null;
  installer_size?: number;
  installer_sha256?: string | null;
  downloaded_bytes?: number;
  total_bytes?: number;
  percent?: number;
  speed_bytes_per_sec?: number;
  error?: string | null;
}

export type RoomConnectionKind =
  | {
      kind: "bilibili_direct";
      room_id: number;
      cookie_override?: string | null;
    }
  | {
      kind: "bilibili_open_live";
      auth_code: string;
      access_key_id: string;
      access_key_secret: string;
      app_id: number;
      endpoint?: string | null;
    };

export interface SavedRoomProfile {
  id: string;
  label: string;
  auto_connect: boolean;
  target: RoomConnectionKind;
}

export interface RoomStatusInfo {
  id: string;
  label: string;
  kind: "bilibili_direct" | "bilibili_open_live" | string;
  room_id?: number | null;
  state: ConnectionState;
  message?: string | null;
}

export interface AudioDeviceInfo {
  name: string;
  is_default: boolean;
}

export interface SavedPlaylist {
  id: string;
  name: string;
  items: QueueItem[];
  source_uri?: string | null;
  auto_daily_sync?: boolean;
  last_synced_date?: string | null;
  updated_at_ms?: number;
}

export interface YinliangConfig {
  enabled: boolean;
  allow_admin: boolean;
  allow_guard: boolean;
  volume_up_cmd: string;
  volume_down_cmd: string;
  volume_set_cmd: string;
  step: number;
  min_volume: number;
  max_volume: number;
}

export interface Picture {
  url: string;
}

export interface MediaMeta {
  provider: string;
  identifier: string;
}

export interface MediaInfo {
  title: string;
  artist: string;
  artists: string[];
  album: string;
  cover: Picture;
  duration_secs?: number | null;
  media_kind: MediaKind;
  meta: MediaMeta;
}

export interface LyricWord {
  start: number;
  duration: number;
  text: string;
}

export interface FuriganaSegment {
  text: string;
  ruby?: string | null;
}

export interface LyricLine {
  time: number;
  end_time?: number | null;
  text: string;
  words?: LyricWord[];
  roma_words?: LyricWord[];
  furigana?: FuriganaSegment[];
}

export interface Lyrics {
  lang: string;
  lines: LyricLine[];
}

export interface LyricContext {
  now: LyricLine;
  index: number;
  total: number;
  prev: LyricLine[];
  next: LyricLine[];
}

export interface FanMedal {
  name: string;
  level: number;
  is_lighted?: boolean;
  is_current_room?: boolean;
  room_id?: number | null;
  anchor_uid?: number | null;
}

export interface LiveUser {
  uid: string;
  name: string;
  is_anchor?: boolean;
  is_admin: boolean;
  guard_level: number;
  medal?: FanMedal | null;
}

export interface DanmakuMessage {
  room_id: number;
  text: string;
  user: LiveUser;
  timestamp_ms: number;
  sc_price_cny?: number | null;
}

export interface QueueItem {
  id: string;
  media: MediaInfo;
  requester: LiveUser;
  playback_mode: PlaybackMode;
  priority: RequestPriority;
  requested_at_ms: number;
  is_idle: boolean;
  sc_price_cny?: number | null;
}

export interface BlacklistEntry {
  id: string;
  kind: BlacklistKind;
  value: string;
  exact: boolean;
  reason: string;
}

export const REDACTED_OBS_PASSWORD = "__FIREFLY_REDACTED__";

export interface NowPlaying {
  item: QueueItem;
  effective_mode: PlaybackMode;
  stream_token?: string | null;
  proxy_url?: string | null;
  duration_secs: number;
  position_secs: number;
  position_at_ms?: number;
  source_label?: string | null;
  video_quality_label?: string | null;
  initial_seek_secs?: number;
  measured_lufs?: number | null;
  loudness_gain_db?: number | null;
  lyrics: Lyrics[];
  lyric_now?: LyricContext | null;
  lyric_trans?: LyricLine | null;
  lyric_roma?: LyricLine | null;
}

export interface SourceRule {
  enable: boolean;
  command: string;
  priority: number;
}

export interface DiangeConfig {
  enabled: boolean;
  song_commands: string;
  video_commands: string;
  cancel_commands?: string;
  allow_everyone: boolean;
  allow_guard: boolean;
  allow_admin: boolean;
  medal_name: string;
  medal_min_level: number;
  queue_max: number;
  user_max: number;
  cooldown_secs: number;
  guard_priority_insert: boolean;
  sc_priority_insert?: boolean;
  sc_min_price_cny?: number;
  sc_bypass_limits?: boolean;
  sc_sort_by_price?: boolean;
  sc_skip_current_playing?: boolean;
  skip_idle_on_request: boolean;
  dedupe_in_queue: boolean;
  max_audio_duration_secs: number;
  max_video_duration_secs: number;
  skip_on_play_exceed: boolean;
  skip_on_reach_exceed: boolean;
  default_bv_video_mode: boolean;
  manual_only_mode?: boolean;
  auto_play_mode?: AutoPlayMode;
  sources: Record<string, SourceRule>;
}

export function getAutoPlayMode(diange: DiangeConfig): AutoPlayMode {
  if (diange.auto_play_mode && diange.auto_play_mode !== "auto_all") {
    return diange.auto_play_mode;
  }
  if (diange.manual_only_mode) {
    return "manual_all";
  }
  return diange.auto_play_mode ?? "auto_all";
}

export interface QiegeConfig {
  enabled: boolean;
  commands: string;
  allow_requester: boolean;
  allow_guard: boolean;
  allow_admin: boolean;
  vote_skip_threshold: number;
}

export interface VideoWidgetConfig {
  theme: "minimal" | "firefly" | "glass" | "vinyl" | "cyber" | "sakura" | string;
  accent_color: string;
  fill_canvas: boolean;
  width: number;
  scale: number;
  font_scale: number;
  opacity: number;
  corner_radius: number;
  show_hud: boolean;
  show_requester: boolean;
  show_progress: boolean;
  enable_animations: boolean;
  font_family?: string;
}

export type LyricEffectStyle =
  | "karaoke_sweep"
  | "spring_glow"
  | "apple_depth"
  | "neon_stroke"
  | "clean_broadcast";

export interface LyricsWidgetConfig {
  theme: "transparent" | "pill" | "firefly" | "glass" | "vinyl" | "cyber" | "sakura" | string;
  accent_color: string;
  text_color: string;
  width: number;
  scale: number;
  font_scale: number;
  opacity: number;
  corner_radius: number;
  align: "left" | "center" | "right" | string;
  show_prev_next: boolean;
  show_translation: boolean;
  enable_animations: boolean;
  font_family?: string;
  effect_style?: LyricEffectStyle | string;
  show_roma?: boolean;
  show_furigana?: boolean;
  stroke_width?: number;
  active_glow?: boolean;
}

export type SpectrumStyle = "mirror" | "bars" | "wave" | "ring";
export type SpectrumColorMode = "accent" | "cover_auto" | "rainbow";

export interface SpectrumWidgetConfig {
  style: SpectrumStyle | string;
  theme: "transparent" | "firefly" | "glass" | "cyber" | "sakura" | string;
  width: number;
  height: number;
  bar_count: number;
  color_mode: SpectrumColorMode | string;
  accent_color: string;
  secondary_color: string;
  opacity: number;
  scale: number;
  sensitivity: number;
  glow: boolean;
  corner_radius: number;
}

export interface SpectrumFrame {
  ts_ms: number;
  bands: number[];
  rms: number;
  peak_l: number;
  peak_r: number;
  active: boolean;
  bass?: number;
  low_mid?: number;
  mid?: number;
  vocal?: number;
  treble?: number;
  beat_pulse?: number;
  downbeat_pulse?: number;
  beat_seq?: number;
  downbeat_seq?: number;
  vocal_onset_seq?: number;
}

export interface EffectWidgetConfig {
  mode: string;
  transparent: boolean;
  background_mode: "latent" | "common" | "monet" | "nomand" | "sora" | "url" | string;
  is_daylight: boolean;
  color_mode: "cover_auto" | "custom" | string;
  primary_color: string;
  accent_color: string;
  secondary_color: string;
  background_color: string;
  font_family: string;
  font_weight: number;
  lyrics_font_scale: number;
  subtitle_font_scale: number;
  opacity: number;
  subtitle_content_mode: "translation" | "romanization" | "both" | "none" | string;
  subtitle_overlay_background: boolean;
  audio_reactive: boolean;
  beat_strength: number;
  render_scale: 0.5 | 0.75 | 1 | 1.5 | 2 | number;
  antialias: "auto" | "on" | "off" | string;
  static_mode: boolean;
  show_now_playing_card: boolean;
  width: number;
  height: number;
  mode_tunings: Record<string, unknown>;
}

export interface PlayerCapCompatConfig {
  enabled: boolean;
  port: number;
  allow_lan: boolean;
  expose_audio_ws: boolean;
}

export interface PlayerCapRuntimeStatus {
  enabled: boolean;
  running: boolean;
  port: number;
  allow_lan: boolean;
  expose_audio_ws: boolean;
  ws_clients: number;
  audio_ws_clients: number;
  active_player: string;
  error?: string | null;
}

export interface EffectModInfo {
  id: string;
  name: string;
  version: string;
  author: string;
  description: string;
  client: string;
  preview?: string | null;
  enabled: boolean;
  revision: number;
  installed_at_ms: number;
  file_count: number;
  total_bytes: number;
  folium_api: number;
  error?: string | null;
}

export type FoliumSettingLocalized = string | Record<string, string>;

export interface FoliumSettingOption {
  value: string;
  label: FoliumSettingLocalized;
}

export interface FoliumSettingField {
  key: string;
  type: "number" | "boolean" | "select" | "string" | "color" | string;
  label: FoliumSettingLocalized;
  description?: FoliumSettingLocalized;
  min?: number;
  max?: number;
  step?: number;
  options?: FoliumSettingOption[];
  defaultValue?: unknown;
}

export interface FoliumModVisualizerDescriptor {
  mode: string;
  modId: string;
  modName: string;
  visualizerId: string;
  label: string;
  order: number;
  settings: FoliumSettingField[];
}

export interface OverlayConfig {
  theme: "firefly" | "glass" | "vinyl" | "cyber" | "sakura" | "bar" | string;
  opacity: number;
  scale: number;
  corner_radius: number;
  accent_color: string;
  show_lyrics: boolean;
  show_translation: boolean;
  show_queue: boolean;
  max_visible_queue: number;
  show_requester: boolean;
  video_layout: "fullscreen" | "card" | "pip" | string;
  font_scale?: number;
  enable_animations?: boolean;
  board_title?: string;
  title_font_scale?: number;
  card_width?: number;
  show_marquee?: boolean;
  marquee_speed?: number;
  marquee_font_size?: number;
  marquee_custom_text?: string;
  font_family?: string;
  queue_auto_scroll?: boolean;
  separate_video_source?: boolean;
  lyrics_mode?: "embedded" | "separate" | string;
  lyrics_width?: number;
  video?: VideoWidgetConfig;
  lyrics?: LyricsWidgetConfig;
  spectrum?: SpectrumWidgetConfig;
  effect?: EffectWidgetConfig;
  cover_ambient_glow?: boolean;
}

export const DEFAULT_VIDEO_WIDGET: VideoWidgetConfig = {
  theme: "firefly",
  accent_color: "#38bdf8",
  fill_canvas: true,
  width: 960,
  scale: 1.0,
  font_scale: 1.1,
  opacity: 1.0,
  corner_radius: 16,
  show_hud: true,
  show_requester: true,
  show_progress: true,
  enable_animations: true,
  font_family: "",
};

export const DEFAULT_LYRICS_WIDGET: LyricsWidgetConfig = {
  theme: "transparent",
  accent_color: "#f5b95f",
  text_color: "#ffffff",
  width: 780,
  scale: 1.0,
  font_scale: 1.2,
  opacity: 0.98,
  corner_radius: 18,
  align: "center",
  show_prev_next: true,
  show_translation: true,
  enable_animations: true,
  font_family: "",
  effect_style: "karaoke_sweep",
  show_roma: true,
  show_furigana: true,
  stroke_width: 2,
  active_glow: true,
};

export const DEFAULT_SPECTRUM_WIDGET: SpectrumWidgetConfig = {
  style: "mirror",
  theme: "transparent",
  width: 760,
  height: 120,
  bar_count: 32,
  color_mode: "accent",
  accent_color: "#f5b95f",
  secondary_color: "#38bdf8",
  opacity: 0.95,
  scale: 1.0,
  sensitivity: 1.0,
  glow: true,
  corner_radius: 16,
};

export function resolveVideoWidget(overlay: OverlayConfig): VideoWidgetConfig {
  return {
    ...DEFAULT_VIDEO_WIDGET,
    ...(overlay.video ?? {}),
  };
}

export function resolveLyricsWidget(overlay: OverlayConfig): LyricsWidgetConfig {
  return {
    ...DEFAULT_LYRICS_WIDGET,
    width: overlay.lyrics?.width ?? overlay.lyrics_width ?? DEFAULT_LYRICS_WIDGET.width,
    ...(overlay.lyrics ?? {}),
  };
}

export const DEFAULT_EFFECT_WIDGET: EffectWidgetConfig = {
  mode: "fume",
  transparent: true,
  background_mode: "latent",
  is_daylight: false,
  color_mode: "cover_auto",
  primary_color: "#f8fafc",
  accent_color: "#f5b95f",
  secondary_color: "#38bdf8",
  background_color: "#090d1a",
  font_family: "",
  font_weight: 600,
  lyrics_font_scale: 1.0,
  subtitle_font_scale: 1.0,
  opacity: 1.0,
  subtitle_content_mode: "translation",
  subtitle_overlay_background: false,
  audio_reactive: true,
  beat_strength: 1.0,
  render_scale: 1.0,
  antialias: "auto",
  static_mode: false,
  show_now_playing_card: false,
  width: 1920,
  height: 1080,
  mode_tunings: {},
};

export function resolveEffectWidget(overlay: OverlayConfig): EffectWidgetConfig {
  return {
    ...DEFAULT_EFFECT_WIDGET,
    ...(overlay.effect ?? {}),
    mode_tunings:
      overlay.effect?.mode_tunings && typeof overlay.effect.mode_tunings === "object"
        ? overlay.effect.mode_tunings
        : {},
  };
}

export const DEFAULT_PLAYERCAP_COMPAT: PlayerCapCompatConfig = {
  enabled: false,
  port: 8765,
  allow_lan: false,
  expose_audio_ws: true,
};

export function resolveSpectrumWidget(overlay: OverlayConfig): SpectrumWidgetConfig {
  return {
    ...DEFAULT_SPECTRUM_WIDGET,
    ...(overlay.spectrum ?? {}),
  };
}

export interface ObsWebSocketConfig {
  host: string;
  port: number;
  password: string;
}

export interface ObsProbeStatus {
  obs_running: boolean;
  obs_process_name?: string | null;
  ws_reachable: boolean;
  ws_authenticated: boolean;
  auth_required: boolean;
  obs_version?: string | null;
  obs_ws_version?: string | null;
  current_scene?: string | null;
  scenes: string[];
  existing_firefly_sources: string[];
  canvas_width?: number | null;
  canvas_height?: number | null;
  message: string;
}

export interface ObsInjectResult {
  scene_name: string;
  created: string[];
  updated: string[];
  refreshed: string[];
  message: string;
}

export type StageSourceKind = "internal" | "we_sing" | "gsmtc";
export type CapturePhase = "idle" | "loading" | "playing" | "paused";
export type ObsSourceParam = "auto" | "internal" | "wesing";

export type StageRoutingState =
  | { state: "idle" }
  | { state: "active" }
  | { state: "holding"; remaining_ms: number };

export type CapturePermissionState =
  | { state: "ok" }
  | { state: "needs_elevation"; target_exe: string }
  | { state: "unsupported_platform" };

export interface CaptureSourceStatus {
  kind: "we_sing" | "gsmtc" | string;
  id: string;
  label: string;
  enabled: boolean;
  phase: CapturePhase;
  permission: CapturePermissionState;
  active_title?: string | null;
  active_artist?: string | null;
  audio_pid?: number | null;
  message?: string | null;
}

export interface StageOutputView {
  source: StageSourceKind;
  source_id: string;
  source_label: string;
  routing_state: StageRoutingState;
  status: PlayerStatus;
  track_key: string;
  title: string;
  artist: string;
  album: string;
  cover_url: string;
  requester_name?: string | null;
  duration_secs: number;
  position_secs: number;
  position_at_ms?: number;
  playback_rate?: number;
  lyrics: Lyrics[];
  lyric_now?: LyricContext | null;
  lyric_trans?: LyricLine | null;
  lyric_roma?: LyricLine | null;
  audio_pid?: number | null;
}

export interface CaptureOverview {
  active_source: StageSourceKind;
  active_source_id: string;
  active_source_label: string;
  routing_state: StageRoutingState;
  internal_ducked_by_prior: boolean;
  internal_ducked_by_external?: boolean;
  ducked_by_label?: string | null;
  wasapi_helper_active: boolean;
  wasapi_helper_pid?: number | null;
  sources: CaptureSourceStatus[];
}

export interface CaptureRouterConfig {
  enabled: boolean;
  wesing_enabled: boolean;
  gsmtc_enabled: boolean;
  gsmtc_auto_enrich_lyrics: boolean;
  gsmtc_ignore_browsers: boolean;
  gsmtc_ignored_apps: string[];
  process_loopback_spectrum: boolean;
  prior_holding_secs: number;
  auto_pause_internal_on_prior: boolean;
  auto_resume_internal_after_holding: boolean;
  auto_pause_internal_on_gsmtc: boolean;
  auto_resume_internal_after_gsmtc: boolean;
  gsmtc_resume_grace_secs: number;
  show_external_on_board: boolean;
}

export const DEFAULT_CAPTURE_ROUTER_CONFIG: CaptureRouterConfig = {
  enabled: true,
  wesing_enabled: true,
  gsmtc_enabled: true,
  gsmtc_auto_enrich_lyrics: true,
  gsmtc_ignore_browsers: true,
  gsmtc_ignored_apps: [],
  process_loopback_spectrum: true,
  prior_holding_secs: 15,
  auto_pause_internal_on_prior: true,
  auto_resume_internal_after_holding: false,
  auto_pause_internal_on_gsmtc: true,
  auto_resume_internal_after_gsmtc: true,
  gsmtc_resume_grace_secs: 3,
  show_external_on_board: true,
};

export function resolveCaptureConfig(cfg?: AppConfig | null): CaptureRouterConfig {
  return {
    ...DEFAULT_CAPTURE_ROUTER_CONFIG,
    ...(cfg?.capture ?? {}),
  };
}

/** Adapt a routed `StageOutputView` (Internal / WeSing / GSMTC) into `NowPlaying` for `LyricStage` & OBS widgets. */
export function stageOutputToNowPlaying(view: StageOutputView): NowPlaying {
  const providerKey = view.source === "we_sing" ? "wesing" : view.source_id;
  return {
    item: {
      id: `stage:${view.source_id}:${view.track_key}`,
      media: {
        title: view.title,
        artist: view.artist,
        artists: view.artist ? [view.artist] : [],
        album: view.album || view.source_label,
        cover: { url: view.cover_url || "" },
        duration_secs: view.duration_secs > 0 ? Math.round(view.duration_secs) : null,
        media_kind: "audio",
        meta: {
          provider: providerKey,
          identifier: view.track_key,
        },
      },
      requester: {
        uid: "stage",
        name: view.requester_name ?? "",
        is_admin: false,
        guard_level: 0,
      },
      playback_mode: "audio_only",
      priority: "normal",
      requested_at_ms: view.position_at_ms ?? Date.now(),
      is_idle: false,
    },
    effective_mode: "audio_only",
    stream_token: null,
    proxy_url: null,
    duration_secs: view.duration_secs,
    position_secs: view.position_secs,
    position_at_ms: view.position_at_ms ?? Date.now(),
    source_label: view.source_label,
    lyrics: view.lyrics ?? [],
    lyric_now: view.lyric_now ?? null,
    lyric_trans: view.lyric_trans ?? null,
    lyric_roma: view.lyric_roma ?? null,
  };
}

export interface TextInfoConfig {
  enabled: boolean;
  output_dir: string;
  current_template: string;
  playlist_template: string;
}

export interface AppConfig {
  server_port: number;
  allow_lan_remote: boolean;
  room_id?: number | null;
  auto_connect_room: boolean;
  volume: number;
  muted: boolean;
  pause_fade_enabled?: boolean;
  pause_fade_ms?: number;
  audio_output_device?: string | null;
  play_order_mode: PlayOrderMode;
  active_playlist_id: string;
  global_video_enabled: boolean;
  video_audio_output: VideoAudioOutput;
  video_quality?: "360p" | "480p" | "720p" | "1080p" | string;
  video_playback_rate?: number;
  use_idle_playlist: boolean;
  play_next_on_error: boolean;
  local_music_dirs: string[];
  saved_rooms: SavedRoomProfile[];
  audio_backend: AudioBackendKind;
  mpv_path: string;
  mpv_extra_args: string;
  loudness: LoudnessConfig;
  smtc_enabled: boolean;
  auto_check_updates: boolean;
  close_to_tray?: boolean;
  preserve_queue_on_exit?: boolean;
  auto_enrich_lyrics?: boolean;
  upgrade_lrc_to_karaoke?: boolean;
  lyric_offset_ms?: number;
  privileged_uids?: string[];
  privilege_notice_acknowledged?: boolean;
  diange: DiangeConfig;
  qiege: QiegeConfig;
  yinliang: YinliangConfig;
  overlay: OverlayConfig;
  obs_ws?: ObsWebSocketConfig;
  capture?: CaptureRouterConfig;
  playercap_compat?: PlayerCapCompatConfig;
  textinfo: TextInfoConfig;
}

export interface ToastNotice {
  id: string;
  level: "info" | "success" | "warning" | "error" | string;
  title: string;
  detail: string;
  timestamp_ms: number;
}

export interface StageSnapshot {
  status: PlayerStatus;
  now_playing?: NowPlaying | null;
  queue: QueueItem[];
  idle_playlist: QueueItem[];
  saved_playlists: SavedPlaylist[];
  active_playlist_id: string;
  history: QueueItem[];
  blacklist: BlacklistEntry[];
  recent_danmaku: DanmakuMessage[];
  room_id?: number | null;
  room_state: ConnectionState;
  room_message?: string | null;
  rooms: RoomStatusInfo[];
  active_audio_backend: AudioBackendKind;
  last_update_check?: UpdateCheckResult | null;
  vote_skip_count: number;
  stage_output?: StageOutputView | null;
  wesing_output?: StageOutputView | null;
  capture?: CaptureOverview | null;
  config: AppConfig;
}

export interface ProviderAuthStatus {
  provider: string;
  display_name: string;
  supports_qr_login: boolean;
  qr_channels?: string[];
  supports_cookie: boolean;
  supports_video: boolean;
  logged_in: boolean;
  nickname?: string | null;
}

export interface QrLoginSession {
  provider: string;
  url: string;
  key: string;
  channel?: string | null;
  image_data_url?: string | null;
}

export interface QrLoginPollResult {
  status: "pending" | "scanned" | "success" | "expired" | "error";
  message: string;
  nickname?: string | null;
}

export interface DesktopLyricsStatus {
  visible: boolean;
  click_through: boolean;
}

export interface FireflyBackupBundle {
  format_version: number;
  app_version: string;
  exported_at_ms: number;
  config: AppConfig;
  saved_playlists: SavedPlaylist[];
  blacklist: BlacklistEntry[];
}

export type EngineEvent =
  | { event: "snapshot"; data: StageSnapshot }
  | { event: "status_changed"; data: PlayerStatus }
  | { event: "now_playing_changed"; data: NowPlaying | null }
  | {
      event: "progress_tick";
      data: {
        position_secs: number;
        duration_secs: number;
        lyric_now?: LyricContext | null;
        lyric_trans?: LyricLine | null;
        lyric_roma?: LyricLine | null;
        server_ts_ms?: number;
        is_paused?: boolean;
        playback_rate?: number;
      };
    }
  | { event: "queue_updated"; data: QueueItem[] }
  | { event: "danmaku_received"; data: DanmakuMessage }
  | {
      event: "room_status_changed";
      data: {
        room_id?: number | null;
        state: ConnectionState;
        message?: string | null;
      };
    }
  | { event: "rooms_updated"; data: RoomStatusInfo[] }
  | { event: "config_updated"; data: AppConfig }
  | { event: "update_checked"; data: UpdateCheckResult }
  | { event: "video_seek"; data: { track_id: string; position_secs: number } }
  | { event: "video_playback_rate_changed"; data: number }
  | {
      event: "stage_output_changed";
      data: {
        auto_view?: StageOutputView | null;
        wesing_view?: StageOutputView | null;
        capture: CaptureOverview;
      };
    }
  | {
      event: "stage_progress_tick";
      data: {
        source: StageSourceKind;
        source_id: string;
        position_secs: number;
        duration_secs: number;
        lyric_now?: LyricContext | null;
        lyric_trans?: LyricLine | null;
        lyric_roma?: LyricLine | null;
        server_ts_ms?: number;
        is_paused?: boolean;
        playback_rate?: number;
      };
    }
  | { event: "toast"; data: ToastNotice };

export function formatTime(secs?: number | null): string {
  if (!secs || !Number.isFinite(secs) || secs < 0) return "00:00";
  const total = Math.floor(secs);
  const m = Math.floor(total / 60);
  const s = total % 60;
  return `${String(m).padStart(2, "0")}:${String(s).padStart(2, "0")}`;
}

export function providerBadge(
  provider: string,
  sourceLabel?: string | null,
): { label: string; color: string } {
  switch (provider) {
    case "netease":
      return { label: "网易云", color: "bg-rose-500/20 text-rose-300 border-rose-500/30" };
    case "qq":
      return { label: "QQ音乐", color: "bg-emerald-500/20 text-emerald-300 border-emerald-500/30" };
    case "kuwo":
      return { label: "酷我", color: "bg-yellow-500/20 text-yellow-200 border-yellow-500/30" };
    case "kugou":
      return { label: "酷狗", color: "bg-blue-500/20 text-blue-300 border-blue-500/30" };
    case "kugou-instr":
      return { label: "酷狗伴奏", color: "bg-indigo-500/20 text-indigo-300 border-indigo-500/30" };
    case "migu":
      return { label: "咪咕", color: "bg-fuchsia-500/20 text-fuchsia-300 border-fuchsia-500/30" };
    case "bilibili-video":
      return { label: "B站 BV", color: "bg-sky-500/20 text-sky-300 border-sky-500/30" };
    case "bilibili":
      return { label: "B站音频", color: "bg-cyan-500/20 text-cyan-300 border-cyan-500/30" };
    case "local":
      return { label: "本地", color: "bg-amber-500/20 text-amber-300 border-amber-500/30" };
    case "manual":
      return { label: "手动点歌", color: "bg-violet-500/20 text-violet-200 border-violet-400/35" };
    case "wesing":
      return { label: "全民K歌", color: "bg-amber-500/25 text-amber-200 border-amber-400/50" };
    case "gsmtc:apple_music":
      return { label: "Apple Music", color: "bg-rose-500/25 text-rose-200 border-rose-400/45" };
    case "gsmtc:qqmusic":
      return { label: "QQ音乐 · 外源", color: "bg-emerald-500/25 text-emerald-200 border-emerald-400/45" };
    case "gsmtc:netease":
      return { label: "网易云 · 外源", color: "bg-rose-500/25 text-rose-200 border-rose-400/45" };
    case "gsmtc:kugou":
      return { label: "酷狗 · 外源", color: "bg-blue-500/25 text-blue-200 border-blue-400/45" };
    case "gsmtc:kuwo":
      return { label: "酷我 · 外源", color: "bg-yellow-500/25 text-yellow-200 border-yellow-400/45" };
    case "gsmtc:spotify":
      return { label: "Spotify", color: "bg-emerald-500/25 text-emerald-200 border-emerald-400/45" };
    case "gsmtc:soda":
      return { label: "汽水音乐", color: "bg-cyan-500/25 text-cyan-200 border-cyan-400/45" };
    default:
      if (provider.startsWith("gsmtc:")) {
        return {
          label: sourceLabel?.trim() || "外部播放器",
          color: "bg-cyan-500/20 text-cyan-200 border-cyan-400/40",
        };
      }
      return { label: sourceLabel?.trim() || provider, color: "bg-slate-500/20 text-slate-300 border-slate-500/30" };
  }
}

/**
 * Extract a direct Bilibili video browser URL (`https://www.bilibili.com/video/BV...`)
 * if this queue item represents a BV/av video request, or `null` for normal songs.
 */
export function extractBilibiliVideoUrl(item: QueueItem): string | null {
  const id = (item.media.meta.identifier || "").trim();
  const provider = item.media.meta.provider;

  if (provider === "bilibili-video" && id) {
    if (/^(BV[0-9A-Za-z]{10}|av\d+)(\?p=\d+)?$/i.test(id)) {
      return `https://www.bilibili.com/video/${id}`;
    }
  }
  // Also catch BV/av IDs routed via Bilibili music zone (`bilibili`) or manual raw entry
  const idMatch = id.match(/^(BV[0-9A-Za-z]{10}(?:\?p=\d+)?|av\d+(?:\?p=\d+)?)$/i);
  if (idMatch) {
    return `https://www.bilibili.com/video/${idMatch[1]}`;
  }
  const titleBv = item.media.title.match(/\b(BV[0-9A-Za-z]{10})\b/i);
  if (titleBv && (provider === "manual" || provider === "bilibili-video")) {
    return `https://www.bilibili.com/video/${titleBv[1]}`;
  }
  return null;
}
