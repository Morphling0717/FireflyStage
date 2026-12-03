import React, { useEffect, useRef } from "react";
import { Disc3, Film, Music2, Sparkles, User } from "lucide-react";
import {
  formatTime,
  providerBadge,
  type NowPlaying,
  type OverlayConfig,
  type PlayerStatus,
  type QueueItem,
} from "../types";

interface ObsOverlayViewProps {
  status: PlayerStatus;
  nowPlaying?: NowPlaying | null;
  queue: QueueItem[];
  overlay: OverlayConfig;
  volume: number;
  muted: boolean;
  /** True when mounted in real OBS Browser Source; false in Desktop preview */
  isLiveObs?: boolean;
  audioEnabled?: boolean;
  onVideoProgress?: (trackId: string, pos: number, dur: number) => void;
  onVideoEnded?: (trackId: string) => void;
}

export const ObsOverlayView: React.FC<ObsOverlayViewProps> = ({
  status,
  nowPlaying,
  queue,
  overlay,
  volume,
  muted,
  isLiveObs = false,
  audioEnabled = true,
  onVideoProgress,
  onVideoEnded,
}) => {
  const videoRef = useRef<HTMLVideoElement | null>(null);
  const lastReportRef = useRef<number>(0);

  const isVideoStage =
    Boolean(nowPlaying) &&
    nowPlaying?.effective_mode === "video_stage" &&
    (Boolean(nowPlaying?.proxy_url) || !isLiveObs);

  // Sync play/pause & volume to HTML5 <video>
  useEffect(() => {
    const el = videoRef.current;
    if (!el || !isVideoStage || !nowPlaying?.proxy_url) return;
    el.volume = muted || !audioEnabled ? 0 : Math.max(0, Math.min(1, volume));
    el.muted = muted || !audioEnabled;
    if (status === "paused") {
      el.pause();
    } else if (status === "playing") {
      el.play().catch(() => {});
    }
  }, [status, volume, muted, audioEnabled, isVideoStage, nowPlaying?.proxy_url]);

  const theme = overlay.theme || "firefly";
  const accent = overlay.accent_color || "#f5b95f";
  const radius = `${overlay.corner_radius ?? 20}px`;
  const fontScale = overlay.font_scale ?? 1.0;
  const animOn = overlay.enable_animations !== false;

  const themeSurface = (() => {
    switch (theme) {
      case "glass":
        return "bg-slate-900/52 border-white/22 shadow-[0_20px_50px_rgba(0,0,0,0.45)] backdrop-blur-2xl";
      case "vinyl":
        return "bg-[#17110f]/88 border-amber-200/22 shadow-[0_20px_60px_rgba(0,0,0,0.68)] backdrop-blur-xl";
      case "cyber":
        return "bg-[#070b18]/86 border-cyan-400/40 shadow-[0_0_38px_rgba(34,211,238,0.24)] backdrop-blur-xl";
      case "sakura":
        return "bg-gradient-to-br from-[#241322]/84 via-[#1a1020]/84 to-[#140e1c]/86 border-pink-300/30 shadow-[0_20px_55px_rgba(244,114,182,0.2)] backdrop-blur-2xl";
      case "bar":
        return "bg-[#0b0f1c]/82 border-white/15 shadow-[0_14px_38px_rgba(0,0,0,0.5)] backdrop-blur-2xl";
      case "firefly":
      default:
        return "bg-[#0c1020]/82 border-amber-300/22 shadow-[0_20px_55px_rgba(0,0,0,0.55)] backdrop-blur-2xl";
    }
  })();

  const pct =
    nowPlaying && nowPlaying.duration_secs > 0
      ? Math.min(100, Math.max(0, (nowPlaying.position_secs / nowPlaying.duration_secs) * 100))
      : 0;

  const visibleQueue = queue.slice(0, overlay.max_visible_queue || 5);

  // ---- VIDEO STAGE RENDERING (when BV video is playing!) ----
  if (isVideoStage && nowPlaying) {
    const isFullscreen = overlay.video_layout === "fullscreen";
    const isPip = overlay.video_layout === "pip";

    return (
      <div
        className={`relative select-none ${animOn ? "animate-track-enter" : ""} ${
          isFullscreen ? "h-full w-full" : isPip ? "w-[460px]" : "w-[720px] max-w-full"
        }`}
        style={{
          transform: `scale(${overlay.scale || 1})`,
          transformOrigin: "top left",
          opacity: overlay.opacity ?? 0.95,
          fontSize: `${fontScale}rem`,
        }}
      >
        <div
          className={`relative overflow-hidden border ${themeSurface}`}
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
                isFullscreen ? "h-full" : isPip ? "aspect-video" : "aspect-video max-h-[420px]"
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
                isFullscreen ? "h-[360px]" : isPip ? "aspect-video" : "aspect-video max-h-[360px]"
              }`}
            >
              <Film className="h-12 w-12 text-sky-400/70" />
              <div className="mt-2 text-xs text-slate-300">BV 视频画面预览区（{overlay.video_layout} 布局）</div>
            </div>
          )}

          {/* Video Corner HUD */}
          <div className="pointer-events-none absolute inset-x-0 bottom-0 bg-gradient-to-t from-black/88 via-black/48 to-transparent px-4 pb-3 pt-10">
            <div className="flex items-end justify-between gap-3">
              <div className="min-w-0">
                <div className="mb-1 flex items-center gap-2">
                  <span
                    className="inline-flex items-center gap-1 rounded-full px-2 py-0.5 text-[11px] font-medium text-slate-950"
                    style={{ backgroundColor: accent }}
                  >
                    <Film className="h-3 w-3" />
                    BV 视频点播
                  </span>
                  {overlay.show_requester && (
                    <span className="inline-flex items-center gap-1 rounded-full bg-white/10 px-2 py-0.5 text-[11px] text-slate-200">
                      <User className="h-3 w-3 opacity-80" />
                      {nowPlaying.item.requester.name}
                    </span>
                  )}
                </div>
                <div className="truncate text-base font-semibold text-white drop-shadow">
                  {nowPlaying.item.media.title}
                </div>
                <div className="truncate text-xs text-slate-300">
                  UP主：{nowPlaying.item.media.artist || "Bilibili"} · {nowPlaying.item.media.meta.identifier}
                </div>
              </div>
              <div className="shrink-0 font-mono text-xs tabular-nums text-slate-200">
                {formatTime(nowPlaying.position_secs)} / {formatTime(nowPlaying.duration_secs)}
              </div>
            </div>
            <div className="mt-2 h-1 w-full overflow-hidden rounded-full bg-white/15">
              <div
                className="h-full rounded-full transition-all duration-300"
                style={{ width: `${pct}%`, backgroundColor: accent, boxShadow: `0 0 10px ${accent}` }}
              />
            </div>
          </div>
        </div>

        {/* Compact next-up pill under video */}
        {overlay.show_queue && visibleQueue.length > 0 && !isFullscreen && (
          <div
            className={`mt-2.5 flex items-center gap-2 border px-3.5 py-2 text-xs text-slate-200 ${themeSurface}`}
            style={{ borderRadius: radius }}
          >
            <span className="shrink-0 font-semibold" style={{ color: accent }}>
              下一首
            </span>
            <span className="truncate font-medium text-white">{visibleQueue[0].media.title}</span>
            <span className="ml-auto shrink-0 text-[11px] text-slate-400">
              待播 {queue.length} 项
            </span>
          </div>
        )}
      </div>
    );
  }

  // ---- ULTRA-SLIM HORIZONTAL BAR THEME (Zero-obstruction gaming HUD) ----
  if (theme === "bar") {
    const badge = nowPlaying ? providerBadge(nowPlaying.item.media.meta.provider) : null;
    return (
      <div
        className="relative w-[720px] max-w-full select-none text-slate-100"
        style={{
          transform: `scale(${overlay.scale || 1})`,
          transformOrigin: "top left",
          opacity: overlay.opacity ?? 0.92,
          fontSize: `${fontScale}rem`,
        }}
      >
        <div
          key={nowPlaying?.item.id ?? "idle"}
          className={`relative overflow-hidden border px-4 py-2.5 ${animOn ? "animate-track-enter" : ""} ${themeSurface}`}
          style={{ borderRadius: radius }}
        >
          <div className="flex items-center gap-3.5">
            <div className="h-11 w-11 shrink-0 overflow-hidden rounded-xl border border-white/15 bg-slate-900">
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
                {badge && (
                  <span className={`shrink-0 rounded border px-1.5 py-0.5 text-[10px] ${badge.color}`}>
                    {badge.label}
                  </span>
                )}
                <span className="truncate text-sm font-bold text-white">
                  {nowPlaying ? nowPlaying.item.media.title : "等待弹幕点歌中..."}
                </span>
                <span className="truncate text-xs text-slate-400">
                  {nowPlaying?.item.media.artist ? `· ${nowPlaying.item.media.artist}` : ""}
                </span>
                {overlay.show_requester && nowPlaying && (
                  <span className="ml-auto shrink-0 text-[11px] text-slate-400">
                    点播：{nowPlaying.item.requester.name}
                  </span>
                )}
              </div>

              {overlay.show_lyrics && nowPlaying?.lyric_now?.now.text ? (
                <div className="mt-0.5 flex items-center gap-2 truncate text-xs">
                  <span className="truncate font-medium" style={{ color: accent }}>
                    ♪ {nowPlaying.lyric_now.now.text}
                  </span>
                  {overlay.show_translation && nowPlaying.lyric_trans?.text && (
                    <span className="truncate text-[11px] text-slate-400">
                      {nowPlaying.lyric_trans.text}
                    </span>
                  )}
                </div>
              ) : overlay.show_queue && visibleQueue[0] ? (
                <div className="mt-0.5 truncate text-xs text-slate-400">
                  下一首：{visibleQueue[0].media.title}（共 {queue.length} 首待播）
                </div>
              ) : null}
            </div>

            {nowPlaying && (
              <div className="shrink-0 font-mono text-[11px] tabular-nums text-slate-400">
                {formatTime(nowPlaying.position_secs)} / {formatTime(nowPlaying.duration_secs)}
              </div>
            )}
          </div>

          {nowPlaying && (
            <div className="absolute inset-x-0 bottom-0 h-[3px] bg-white/10">
              <div
                className="h-full transition-all duration-300"
                style={{ width: `${pct}%`, backgroundColor: accent, boxShadow: `0 0 10px ${accent}` }}
              />
            </div>
          )}
        </div>
      </div>
    );
  }

  // ---- STANDARD CARD THEMES (Firefly / Glass / Vinyl / Cyber / Sakura) ----
  const badge = nowPlaying ? providerBadge(nowPlaying.item.media.meta.provider) : null;

  return (
    <div
      className="relative w-[430px] select-none text-slate-100"
      style={{
        transform: `scale(${overlay.scale || 1})`,
        transformOrigin: "top left",
        opacity: overlay.opacity ?? 0.92,
        fontSize: `${fontScale}rem`,
      }}
    >
      <div
        className={`relative overflow-hidden border p-4 transition-all duration-500 ${themeSurface}`}
        style={{ borderRadius: radius }}
      >
        {/* Ambient firefly sparks */}
        {theme === "firefly" && (
          <>
            <div
              className={`pointer-events-none absolute -right-10 -top-10 h-36 w-36 rounded-full opacity-25 blur-3xl ${
                animOn && status === "playing" ? "animate-stage-breathe" : ""
              }`}
              style={{ backgroundColor: accent }}
            />
            {animOn && (
              <>
                <span
                  className="animate-firefly pointer-events-none absolute right-6 top-4 h-1.5 w-1.5 rounded-full"
                  style={{ backgroundColor: accent, boxShadow: `0 0 12px ${accent}` }}
                />
                <span
                  className="animate-firefly pointer-events-none absolute right-14 top-9 h-1 w-1 rounded-full opacity-60"
                  style={{
                    backgroundColor: "#63c7ff",
                    boxShadow: "0 0 10px #63c7ff",
                    animationDelay: "1.4s",
                  }}
                />
              </>
            )}
          </>
        )}

        {/* Ambient Sakura petals */}
        {theme === "sakura" && (
          <>
            <div
              className="pointer-events-none absolute -left-8 -top-10 h-36 w-36 rounded-full opacity-25 blur-3xl"
              style={{ backgroundColor: "#f472b6" }}
            />
            {animOn && (
              <>
                <span
                  className="animate-petal pointer-events-none absolute right-8 top-2 h-2 w-3 rounded-full bg-pink-300/75 blur-[0.3px]"
                />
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

        {/* Header Row */}
        <div className="relative mb-3 flex items-center justify-between">
          <div className="flex items-center gap-2">
            <Sparkles className="h-3.5 w-3.5" style={{ color: accent }} />
            <span className="text-[11px] font-semibold tracking-wider uppercase text-slate-300">
              萤幕 · FireflyStage
            </span>
          </div>
          {status === "playing" && animOn && (
            <div className="flex h-3 items-end gap-[2px]">
              <span className="animate-eq-1 h-full w-[3px] origin-bottom rounded-full" style={{ backgroundColor: accent }} />
              <span className="animate-eq-2 h-full w-[3px] origin-bottom rounded-full" style={{ backgroundColor: accent }} />
              <span className="animate-eq-3 h-full w-[3px] origin-bottom rounded-full" style={{ backgroundColor: accent }} />
            </div>
          )}
        </div>

        {/* Now Playing Main Block */}
        {nowPlaying ? (
          <div
            key={nowPlaying.item.id}
            className={`relative flex items-center gap-3.5 ${animOn ? "animate-track-enter" : ""}`}
          >
            <div className="relative h-16 w-16 shrink-0">
              <div
                className={`h-16 w-16 overflow-hidden border border-white/15 bg-slate-900 shadow-lg ${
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
                    {theme === "vinyl" ? <Disc3 className="h-8 w-8" /> : <Music2 className="h-7 w-7" />}
                  </div>
                )}
              </div>
              {theme === "vinyl" && (
                <>
                  <div className="pointer-events-none absolute left-1/2 top-1/2 h-3.5 w-3.5 -translate-x-1/2 -translate-y-1/2 rounded-full border border-white/25 bg-[#121010]" />
                  <div
                    className={`pointer-events-none absolute -right-1 -top-1 h-6 w-1 origin-top rounded-full bg-gradient-to-b from-amber-200 to-amber-500/60 transition-transform duration-500 ${
                      status === "playing" ? "rotate-[28deg]" : "rotate-[6deg]"
                    }`}
                  />
                </>
              )}
            </div>

            <div className="min-w-0 flex-1">
              <div className="flex items-center gap-1.5">
                {badge && (
                  <span className={`shrink-0 rounded-md border px-1.5 py-0.5 text-[10px] font-medium ${badge.color}`}>
                    {badge.label}
                  </span>
                )}
                {nowPlaying.item.requester.guard_level > 0 && (
                  <span className="shrink-0 rounded-md border border-pink-400/35 bg-pink-500/20 px-1.5 py-0.5 text-[10px] font-medium text-pink-200">
                    舰长
                  </span>
                )}
                {overlay.show_requester && (
                  <span className="truncate text-[11px] text-slate-400">
                    点播：{nowPlaying.item.requester.name}
                  </span>
                )}
              </div>
              <div className="mt-1 truncate text-base font-bold text-white">
                {nowPlaying.item.media.title}
              </div>
              <div className="truncate text-xs text-slate-300/85">
                {nowPlaying.item.media.artist || "未知歌手"}
              </div>
            </div>
          </div>
        ) : (
          <div className="relative flex items-center gap-3 py-2 text-slate-400">
            <div className="flex h-12 w-12 items-center justify-center rounded-2xl border border-white/10 bg-white/5">
              <Music2 className="h-5 w-5 opacity-70" />
            </div>
            <div>
              <div className="text-sm font-medium text-slate-200">等待弹幕点歌中...</div>
              <div className="text-xs text-slate-400">发送「点歌 歌名」或「点视频 BV号」</div>
            </div>
          </div>
        )}

        {/* Progress bar with glowing tip */}
        {nowPlaying && (
          <div className="relative mt-3">
            <div className="h-1.5 w-full overflow-hidden rounded-full bg-white/10">
              <div
                className="relative h-full rounded-full transition-all duration-300"
                style={{
                  width: `${pct}%`,
                  backgroundColor: accent,
                  boxShadow: `0 0 10px ${accent}`,
                }}
              />
            </div>
            <div className="mt-1 flex justify-between font-mono text-[10px] tabular-nums text-slate-400">
              <span>{formatTime(nowPlaying.position_secs)}</span>
              <span>{formatTime(nowPlaying.duration_secs)}</span>
            </div>
          </div>
        )}

        {/* Synced Bilingual Lyrics */}
        {overlay.show_lyrics && nowPlaying?.lyric_now && (
          <div className="relative mt-3 rounded-xl border border-white/8 bg-black/25 px-3 py-2.5 text-center">
            <div
              className="text-sm font-semibold leading-snug tracking-wide transition-all duration-300"
              style={{ color: accent }}
            >
              {nowPlaying.lyric_now.now.text || "♪ 间奏中 ♪"}
            </div>
            {overlay.show_translation && nowPlaying.lyric_trans?.text && (
              <div className="mt-0.5 text-xs text-slate-300/80">
                {nowPlaying.lyric_trans.text}
              </div>
            )}
            {nowPlaying.lyric_now.next[0]?.text && (
              <div className="mt-1 truncate text-[11px] text-slate-500">
                {nowPlaying.lyric_now.next[0].text}
              </div>
            )}
          </div>
        )}

        {/* Queue Section */}
        {overlay.show_queue && (
          <div className="relative mt-3 border-t border-white/10 pt-2.5">
            <div className="mb-1.5 flex items-center justify-between text-[11px] text-slate-400">
              <span>待播队列</span>
              <span className="font-mono tabular-nums">{queue.length} 项</span>
            </div>
            {visibleQueue.length === 0 ? (
              <div className="py-1.5 text-center text-xs text-slate-500">
                队列空空如也，发弹幕点一首吧 ♪
              </div>
            ) : (
              <div className="space-y-1">
                {visibleQueue.map((item, idx) => (
                  <div
                    key={item.id}
                    className="flex items-center gap-2 rounded-lg bg-white/[0.04] px-2.5 py-1.5 text-xs"
                  >
                    <span
                      className="w-4 shrink-0 font-mono text-[11px] font-semibold tabular-nums"
                      style={{ color: idx === 0 ? accent : "#94a3b8" }}
                    >
                      {idx + 1}
                    </span>
                    {item.playback_mode === "video_stage" && (
                      <Film className="h-3 w-3 shrink-0 text-sky-400" />
                    )}
                    <span className="truncate font-medium text-slate-100">{item.media.title}</span>
                    <span className="ml-auto max-w-[92px] shrink-0 truncate text-[10px] text-slate-400">
                      {item.requester.name}
                    </span>
                  </div>
                ))}
              </div>
            )}
          </div>
        )}
      </div>
    </div>
  );
};
