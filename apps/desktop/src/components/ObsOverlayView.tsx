import React, { useEffect, useMemo, useRef, useState } from "react";
import { Disc3, Film, Music2, User } from "lucide-react";
import { CoverImage } from "./CoverImage";
import { LyricStage } from "./LyricStage";
import { ScaledStageBox } from "./ScaledStageBox";
import { MiniSpectrumBars, SpectrumStage } from "./SpectrumStage";
import { useCoverColors } from "../utils/coverColor";
import { resolveLocalAssetUrl, resolveMediaProxyUrl, VideoFadeController } from "../utils/videoFade";
import {
  formatTime,
  getPriorityBadge,
  providerBadge,
  resolveLyricsWidget,
  resolveSpectrumWidget,
  resolveVideoWidget,
  type DiangeConfig,
  type NowPlaying,
  type ObsSourceParam,
  type OverlayConfig,
  type PlayerStatus,
  type QiegeConfig,
  type QueueItem,
} from "../types";

export type ObsWidgetMode = "auto" | "all" | "board" | "video" | "lyrics" | "spectrum";

interface ObsOverlayViewProps {
  /** Which OBS widget surface to render (`board` / `video` / `lyrics` / `all` / `auto`) */
  widget?: ObsWidgetMode;
  /** Which stage audio/lyric source to bind (`auto` | `internal` | `wesing`) */
  stageSource?: ObsSourceParam;
  status: PlayerStatus;
  nowPlaying?: NowPlaying | null;
  queue: QueueItem[];
  overlay: OverlayConfig;
  diange?: DiangeConfig;
  qiege?: QiegeConfig;
  volume: number;
  muted: boolean;
  /** Smooth raised-cosine pause fade-out toggle & duration */
  pauseFadeEnabled?: boolean;
  pauseFadeMs?: number;
  /** Video playback speed multiplier (`0.5` .. `2.0`, default `1.0`) */
  videoPlaybackRate?: number;
  /** Global lyric lead/lag fine-tuning offset in milliseconds */
  lyricOffsetMs?: number;
  /** Local backend HTTP/WS port (used by /ws/spectrum & /proxy/image inside Tauri preview) */
  serverPort?: number;
  /** Loop synthetic 60fps karaoke/spectrum preview clock in OverlayStudio demo mode */
  demoClockLoop?: boolean;
  /** Monotonic seek command signal from host scrubber */
  videoSeekSignal?: { seq: number; trackId: string; secs: number } | null;
  /** True when mounted in real OBS Browser Source; false in Desktop preview */
  isLiveObs?: boolean;
  audioEnabled?: boolean;
  onVideoProgress?: (trackId: string, pos: number, dur: number) => void;
  onVideoEnded?: (trackId: string) => void;
}

function buildFontStack(customFamily?: string): string | undefined {
  const trimmed = (customFamily || "").trim();
  if (!trimmed) return undefined;
  const escaped = trimmed.replace(/"/g, '\\"');
  return `"${escaped}", "PingFang SC", "Microsoft YaHei UI", "Noto Sans SC", system-ui, sans-serif`;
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

  if (diange.sc_priority_insert !== false) {
    const minPrice = diange.sc_min_price_cny ?? 30;
    items.push(minPrice > 0 ? `SC ≥¥${minPrice} 点歌插队` : "SC 点歌插队");
  }

  const cancelCmd = firstCmd(diange.cancel_commands || "取消点歌|撤回点歌");
  if (cancelCmd) {
    items.push(cancelCmd);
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

function getThemeSurface(theme: string, isLiveObs: boolean): string {
  // IMPORTANT for 100% OBS transparency:
  // In live OBS Browser Source (`isLiveObs = true`), avoid `backdrop-blur-*` and huge outer dark
  // `shadow-[0_20px_60px_rgba(0,0,0,0.68)]`, which cause CEF/OBS to render a faint smoky dark film
  // on the surrounding transparent canvas!
  if (theme === "transparent" || theme === "minimal") {
    return "bg-transparent border-transparent";
  }
  if (theme === "pill") {
    return isLiveObs
      ? "bg-[#090d19]/82 border-white/18"
      : "bg-[#090d19]/76 border-white/18 backdrop-blur-xl";
  }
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
}

export const ObsOverlayView: React.FC<ObsOverlayViewProps> = ({
  widget = "auto",
  stageSource = "auto",
  status,
  nowPlaying,
  queue,
  overlay,
  diange,
  qiege,
  volume,
  muted,
  pauseFadeEnabled = true,
  pauseFadeMs = 450,
  videoPlaybackRate = 1,
  lyricOffsetMs = 0,
  serverPort = 29580,
  demoClockLoop = false,
  videoSeekSignal = null,
  isLiveObs = false,
  audioEnabled = true,
  onVideoProgress,
  onVideoEnded,
}) => {
  const videoRef = useRef<HTMLVideoElement | null>(null);
  const videoContainerRef = useRef<HTMLDivElement | null>(null);
  const [videoHudScale, setVideoHudScale] = useState(1);
  const fadeCtrlRef = useRef<VideoFadeController>(new VideoFadeController());
  const prevStatusRef = useRef<PlayerStatus>(status);
  const errorRetryTimerRef = useRef<number | null>(null);
  const lastReportRef = useRef<number>(0);
  const appliedInitialSeekRef = useRef<string | null>(null);
  const [videoRetry, setVideoRetry] = useState(0);

  const separateVideo = overlay.separate_video_source !== false;
  const effectiveWidget: "all" | "board" | "video" | "lyrics" | "spectrum" =
    widget === "auto" ? (separateVideo ? "board" : "all") : widget;

  const resolvedProxyUrl = resolveMediaProxyUrl(nowPlaying?.proxy_url);
  const isVideoStage =
    Boolean(nowPlaying) &&
    nowPlaying?.effective_mode === "video_stage" &&
    (Boolean(resolvedProxyUrl) || !isLiveObs);

  const shouldRenderVideoPlayer =
    effectiveWidget === "video" || (effectiveWidget === "all" && isVideoStage);

  const safeVideoRate = Math.max(0.5, Math.min(2.0, Number(videoPlaybackRate) || 1.0));
  const effectivePauseFadeMs = pauseFadeEnabled
    ? Math.max(0, Math.min(1500, Math.round(pauseFadeMs || 0)))
    : 0;

  useEffect(() => {
    return () => {
      fadeCtrlRef.current.cancel();
      if (errorRetryTimerRef.current) window.clearTimeout(errorRetryTimerRef.current);
    };
  }, []);

  // Scale down video corner HUD proportionally when video frame is shrunk small so text/badges never overlap
  useEffect(() => {
    const box = videoContainerRef.current;
    if (!box || !shouldRenderVideoPlayer) {
      setVideoHudScale(1);
      return;
    }
    const updateHudScale = () => {
      const w = box.clientWidth;
      const h = box.clientHeight;
      if (w <= 0 || h <= 0) return;
      const next = Math.min(1, Math.max(0.55, Math.min(w / 640, h / 360)));
      const rounded = Math.round(next * 100) / 100;
      setVideoHudScale((prev) => (Math.abs(prev - rounded) > 0.02 ? rounded : prev));
    };
    updateHudScale();
    if (typeof ResizeObserver === "undefined") return;
    const ro = new ResizeObserver(updateHudScale);
    ro.observe(box);
    return () => ro.disconnect();
  }, [shouldRenderVideoPlayer, isVideoStage]);

  // Reset retry counter & fade controller whenever a fresh track or quality stream URL arrives
  useEffect(() => {
    setVideoRetry(0);
    appliedInitialSeekRef.current = null;
    fadeCtrlRef.current.cancel();
    if (errorRetryTimerRef.current) {
      window.clearTimeout(errorRetryTimerRef.current);
      errorRetryTimerRef.current = null;
    }
  }, [nowPlaying?.item.id, resolvedProxyUrl]);

  // 1) Volume / mute / playbackRate sync (decoupled from play/pause fade!)
  useEffect(() => {
    const el = videoRef.current;
    if (!el || !shouldRenderVideoPlayer || !isVideoStage || !resolvedProxyUrl) return;
    const wantMuted = muted || !audioEnabled;
    const clampedVol = Math.max(0, Math.min(1, Number(volume) || 0));
    fadeCtrlRef.current.setTargetVolume(el, clampedVol, wantMuted);
    if (Math.abs(el.playbackRate - safeVideoRate) > 0.01) {
      el.playbackRate = safeVideoRate;
    }
  }, [
    volume,
    muted,
    audioEnabled,
    safeVideoRate,
    shouldRenderVideoPlayer,
    isVideoStage,
    resolvedProxyUrl,
    videoRetry,
  ]);

  // 2) Play / Pause / Smooth Raised-Cosine Fade-Out & Resume Fade-In sync
  useEffect(() => {
    const el = videoRef.current;
    const prevStatus = prevStatusRef.current;
    prevStatusRef.current = status;
    if (!el || !shouldRenderVideoPlayer || !isVideoStage || !resolvedProxyUrl) return;
    const wantMuted = muted || !audioEnabled;
    const clampedVol = Math.max(0, Math.min(1, Number(volume) || 0));
    if (status === "paused") {
      fadeCtrlRef.current.fadeOutAndPause(el, audioEnabled ? effectivePauseFadeMs : 0);
    } else if (status === "playing") {
      const isResuming = prevStatus === "paused" || fadeCtrlRef.current.isFadingOut();
      fadeCtrlRef.current.playWithOptionalFadeIn(
        el,
        clampedVol,
        wantMuted,
        isResuming && audioEnabled ? effectivePauseFadeMs : 0,
        true,
      );
    } else {
      fadeCtrlRef.current.cancel();
      el.pause();
    }
  }, [
    status,
    shouldRenderVideoPlayer,
    isVideoStage,
    resolvedProxyUrl,
    videoRetry,
  ]);

  // Apply explicit seek commands immediately to OBS <video>
  useEffect(() => {
    const el = videoRef.current;
    if (!el || !videoSeekSignal || !nowPlaying) return;
    if (videoSeekSignal.trackId !== nowPlaying.item.id) return;
    const target = Math.max(
      0,
      Number.isFinite(el.duration) && el.duration > 0
        ? Math.min(el.duration, videoSeekSignal.secs)
        : videoSeekSignal.secs,
    );
    try {
      el.currentTime = target;
    } catch {
      // ignore if metadata not yet loaded (onLoadedMetadata will pick up initial_seek_secs)
    }
  }, [videoSeekSignal?.seq, nowPlaying?.item.id]);

  // OBS live video blank-frame / stall recovery watchdog:
  // Only retries on fatal error, blank decode (`videoWidth === 0`), or 2 consecutive stalled ticks
  // (~7s without buffering/advancing), preventing false reloads on normal 1080p buffering or pause fades.
  useEffect(() => {
    if (
      !isLiveObs ||
      !shouldRenderVideoPlayer ||
      !isVideoStage ||
      !resolvedProxyUrl ||
      status !== "playing"
    ) {
      return;
    }
    if (videoRetry >= 4) return;
    let lastTime = -1;
    let stuckTicks = 0;
    const timer = window.setInterval(() => {
      const el = videoRef.current;
      if (!el || fadeCtrlRef.current.isFadingOut()) {
        stuckTicks = 0;
        return;
      }
      const fatalBroken =
        Boolean(el.error) || (el.currentTime > 0.8 && el.videoWidth === 0);
      if (fatalBroken) {
        setVideoRetry((n) => (n < 4 ? n + 1 : n));
        return;
      }
      const notAdvancing =
        el.readyState < 2 ||
        (lastTime >= 0 && Math.abs(el.currentTime - lastTime) < 0.05 && !el.paused);
      lastTime = el.currentTime;
      if (notAdvancing) {
        stuckTicks += 1;
        if (stuckTicks >= 2) {
          stuckTicks = 0;
          setVideoRetry((n) => (n < 4 ? n + 1 : n));
        }
      } else {
        stuckTicks = 0;
      }
    }, 3500);
    return () => window.clearInterval(timer);
  }, [isLiveObs, shouldRenderVideoPlayer, isVideoStage, resolvedProxyUrl, status, videoRetry]);

  // Board-specific visual settings (isolated from Video & Lyrics widgets)
  const theme = overlay.theme || "firefly";
  const accent = overlay.accent_color || "#f5b95f";
  const radius = `${overlay.corner_radius ?? 20}px`;
  const fontScale = Math.max(0.65, Math.min(2.2, overlay.font_scale ?? 1.15));
  const titleFontScale = Math.max(0.8, Math.min(2.0, overlay.title_font_scale ?? 1.35));
  const cardWidth = Math.max(360, Math.min(960, overlay.card_width ?? 540));
  const animOn = overlay.enable_animations !== false;
  const boardTitle = (overlay.board_title ?? "直播间点歌台").trim();
  const boardFontFamily = buildFontStack(overlay.font_family);
  const showMarquee = overlay.show_marquee !== false;
  const marqueeSpeed = Math.max(8, Math.min(80, overlay.marquee_speed ?? 26));
  const marqueeFontSize = Math.max(10, Math.min(42, overlay.marquee_font_size ?? 15));
  const queueAutoScroll = overlay.queue_auto_scroll !== false;
  const lyricsSeparate = overlay.lyrics_mode === "separate";

  // Independent Video & Lyrics widget configs
  const videoCfg = resolveVideoWidget(overlay);
  const lyricsCfg = resolveLyricsWidget(overlay);
  const spectrumCfg = resolveSpectrumWidget(overlay);

  const coverAmbientEnabled = overlay.cover_ambient_glow !== false;
  const resolvedCoverUrl = resolveLocalAssetUrl(nowPlaying?.item.media.cover.url);
  const needCoverPalette =
    (effectiveWidget === "spectrum" && spectrumCfg.color_mode === "cover_auto") ||
    ((effectiveWidget === "board" || effectiveWidget === "all") && coverAmbientEnabled);
  const coverPalette = useCoverColors(
    resolvedCoverUrl,
    needCoverPalette,
    serverPort,
  );

  // Helper that actually applies a widget's own `fontScale` cleanly in px so scaling ALWAYS works!
  const scalePx = (basePx: number, factor: number) => `${Math.round(basePx * factor * 10) / 10}px`;
  const fs = (basePx: number) => scalePx(basePx, fontScale);

  const marqueeText = useMemo(() => {
    const custom = (overlay.marquee_custom_text || "").trim();
    if (custom) return custom;
    return buildCommandMarqueeItems(diange, qiege).join("   ✦   ");
  }, [overlay.marquee_custom_text, diange, qiege]);

  const themeSurface = getThemeSurface(theme, isLiveObs);

  const pct =
    nowPlaying && nowPlaying.duration_secs > 0
      ? Math.min(100, Math.max(0, (nowPlaying.position_secs / nowPlaying.duration_secs) * 100))
      : 0;

  const visibleQueue = queue.slice(0, overlay.max_visible_queue || 5);

  // =========================================================================
  // 0. STANDALONE REAL-TIME AUDIO SPECTRUM OBS SOURCE (`?widget=spectrum`)
  //    Default style: `mirror` (centered symmetric FFT bars via Drop-Oldest `/ws/spectrum`)
  // =========================================================================
  if (effectiveWidget === "spectrum") {
    const sTheme = spectrumCfg.theme || "transparent";
    const sSurface = getThemeSurface(sTheme, isLiveObs);
    return (
      <SpectrumStage
        config={spectrumCfg}
        isPlaying={status === "playing"}
        coverPalette={coverPalette}
        serverPort={serverPort}
        stageSource={stageSource}
        isLiveObs={isLiveObs}
        demoPreview={!isLiveObs && demoClockLoop}
        surfaceClassName={sSurface}
      />
    );
  }

  // =========================================================================
  // 1. STANDALONE SCROLLING LYRICS OBS SOURCE (`?widget=lyrics`)
  //    Driven by 60fps LyricStage (5 effect presets + <ruby> furigana + roma + trans)!
  // =========================================================================
  if (effectiveWidget === "lyrics") {
    const lTheme = lyricsCfg.theme || "transparent";
    const lSurface = getThemeSurface(lTheme, isLiveObs);
    const lFontFamily = buildFontStack(lyricsCfg.font_family);

    return (
      <LyricStage
        status={status}
        nowPlaying={nowPlaying}
        lyricsCfg={lyricsCfg}
        lyricOffsetMs={lyricOffsetMs}
        videoPlaybackRate={videoPlaybackRate}
        isLiveObs={isLiveObs}
        demoClockLoop={demoClockLoop}
        fontFamily={lFontFamily}
        surfaceClassName={lSurface}
      />
    );
  }

  // =========================================================================
  // 2. STANDALONE VIDEO STAGE OBS SOURCE (`?widget=video`) OR LEGACY COMBINED
  //    When `?widget=video`, 100% controlled by `overlay.video`!
  // =========================================================================
  if (effectiveWidget === "video" || (effectiveWidget === "all" && isVideoStage)) {
    const isDedicatedVideo = effectiveWidget === "video";
    const vTheme = isDedicatedVideo ? videoCfg.theme || "firefly" : theme;
    const vAccent = isDedicatedVideo ? videoCfg.accent_color || "#38bdf8" : accent;
    const vFontScale = isDedicatedVideo
      ? Math.max(0.65, Math.min(2.2, videoCfg.font_scale ?? 1.1))
      : fontScale;
    const vFs = (basePx: number) => scalePx(basePx, vFontScale);
    const vScale = isDedicatedVideo ? Math.max(0.5, Math.min(2.0, videoCfg.scale ?? 1.0)) : overlay.scale || 1;
    const vOpacity = isDedicatedVideo ? Math.max(0.25, Math.min(1, videoCfg.opacity ?? 1.0)) : overlay.opacity ?? 0.95;
    const vRadius = isDedicatedVideo ? `${videoCfg.corner_radius ?? 16}px` : radius;
    const vAnim = isDedicatedVideo ? videoCfg.enable_animations !== false : animOn;
    const vShowHud = isDedicatedVideo ? videoCfg.show_hud !== false : true;
    const vShowRequester = isDedicatedVideo ? videoCfg.show_requester !== false : overlay.show_requester;
    const vShowProgress = isDedicatedVideo ? videoCfg.show_progress !== false : true;
    const vFillCanvas = isDedicatedVideo ? videoCfg.fill_canvas !== false : overlay.video_layout === "fullscreen";
    const vWidth = Math.max(420, Math.min(1920, videoCfg.width ?? 960));
    const vIsMinimal = vTheme === "minimal";
    const vSurface = getThemeSurface(vTheme, isLiveObs);
    const vFontFamily = buildFontStack(isDedicatedVideo ? videoCfg.font_family : overlay.font_family);
    const effectiveVideoSrc = resolvedProxyUrl
      ? videoRetry > 0
        ? `${resolvedProxyUrl}${resolvedProxyUrl.includes("?") ? "&" : "?"}r=${videoRetry}`
        : resolvedProxyUrl
      : undefined;

    if (!isVideoStage || !nowPlaying) {
      if (isLiveObs) {
        // 100% pure transparent when no BV video is active!
        return null;
      }
      const placeholderW = Math.min(vWidth, 720);
      return (
        <ScaledStageBox widthPx={placeholderW} scale={vFillCanvas ? 1 : vScale} fitViewport={false}>
          <div
            className={`flex aspect-video flex-col items-center justify-center px-6 text-center ${
              vIsMinimal ? "border border-dashed border-white/25 bg-black/75" : `border ${vSurface}`
            }`}
            style={{
              width: `${placeholderW}px`,
              borderRadius: vRadius,
              opacity: vOpacity,
              fontFamily: vFontFamily,
            }}
          >
            <Film className="h-12 w-12" style={{ color: vAccent }} />
            <div className="mt-2 font-semibold text-slate-200" style={{ fontSize: vFs(16) }}>
              独立 BV 视频舞台源（无视频播放时在 OBS 中 100% 透明隐藏）
            </div>
            <div className="mt-1 text-slate-400" style={{ fontSize: vFs(12) }}>
              主题、字体、字号、圆角与大小均与点歌板/歌词源完全独立调试
            </div>
          </div>
        </ScaledStageBox>
      );
    }

    const isFullscreen = (isDedicatedVideo && vFillCanvas && isLiveObs) || (!isDedicatedVideo && overlay.video_layout === "fullscreen");
    const isPip = !isDedicatedVideo && overlay.video_layout === "pip";
    const cappedHudFactor = Math.min(
      vFontScale * videoHudScale,
      videoHudScale < 0.85 ? Math.max(0.75, videoHudScale * 1.45) : 2.2,
    );
    const vHudFs = (basePx: number) => scalePx(basePx, cappedHudFactor);

    // IMPORTANT for OBS CEF GPU stability: avoid CSS transform keyframes (`animate-track-enter`)
    // directly on a live OBS `<video>` container, which can cause blank/black compositing frames on some GPUs.
    const applyOuterAnim = vAnim && !(isLiveObs && isDedicatedVideo);
    const fixedVideoWidth = isPip ? 480 : isDedicatedVideo ? vWidth : 760;
    const useFluidWidth = isFullscreen || (isDedicatedVideo && vFillCanvas);

    const videoInner = (
      <div
        className={`relative select-none ${applyOuterAnim ? "animate-track-enter" : ""} ${
          isFullscreen ? "h-full w-full" : useFluidWidth ? "w-full" : ""
        }`}
        style={{
          width: useFluidWidth ? "100%" : `${fixedVideoWidth}px`,
          opacity: vOpacity,
          fontFamily: vFontFamily,
        }}
      >
        <div
          ref={videoContainerRef}
          className={`relative overflow-hidden ${
            isFullscreen
              ? vIsMinimal
                ? "h-full w-full bg-black"
                : `h-full w-full border ${vSurface}`
              : vIsMinimal
              ? "bg-black"
              : `border ${vSurface}`
          }`}
          style={{ borderRadius: useFluidWidth && vIsMinimal ? "0px" : vRadius }}
        >
          {vTheme === "cyber" && (
            <div className="cyber-scanlines pointer-events-none absolute inset-0 z-10 opacity-45" />
          )}

          {effectiveVideoSrc ? (
            <video
              ref={videoRef}
              key={`${nowPlaying.item.id}-${resolvedProxyUrl}-${videoRetry}`}
              src={effectiveVideoSrc}
              autoPlay={status === "playing"}
              playsInline
              preload="auto"
              muted={muted || !audioEnabled}
              className={`w-full bg-black object-contain ${
                isFullscreen ? "h-full" : isPip ? "aspect-video" : "aspect-video"
              }`}
              style={isFullscreen ? { width: "100%", height: "100%", display: "block" } : { display: "block" }}
              onLoadedMetadata={(e) => {
                const v = e.currentTarget;
                v.playbackRate = safeVideoRate;
                const initSeek = Math.max(
                  nowPlaying.initial_seek_secs ?? 0,
                  videoRetry > 0 || isLiveObs ? nowPlaying.position_secs ?? 0 : 0,
                );
                const seekKey = `${nowPlaying.item.id}-${resolvedProxyUrl}-${videoRetry}`;
                if (initSeek > 0.8 && appliedInitialSeekRef.current !== seekKey) {
                  appliedInitialSeekRef.current = seekKey;
                  try {
                    v.currentTime =
                      Number.isFinite(v.duration) && v.duration > 0
                        ? Math.min(v.duration - 0.2, initSeek)
                        : initSeek;
                  } catch {
                    // ignore
                  }
                }
              }}
              onCanPlay={(e) => {
                const v = e.currentTarget;
                if (Math.abs(v.playbackRate - safeVideoRate) > 0.01) {
                  v.playbackRate = safeVideoRate;
                }
                if (status !== "playing" || fadeCtrlRef.current.isFadingOut()) return;
                if (v.paused) {
                  v.play().catch((err) => {
                    if (!v.muted && err && String(err.name) === "NotAllowedError") {
                      v.muted = true;
                      v.play().catch(() => {});
                    }
                  });
                }
              }}
              onPlaying={(e) => {
                if (fadeCtrlRef.current.isFadingOut()) return;
                const v = e.currentTarget;
                const wantMuted = muted || !audioEnabled;
                if (!wantMuted && v.muted) {
                  v.muted = false;
                  v.volume = Math.max(0, Math.min(1, Number(volume) || 0));
                }
              }}
              onError={() => {
                if (isLiveObs && videoRetry < 4) {
                  if (errorRetryTimerRef.current) window.clearTimeout(errorRetryTimerRef.current);
                  errorRetryTimerRef.current = window.setTimeout(() => {
                    errorRetryTimerRef.current = null;
                    setVideoRetry((n) => (n < 4 ? n + 1 : n));
                  }, 900);
                }
              }}
              onTimeUpdate={(e) => {
                if (!isLiveObs || !onVideoProgress || fadeCtrlRef.current.isFadingOut()) return;
                if (status !== "playing") return;
                const now = performance.now();
                if (now - lastReportRef.current > 400) {
                  lastReportRef.current = now;
                  const v = e.currentTarget;
                  const safeDur =
                    Number.isFinite(v.duration) && v.duration > 0
                      ? v.duration
                      : nowPlaying.duration_secs;
                  onVideoProgress(nowPlaying.item.id, v.currentTime, safeDur);
                }
              }}
              onEnded={() => {
                if (fadeCtrlRef.current.isFadingOut()) return;
                if (isLiveObs && onVideoEnded) {
                  onVideoEnded(nowPlaying.item.id);
                }
              }}
            />
          ) : (
            <div className="relative flex aspect-video w-full flex-col items-center justify-center bg-gradient-to-br from-slate-900 via-[#121933] to-slate-950">
              <Film className="h-14 w-14 opacity-85" style={{ color: vAccent }} />
              <div className="mt-2 font-medium text-slate-200" style={{ fontSize: vFs(15) }}>
                独立 BV 视频舞台源（16:9 联动画面）
              </div>
              {!vFillCanvas && (
                <div className="mt-1 font-mono text-slate-400" style={{ fontSize: vFs(11) }}>
                  固定宽度：{vWidth}px · 缩放 {vScale.toFixed(2)}x
                </div>
              )}
            </div>
          )}

          {/* Video Corner HUD (independently styled & responsively scaled when frame shrinks!) */}
          {vShowHud && (
            <div
              className="pointer-events-none absolute inset-x-0 bottom-0 z-20 bg-gradient-to-t from-black/88 via-black/48 to-transparent"
              style={{
                paddingLeft: `${Math.round(20 * videoHudScale)}px`,
                paddingRight: `${Math.round(20 * videoHudScale)}px`,
                paddingBottom: `${Math.round(14 * videoHudScale)}px`,
                paddingTop: `${Math.round(32 * videoHudScale)}px`,
              }}
            >
              <div className="flex items-end justify-between gap-2.5">
                <div className="min-w-0 flex-1">
                  <div className="mb-1 flex flex-wrap items-center gap-1.5">
                    <span
                      className="inline-flex shrink-0 items-center gap-1 rounded-full px-2 py-0.5 font-semibold text-slate-950"
                      style={{ backgroundColor: vAccent, fontSize: vHudFs(11) }}
                    >
                      <Film className="h-3 w-3" />
                      BV 视频点播
                    </span>
                    {vShowRequester && nowPlaying.item.requester.name.trim() && (
                      <span
                        className="inline-flex max-w-[160px] items-center gap-1 truncate rounded-full bg-white/15 px-2 py-0.5 text-slate-100"
                        style={{ fontSize: vHudFs(11) }}
                      >
                        <User className="h-3 w-3 shrink-0 opacity-85" />
                        <span className="truncate">{nowPlaying.item.requester.name}</span>
                      </span>
                    )}
                    {(() => {
                      const prioBadge = getPriorityBadge(
                        nowPlaying.item.priority,
                        nowPlaying.item.sc_price_cny,
                      );
                      if (!prioBadge) return null;
                      return (
                        <span
                          className={`inline-flex shrink-0 items-center gap-1 rounded-full border px-2 py-0.5 ${prioBadge.className}`}
                          style={{ fontSize: vHudFs(11) }}
                        >
                          {prioBadge.shortLabel}
                        </span>
                      );
                    })()}
                  </div>
                  <div className="truncate font-bold text-white drop-shadow" style={{ fontSize: vHudFs(18) }}>
                    {nowPlaying.item.media.title}
                  </div>
                  <div className="truncate text-slate-300" style={{ fontSize: vHudFs(13) }}>
                    UP主：{nowPlaying.item.media.artist || "Bilibili"} · {nowPlaying.item.media.meta.identifier}
                  </div>
                </div>
                <div
                  className="shrink-0 font-mono tabular-nums text-slate-200"
                  style={{ fontSize: vHudFs(13) }}
                >
                  {formatTime(nowPlaying.position_secs)} / {formatTime(nowPlaying.duration_secs)}
                </div>
              </div>
              {vShowProgress && (
                <div className="mt-1.5 h-1.5 w-full overflow-hidden rounded-full bg-white/20">
                  <div
                    className="h-full rounded-full transition-all duration-300"
                    style={{ width: `${pct}%`, backgroundColor: vAccent }}
                  />
                </div>
              )}
            </div>
          )}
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
            <span className="min-w-0 flex-1 truncate font-medium text-white">{visibleQueue[0].media.title}</span>
            <span className="ml-auto shrink-0 text-slate-400" style={{ fontSize: fs(12) }}>
              待播 {queue.length} 项
            </span>
          </div>
        )}
      </div>
    );

    return useFluidWidth ? (
      videoInner
    ) : (
      <ScaledStageBox widthPx={fixedVideoWidth} scale={vScale} fitViewport={isLiveObs}>
        {videoInner}
      </ScaledStageBox>
    );
  }

  // =========================================================================
  // 3. ULTRA-SLIM HORIZONTAL BAR THEME (`theme === "bar"`)
  // =========================================================================
  const badge = nowPlaying
    ? providerBadge(nowPlaying.item.media.meta.provider, nowPlaying.source_label)
    : null;
  const requesterName = (nowPlaying?.item.requester.name || "").trim();
  const showEmbeddedLyrics = overlay.show_lyrics && !lyricsSeparate;

  if (theme === "bar") {
    const barWidth = Math.max(cardWidth, 480);
    return (
      <ScaledStageBox
        widthPx={barWidth}
        scale={overlay.scale || 1}
        fitViewport={isLiveObs}
      >
        <div
          className="relative select-none text-slate-100"
          style={{
            width: `${barWidth}px`,
            opacity: overlay.opacity ?? 0.92,
            fontFamily: boardFontFamily,
          }}
        >
          <div
            key={nowPlaying?.item.id ?? "idle"}
            className={`relative overflow-hidden border px-4 pb-3.5 pt-3 transition-all duration-500 ${animOn ? "animate-track-enter" : ""} ${themeSurface}`}
          style={{
            borderRadius: radius,
            boxShadow:
              coverAmbientEnabled && coverPalette
                ? `0 10px 34px -10px ${coverPalette.primary}45, inset 0 1px 0 rgba(255,255,255,0.08)`
                : undefined,
          }}
        >
          {coverAmbientEnabled && coverPalette && (
            <>
              <div
                className="pointer-events-none absolute -left-10 -top-10 h-32 w-40 rounded-full opacity-25 blur-3xl transition-colors duration-700"
                style={{ backgroundColor: coverPalette.primary }}
              />
              <div
                className="pointer-events-none absolute -bottom-12 -right-10 h-32 w-40 rounded-full opacity-20 blur-3xl transition-colors duration-700"
                style={{ backgroundColor: coverPalette.secondary }}
              />
            </>
          )}
          <div className="relative flex items-center gap-3.5">
            <div className="h-12 w-12 shrink-0 overflow-hidden rounded-xl border border-white/15 bg-slate-900">
              <CoverImage
                src={resolvedCoverUrl}
                alt={nowPlaying?.item.media.title || ""}
                className="h-full w-full object-cover"
                serverPort={serverPort}
                fallback={
                  <div className="flex h-full w-full items-center justify-center text-slate-400">
                    <Music2 className="h-5 w-5" />
                  </div>
                }
              />
            </div>

            <div className="min-w-0 flex-1 overflow-hidden">
              <div className="flex min-w-0 items-center gap-2">
                {boardTitle && (
                  <span
                    className="max-w-[26%] shrink truncate font-extrabold tracking-wide"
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
                <span className="min-w-[100px] flex-1 truncate font-bold text-white" style={{ fontSize: fs(16) }}>
                  {nowPlaying ? nowPlaying.item.media.title : "等待弹幕点歌中..."}
                </span>
                {nowPlaying?.item.media.artist && (
                  <span className="min-w-0 max-w-[22%] shrink truncate text-slate-400" style={{ fontSize: fs(13) }}>
                    · {nowPlaying.item.media.artist}
                  </span>
                )}
                {overlay.show_requester && nowPlaying && requesterName && (
                  <span className="ml-auto max-w-[96px] shrink truncate text-slate-300" style={{ fontSize: fs(12) }}>
                    点播：{requesterName}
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

            {status === "playing" && animOn && (
              <div className="flex shrink-0 items-center">
                <MiniSpectrumBars
                  accent={coverAmbientEnabled && coverPalette ? coverPalette.primary : accent}
                  isPlaying={status === "playing"}
                  isLiveObs={isLiveObs}
                  serverPort={serverPort}
                  stageSource={stageSource}
                />
              </div>
            )}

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
              style={{ fontSize: `${marqueeFontSize}px` }}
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
      </ScaledStageBox>
    );
  }

  // =========================================================================
  // 4. STANDARD SONG BOARD CARD (`?widget=board` / Firefly / Glass / Vinyl / Cyber / Sakura)
  // =========================================================================
  return (
    <ScaledStageBox
      widthPx={cardWidth}
      scale={overlay.scale || 1}
      fitViewport={isLiveObs}
    >
    <div
      className="relative select-none text-slate-100"
      style={{
        width: `${cardWidth}px`,
        opacity: overlay.opacity ?? 0.92,
        fontFamily: boardFontFamily,
      }}
    >
      <div
        className={`relative overflow-hidden border p-5 transition-all duration-500 ${themeSurface}`}
        style={{
          borderRadius: radius,
          boxShadow:
            coverAmbientEnabled && coverPalette
              ? `0 12px 42px -12px ${coverPalette.primary}45, inset 0 1px 0 rgba(255,255,255,0.08)`
              : undefined,
        }}
      >
        {/* Cover-extracted dynamic ambient color glow */}
        {coverAmbientEnabled && coverPalette && (
          <>
            <div
              className="pointer-events-none absolute -left-14 -top-14 h-48 w-48 rounded-full opacity-25 blur-3xl transition-colors duration-700"
              style={{ backgroundColor: coverPalette.primary }}
            />
            <div
              className="pointer-events-none absolute -bottom-16 -right-14 h-48 w-48 rounded-full opacity-20 blur-3xl transition-colors duration-700"
              style={{ backgroundColor: coverPalette.secondary }}
            />
          </>
        )}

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
              <div className="flex shrink-0 items-center">
                <MiniSpectrumBars
                  accent={coverAmbientEnabled && coverPalette ? coverPalette.primary : accent}
                  isPlaying={status === "playing"}
                  isLiveObs={isLiveObs}
                  serverPort={serverPort}
                  stageSource={stageSource}
                />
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
                <CoverImage
                  src={resolvedCoverUrl}
                  alt={nowPlaying.item.media.title}
                  className="h-full w-full object-cover"
                  serverPort={serverPort}
                  fallback={
                    <div className="flex h-full w-full items-center justify-center text-slate-400">
                      {theme === "vinyl" ? <Disc3 className="h-9 w-9" /> : <Music2 className="h-8 w-8" />}
                    </div>
                  }
                />
              </div>
              {theme === "vinyl" && (
                <>
                  <div className="pointer-events-none absolute left-1/2 top-1/2 h-4 w-4 -translate-x-1/2 -translate-y-1/2 rounded-full border border-white/25 bg-[#121010]" />
                  <div
                    className={`pointer-events-none absolute right-0.5 top-0.5 h-6 w-1 origin-top rounded-full bg-gradient-to-b from-amber-200 to-amber-500/60 transition-transform duration-500 ${
                      status === "playing" ? "rotate-[24deg]" : "rotate-[6deg]"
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
                {(() => {
                  const prioBadge = getPriorityBadge(
                    nowPlaying.item.priority,
                    nowPlaying.item.sc_price_cny,
                  );
                  if (!prioBadge) return null;
                  return (
                    <span
                      className={`shrink-0 rounded-md border px-2 py-0.5 ${prioBadge.className}`}
                      style={{ fontSize: fs(11) }}
                    >
                      {prioBadge.label}
                    </span>
                  );
                })()}
                {overlay.show_requester && requesterName && (
                  <span className="truncate text-slate-300" style={{ fontSize: fs(12) }}>
                    点播：{requesterName}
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
            {lyricsCfg.show_roma !== false && nowPlaying.lyric_now.now.text.trim() && nowPlaying.lyric_roma?.text && (
              <div className="mt-0.5 truncate text-slate-300/80" style={{ fontSize: fs(12) }}>
                {nowPlaying.lyric_roma.text}
              </div>
            )}
            {overlay.show_translation && nowPlaying.lyric_now.now.text.trim() && nowPlaying.lyric_trans?.text && (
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

        {/* Queue Section (auto-scrolls smoothly when exceeding max_visible_queue!) */}
        {overlay.show_queue && (() => {
          const maxVisible = Math.max(1, overlay.max_visible_queue || 5);
          const shouldScrollQueue = queueAutoScroll && queue.length > maxVisible;
          const estRowPx = Math.round(14 * fontScale * 1.55 + 26);
          const scrollViewportMaxH = Math.max(60, maxVisible * estRowPx);
          const scrollDurationSecs = Math.max(8, Math.round(queue.length * 2.6));

          const renderBoardQueueItem = (item: QueueItem, rankIdx: number, keyPrefix: string) => (
            <div
              key={`${keyPrefix}-${item.id}-${rankIdx}`}
              className="flex items-center gap-2.5 rounded-xl bg-white/[0.05] px-3 py-2"
              style={{ fontSize: fs(14) }}
            >
              <span
                className="w-6 shrink-0 font-mono font-bold tabular-nums"
                style={{ color: rankIdx === 0 ? accent : "#94a3b8", fontSize: fs(13) }}
              >
                {rankIdx + 1}
              </span>
              {item.playback_mode === "video_stage" && (
                <Film className="h-4 w-4 shrink-0 text-sky-400" />
              )}
              {(() => {
                const prioBadge = getPriorityBadge(item.priority, item.sc_price_cny);
                if (!prioBadge) return null;
                return (
                  <span
                    className={`shrink-0 rounded border px-1.5 py-0.5 ${prioBadge.className}`}
                    style={{ fontSize: fs(10) }}
                  >
                    {prioBadge.shortLabel}
                  </span>
                );
              })()}
              <span className="min-w-0 flex-1 truncate font-medium text-white">{item.media.title}</span>
              <span
                className="ml-auto max-w-[110px] shrink-0 truncate text-slate-300/85"
                style={{ fontSize: fs(12) }}
              >
                {item.requester.name}
              </span>
            </div>
          );

          return (
            <div className="relative mt-3.5 border-t border-white/10 pt-3">
              <div
                className="mb-2 flex items-center justify-between text-slate-300/90"
                style={{ fontSize: fs(13) }}
              >
                <span className="font-medium">
                  待播队列{shouldScrollQueue ? " · 自动滚动" : ""}
                </span>
                <span className="font-mono tabular-nums">{queue.length} 项</span>
              </div>
              {queue.length === 0 ? (
                <div className="py-2 text-center text-slate-400" style={{ fontSize: fs(13) }}>
                  队列空空如也，发弹幕点一首吧 ♪
                </div>
              ) : shouldScrollQueue ? (
                <div
                  className="firefly-queue-mask relative overflow-hidden"
                  style={{ maxHeight: `${scrollViewportMaxH}px` }}
                >
                  <div
                    className="firefly-queue-scroll-track"
                    style={{ animationDuration: `${scrollDurationSecs}s` }}
                  >
                    <div className="flex flex-col gap-1.5 pb-1.5">
                      {queue.map((item, idx) => renderBoardQueueItem(item, idx, "a"))}
                    </div>
                    <div className="flex flex-col gap-1.5 pb-1.5" aria-hidden="true">
                      {queue.map((item, idx) => renderBoardQueueItem(item, idx, "b"))}
                    </div>
                  </div>
                </div>
              ) : (
                <div className="flex flex-col gap-1.5">
                  {visibleQueue.map((item, idx) => renderBoardQueueItem(item, idx, "s"))}
                </div>
              )}
            </div>
          );
        })()}

        {/* Bottom Horizontal Scrolling Command Marquee (dedicated marquee_font_size!) */}
        {showMarquee && marqueeText && (
          <div className="relative mt-3.5 overflow-hidden rounded-xl border border-white/10 bg-black/30 px-3 py-2">
            <div
              className="firefly-marquee-track font-medium text-slate-200/95"
              style={{ animationDuration: `${marqueeSpeed}s`, fontSize: `${marqueeFontSize}px` }}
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
    </ScaledStageBox>
  );
};
