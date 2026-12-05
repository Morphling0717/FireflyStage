import React, { useEffect, useMemo, useRef } from "react";
import { Disc3, Film, Music2, User } from "lucide-react";
import {
  formatTime,
  providerBadge,
  type DiangeConfig,
  type NowPlaying,
  type OverlayConfig,
  type PlayerStatus,
  type QiegeConfig,
  type QueueItem,
} from "../types";

export type ObsWidgetMode = "auto" | "all" | "board" | "video" | "lyrics";

interface ObsOverlayViewProps {
  /** Which OBS widget surface to render (`board` / `video` / `lyrics` / `all` / `auto`) */
  widget?: ObsWidgetMode;
  status: PlayerStatus;
  nowPlaying?: NowPlaying | null;
  queue: QueueItem[];
  overlay: OverlayConfig;
  diange?: DiangeConfig;
  qiege?: QiegeConfig;
  volume: number;
  muted: boolean;
  /** True when mounted in real OBS Browser Source; false in Desktop preview */
  isLiveObs?: boolean;
  audioEnabled?: boolean;
  onVideoProgress?: (trackId: string, pos: number, dur: number) => void;
  onVideoEnded?: (trackId: string) => void;
}

const SOURCE_LABELS: Record<string, string> = {
  netease: "网易云",
  qq: "QQ音乐",
  kuwo: "酷我",
  kugou: "酷狗",
  "kugou-instr": "酷狗伴奏",
  migu: "咪咕",
  "bilibili-video": "B站视频",
  bilibili: "B站音频",
  local: "本地曲库",
};

export function buildCommandMarqueeItems(diange?: DiangeConfig, qiege?: QiegeConfig): string[] {
  if (!diange) {
    return [
      "点歌 <歌名>",
      "点视频 <BV号>",
      "点w歌 <网易云>",
      "点q歌 <QQ音乐>",
      "点k歌 <酷我>",
      "点kg歌 <酷狗>",
      "点b歌 <B站>",
      "切歌",
    ];
  }
  const items: string[] = [];
  const firstCmd = (raw: string) => raw.split("|")[0]?.trim() || "";
  const songCmd = firstCmd(diange.song_commands);
  const videoCmd = firstCmd(diange.video_commands);
  if (songCmd) items.push(`${songCmd} <歌名/歌手>`);
  if (videoCmd) items.push(`${videoCmd} <BV号/关键词>`);

  const sortedSources = Object.entries(diange.sources || {}).sort(
    ([, a], [, b]) => a.priority - b.priority,
  );
  for (const [key, rule] of sortedSources) {
    const cmd = firstCmd(rule.command);
    if (!cmd) continue;
    // Include enabled sources + explicit accompaniment shortcut (`kugou-instr`)
    if (!rule.enable && key !== "kugou-instr") continue;
    const label = SOURCE_LABELS[key] || key;
    items.push(`${cmd} <${label}>`);
  }

  if (qiege?.enabled) {
    const skipCmd = firstCmd(qiege.commands);
    if (skipCmd) {
      items.push(
        qiege.vote_skip_threshold > 0
          ? `${skipCmd}（${qiege.vote_skip_threshold}人投票）`
          : skipCmd,
      );
    }
  }
  return items.length > 0 ? items : ["点歌 <歌名>", "点视频 <BV号>", "切歌"];
}

export const ObsOverlayView: React.FC<ObsOverlayViewProps> = ({
  widget = "auto",
  status,
  nowPlaying,
  queue,
  overlay,
  diange,
  qiege,
  volume,
  muted,
  isLiveObs = false,
  audioEnabled = true,
  onVideoProgress,
  onVideoEnded,
}) => {
  const videoRef = useRef<HTMLVideoElement | null>(null);
  const lastReportRef = useRef<number>(0);

  const separateVideo = overlay.separate_video_source !== false;
  const effectiveWidget: "all" | "board" | "video" | "lyrics" =
    widget === "auto" ? (separateVideo ? "board" : "all") : widget;

  const isVideoStage =
    Boolean(nowPlaying) &&
    nowPlaying?.effective_mode === "video_stage" &&
    (Boolean(nowPlaying?.proxy_url) || !isLiveObs);

  const shouldRenderVideoPlayer =
    effectiveWidget === "video" || (effectiveWidget === "all" && isVideoStage);

  // Sync play/pause & volume to HTML5 <video>
  useEffect(() => {
    const el = videoRef.current;
    if (!el || !shouldRenderVideoPlayer || !isVideoStage || !nowPlaying?.proxy_url) return;
    el.volume = muted || !audioEnabled ? 0 : Math.max(0, Math.min(1, volume));
    el.muted = muted || !audioEnabled;
    if (status === "paused") {
      el.pause();
    } else if (status === "playing") {
      el.play().catch(() => {});
    }
  }, [status, volume, muted, audioEnabled, shouldRenderVideoPlayer, isVideoStage, nowPlaying?.proxy_url]);

  const theme = overlay.theme || "firefly";
  const accent = overlay.accent_color || "#f5b95f";
  const radius = `${overlay.corner_radius ?? 20}px`;
  const fontScale = Math.max(0.65, Math.min(2.2, overlay.font_scale ?? 1.15));
  const titleFontScale = Math.max(0.8, Math.min(2.0, overlay.title_font_scale ?? 1.35));
  const cardWidth = Math.max(360, Math.min(960, overlay.card_width ?? 540));
  const lyricsWidth = Math.max(420, Math.min(1280, overlay.lyrics_width ?? 780));
  const animOn = overlay.enable_animations !== false;
  const boardTitle = (overlay.board_title ?? "直播间点歌台").trim();
  const showMarquee = overlay.show_marquee !== false;
  const marqueeSpeed = Math.max(8, Math.min(80, overlay.marquee_speed ?? 26));
  const lyricsSeparate = overlay.lyrics_mode === "separate";

  // Helper that actually applies `fontScale` cleanly in px so font scaling ALWAYS works!
  const fs = (basePx: number) => `${Math.round(basePx * fontScale * 10) / 10}px`;

  const marqueeText = useMemo(() => {
    const custom = (overlay.marquee_custom_text || "").trim();
    if (custom) return custom;
    return buildCommandMarqueeItems(diange, qiege).join("   ✦   ");
  }, [overlay.marquee_custom_text, diange, qiege]);

  // IMPORTANT for 100% OBS transparency:
  // In live OBS Browser Source (`isLiveObs = true`), avoid `backdrop-blur-*` and huge outer dark
  // `shadow-[0_20px_60px_rgba(0,0,0,0.68)]`, which cause CEF/OBS to render a faint smoky dark film
  // on the surrounding transparent canvas!
  const themeSurface = (() => {
    if (isLiveObs) {
      switch (theme) {
        case "glass":
          return "bg-slate-900/72 border-white/25";
        case "vinyl":
          return "bg-[#17110f]/92 border-amber-200/25";
        case "cyber":
          return "bg-[#070b18]/92 border-cyan-400/45";
        case "sakura":
          return "bg-gradient-to-br from-[#241322]/90 via-[#1a1020]/90 to-[#140e1c]/92 border-pink-300/35";
        case "bar":
          return "bg-[#0b0f1c]/88 border-white/18";
        case "firefly":
        default:
          return "bg-[#0c1020]/88 border-amber-300/28";
      }
    }
    switch (theme) {
      case "glass":
        return "bg-slate-900/62 border-white/22 backdrop-blur-xl";
      case "vinyl":
        return "bg-[#17110f]/90 border-amber-200/22 backdrop-blur-lg";
      case "cyber":
        return "bg-[#070b18]/90 border-cyan-400/40 backdrop-blur-lg";
      case "sakura":
        return "bg-gradient-to-br from-[#241322]/88 via-[#1a1020]/88 to-[#140e1c]/90 border-pink-300/30 backdrop-blur-xl";
      case "bar":
        return "bg-[#0b0f1c]/86 border-white/15 backdrop-blur-xl";
      case "firefly":
      default:
        return "bg-[#0c1020]/86 border-amber-300/25 backdrop-blur-xl";
    }
  })();

  const pct =
    nowPlaying && nowPlaying.duration_secs > 0
      ? Math.min(100, Math.max(0, (nowPlaying.position_secs / nowPlaying.duration_secs) * 100))
      : 0;

  const visibleQueue = queue.slice(0, overlay.max_visible_queue || 5);

  // =========================================================================
  // 1. STANDALONE SCROLLING LYRICS OBS SOURCE (`?widget=lyrics`)
  // =========================================================================
  if (effectiveWidget === "lyrics") {
    if (!overlay.show_lyrics) {
      return null;
    }
    const lyricNow = nowPlaying?.lyric_now;
    const prevLine = lyricNow?.prev?.[lyricNow.prev.length - 1]?.text || "";
    const curLine = lyricNow?.now?.text || "";
    const transLine = overlay.show_translation ? nowPlaying?.lyric_trans?.text || "" : "";
    const nextLine = lyricNow?.next?.[0]?.text || "";

    if (!nowPlaying || (!curLine && !nextLine && !prevLine)) {
      if (isLiveObs) {
        // 100% pure transparent when no lyrics are playing!
        return null;
      }
      return (
        <div
          className="select-none text-center"
          style={{
            width: `${lyricsWidth}px`,
            maxWidth: "100%",
            transform: `scale(${overlay.scale || 1})`,
            transformOrigin: "top left",
            opacity: overlay.opacity ?? 0.96,
          }}
        >
          <div className="obs-lyric-shadow font-semibold text-slate-300/80" style={{ fontSize: fs(24) }}>
            等待歌曲歌词滚动中 ♪
          </div>
        </div>
      );
    }

    return (
      <div
        className="select-none px-4 py-2 text-center"
        style={{
          width: `${lyricsWidth}px`,
          maxWidth: "100%",
          transform: `scale(${overlay.scale || 1})`,
          transformOrigin: "top left",
          opacity: overlay.opacity ?? 0.96,
          background: "transparent",
        }}
      >
        {prevLine && (
          <div
            className="obs-lyric-shadow truncate font-medium text-slate-300/65 transition-all duration-300"
            style={{ fontSize: fs(16), lineHeight: 1.45 }}
          >
            {prevLine}
          </div>
        )}
        <div
          key={`${nowPlaying.item.id}-${lyricNow?.index ?? 0}`}
          className={`obs-lyric-shadow mt-1 font-extrabold tracking-wide transition-all duration-300 ${
            animOn ? "animate-track-enter" : ""
          }`}
          style={{
            color: accent,
            fontSize: fs(30),
            lineHeight: 1.35,
          }}
        >
          {curLine || "♪ 间奏中 ♪"}
        </div>
        {transLine && (
          <div
            className="obs-lyric-shadow mt-1 font-semibold text-white/95"
            style={{ fontSize: fs(19), lineHeight: 1.4 }}
          >
            {transLine}
          </div>
        )}
        {nextLine && (
          <div
            className="obs-lyric-shadow mt-1.5 truncate font-medium text-slate-300/75"
            style={{ fontSize: fs(16), lineHeight: 1.45 }}
          >
            {nextLine}
          </div>
        )}
      </div>
    );
  }

  // =========================================================================
  // 2. STANDALONE VIDEO STAGE OBS SOURCE (`?widget=video`) OR LEGACY COMBINED
  // =========================================================================
  if (effectiveWidget === "video" || (effectiveWidget === "all" && isVideoStage)) {
    if (!isVideoStage || !nowPlaying) {
      if (isLiveObs) {
        // 100% pure transparent when no BV video is active!
        return null;
      }
      return (
        <div
          className={`flex aspect-video w-[720px] max-w-full flex-col items-center justify-center border ${themeSurface}`}
          style={{ borderRadius: radius }}
        >
          <Film className="h-12 w-12 text-sky-400/70" />
          <div className="mt-2 font-semibold text-slate-200" style={{ fontSize: fs(16) }}>
            独立 BV 视频舞台源（无视频播放时在 OBS 中 100% 透明隐藏）
          </div>
          <div className="mt-1 text-slate-400" style={{ fontSize: fs(12) }}>
            点播视频后将按 16:9 比例独立展示，完全不挤压或错位点歌板
          </div>
        </div>
      );
    }

    const isDedicatedVideo = effectiveWidget === "video";
    const isFullscreen = isDedicatedVideo || overlay.video_layout === "fullscreen";
    const isPip = !isDedicatedVideo && overlay.video_layout === "pip";

    return (
      <div
        className={`relative select-none ${animOn ? "animate-track-enter" : ""} ${
          isFullscreen ? "h-full w-full" : isPip ? "w-[480px]" : "w-[760px] max-w-full"
        }`}
        style={
          isDedicatedVideo
            ? { opacity: overlay.opacity ?? 1 }
            : {
                transform: `scale(${overlay.scale || 1})`,
                transformOrigin: "top left",
                opacity: overlay.opacity ?? 0.95,
              }
        }
      >
        <div
          className={`relative overflow-hidden ${isDedicatedVideo ? "h-full w-full bg-black" : `border ${themeSurface}`}`}
          style={{ borderRadius: isFullscreen ? "0px" : radius }}
        >
          {nowPlaying.proxy_url ? (
            <video
              ref={videoRef}
              key={nowPlaying.item.id}
              src={nowPlaying.proxy_url}
              autoPlay
              playsInline
              muted={muted || !audioEnabled}
              className={`w-full bg-black object-contain ${
                isFullscreen ? "h-full" : isPip ? "aspect-video" : "aspect-video max-h-[440px]"
              }`}
              onTimeUpdate={(e) => {
                if (!isLiveObs || !onVideoProgress) return;
                const now = performance.now();
                if (now - lastReportRef.current > 400) {
                  lastReportRef.current = now;
                  const v = e.currentTarget;
                  onVideoProgress(
                    nowPlaying.item.id,
                    v.currentTime,
                    v.duration || nowPlaying.duration_secs,
                  );
                }
              }}
              onEnded={() => {
                if (isLiveObs && onVideoEnded) {
                  onVideoEnded(nowPlaying.item.id);
                }
              }}
            />
          ) : (
            <div
              className={`relative flex w-full flex-col items-center justify-center bg-gradient-to-br from-slate-900 via-[#121933] to-slate-950 ${
                isFullscreen ? "aspect-video" : isPip ? "aspect-video" : "aspect-video max-h-[380px]"
              }`}
            >
              <Film className="h-14 w-14 text-sky-400/80" />
              <div className="mt-2 font-medium text-slate-200" style={{ fontSize: fs(15) }}>
                独立 BV 视频舞台源（16:9 联动画面）
              </div>
            </div>
          )}

          {/* Video Corner HUD */}
          <div className="pointer-events-none absolute inset-x-0 bottom-0 bg-gradient-to-t from-black/88 via-black/48 to-transparent px-5 pb-3.5 pt-10">
            <div className="flex items-end justify-between gap-3">
              <div className="min-w-0">
                <div className="mb-1 flex items-center gap-2">
                  <span
                    className="inline-flex items-center gap-1 rounded-full px-2.5 py-0.5 font-semibold text-slate-950"
                    style={{ backgroundColor: accent, fontSize: fs(11) }}
                  >
                    <Film className="h-3.5 w-3.5" />
                    BV 视频点播
                  </span>
                  {overlay.show_requester && (
                    <span
                      className="inline-flex items-center gap-1 rounded-full bg-white/15 px-2.5 py-0.5 text-slate-100"
                      style={{ fontSize: fs(11) }}
                    >
                      <User className="h-3.5 w-3.5 opacity-85" />
                      {nowPlaying.item.requester.name}
                    </span>
                  )}
                </div>
                <div className="truncate font-bold text-white drop-shadow" style={{ fontSize: fs(18) }}>
                  {nowPlaying.item.media.title}
                </div>
                <div className="truncate text-slate-300" style={{ fontSize: fs(13) }}>
                  UP主：{nowPlaying.item.media.artist || "Bilibili"} · {nowPlaying.item.media.meta.identifier}
                </div>
              </div>
              <div
                className="shrink-0 font-mono tabular-nums text-slate-200"
                style={{ fontSize: fs(13) }}
              >
                {formatTime(nowPlaying.position_secs)} / {formatTime(nowPlaying.duration_secs)}
              </div>
            </div>
            <div className="mt-2 h-1.5 w-full overflow-hidden rounded-full bg-white/20">
              <div
                className="h-full rounded-full transition-all duration-300"
                style={{ width: `${pct}%`, backgroundColor: accent }}
              />
            </div>
          </div>
        </div>

        {/* Compact next-up pill under legacy non-fullscreen video */}
        {!isDedicatedVideo && overlay.show_queue && visibleQueue.length > 0 && !isFullscreen && (
          <div
            className={`mt-2.5 flex items-center gap-2 border px-3.5 py-2 text-slate-200 ${themeSurface}`}
            style={{ borderRadius: radius, fontSize: fs(13) }}
          >
            <span className="shrink-0 font-semibold" style={{ color: accent }}>
              下一首
            </span>
            <span className="truncate font-medium text-white">{visibleQueue[0].media.title}</span>
            <span className="ml-auto shrink-0 text-slate-400" style={{ fontSize: fs(12) }}>
              待播 {queue.length} 项
            </span>
          </div>
        )}
      </div>
    );
  }

  // =========================================================================
  // 3. ULTRA-SLIM HORIZONTAL BAR THEME (`theme === "bar"`)
  // =========================================================================
  const badge = nowPlaying ? providerBadge(nowPlaying.item.media.meta.provider) : null;
  const showEmbeddedLyrics = overlay.show_lyrics && !lyricsSeparate;

  if (theme === "bar") {
    const barWidth = Math.max(cardWidth, 720);
    return (
      <div
        className="relative max-w-full select-none text-slate-100"
        style={{
          width: `${barWidth}px`,
          transform: `scale(${overlay.scale || 1})`,
          transformOrigin: "top left",
          opacity: overlay.opacity ?? 0.92,
        }}
      >
        <div
          key={nowPlaying?.item.id ?? "idle"}
          className={`relative overflow-hidden border px-4 py-3 ${animOn ? "animate-track-enter" : ""} ${themeSurface}`}
          style={{ borderRadius: radius }}
        >
          <div className="flex items-center gap-3.5">
            <div className="h-12 w-12 shrink-0 overflow-hidden rounded-xl border border-white/15 bg-slate-900">
              {nowPlaying?.item.media.cover.url ? (
                <img
                  src={nowPlaying.item.media.cover.url}
                  alt={nowPlaying.item.media.title}
                  className="h-full w-full object-cover"
                  referrerPolicy="no-referrer"
                />
              ) : (
                <div className="flex h-full w-full items-center justify-center text-slate-400">
                  <Music2 className="h-5 w-5" />
                </div>
              )}
            </div>

            <div className="min-w-0 flex-1">
              <div className="flex items-center gap-2">
                {boardTitle && (
                  <span
                    className="shrink-0 font-extrabold tracking-wide"
                    style={{ color: accent, fontSize: fs(16 * Math.min(1.4, titleFontScale)) }}
                  >
                    {boardTitle}
                  </span>
                )}
                {badge && (
                  <span
                    className={`shrink-0 rounded border px-1.5 py-0.5 font-medium ${badge.color}`}
                    style={{ fontSize: fs(11) }}
                  >
                    {badge.label}
                  </span>
                )}
                <span className="truncate font-bold text-white" style={{ fontSize: fs(16) }}>
                  {nowPlaying ? nowPlaying.item.media.title : "等待弹幕点歌中..."}
                </span>
                <span className="truncate text-slate-400" style={{ fontSize: fs(13) }}>
                  {nowPlaying?.item.media.artist ? `· ${nowPlaying.item.media.artist}` : ""}
                </span>
                {overlay.show_requester && nowPlaying && (
                  <span className="ml-auto shrink-0 text-slate-300" style={{ fontSize: fs(12) }}>
                    点播：{nowPlaying.item.requester.name}
                  </span>
                )}
              </div>

              {showEmbeddedLyrics && nowPlaying?.lyric_now?.now.text ? (
                <div className="mt-1 flex items-center gap-2 truncate" style={{ fontSize: fs(14) }}>
                  <span className="truncate font-semibold" style={{ color: accent }}>
                    ♪ {nowPlaying.lyric_now.now.text}
                  </span>
                  {overlay.show_translation && nowPlaying.lyric_trans?.text && (
                    <span className="truncate text-slate-300/85" style={{ fontSize: fs(12) }}>
                      {nowPlaying.lyric_trans.text}
                    </span>
                  )}
                </div>
              ) : overlay.show_queue && visibleQueue[0] ? (
                <div className="mt-1 truncate text-slate-300" style={{ fontSize: fs(13) }}>
                  下一首：{visibleQueue[0].media.title}（共 {queue.length} 首待播）
                </div>
              ) : null}
            </div>

            {nowPlaying && (
              <div
                className="shrink-0 font-mono tabular-nums text-slate-300"
                style={{ fontSize: fs(13) }}
              >
                {formatTime(nowPlaying.position_secs)} / {formatTime(nowPlaying.duration_secs)}
              </div>
            )}
          </div>

          {showMarquee && marqueeText && (
            <div
              className="mt-2 overflow-hidden border-t border-white/10 pt-1.5 text-slate-300/90"
              style={{ fontSize: fs(12) }}
            >
              <div
                className="firefly-marquee-track"
                style={{ animationDuration: `${marqueeSpeed}s` }}
              >
                <span className="pr-12">{marqueeText}</span>
                <span className="pr-12" aria-hidden="true">
                  {marqueeText}
                </span>
              </div>
            </div>
          )}

          {nowPlaying && (
            <div className="absolute inset-x-0 bottom-0 h-[3px] bg-white/10">
              <div
                className="h-full transition-all duration-300"
                style={{ width: `${pct}%`, backgroundColor: accent }}
              />
            </div>
          )}
        </div>
      </div>
    );
  }

  // =========================================================================
  // 4. STANDARD SONG BOARD CARD (`?widget=board` / Firefly / Glass / Vinyl / Cyber / Sakura)
  // =========================================================================
  return (
    <div
      className="relative max-w-full select-none text-slate-100"
      style={{
        width: `${cardWidth}px`,
        transform: `scale(${overlay.scale || 1})`,
        transformOrigin: "top left",
        opacity: overlay.opacity ?? 0.92,
      }}
    >
      <div
        className={`relative overflow-hidden border p-5 transition-all duration-500 ${themeSurface}`}
        style={{ borderRadius: radius }}
      >
        {/* Ambient firefly sparks (strictly clipped inside overflow-hidden card!) */}
        {theme === "firefly" && (
          <>
            <div
              className={`pointer-events-none absolute -right-10 -top-10 h-36 w-36 rounded-full opacity-20 blur-3xl ${
                animOn && status === "playing" ? "animate-stage-breathe" : ""
              }`}
              style={{ backgroundColor: accent }}
            />
            {animOn && (
              <>
                <span
                  className="animate-firefly pointer-events-none absolute right-6 top-4 h-1.5 w-1.5 rounded-full"
                  style={{ backgroundColor: accent }}
                />
                <span
                  className="animate-firefly pointer-events-none absolute right-14 top-9 h-1 w-1 rounded-full opacity-60"
                  style={{ backgroundColor: "#63c7ff", animationDelay: "1.4s" }}
                />
              </>
            )}
          </>
        )}

        {/* Ambient Sakura petals */}
        {theme === "sakura" && (
          <>
            <div
              className="pointer-events-none absolute -left-8 -top-10 h-36 w-36 rounded-full opacity-20 blur-3xl"
              style={{ backgroundColor: "#f472b6" }}
            />
            {animOn && (
              <>
                <span className="animate-petal pointer-events-none absolute right-8 top-2 h-2 w-3 rounded-full bg-pink-300/75" />
                <span
                  className="animate-petal pointer-events-none absolute right-24 top-1 h-1.5 w-2.5 rounded-full bg-rose-200/70"
                  style={{ animationDelay: "1.9s" }}
                />
                <span
                  className="animate-petal pointer-events-none absolute right-14 top-6 h-1.5 w-2 rounded-full bg-pink-400/60"
                  style={{ animationDelay: "3.4s" }}
                />
              </>
            )}
          </>
        )}

        {/* Cyber subtle scanlines */}
        {theme === "cyber" && (
          <div className="cyber-scanlines pointer-events-none absolute inset-0 opacity-70" />
        )}

        {/* Custom Board Title Header (replaces software name & logo, larger than all other text!) */}
        {boardTitle && (
          <div className="relative mb-3.5 flex items-center justify-between gap-3 border-b border-white/10 pb-2.5">
            <div
              className="truncate font-extrabold tracking-wide text-white"
              style={{
                fontSize: fs(22 * titleFontScale),
                lineHeight: 1.2,
                color: accent,
              }}
            >
              {boardTitle}
            </div>
            {status === "playing" && animOn && (
              <div className="flex h-4 shrink-0 items-end gap-[3px]">
                <span className="animate-eq-1 h-full w-[3.5px] origin-bottom rounded-full" style={{ backgroundColor: accent }} />
                <span className="animate-eq-2 h-full w-[3.5px] origin-bottom rounded-full" style={{ backgroundColor: accent }} />
                <span className="animate-eq-3 h-full w-[3.5px] origin-bottom rounded-full" style={{ backgroundColor: accent }} />
              </div>
            )}
          </div>
        )}

        {/* Now Playing Main Block */}
        {nowPlaying ? (
          <div
            key={nowPlaying.item.id}
            className={`relative flex items-center gap-4 ${animOn ? "animate-track-enter" : ""}`}
          >
            <div className="relative h-20 w-20 shrink-0">
              <div
                className={`h-20 w-20 overflow-hidden border border-white/15 bg-slate-900 ${
                  theme === "vinyl" ? "rounded-full ring-2 ring-amber-200/15" : "rounded-2xl"
                } ${theme === "vinyl" && status === "playing" && animOn ? "animate-spin-slow" : ""}`}
              >
                {nowPlaying.item.media.cover.url ? (
                  <img
                    src={nowPlaying.item.media.cover.url}
                    alt={nowPlaying.item.media.title}
                    className="h-full w-full object-cover"
                    referrerPolicy="no-referrer"
                  />
                ) : (
                  <div className="flex h-full w-full items-center justify-center text-slate-400">
                    {theme === "vinyl" ? <Disc3 className="h-9 w-9" /> : <Music2 className="h-8 w-8" />}
                  </div>
                )}
              </div>
              {theme === "vinyl" && (
                <>
                  <div className="pointer-events-none absolute left-1/2 top-1/2 h-4 w-4 -translate-x-1/2 -translate-y-1/2 rounded-full border border-white/25 bg-[#121010]" />
                  <div
                    className={`pointer-events-none absolute -right-1 -top-1 h-7 w-1 origin-top rounded-full bg-gradient-to-b from-amber-200 to-amber-500/60 transition-transform duration-500 ${
                      status === "playing" ? "rotate-[28deg]" : "rotate-[6deg]"
                    }`}
                  />
                </>
              )}
            </div>

            <div className="min-w-0 flex-1">
              <div className="flex flex-wrap items-center gap-1.5">
                {badge && (
                  <span
                    className={`shrink-0 rounded-md border px-2 py-0.5 font-medium ${badge.color}`}
                    style={{ fontSize: fs(11) }}
                  >
                    {badge.label}
                  </span>
                )}
                {nowPlaying.effective_mode === "video_stage" && (
                  <span
                    className="inline-flex shrink-0 items-center gap-1 rounded-md border border-sky-400/40 bg-sky-500/20 px-2 py-0.5 font-medium text-sky-200"
                    style={{ fontSize: fs(11) }}
                  >
                    <Film className="h-3 w-3" /> 独立视频源播放中
                  </span>
                )}
                {nowPlaying.item.requester.guard_level > 0 && (
                  <span
                    className="shrink-0 rounded-md border border-pink-400/35 bg-pink-500/20 px-2 py-0.5 font-medium text-pink-200"
                    style={{ fontSize: fs(11) }}
                  >
                    舰长
                  </span>
                )}
                {overlay.show_requester && (
                  <span className="truncate text-slate-300" style={{ fontSize: fs(12) }}>
                    点播：{nowPlaying.item.requester.name}
                  </span>
                )}
              </div>
              <div
                className="mt-1 truncate font-bold text-white"
                style={{ fontSize: fs(19), lineHeight: 1.3 }}
              >
                {nowPlaying.item.media.title}
              </div>
              <div className="truncate text-slate-300/90" style={{ fontSize: fs(14) }}>
                {nowPlaying.item.media.artist || "未知歌手"}
              </div>
            </div>
          </div>
        ) : (
          <div className="relative flex items-center gap-3.5 py-2 text-slate-300">
            <div className="flex h-14 w-14 items-center justify-center rounded-2xl border border-white/10 bg-white/5">
              <Music2 className="h-6 w-6 opacity-75" />
            </div>
            <div>
              <div className="font-semibold text-white" style={{ fontSize: fs(17) }}>
                等待弹幕点歌中...
              </div>
              <div className="mt-0.5 text-slate-400" style={{ fontSize: fs(13) }}>
                发送「点歌 歌名」或「点视频 BV号」
              </div>
            </div>
          </div>
        )}

        {/* Progress bar */}
        {nowPlaying && (
          <div className="relative mt-3.5">
            <div className="h-2 w-full overflow-hidden rounded-full bg-white/12">
              <div
                className="relative h-full rounded-full transition-all duration-300"
                style={{ width: `${pct}%`, backgroundColor: accent }}
              />
            </div>
            <div
              className="mt-1 flex justify-between font-mono tabular-nums text-slate-300/85"
              style={{ fontSize: fs(12) }}
            >
              <span>{formatTime(nowPlaying.position_secs)}</span>
              <span>{formatTime(nowPlaying.duration_secs)}</span>
            </div>
          </div>
        )}

        {/* Synced Bilingual Lyrics (ONLY in embedded mode; hidden when standalone lyrics source mode is selected) */}
        {showEmbeddedLyrics && nowPlaying?.lyric_now && (
          <div className="relative mt-3.5 rounded-2xl border border-white/10 bg-black/28 px-4 py-3 text-center">
            <div
              className="font-bold leading-snug tracking-wide transition-all duration-300"
              style={{ color: accent, fontSize: fs(17) }}
            >
              {nowPlaying.lyric_now.now.text || "♪ 间奏中 ♪"}
            </div>
            {overlay.show_translation && nowPlaying.lyric_trans?.text && (
              <div className="mt-1 text-slate-200/85" style={{ fontSize: fs(14) }}>
                {nowPlaying.lyric_trans.text}
              </div>
            )}
            {nowPlaying.lyric_now.next[0]?.text && (
              <div className="mt-1 truncate text-slate-400" style={{ fontSize: fs(13) }}>
                {nowPlaying.lyric_now.next[0].text}
              </div>
            )}
          </div>
        )}

        {/* Queue Section */}
        {overlay.show_queue && (
          <div className="relative mt-3.5 border-t border-white/10 pt-3">
            <div
              className="mb-2 flex items-center justify-between text-slate-300/90"
              style={{ fontSize: fs(13) }}
            >
              <span className="font-medium">待播队列</span>
              <span className="font-mono tabular-nums">{queue.length} 项</span>
            </div>
            {visibleQueue.length === 0 ? (
              <div className="py-2 text-center text-slate-400" style={{ fontSize: fs(13) }}>
                队列空空如也，发弹幕点一首吧 ♪
              </div>
            ) : (
              <div className="space-y-1.5">
                {visibleQueue.map((item, idx) => (
                  <div
                    key={item.id}
                    className="flex items-center gap-2.5 rounded-xl bg-white/[0.05] px-3 py-2"
                    style={{ fontSize: fs(14) }}
                  >
                    <span
                      className="w-5 shrink-0 font-mono font-bold tabular-nums"
                      style={{ color: idx === 0 ? accent : "#94a3b8", fontSize: fs(13) }}
                    >
                      {idx + 1}
                    </span>
                    {item.playback_mode === "video_stage" && (
                      <Film className="h-4 w-4 shrink-0 text-sky-400" />
                    )}
                    <span className="truncate font-medium text-white">{item.media.title}</span>
                    <span
                      className="ml-auto max-w-[120px] shrink-0 truncate text-slate-300/85"
                      style={{ fontSize: fs(12) }}
                    >
                      {item.requester.name}
                    </span>
                  </div>
                ))}
              </div>
            )}
          </div>
        )}

        {/* Bottom Horizontal Scrolling Command Marquee */}
        {showMarquee && marqueeText && (
          <div className="relative mt-3.5 overflow-hidden rounded-xl border border-white/10 bg-black/30 px-3 py-2">
            <div
              className="firefly-marquee-track font-medium text-slate-200/95"
              style={{ animationDuration: `${marqueeSpeed}s`, fontSize: fs(13) }}
            >
              <span className="pr-14">{marqueeText}</span>
              <span className="pr-14" aria-hidden="true">
                {marqueeText}
              </span>
            </div>
          </div>
        )}
      </div>
    </div>
  );
};
