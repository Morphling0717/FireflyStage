import React, { useEffect, useRef, useState } from "react";
import {
  Activity,
  ArrowDown,
  ArrowUp,
  ArrowUpToLine,
  Ban,
  Check,
  Copy,
  ExternalLink,
  Eye,
  EyeOff,
  Film,
  GripVertical,
  Hand,
  Headphones,
  History,
  ListMusic,
  Lock,
  MessageSquare,
  Mic,
  Music2,
  Pause,
  Play,
  Plus,
  Radio,
  RefreshCw,
  Repeat,
  Repeat1,
  Send,
  ShieldAlert,
  Shuffle,
  SkipForward,
  Sparkles,
  Square,
  Subtitles,
  Trash2,
  Unlock,
  Volume2,
  VolumeX,
} from "lucide-react";
import { fireflyApi, isTauriRuntime } from "../api/bridge";
import { CoverImage } from "./CoverImage";
import { resolveLocalAssetUrl, resolveMediaProxyUrl, VideoFadeController } from "../utils/videoFade";
import {
  extractBilibiliVideoUrl,
  formatTime,
  getAutoPlayMode,
  getGuardBadge,
  getPriorityBadge,
  providerBadge,
  resolveCaptureConfig,
  type AudioDeviceInfo,
  type AutoPlayMode,
  type DesktopLyricsStatus,
  type PlayOrderMode,
  type QueueItem,
  type StageSnapshot,
} from "../types";

async function copyTextToClipboard(text: string): Promise<boolean> {
  try {
    if (navigator.clipboard && navigator.clipboard.writeText) {
      await navigator.clipboard.writeText(text);
      return true;
    }
  } catch {
    // Fallback for non-HTTPS LAN webviews
  }
  try {
    const ta = document.createElement("textarea");
    ta.value = text;
    ta.style.position = "fixed";
    ta.style.opacity = "0";
    ta.style.left = "-9999px";
    document.body.appendChild(ta);
    ta.focus();
    ta.select();
    const ok = document.execCommand("copy");
    document.body.removeChild(ta);
    return ok;
  } catch {
    return false;
  }
}

interface StageDashboardProps {
  snapshot: StageSnapshot;
  videoSeekSignal?: { seq: number; trackId: string; secs: number } | null;
  onOpenPlaylists?: () => void;
}

const VIDEO_SPEED_PRESETS = [0.5, 0.75, 1, 1.25, 1.5, 2];
const VIDEO_QUALITY_PRESETS = [
  { id: "360p", label: "360P" },
  { id: "480p", label: "480P" },
  { id: "720p", label: "720P" },
  { id: "1080p", label: "1080P" },
];

export const StageDashboard: React.FC<StageDashboardProps> = ({
  snapshot,
  videoSeekSignal = null,
  onOpenPlaylists,
}) => {
  const [listTab, setListTab] = useState<"queue" | "idle" | "history">("queue");
  const [mockUser, setMockUser] = useState("萤火测试观众");
  const [mockRole, setMockRole] = useState<
    "normal" | "medal" | "captain" | "admiral" | "governor" | "admin" | "anchor" | "developer" | "sc"
  >("normal");
  const [mockScPrice, setMockScPrice] = useState("50");
  const [mockText, setMockText] = useState("点歌 夜曲");
  const [audioDevices, setAudioDevices] = useState<AudioDeviceInfo[]>([]);
  const [newPlName, setNewPlName] = useState("");
  const [dragItemId, setDragItemId] = useState<string | null>(null);
  const [dragOverItemId, setDragOverItemId] = useState<string | null>(null);
  const [draggingSeek, setDraggingSeek] = useState<number | null>(null);
  const [switchingQuality, setSwitchingQuality] = useState(false);
  const [elevationErr, setElevationErr] = useState<string | null>(null);
  const [desktopLyrics, setDesktopLyrics] = useState<DesktopLyricsStatus>({
    visible: false,
    click_through: false,
  });
  const [rowFeedback, setRowFeedback] = useState<{
    id: string;
    label: string;
    kind: "copy" | "bv" | "err";
  } | null>(null);
  const feedbackTimerRef = useRef<number | null>(null);
  const endedFallbackTimerRef = useRef<number | null>(null);
  const previewVideoRef = useRef<HTMLVideoElement | null>(null);
  const fadeCtrlRef = useRef<VideoFadeController>(new VideoFadeController());
  const prevStatusRef = useRef(snapshot.status);
  const appliedInitialSeekRef = useRef<string | null>(null);
  const lastFallbackProgressRef = useRef<number>(0);
  const lastExternalPosRef = useRef<number>(-1);
  const lastExternalAdvancePerfRef = useRef<number>(performance.now());
  const lastOwnFallbackPosRef = useRef<number>(-1);
  const [volumeDraft, setVolumeDraft] = useState<number | null>(null);
  const volumeTimerRef = useRef<number | null>(null);
  const pendingVolumeRef = useRef<number | null>(null);
  const draggingSeekRef = useRef<number | null>(null);
  draggingSeekRef.current = draggingSeek;

  const autoPlayMode: AutoPlayMode = getAutoPlayMode(snapshot.config.diange);
  const manualOnly = autoPlayMode === "manual_all";
  const deferVideos = autoPlayMode === "audio_only_auto";
  const deferredVideoCount = snapshot.queue.filter((q) => q.media.media_kind === "video").length;
  const inTauri = isTauriRuntime();

  useEffect(() => {
    if (!inTauri) return;
    fireflyApi
      .getDesktopLyricsState()
      .then(setDesktopLyrics)
      .catch(() => {});
    return fireflyApi.subscribeDesktopLyricsState(setDesktopLyrics);
  }, [inTauri]);

  const showRowFeedback = (id: string, label: string, kind: "copy" | "bv" | "err") => {
    setRowFeedback({ id, label, kind });
    if (feedbackTimerRef.current) window.clearTimeout(feedbackTimerRef.current);
    feedbackTimerRef.current = window.setTimeout(() => {
      setRowFeedback(null);
    }, 2200);
  };

  const handleManualAction = async (
    item: QueueItem,
    listKind: "queue" | "idle" | "history" = "queue",
  ) => {
    const bvUrl = extractBilibiliVideoUrl(item);
    if (bvUrl) {
      try {
        await fireflyApi.openExternalUrl(bvUrl);
        if (listKind === "queue") {
          await fireflyApi.removeQueueItem(item.id);
          showRowFeedback(
            item.id,
            `已在浏览器打开并移出队列：${item.media.meta.identifier}`,
            "bv",
          );
        } else {
          showRowFeedback(item.id, `已在浏览器打开：${item.media.meta.identifier}`, "bv");
        }
      } catch (e) {
        showRowFeedback(item.id, `打开浏览器失败：${String(e)}`, "err");
      }
      return;
    }

    const ok = await copyTextToClipboard(item.media.title);
    if (ok) {
      showRowFeedback(item.id, `已复制歌名：《${item.media.title}》`, "copy");
    } else {
      showRowFeedback(item.id, "复制失败，请检查剪贴板权限", "err");
    }
  };

  const loadDevices = async () => {
    try {
      const list = await fireflyApi.listAudioDevices();
      setAudioDevices(list);
    } catch {
      // ignore
    }
  };

  useEffect(() => {
    loadDevices();
  }, []);

  const cyclePlayOrder = () => {
    const order: PlayOrderMode[] = ["sequential", "shuffle", "repeat_one"];
    const idx = order.indexOf(snapshot.config.play_order_mode);
    const next = order[(idx + 1) % order.length];
    fireflyApi.setPlayOrderMode(next).catch(() => {});
  };

  const flushPendingVolume = () => {
    if (volumeTimerRef.current !== null) {
      window.clearTimeout(volumeTimerRef.current);
      volumeTimerRef.current = null;
    }
    const v = pendingVolumeRef.current;
    pendingVolumeRef.current = null;
    setVolumeDraft(null);
    if (v !== null) {
      fireflyApi.setVolume(v).catch(() => {});
    }
  };

  const scheduleVolume = (nextVol: number) => {
    const clamped = Math.max(0, Math.min(1, nextVol));
    setVolumeDraft(clamped);
    pendingVolumeRef.current = clamped;
    if (volumeTimerRef.current !== null) return;
    volumeTimerRef.current = window.setTimeout(() => {
      volumeTimerRef.current = null;
      const v = pendingVolumeRef.current;
      pendingVolumeRef.current = null;
      if (v !== null) {
        fireflyApi.setVolume(v).catch(() => {});
      }
      setVolumeDraft(null);
    }, 80);
  };

  const np = snapshot.now_playing;
  const resolvedProxyUrl = resolveMediaProxyUrl(np?.proxy_url);
  const isVideoActive =
    Boolean(np) && np?.effective_mode === "video_stage" && Boolean(resolvedProxyUrl);
  const desktopOutputsVideoAudio =
    snapshot.config.video_audio_output === "desktop_preview";
  const videoPlaybackRate = Math.max(0.5, Math.min(2.0, snapshot.config.video_playback_rate ?? 1.0));
  const videoQualityPref = (snapshot.config.video_quality || "720p").toLowerCase();
  const pauseFadeMs =
    snapshot.config.pause_fade_enabled === false
      ? 0
      : Math.max(0, Math.min(1500, snapshot.config.pause_fade_ms ?? 450));

  // Cleanup timers & fade animation frame on unmount
  useEffect(() => {
    return () => {
      if (feedbackTimerRef.current) window.clearTimeout(feedbackTimerRef.current);
      if (endedFallbackTimerRef.current) window.clearTimeout(endedFallbackTimerRef.current);
      if (volumeTimerRef.current !== null) {
        window.clearTimeout(volumeTimerRef.current);
        volumeTimerRef.current = null;
      }
      if (pendingVolumeRef.current !== null) {
        const v = pendingVolumeRef.current;
        pendingVolumeRef.current = null;
        fireflyApi.setVolume(v).catch(() => {});
      }
      fadeCtrlRef.current.cancel();
    };
  }, []);

  // Reset per-track video timers, fade state, and seek drag on track/stream switch
  useEffect(() => {
    appliedInitialSeekRef.current = null;
    fadeCtrlRef.current.cancel();
    if (endedFallbackTimerRef.current) {
      window.clearTimeout(endedFallbackTimerRef.current);
      endedFallbackTimerRef.current = null;
    }
    setDraggingSeek(null);
    lastExternalPosRef.current = np?.position_secs ?? -1;
    lastExternalAdvancePerfRef.current = performance.now();
    lastOwnFallbackPosRef.current = -1;
  }, [np?.item.id, np?.proxy_url]);

  // Detect whether OBS is actively advancing backend position so backstage preview never tug-of-wars
  useEffect(() => {
    const pos = np?.position_secs;
    if (pos == null) return;
    if (
      Math.abs(pos - lastExternalPosRef.current) > 0.02 &&
      Math.abs(pos - lastOwnFallbackPosRef.current) > 0.05
    ) {
      lastExternalPosRef.current = pos;
      lastExternalAdvancePerfRef.current = performance.now();
    }
  }, [np?.item.id, np?.position_secs]);

  const commitSeek = (target: number) => {
    draggingSeekRef.current = null;
    setDraggingSeek(null);
    fireflyApi.seekPlayback(target).catch(() => {});
  };

  // Guarantee scrubber drag releases even if pointer is released outside the range input
  useEffect(() => {
    if (draggingSeek === null) return;
    const finishDrag = () => {
      const target = draggingSeekRef.current;
      if (target !== null) {
        commitSeek(target);
      }
    };
    window.addEventListener("pointerup", finishDrag);
    window.addEventListener("pointercancel", finishDrag);
    return () => {
      window.removeEventListener("pointerup", finishDrag);
      window.removeEventListener("pointercancel", finishDrag);
    };
  }, [draggingSeek !== null]);

  // 1) Volume / mute / playbackRate sync (decoupled from play/pause fade so slider moves never break a fade)
  useEffect(() => {
    const v = previewVideoRef.current;
    if (!v || !isVideoActive) return;
    const wantMuted = !desktopOutputsVideoAudio || snapshot.config.muted;
    const clampedVol = Math.max(0, Math.min(1, Number(snapshot.config.volume) || 0));
    fadeCtrlRef.current.setTargetVolume(v, clampedVol, wantMuted);
    if (Math.abs(v.playbackRate - videoPlaybackRate) > 0.01) {
      v.playbackRate = videoPlaybackRate;
    }
  }, [
    isVideoActive,
    desktopOutputsVideoAudio,
    snapshot.config.muted,
    snapshot.config.volume,
    videoPlaybackRate,
    resolvedProxyUrl,
  ]);

  // 2) Play / Pause / Smooth Raised-Cosine Fade-Out & Resume Fade-In sync
  useEffect(() => {
    const v = previewVideoRef.current;
    const prevStatus = prevStatusRef.current;
    prevStatusRef.current = snapshot.status;
    if (!v || !isVideoActive) return;
    const wantMuted = !desktopOutputsVideoAudio || snapshot.config.muted;
    const clampedVol = Math.max(0, Math.min(1, Number(snapshot.config.volume) || 0));
    if (snapshot.status === "paused") {
      fadeCtrlRef.current.fadeOutAndPause(v, desktopOutputsVideoAudio ? pauseFadeMs : 0);
    } else if (snapshot.status === "playing") {
      const isResuming = prevStatus === "paused" || fadeCtrlRef.current.isFadingOut();
      fadeCtrlRef.current.playWithOptionalFadeIn(
        v,
        clampedVol,
        wantMuted,
        isResuming && desktopOutputsVideoAudio ? pauseFadeMs : 0,
        false,
      );
    } else {
      fadeCtrlRef.current.cancel();
      v.pause();
    }
  }, [isVideoActive, snapshot.status, resolvedProxyUrl]);

  // Apply explicit scrubber seek commands to backstage preview <video> immediately!
  useEffect(() => {
    const v = previewVideoRef.current;
    if (!v || !videoSeekSignal || !np) return;
    if (videoSeekSignal.trackId !== np.item.id) return;
    const target = Math.max(
      0,
      Number.isFinite(v.duration) && v.duration > 0
        ? Math.min(v.duration, videoSeekSignal.secs)
        : videoSeekSignal.secs,
    );
    try {
      v.currentTime = target;
    } catch {
      // ignore if metadata not loaded yet
    }
  }, [videoSeekSignal?.seq, np?.item.id]);

  const handleQualityChange = async (q: string) => {
    if (switchingQuality) return;
    setSwitchingQuality(true);
    try {
      await fireflyApi.setVideoQuality(q);
    } finally {
      setSwitchingQuality(false);
    }
  };

  const shownPos = draggingSeek ?? (np?.position_secs || 0);
  const pct =
    np && np.duration_secs > 0
      ? Math.min(100, Math.max(0, (shownPos / np.duration_secs) * 100))
      : 0;

  const sendMock = async (textOverride?: string, forceScPrice?: number | null) => {
    const text = (textOverride ?? mockText).trim();
    if (!text) return;
    const scPrice =
      forceScPrice !== undefined
        ? forceScPrice
        : mockRole === "sc"
        ? Math.max(1, Number(mockScPrice) || 30)
        : null;
    const isAnchor = mockRole === "anchor";
    const isAdmin = mockRole === "admin" || isAnchor;
    const guardLevel =
      mockRole === "governor"
        ? 1
        : mockRole === "admiral"
        ? 2
        : mockRole === "captain"
        ? 3
        : 0;
    const uid = mockRole === "developer" ? "8628183" : undefined;
    const medalName =
      mockRole === "medal"
        ? snapshot.config.diange.medal_name.trim() || "粉丝团"
        : undefined;
    const medalLevel =
      mockRole === "medal"
        ? Math.max(1, snapshot.config.diange.medal_min_level || 12)
        : undefined;
    await fireflyApi.injectMockDanmaku(
      mockUser || "测试观众",
      isAdmin,
      guardLevel,
      text,
      scPrice,
      {
        uid,
        isAnchor,
        medalName,
        medalLevel,
        medalLighted: mockRole === "medal" ? true : undefined,
      },
    );
  };

  const playQueuedVideoWithStage = async (item: QueueItem) => {
    if (
      item.media.media_kind === "video" &&
      snapshot.config.global_video_enabled &&
      item.playback_mode !== "video_stage"
    ) {
      await fireflyApi.toggleItemMode(item.id);
    }
    await fireflyApi.playQueueItem(item.id);
  };

  const renderQueueRow = (item: QueueItem, idx: number, listKind: "queue" | "idle" | "history") => {
    const badge = providerBadge(item.media.meta.provider);
    const isBili = item.media.media_kind === "video";
    const bvUrl = extractBilibiliVideoUrl(item);
    const isDraggable = listKind === "queue";
    const isManualClickable = manualOnly && listKind === "queue";
    const isDeferredVideo = deferVideos && listKind === "queue" && isBili;
    const isRowClickable = isManualClickable || isDeferredVideo;
    const isRowDone = rowFeedback?.id === item.id;
    const isDropTarget =
      isDraggable && dragOverItemId === item.id && dragItemId !== null && dragItemId !== item.id;
    const hasWideActions =
      isManualClickable || isDeferredVideo || (isBili && listKind === "queue" && !manualOnly);
    return (
      <div
        key={`${listKind}-${item.id}-${idx}`}
        draggable={isDraggable}
        onClick={() => {
          if (isManualClickable) {
            handleManualAction(item, listKind);
          } else if (isDeferredVideo) {
            playQueuedVideoWithStage(item);
          }
        }}
        title={
          isManualClickable
            ? bvUrl
              ? `点击在浏览器打开并自动移出队列：${bvUrl}`
              : `点击复制歌名：「${item.media.title}」`
            : isDeferredVideo
            ? `已暂存待看（自动播放时略过）：点击立即播放视频，或点右侧按钮在浏览器打开并移出队列`
            : undefined
        }
        onDragStart={() => isDraggable && setDragItemId(item.id)}
        onDragOver={(e) => {
          if (!isDraggable) return;
          e.preventDefault();
          setDragOverItemId(item.id);
        }}
        onDragLeave={() => {
          if (dragOverItemId === item.id) setDragOverItemId(null);
        }}
        onDrop={(e) => {
          if (!isDraggable) return;
          e.preventDefault();
          if (dragItemId && dragItemId !== item.id) {
            const fromIdx = snapshot.queue.findIndex((q) => q.id === dragItemId);
            const toIdx = snapshot.queue.findIndex((q) => q.id === item.id);
            if (fromIdx !== -1 && toIdx !== -1 && fromIdx !== toIdx) {
              fireflyApi.reorderQueue(fromIdx, toIdx);
            }
          }
          setDragItemId(null);
          setDragOverItemId(null);
        }}
        onDragEnd={() => {
          setDragItemId(null);
          setDragOverItemId(null);
        }}
        className={`group flex rounded-xl border px-3 py-2.5 transition-all ${
          hasWideActions ? "flex-col gap-2 2xl:flex-row 2xl:items-center 2xl:gap-3" : "items-center gap-3"
        } ${
          isRowClickable ? "cursor-pointer" : ""
        } ${
          isDropTarget
            ? "border-amber-300/60 bg-amber-400/12"
            : isRowDone
            ? "border-emerald-400/50 bg-emerald-500/12"
            : isDeferredVideo
            ? "border-sky-400/25 bg-sky-500/[0.06] hover:border-sky-400/55 hover:bg-sky-500/[0.12]"
            : isManualClickable && bvUrl
            ? "border-sky-400/15 bg-white/[0.025] hover:border-sky-400/45 hover:bg-sky-500/[0.08]"
            : isManualClickable
            ? "border-violet-400/15 bg-white/[0.025] hover:border-violet-400/45 hover:bg-violet-500/[0.08]"
            : "border-white/[0.05] bg-white/[0.025] hover:border-amber-300/20 hover:bg-white/[0.05]"
        }`}
      >
        <div className="flex min-w-0 flex-1 items-center gap-3">
          {isDraggable && (
            <GripVertical className="h-3.5 w-3.5 shrink-0 cursor-grab text-slate-600 group-hover:text-slate-400" />
          )}
          <div className="w-5 shrink-0 text-center font-mono text-xs tabular-nums text-slate-500">
            {idx + 1}
          </div>
          <div className="h-10 w-10 shrink-0 overflow-hidden rounded-lg border border-white/10 bg-slate-900">
            <CoverImage
              src={item.media.cover.url}
              alt={item.media.title}
              className="h-full w-full object-cover"
              serverPort={snapshot.config.server_port}
              fallback={
                <div className="flex h-full w-full items-center justify-center text-slate-600">
                  {bvUrl ? <Film className="h-4 w-4 text-sky-400/70" /> : <Music2 className="h-4 w-4" />}
                </div>
              }
            />
          </div>
          <div className="min-w-0 flex-1">
            <div className="flex flex-wrap items-center gap-1.5">
              <span className="min-w-0 truncate text-sm font-medium text-slate-100">{item.media.title}</span>
              <span className={`shrink-0 rounded border px-1.5 py-0.5 text-[10px] ${badge.color}`}>
                {badge.label}
              </span>
              {isDeferredVideo && (
                <span className="shrink-0 rounded border border-sky-400/40 bg-sky-400/20 px-1.5 py-0.5 text-[10px] font-medium text-sky-200">
                  暂存待看
                </span>
              )}
              {(() => {
                const prioBadge = getPriorityBadge(item.priority, item.sc_price_cny);
                if (!prioBadge) return null;
                return (
                  <span className={`shrink-0 rounded border px-1.5 py-0.5 text-[10px] ${prioBadge.className}`}>
                    {prioBadge.label}
                  </span>
                );
              })()}
            </div>
            <div className="mt-0.5 flex items-center gap-2 text-xs text-slate-400">
              <span className="truncate">{item.media.artist || "未知"}</span>
              <span>·</span>
              <span className="truncate text-slate-500">点播：{item.requester.name}</span>
              {item.media.duration_secs ? (
                <>
                  <span>·</span>
                  <span className="font-mono text-[11px] tabular-nums text-slate-500">
                    {formatTime(item.media.duration_secs)}
                  </span>
                </>
              ) : null}
            </div>
          </div>
        </div>

        {/* Actions */}
        <div
          className={`flex flex-wrap shrink-0 items-center justify-end gap-1.5 ${
            hasWideActions ? "border-t border-white/[0.06] pt-2 2xl:border-t-0 2xl:pt-0" : ""
          }`}
          onClick={(e) => e.stopPropagation()}
        >
          {isManualClickable ? (
            <>
              <button
                onClick={() => handleManualAction(item, listKind)}
                title={
                  bvUrl
                    ? `在浏览器打开 ${bvUrl}（打开后自动移出队列）`
                    : `复制歌名「${item.media.title}」`
                }
                className={`inline-flex items-center gap-1 rounded-lg border px-2.5 py-1 text-[11px] font-medium transition-colors ${
                  isRowDone
                    ? "border-emerald-400/50 bg-emerald-500/20 text-emerald-200"
                    : bvUrl
                    ? "border-sky-400/40 bg-sky-400/15 text-sky-200 hover:bg-sky-400/25"
                    : "border-violet-400/40 bg-violet-500/15 text-violet-200 hover:bg-violet-500/25"
                }`}
              >
                {isRowDone ? (
                  <>
                    <Check className="h-3 w-3" /> {bvUrl ? "已跳转" : "已复制"}
                  </>
                ) : bvUrl ? (
                  <>
                    <ExternalLink className="h-3 w-3" /> 打开 B 站
                  </>
                ) : (
                  <>
                    <Copy className="h-3 w-3" /> 复制歌名
                  </>
                )}
              </button>
              {item.media.meta.provider !== "manual" && (
                <button
                  onClick={() => fireflyApi.playQueueItem(item.id)}
                  title="改用内置播放器立即播放"
                  className="rounded-lg p-1.5 text-slate-400 hover:bg-amber-400/15 hover:text-amber-300"
                >
                  <Play className="h-3.5 w-3.5" />
                </button>
              )}
            </>
          ) : isDeferredVideo ? (
            <>
              <button
                onClick={() => playQueuedVideoWithStage(item)}
                title="立即在点歌台与 OBS 独立视频源播放该视频"
                className="inline-flex items-center gap-1 rounded-lg border border-amber-300/45 bg-amber-400/20 px-2.5 py-1 text-[11px] font-medium text-amber-100 hover:bg-amber-400/30"
              >
                <Play className="h-3 w-3" /> 播放视频
              </button>
              {bvUrl && (
                <button
                  onClick={() => handleManualAction(item, listKind)}
                  title={`在系统浏览器打开 ${bvUrl}（打开后自动移出队列）`}
                  className={`inline-flex items-center gap-1 rounded-lg border px-2 py-1 text-[11px] font-medium transition-colors ${
                    isRowDone
                      ? "border-emerald-400/50 bg-emerald-500/20 text-emerald-200"
                      : "border-sky-400/40 bg-sky-400/15 text-sky-200 hover:bg-sky-400/25"
                  }`}
                >
                  {isRowDone ? (
                    <>
                      <Check className="h-3 w-3" /> 已打开
                    </>
                  ) : (
                    <>
                      <ExternalLink className="h-3 w-3" /> 浏览器
                    </>
                  )}
                </button>
              )}
            </>
          ) : (
            <button
              onClick={() => handleManualAction(item, listKind)}
              title={
                bvUrl
                  ? listKind === "queue"
                    ? `在浏览器打开 ${bvUrl}（打开后自动移出队列）`
                    : `在浏览器打开 ${bvUrl}`
                  : `复制歌名「${item.media.title}」`
              }
              className={`rounded-lg p-1.5 transition-colors ${
                isRowDone
                  ? "bg-emerald-500/20 text-emerald-300"
                  : bvUrl
                  ? "text-slate-400 hover:bg-sky-400/15 hover:text-sky-300"
                  : "text-slate-400 hover:bg-white/10 hover:text-slate-200"
              }`}
            >
              {isRowDone ? (
                <Check className="h-3.5 w-3.5" />
              ) : bvUrl ? (
                <ExternalLink className="h-3.5 w-3.5" />
              ) : (
                <Copy className="h-3.5 w-3.5" />
              )}
            </button>
          )}

          {isBili && listKind === "queue" && !manualOnly && (
            <button
              onClick={() => fireflyApi.toggleItemMode(item.id)}
              title="点击切换该 BV 的播放模式（出视频画面 / 仅播音频）"
              className={`inline-flex items-center gap-1 rounded-lg border px-2 py-1 text-[11px] font-medium transition-colors ${
                item.playback_mode === "video_stage"
                  ? "border-sky-400/40 bg-sky-400/15 text-sky-200 hover:bg-sky-400/25"
                  : "border-white/10 bg-white/5 text-slate-400 hover:text-slate-200"
              }`}
            >
              {item.playback_mode === "video_stage" ? (
                <>
                  <Film className="h-3 w-3" /> 视频
                </>
              ) : (
                <>
                  <Music2 className="h-3 w-3" /> 仅音频
                </>
              )}
            </button>
          )}

          {listKind === "queue" && idx > 0 && (
            <>
              <button
                onClick={() => fireflyApi.reorderQueue(idx, idx - 1)}
                title="上移一位"
                className="rounded-lg p-1 text-slate-500 hover:bg-white/10 hover:text-slate-200"
              >
                <ArrowUp className="h-3.5 w-3.5" />
              </button>
              <button
                onClick={() => fireflyApi.promoteQueueItem(item.id)}
                title="置顶到首位"
                className="rounded-lg p-1.5 text-slate-400 hover:bg-amber-400/15 hover:text-amber-300"
              >
                <ArrowUpToLine className="h-4 w-4" />
              </button>
            </>
          )}
          {listKind === "queue" && idx < snapshot.queue.length - 1 && (
            <button
              onClick={() => fireflyApi.reorderQueue(idx, idx + 1)}
              title="下移一位"
              className="rounded-lg p-1 text-slate-500 hover:bg-white/10 hover:text-slate-200"
            >
              <ArrowDown className="h-3.5 w-3.5" />
            </button>
          )}
          {listKind === "queue" && (
            <button
              onClick={() => fireflyApi.removeQueueItem(item.id)}
              title={manualOnly ? "标记已处理并移出队列" : "移出队列"}
              className="rounded-lg p-1.5 text-slate-400 hover:bg-rose-500/15 hover:text-rose-300"
            >
              <Trash2 className="h-4 w-4" />
            </button>
          )}
          {listKind === "idle" && (
            <button
              onClick={() => fireflyApi.removeIdleItem(item.id)}
              title="从空闲歌单移除"
              className="rounded-lg p-1.5 text-slate-400 hover:bg-rose-500/15 hover:text-rose-300"
            >
              <Trash2 className="h-4 w-4" />
            </button>
          )}
          {listKind === "history" && (
            <button
              onClick={() =>
                fireflyApi.enqueueMedia(
                  item.media,
                  isBili && snapshot.config.global_video_enabled ? "video_stage" : item.playback_mode,
                  false,
                )
              }
              className="rounded-lg border border-white/10 bg-white/5 px-2.5 py-1 text-xs text-slate-300 hover:border-amber-300/30 hover:text-amber-200"
            >
              {isBili && snapshot.config.global_video_enabled ? "重播视频" : "重播"}
            </button>
          )}
        </div>
      </div>
    );
  };

  return (
    <div className="h-full overflow-y-auto p-4 sm:p-6">
      <div className="flex flex-col gap-5">
      {/* v0.4.0 Singer Stage Fusion Live Status Bar (WeSing + GSMTC + Process Loopback + Auto-Ducking) */}
      {snapshot.config.capture?.enabled !== false && (() => {
        const cap = snapshot.capture;
        const activeSrc = cap?.active_source ?? "internal";
        const activeLabel = cap?.active_source_label || "萤幕点歌台";
        const isExternal = activeSrc !== "internal";
        const extOut = isExternal ? snapshot.stage_output : null;
        const extCoverUrl = resolveLocalAssetUrl(extOut?.cover_url);
        const extPct =
          extOut && extOut.duration_secs > 0
            ? Math.min(100, Math.max(0, (extOut.position_secs / extOut.duration_secs) * 100))
            : 0;
        const holdingSecs =
          cap?.routing_state?.state === "holding"
            ? Math.max(1, Math.ceil(cap.routing_state.remaining_ms / 1000))
            : null;
        const capCfg = resolveCaptureConfig(snapshot.config);
        const duckedByExternal = Boolean(
          cap?.internal_ducked_by_external || cap?.internal_ducked_by_prior,
        );
        const duckedLabel =
          cap?.ducked_by_label || (cap?.internal_ducked_by_prior ? "全民K歌" : null);
        const duckingAutoResumeOn = cap?.internal_ducked_by_prior
          ? capCfg.auto_resume_internal_after_holding === true
          : capCfg.auto_resume_internal_after_gsmtc !== false;
        const needsElevationSrc = (cap?.sources ?? []).find(
          (s) => s.permission?.state === "needs_elevation",
        );

        return (
          <div className="glass-panel flex flex-col gap-2.5 rounded-2xl border border-white/[0.08] px-4 py-3">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <div className="flex flex-wrap items-center gap-2 text-xs">
                <span
                  className={`inline-flex items-center gap-1.5 rounded-full border px-2.5 py-0.5 font-semibold ${
                    activeSrc === "we_sing"
                      ? "border-amber-300/50 bg-amber-400/20 text-amber-100"
                      : activeSrc === "gsmtc"
                      ? "border-cyan-400/45 bg-cyan-500/20 text-cyan-100"
                      : "border-white/15 bg-white/[0.05] text-slate-200"
                  }`}
                >
                  {activeSrc === "we_sing" ? (
                    <Mic className="h-3.5 w-3.5 text-amber-300" />
                  ) : activeSrc === "gsmtc" ? (
                    <Radio className="h-3.5 w-3.5 text-cyan-300" />
                  ) : (
                    <Sparkles className="h-3.5 w-3.5 text-amber-300/85" />
                  )}
                  OBS 舞台接管：{activeLabel}
                  {holdingSecs !== null ? ` · 宽限 ${holdingSecs}s` : ""}
                </span>

                {duckedByExternal && (
                  <span className="inline-flex items-center gap-1 rounded-full border border-amber-300/45 bg-amber-400/18 px-2.5 py-0.5 text-[11px] font-medium text-amber-100">
                    自动避让（{duckedLabel || "外部播放器"}）·{" "}
                    {duckingAutoResumeOn
                      ? "已淡出暂停点歌 BGM，停播后自动续播"
                      : "已淡出暂停点歌 BGM（自动续播已关闭）"}
                  </span>
                )}

                {cap?.wasapi_helper_active && (
                  <span
                    className="inline-flex items-center gap-1 rounded-full border border-emerald-400/35 bg-emerald-500/15 px-2.5 py-0.5 font-mono text-[11px] text-emerald-200"
                    title="Win10 2004+ 进程树独占 WASAPI 频谱隔离运行中，彻底屏蔽麦克风与游戏杂音"
                  >
                    <Activity className="h-3 w-3" />
                    进程树频谱隔离 · PID {cap.wasapi_helper_pid}
                  </span>
                )}
              </div>

              <div className="flex flex-wrap items-center gap-1.5 text-[11px]">
                {(cap?.sources ?? []).map((src) => {
                  const isLive = src.phase === "playing";
                  const isPaused = src.phase === "paused";
                  const isLoad = src.phase === "loading";
                  return (
                    <span
                      key={src.id}
                      title={src.message || (src.active_title ? `${src.label}：${src.active_title}` : src.label)}
                      className={`inline-flex max-w-[220px] items-center gap-1 rounded-full border px-2 py-0.5 ${
                        isLive
                          ? "border-emerald-400/45 bg-emerald-500/15 text-emerald-200"
                          : isPaused || isLoad
                          ? "border-amber-300/35 bg-amber-400/10 text-amber-200"
                          : "border-white/10 bg-white/[0.03] text-slate-400"
                      }`}
                    >
                      <span
                        className={`h-1.5 w-1.5 shrink-0 rounded-full ${
                          isLive
                            ? "bg-emerald-400 shadow-[0_0_6px_#34d399]"
                            : isPaused || isLoad
                            ? "bg-amber-300"
                            : "bg-slate-500"
                        }`}
                      />
                      <span className="truncate">
                        {src.label}
                        {src.active_title ? `：${src.active_title}` : ""}
                      </span>
                    </span>
                  );
                })}
              </div>
            </div>

            {/* Compact External Now-Playing Strip (cover + live lyric + progress) */}
            {extOut && extOut.title && (
              <div className="flex items-center gap-3 rounded-xl border border-white/[0.08] bg-black/30 px-3 py-2">
                <div className="h-10 w-10 shrink-0 overflow-hidden rounded-lg border border-white/10 bg-slate-900">
                  <CoverImage
                    src={extCoverUrl}
                    alt={extOut.title}
                    className="h-full w-full object-cover"
                    serverPort={snapshot.config.server_port}
                    fallback={
                      <div className="flex h-full w-full items-center justify-center text-slate-500">
                        {extOut.source === "we_sing" ? (
                          <Mic className="h-4 w-4 text-amber-300/80" />
                        ) : (
                          <Radio className="h-4 w-4 text-cyan-300/80" />
                        )}
                      </div>
                    }
                  />
                </div>
                <div className="min-w-0 flex-1">
                  <div className="flex flex-wrap items-center gap-2">
                    <span
                      className={`shrink-0 rounded border px-1.5 py-0.2 text-[10px] font-medium ${
                        providerBadge(
                          extOut.source === "we_sing" ? "wesing" : extOut.source_id,
                          extOut.source_label,
                        ).color
                      }`}
                    >
                      {
                        providerBadge(
                          extOut.source === "we_sing" ? "wesing" : extOut.source_id,
                          extOut.source_label,
                        ).label
                      }
                    </span>
                    <span className="min-w-0 truncate text-xs font-semibold text-white">
                      {extOut.title}
                    </span>
                    {extOut.artist && (
                      <span className="max-w-[200px] truncate text-[11px] text-slate-400">
                        · {extOut.artist}
                      </span>
                    )}
                    <span className="ml-auto shrink-0 font-mono text-[11px] tabular-nums text-slate-400">
                      {formatTime(extOut.position_secs)} / {formatTime(extOut.duration_secs)}
                    </span>
                  </div>
                  {extOut.lyric_now?.now.text && (
                    <div className="mt-0.5 truncate text-[11px] font-medium text-amber-200/90">
                      ♪ {extOut.lyric_now.now.text}
                    </div>
                  )}
                  <div className="mt-1.5 h-1 w-full overflow-hidden rounded-full bg-white/10">
                    <div
                      className={`h-full rounded-full transition-all duration-300 ${
                        extOut.source === "we_sing" ? "bg-amber-400" : "bg-cyan-400"
                      }`}
                      style={{ width: `${extPct}%` }}
                    />
                  </div>
                </div>
              </div>
            )}

            {needsElevationSrc && (
              <div className="flex flex-wrap items-center justify-between gap-2 rounded-xl border border-amber-300/40 bg-amber-500/15 px-3 py-2 text-xs text-amber-100">
                <div className="flex min-w-0 flex-1 items-center gap-2">
                  <ShieldAlert className="h-4 w-4 shrink-0 text-amber-300" />
                  <span>
                    检测到 <strong>{needsElevationSrc.label}</strong> 运行在更高权限，当前进程权限不足以只读采集歌词与进度。
                    {elevationErr ? `（${elevationErr}）` : ""}
                  </span>
                </div>
                {isTauriRuntime() && (
                  <button
                    onClick={() => {
                      setElevationErr(null);
                      fireflyApi.restartAsAdmin().catch((err) => {
                        setElevationErr(`提权重启失败或已取消：${String(err)}`);
                      });
                    }}
                    className="shrink-0 rounded-lg border border-amber-300/50 bg-amber-400/25 px-3 py-1 text-[11px] font-semibold text-amber-100 hover:bg-amber-400/35"
                  >
                    以管理员身份重启萤幕
                  </button>
                )}
              </div>
            )}
          </div>
        );
      })()}

      {/* Top Row: Now Playing Hero + Backstage BV Moderation Preview */}
      <div className="grid grid-cols-1 gap-5 xl:grid-cols-12">
        {/* Hero Player Deck */}
        <div className={`glass-panel relative min-w-0 overflow-hidden rounded-3xl p-5 sm:p-6 ${isVideoActive ? "xl:col-span-7" : "xl:col-span-12"}`}>
          <div
            className={`pointer-events-none absolute -right-12 -top-12 h-48 w-48 rounded-full bg-amber-400/15 blur-3xl ${
              snapshot.status === "playing" ? "animate-stage-breathe" : ""
            }`}
          />

          <div className="flex flex-wrap items-center justify-between gap-3">
            <div className="flex flex-wrap items-center gap-2">
              <span className="inline-flex items-center gap-1.5 rounded-full border border-amber-300/25 bg-amber-400/10 px-3 py-1 text-xs font-medium text-amber-200">
                <Sparkles className="h-3.5 w-3.5" />
                {snapshot.status === "playing"
                  ? "正在舞台演出"
                  : snapshot.status === "loading"
                  ? "正在解析媒体流..."
                  : snapshot.status === "paused"
                  ? snapshot.capture?.internal_ducked_by_external ||
                    snapshot.capture?.internal_ducked_by_prior
                    ? `避让暂停中（${snapshot.capture?.ducked_by_label || "外部播放"}）`
                    : "已暂停"
                  : snapshot.status === "error"
                  ? "播放出错（点击重试下一首）"
                  : "舞台待命"}
              </span>
              {snapshot.config.loudness?.enabled && np?.measured_lufs != null && (
                <span
                  className="inline-flex items-center gap-1 rounded-full border border-emerald-400/30 bg-emerald-500/12 px-2.5 py-1 font-mono text-[11px] text-emerald-200"
                  title="ITU-R BS.1770-4 / EBU R128 自动响度测算与实时补偿增益"
                >
                  <Activity className="h-3 w-3" />
                  R128 {np.measured_lufs.toFixed(1)} LUFS (
                  {(np.loudness_gain_db ?? 0) >= 0 ? "+" : ""}
                  {(np.loudness_gain_db ?? 0).toFixed(1)} dB)
                </span>
              )}
              {snapshot.vote_skip_count > 0 && (
                <span className="rounded-full border border-rose-400/30 bg-rose-500/15 px-2.5 py-1 text-xs text-rose-200">
                  投票切歌 {snapshot.vote_skip_count}/{snapshot.config.qiege.vote_skip_threshold}
                </span>
              )}
            </div>

            {/* Host Master Switches: 3-Way Auto-Play Policy + BV Video Stage */}
            <div className="flex flex-wrap items-center gap-2">
              <div className="inline-flex flex-wrap items-center rounded-2xl border border-white/12 bg-black/30 p-0.5 text-[11px] font-medium sm:rounded-full">
                {(
                  [
                    {
                      id: "auto_all" as AutoPlayMode,
                      label: "全部自动",
                      tip: "歌曲与视频均按队列自动连续播放",
                      activeCls: "bg-amber-400/20 text-amber-200 border-amber-300/40",
                    },
                    {
                      id: "audio_only_auto" as AutoPlayMode,
                      label: "仅歌自动 · 视频暂存",
                      tip: "歌曲自动播放；视频会先略过并保留在点歌台，等主播自己点击再看",
                      activeCls: "bg-sky-400/20 text-sky-200 border-sky-400/45",
                    },
                    {
                      id: "manual_all" as AutoPlayMode,
                      label: "全不自动",
                      tip: "观众点歌/点视频均不自动播；点击歌名复制自搜，点击 BV 直跳浏览器",
                      activeCls: "bg-violet-500/25 text-violet-100 border-violet-400/45",
                    },
                  ] as const
                ).map((opt) => {
                  const active = autoPlayMode === opt.id;
                  return (
                    <button
                      key={opt.id}
                      onClick={() => fireflyApi.setAutoPlayMode(opt.id)}
                      title={opt.tip}
                      className={`inline-flex items-center gap-1 rounded-full border px-2.5 py-1 transition-all ${
                        active
                          ? opt.activeCls
                          : "border-transparent text-slate-400 hover:text-slate-200"
                      }`}
                    >
                      {opt.id === "audio_only_auto" && <Film className="h-3 w-3" />}
                      {opt.id === "manual_all" && <Hand className="h-3 w-3" />}
                      {opt.label}
                    </button>
                  );
                })}
              </div>

              <button
                onClick={() => fireflyApi.setGlobalVideoEnabled(!snapshot.config.global_video_enabled)}
                className={`inline-flex items-center gap-2 rounded-full border px-3.5 py-1.5 text-xs font-medium transition-all ${
                  snapshot.config.global_video_enabled
                    ? "border-sky-400/40 bg-sky-400/15 text-sky-200 shadow-[0_0_20px_rgba(56,189,248,0.18)]"
                    : "border-white/15 bg-white/5 text-slate-400 hover:text-slate-200"
                }`}
              >
                {snapshot.config.global_video_enabled ? (
                  <>
                    <Eye className="h-3.5 w-3.5" /> BV 视频画面：已开启
                  </>
                ) : (
                  <>
                    <EyeOff className="h-3.5 w-3.5" /> BV 视频画面：仅音频模式
                  </>
                )}
              </button>

              {inTauri && (
                <>
                  <button
                    onClick={() =>
                      fireflyApi
                        .toggleDesktopLyrics()
                        .then(setDesktopLyrics)
                        .catch(() => {})
                    }
                    title="打开/隐藏独立透明置顶桌面悬浮提词窗（支持 60fps 逐字扫光与鼠标穿透）"
                    className={`inline-flex items-center gap-1.5 rounded-full border px-3 py-1.5 text-xs font-medium transition-all ${
                      desktopLyrics.visible
                        ? "border-emerald-400/45 bg-emerald-400/15 text-emerald-200 shadow-[0_0_18px_rgba(52,211,153,0.16)]"
                        : "border-white/15 bg-white/5 text-slate-300 hover:border-emerald-400/35 hover:text-emerald-200"
                    }`}
                  >
                    <Subtitles className="h-3.5 w-3.5" />
                    {desktopLyrics.visible ? "桌面提词窗：开" : "桌面提词窗"}
                  </button>

                  {desktopLyrics.visible && (
                    <button
                      onClick={() =>
                        fireflyApi
                          .setDesktopLyricsClickThrough(!desktopLyrics.click_through)
                          .then(setDesktopLyrics)
                          .catch(() => {})
                      }
                      title={
                        desktopLyrics.click_through
                          ? "桌面提词窗已锁定鼠标穿透，点击此处或系统托盘右键立即解锁"
                          : "锁定桌面提词窗鼠标穿透，游戏/直播点击不再误触"
                      }
                      className={`inline-flex items-center gap-1 rounded-full border px-2.5 py-1.5 text-xs font-medium transition-all ${
                        desktopLyrics.click_through
                          ? "border-amber-300/55 bg-amber-400/20 text-amber-100 hover:bg-amber-400/30"
                          : "border-white/15 bg-white/5 text-slate-300 hover:border-amber-300/35 hover:text-amber-200"
                      }`}
                    >
                      {desktopLyrics.click_through ? (
                        <>
                          <Unlock className="h-3.5 w-3.5" /> 解锁提词穿透
                        </>
                      ) : (
                        <>
                          <Lock className="h-3.5 w-3.5" /> 锁穿透
                        </>
                      )}
                    </button>
                  )}
                </>
              )}
            </div>
          </div>

          {/* Media Info */}
          <div className="mt-5 flex flex-col gap-5 sm:flex-row sm:items-center">
            <div className="relative h-24 w-24 shrink-0 overflow-hidden rounded-2xl border border-white/15 bg-slate-900 shadow-2xl">
              <CoverImage
                src={np?.item.media.cover.url}
                alt={np?.item.media.title || ""}
                className="h-full w-full object-cover"
                serverPort={snapshot.config.server_port}
                fallback={
                  <div className="flex h-full w-full items-center justify-center text-slate-600">
                    <Music2 className="h-9 w-9" />
                  </div>
                }
              />
            </div>

            <div className="min-w-0 flex-1">
              {np ? (
                <>
                  <div className="flex flex-wrap items-center gap-2">
                    <span className={`rounded-md border px-2 py-0.5 text-[11px] font-medium ${providerBadge(np.item.media.meta.provider).color}`}>
                      {providerBadge(np.item.media.meta.provider).label}
                    </span>
                    <span className="rounded-md border border-white/10 bg-white/5 px-2 py-0.5 text-[11px] text-slate-300">
                      点播：{np.item.requester.name}
                    </span>
                    {(() => {
                      const prioBadge = getPriorityBadge(np.item.priority, np.item.sc_price_cny);
                      if (!prioBadge) return null;
                      return (
                        <span className={`rounded-md border px-2 py-0.5 text-[11px] ${prioBadge.className}`}>
                          {prioBadge.label}
                        </span>
                      );
                    })()}
                    {np.effective_mode === "video_stage" ? (
                      <span className="inline-flex items-center gap-1 rounded-md border border-sky-400/40 bg-sky-400/15 px-2 py-0.5 text-[11px] text-sky-200">
                        <Film className="h-3 w-3" /> OBS 独立视频源输出中
                      </span>
                    ) : np.item.media.media_kind === "video" ? (
                      <button
                        onClick={async () => {
                          if (!snapshot.config.global_video_enabled) {
                            await fireflyApi.setGlobalVideoEnabled(true);
                          }
                          if (np.item.playback_mode !== "video_stage") {
                            await fireflyApi.toggleItemMode(np.item.id);
                          }
                        }}
                        className="inline-flex items-center gap-1 rounded-md border border-amber-300/45 bg-amber-400/15 px-2 py-0.5 text-[11px] font-medium text-amber-200 hover:bg-amber-400/25"
                        title="当前 B 站视频处于仅音频模式（OBS 视频源不会显示画面），点击立即切到视频出画面"
                      >
                        <Film className="h-3 w-3" /> 当前仅播音频 · 点击切到视频画面
                      </button>
                    ) : null}
                    {(() => {
                      const primaryTrack = (np.lyrics ?? []).find(
                        (t) => t.lang !== "trans" && t.lang !== "roma" && t.lines.length > 0,
                      );
                      if (!primaryTrack) {
                        return (
                          <span
                            className="rounded-md border border-white/10 bg-white/[0.04] px-2 py-0.5 text-[11px] text-slate-400"
                            title="当前歌曲暂无可用时间轴歌词"
                          >
                            暂无歌词
                          </span>
                        );
                      }
                      const hasWordTimings = primaryTrack.lines.some(
                        (l) => (l.words?.length ?? 0) > 0,
                      );
                      if (hasWordTimings) {
                        return (
                          <span
                            className="rounded-md border border-emerald-400/35 bg-emerald-500/12 px-2 py-0.5 text-[11px] font-medium text-emerald-200"
                            title="已加载逐字时间轴歌词，支持卡拉OK扫光与逐字弹跳发光特效"
                          >
                            逐字卡拉OK
                          </span>
                        );
                      }
                      return (
                        <span
                          className="rounded-md border border-amber-300/30 bg-amber-400/10 px-2 py-0.5 text-[11px] text-amber-200"
                          title="当前歌曲仅有逐行 LRC 歌词（无逐字时间戳），特效字幕将自动降级为整行高亮切换"
                        >
                          逐行歌词（无逐字弹跳）
                        </span>
                      );
                    })()}
                  </div>
                  <h2 className="mt-2 truncate text-2xl font-bold tracking-tight text-white">
                    {np.item.media.title}
                  </h2>
                  <p className="mt-0.5 truncate text-sm text-slate-400">
                    {np.item.media.artist || "未知歌手"}
                    {np.item.media.album ? ` · ${np.item.media.album}` : ""}
                  </p>
                  {np.lyric_now?.now.text && (
                    <div className="mt-2 space-y-0.5">
                      <p className="flex items-center gap-2 truncate text-sm font-medium text-amber-300/95">
                        <span className="truncate">♪ {np.lyric_now.now.text}</span>
                        {(np.lyric_now.now.words?.length ?? 0) > 0 && (
                          <span className="shrink-0 rounded border border-emerald-400/35 bg-emerald-500/15 px-1.5 py-0.2 text-[10px] font-semibold text-emerald-200">
                            逐字
                          </span>
                        )}
                        {(np.lyric_now.now.furigana?.length ?? 0) > 0 && (
                          <span className="shrink-0 rounded border border-sky-400/35 bg-sky-500/15 px-1.5 py-0.2 text-[10px] font-semibold text-sky-200">
                            振假名
                          </span>
                        )}
                      </p>
                      {(np.lyric_roma?.text || np.lyric_trans?.text) && (
                        <p className="truncate text-xs text-slate-400">
                          {np.lyric_roma?.text ? (
                            <span className="mr-2 text-sky-300/80">{np.lyric_roma.text}</span>
                          ) : null}
                          {np.lyric_trans?.text ?? ""}
                        </p>
                      )}
                    </div>
                  )}
                </>
              ) : (
                <div>
                  <h2 className="text-xl font-semibold text-slate-200">当前没有正在播放的曲目</h2>
                  <p className="mt-1 text-sm text-slate-400">
                    去「搜歌点播」搜一首歌、粘贴 B站 BV 号，或在下方直接模拟一条弹幕点歌试试！
                  </p>
                </div>
              )}
            </div>
          </div>

          {/* Scrubber + Transport Controls */}
          <div className="mt-6">
            <div className="flex items-center gap-3">
              <span className="w-11 font-mono text-xs tabular-nums text-slate-400">
                {formatTime(shownPos)}
              </span>
              <input
                type="range"
                min={0}
                max={np?.duration_secs || 100}
                step={0.5}
                value={shownPos}
                onChange={(e) => {
                  const next = Number(e.target.value);
                  draggingSeekRef.current = next;
                  setDraggingSeek(next);
                  // Also immediately seek preview video for ultra-snappy scrubbing
                  if (isVideoActive && previewVideoRef.current) {
                    try {
                      previewVideoRef.current.currentTime = next;
                    } catch {
                      // ignore
                    }
                  }
                }}
                onPointerUp={(e) => {
                  if (draggingSeekRef.current === null) return;
                  const next = Number((e.target as HTMLInputElement).value);
                  commitSeek(next);
                }}
                onKeyUp={(e) => {
                  const navKeys = new Set([
                    "ArrowLeft",
                    "ArrowRight",
                    "ArrowUp",
                    "ArrowDown",
                    "Home",
                    "End",
                    "PageUp",
                    "PageDown",
                  ]);
                  if (!navKeys.has(e.key)) return;
                  const next = Number((e.target as HTMLInputElement).value);
                  commitSeek(next);
                }}
                onBlur={() => {
                  if (draggingSeekRef.current !== null) {
                    commitSeek(draggingSeekRef.current);
                  }
                }}
                disabled={!np}
                className="h-1.5 flex-1 cursor-pointer appearance-none rounded-full bg-white/10 accent-amber-400"
              />
              <span className="w-11 text-right font-mono text-xs tabular-nums text-slate-400">
                {formatTime(np?.duration_secs)}
              </span>
            </div>

            <div className="mt-4 flex flex-wrap items-center justify-between gap-4">
              <div className="flex flex-wrap items-center gap-2.5">
                <button
                  onClick={() =>
                    (np && snapshot.status !== "error"
                      ? fireflyApi.togglePause()
                      : fireflyApi.playNext()
                    ).catch(() => {})
                  }
                  className={`relative flex h-11 w-11 items-center justify-center rounded-2xl bg-gradient-to-br from-amber-300 to-amber-500 text-slate-950 shadow-[0_6px_22px_rgba(245,185,95,0.35)] transition-transform hover:scale-105 active:scale-95 ${
                    snapshot.capture?.internal_ducked_by_external ||
                    snapshot.capture?.internal_ducked_by_prior
                      ? "ring-2 ring-cyan-300/80 ring-offset-2 ring-offset-slate-950"
                      : ""
                  }`}
                  title={
                    snapshot.capture?.internal_ducked_by_external ||
                    snapshot.capture?.internal_ducked_by_prior
                      ? `因「${snapshot.capture?.ducked_by_label || "外部播放器"}」自动避让暂停中；点击可手动恢复播放`
                      : snapshot.status === "error"
                      ? "播放失败，点击切下一首"
                      : "播放 / 暂停"
                  }
                >
                  {snapshot.status === "playing" ? (
                    <Pause className="h-5 w-5 fill-current" />
                  ) : (
                    <Play className="ml-0.5 h-5 w-5 fill-current" />
                  )}
                </button>
                <button
                  onClick={() => fireflyApi.playNext().catch(() => {})}
                  className="inline-flex h-10 items-center gap-1.5 rounded-xl border border-white/10 bg-white/5 px-3.5 text-sm font-medium text-slate-200 hover:border-amber-300/30 hover:bg-white/10"
                >
                  <SkipForward className="h-4 w-4" /> 切下一首
                </button>
                <button
                  onClick={() => fireflyApi.stopPlayback().catch(() => {})}
                  className="flex h-10 w-10 items-center justify-center rounded-xl border border-white/10 bg-white/5 text-slate-400 hover:border-rose-400/30 hover:text-rose-300"
                  title="停止播放"
                >
                  <Square className="h-4 w-4" />
                </button>
                <button
                  onClick={cyclePlayOrder}
                  className="inline-flex h-10 items-center gap-1.5 rounded-xl border border-white/10 bg-white/5 px-3 text-xs font-medium text-slate-300 hover:border-amber-300/30 hover:text-amber-200"
                  title="切换空闲歌单与单曲播放模式"
                >
                  {snapshot.config.play_order_mode === "shuffle" ? (
                    <>
                      <Shuffle className="h-3.5 w-3.5 text-amber-300" /> 随机播放
                    </>
                  ) : snapshot.config.play_order_mode === "repeat_one" ? (
                    <>
                      <Repeat1 className="h-3.5 w-3.5 text-amber-300" /> 单曲循环
                    </>
                  ) : (
                    <>
                      <Repeat className="h-3.5 w-3.5 text-slate-400" /> 顺序循环
                    </>
                  )}
                </button>
              </div>

              {/* Audio Output Device Selector (VB-Cable / Virtual Audio Routing) + Volume */}
              <div className="flex flex-wrap items-center gap-3">
                <div className="flex items-center gap-1.5 rounded-xl border border-white/10 bg-black/30 px-2.5 py-1.5">
                  <Headphones className="h-3.5 w-3.5 shrink-0 text-amber-300" />
                  <select
                    value={snapshot.config.audio_output_device ?? ""}
                    onChange={(e) =>
                      fireflyApi.setAudioOutputDevice(e.target.value || null).catch(() => {})
                    }
                    className="max-w-[175px] bg-transparent text-xs text-slate-200 outline-none"
                    title="选择独立音频输出设备（如 VB-Cable 虚拟声卡分轨进 OBS）"
                  >
                    <option value="" className="bg-[#0d111e]">
                      默认输出设备
                    </option>
                    {snapshot.config.audio_output_device &&
                      !audioDevices.some((d) => d.name === snapshot.config.audio_output_device) && (
                        <option
                          value={snapshot.config.audio_output_device}
                          className="bg-[#0d111e]"
                        >
                          {snapshot.config.audio_output_device}（当前未连接）
                        </option>
                      )}
                    {audioDevices.map((d) => (
                      <option key={d.name} value={d.name} className="bg-[#0d111e]">
                        {d.name}
                        {d.is_default ? "（默认）" : ""}
                      </option>
                    ))}
                  </select>
                  <button
                    onClick={loadDevices}
                    className="rounded p-0.5 text-slate-500 hover:text-amber-300"
                    title="刷新音频输出设备列表"
                  >
                    <RefreshCw className="h-3 w-3" />
                  </button>
                </div>

                <div className="flex items-center gap-2">
                  <button
                    onClick={() => fireflyApi.setMuted(!snapshot.config.muted).catch(() => {})}
                    className="rounded-lg p-1.5 text-slate-400 hover:bg-white/5 hover:text-white"
                  >
                    {snapshot.config.muted || (volumeDraft ?? snapshot.config.volume) === 0 ? (
                      <VolumeX className="h-4 w-4 text-rose-400" />
                    ) : (
                      <Volume2 className="h-4 w-4 text-amber-300" />
                    )}
                  </button>
                  <input
                    type="range"
                    min={0}
                    max={1}
                    step={0.01}
                    value={snapshot.config.muted ? 0 : volumeDraft ?? snapshot.config.volume}
                    onChange={(e) => scheduleVolume(Number(e.target.value))}
                    onPointerUp={flushPendingVolume}
                    onBlur={flushPendingVolume}
                    className="h-1.5 w-24 cursor-pointer appearance-none rounded-full bg-white/10 accent-amber-400"
                  />
                  <span className="w-9 font-mono text-xs tabular-nums text-slate-400">
                    {Math.round(
                      (snapshot.config.muted ? 0 : volumeDraft ?? snapshot.config.volume) * 100,
                    )}
                    %
                  </span>
                </div>
              </div>
            </div>
            <div className="mt-3 flex flex-wrap items-center justify-between gap-2 text-[11px] text-slate-500">
              <span>快捷键：Space 播放/暂停 · Alt+→ 切下一首 · Alt+↑↓ 调音量 · M 静音 · 队列支持拖拽排序</span>
              {snapshot.config.smtc_enabled && (
                <span className="text-slate-400">Windows SMTC 系统媒体键已启用</span>
              )}
            </div>
          </div>
        </div>

        {/* Backstage BV Video Moderation Window (Anti-Troll Preview!) */}
        {isVideoActive && np && (
          <div className="glass-panel flex flex-col justify-between rounded-3xl p-5 xl:col-span-5">
            <div>
              <div className="mb-3 flex flex-wrap items-center justify-between gap-2">
                <div className="flex items-center gap-2">
                  <Film className="h-4 w-4 text-sky-400" />
                  <span className="text-sm font-semibold text-white">后台审片窗（防翻车）</span>
                </div>
                <button
                  onClick={() =>
                    fireflyApi
                      .updateConfig({
                        ...snapshot.config,
                        video_audio_output: desktopOutputsVideoAudio
                          ? "obs_overlay"
                          : "desktop_preview",
                      })
                      .catch(() => {})
                  }
                  className={`rounded-full border px-2.5 py-0.5 text-[11px] font-medium transition-colors ${
                    desktopOutputsVideoAudio
                      ? "border-emerald-400/40 bg-emerald-500/20 text-emerald-200 hover:bg-emerald-500/30"
                      : "border-amber-300/40 bg-amber-500/15 text-amber-200 hover:bg-amber-500/25"
                  }`}
                  title={
                    desktopOutputsVideoAudio
                      ? "当前由萤幕桌面窗口出声（系统桌面音频），点击切回 OBS 独立混音器出声"
                      : "当前由 OBS 浏览器源出声（若耳机听不到请在 OBS 高级音频属性开启「监听并输出」，或直接点击切换为萤幕本窗口出声）"
                  }
                >
                  {desktopOutputsVideoAudio ? "🔊 本窗口出声（点此切 OBS）" : "🔇 OBS 出声（没声点此切本窗）"}
                </button>
              </div>

              <div className="relative overflow-hidden rounded-2xl border border-white/10 bg-black">
                <video
                  ref={previewVideoRef}
                  key={`${np.item.id}-${resolvedProxyUrl ?? ""}`}
                  src={resolvedProxyUrl}
                  autoPlay={snapshot.status === "playing"}
                  playsInline
                  preload="auto"
                  muted={!desktopOutputsVideoAudio || snapshot.config.muted}
                  className="aspect-video w-full object-contain"
                  onLoadedMetadata={(e) => {
                    const v = e.currentTarget;
                    v.playbackRate = videoPlaybackRate;
                    const initSeek = Math.max(np.initial_seek_secs ?? 0, np.position_secs ?? 0);
                    const seekKey = `${np.item.id}-${resolvedProxyUrl ?? ""}`;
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
                    if (Math.abs(v.playbackRate - videoPlaybackRate) > 0.01) {
                      v.playbackRate = videoPlaybackRate;
                    }
                    if (
                      snapshot.status === "playing" &&
                      v.paused &&
                      !fadeCtrlRef.current.isFadingOut()
                    ) {
                      v.play().catch(() => {});
                    }
                  }}
                  onTimeUpdate={(e) => {
                    if (draggingSeek !== null || fadeCtrlRef.current.isFadingOut()) return;
                    if (snapshot.status !== "playing") return;
                    const v = e.currentTarget;
                    const safeDur =
                      Number.isFinite(v.duration) && v.duration > 0 ? v.duration : np.duration_secs;
                    if (desktopOutputsVideoAudio) {
                      fireflyApi.reportVideoProgress(np.item.id, v.currentTime, safeDur).catch(() => {});
                    } else if (
                      performance.now() - lastExternalAdvancePerfRef.current > 3000 &&
                      performance.now() - lastFallbackProgressRef.current > 450
                    ) {
                      // Fallback progress reporter ONLY when OBS hasn't reported progress for >3s
                      // (prevents OBS <-> Backstage progress tug-of-war while keeping scrubber alive if OBS is closed!)
                      lastFallbackProgressRef.current = performance.now();
                      lastOwnFallbackPosRef.current = v.currentTime;
                      fireflyApi.reportVideoProgress(np.item.id, v.currentTime, safeDur).catch(() => {});
                    }
                  }}
                  onEnded={() => {
                    if (fadeCtrlRef.current.isFadingOut()) return;
                    const endedId = np.item.id;
                    if (endedFallbackTimerRef.current) {
                      window.clearTimeout(endedFallbackTimerRef.current);
                      endedFallbackTimerRef.current = null;
                    }
                    if (desktopOutputsVideoAudio) {
                      fireflyApi.reportVideoEnded(endedId).catch(() => {});
                    } else {
                      // Give OBS overlay priority when OBS is actively reporting progress;
                      // only emit fallback ended if OBS has been silent for >3s (e.g. OBS closed).
                      endedFallbackTimerRef.current = window.setTimeout(() => {
                        endedFallbackTimerRef.current = null;
                        if (performance.now() - lastExternalAdvancePerfRef.current > 3000) {
                          fireflyApi.reportVideoEnded(endedId).catch(() => {});
                        }
                      }, 1500);
                    }
                  }}
                />
                <div
                  className="h-1 bg-sky-400 transition-all duration-300"
                  style={{ width: `${pct}%` }}
                />
              </div>

              {/* Bilibili Video Speed & Quality Controls (synced to OBS + Backstage!) */}
              <div className="mt-3 space-y-2 rounded-2xl border border-white/[0.07] bg-black/25 p-2.5 text-[11px]">
                <div className="flex flex-wrap items-center justify-between gap-1.5">
                  <span className="font-medium text-slate-400">倍速</span>
                  <div className="flex flex-wrap items-center gap-1">
                    {VIDEO_SPEED_PRESETS.map((rate) => {
                      const active = Math.abs(videoPlaybackRate - rate) < 0.01;
                      return (
                        <button
                          key={rate}
                          onClick={() => fireflyApi.setVideoPlaybackRate(rate).catch(() => {})}
                          className={`rounded-lg border px-2 py-0.5 font-mono transition-colors ${
                            active
                              ? "border-sky-400/50 bg-sky-400/20 font-semibold text-sky-200"
                              : "border-white/10 bg-white/[0.04] text-slate-300 hover:border-white/25 hover:text-white"
                          }`}
                        >
                          {rate}x
                        </button>
                      );
                    })}
                  </div>
                </div>

                <div className="flex flex-wrap items-center justify-between gap-1.5">
                  <div className="flex items-center gap-1.5">
                    <span className="font-medium text-slate-400">画质</span>
                    {np.video_quality_label && (
                      <span className="rounded bg-emerald-500/15 px-1.5 py-0.5 font-mono text-[10px] text-emerald-300">
                        实际 {np.video_quality_label}
                      </span>
                    )}
                  </div>
                  <div className="flex flex-wrap items-center gap-1">
                    {VIDEO_QUALITY_PRESETS.map((q) => {
                      const active = videoQualityPref === q.id;
                      return (
                        <button
                          key={q.id}
                          disabled={switchingQuality}
                          onClick={() => handleQualityChange(q.id)}
                          className={`rounded-lg border px-2 py-0.5 font-mono transition-colors disabled:opacity-50 ${
                            active
                              ? "border-amber-300/50 bg-amber-400/20 font-semibold text-amber-200"
                              : "border-white/10 bg-white/[0.04] text-slate-300 hover:border-white/25 hover:text-white"
                          }`}
                        >
                          {q.label}
                        </button>
                      );
                    })}
                  </div>
                </div>
              </div>
            </div>

            {/* Emergency Host Moderation Controls */}
            <div className="mt-4 flex flex-wrap items-center gap-2">
              <button
                onClick={() => fireflyApi.toggleItemMode(np.item.id)}
                className="inline-flex flex-1 items-center justify-center gap-1.5 rounded-xl border border-amber-300/30 bg-amber-400/10 px-3 py-2 text-xs font-medium text-amber-200 hover:bg-amber-400/20"
              >
                <EyeOff className="h-3.5 w-3.5" /> 关画面改播音频
              </button>
              <button
                onClick={() => fireflyApi.playNext()}
                className="inline-flex flex-1 items-center justify-center gap-1.5 rounded-xl border border-rose-400/35 bg-rose-500/15 px-3 py-2 text-xs font-medium text-rose-200 hover:bg-rose-500/25"
              >
                <SkipForward className="h-3.5 w-3.5" /> 紧急切掉
              </button>
              <button
                onClick={async () => {
                  await fireflyApi.addBlacklist(
                    "bvid",
                    np.item.media.meta.identifier,
                    false,
                    `后台审片拦截：${np.item.media.title}`,
                  );
                  await fireflyApi.playNext();
                }}
                className="inline-flex items-center justify-center gap-1.5 rounded-xl border border-rose-500/40 bg-rose-500/20 px-3 py-2 text-xs font-medium text-rose-100 hover:bg-rose-500/35"
                title="拉黑该 BV 并立即切歌"
              >
                <Ban className="h-3.5 w-3.5" /> 拉黑 BV
              </button>
            </div>
          </div>
        )}
      </div>

      {/* Bottom Split: Queue/Idle/History + Live Danmaku & Simulator */}
      <div className="grid grid-cols-1 gap-5 xl:grid-cols-12">
        {/* Queue Panel */}
        <div className="glass-panel flex h-[480px] min-h-0 min-w-0 flex-col overflow-hidden rounded-3xl p-5 xl:col-span-7">
          <div className="mb-4 flex flex-wrap items-center justify-between gap-2">
            <div className="flex flex-wrap items-center gap-1 rounded-xl border border-white/10 bg-black/25 p-1">
              <button
                onClick={() => setListTab("queue")}
                className={`inline-flex items-center gap-1.5 rounded-lg px-3 py-1.5 text-xs font-medium transition-colors ${
                  listTab === "queue"
                    ? "bg-amber-400/20 text-amber-200"
                    : "text-slate-400 hover:text-slate-200"
                }`}
              >
                <ListMusic className="h-3.5 w-3.5" /> 待播队列 ({snapshot.queue.length})
              </button>
              <button
                onClick={() => setListTab("idle")}
                className={`inline-flex items-center gap-1.5 rounded-lg px-3 py-1.5 text-xs font-medium transition-colors ${
                  listTab === "idle"
                    ? "bg-amber-400/20 text-amber-200"
                    : "text-slate-400 hover:text-slate-200"
                }`}
              >
                <Music2 className="h-3.5 w-3.5" /> 空闲歌单 ({snapshot.idle_playlist.length})
              </button>
              <button
                onClick={() => setListTab("history")}
                className={`inline-flex items-center gap-1.5 rounded-lg px-3 py-1.5 text-xs font-medium transition-colors ${
                  listTab === "history"
                    ? "bg-amber-400/20 text-amber-200"
                    : "text-slate-400 hover:text-slate-200"
                }`}
              >
                <History className="h-3.5 w-3.5" /> 播放历史 ({snapshot.history.length})
              </button>
            </div>

            {listTab === "queue" && snapshot.queue.length > 0 && (
              <button
                onClick={() => fireflyApi.clearQueue()}
                className="text-xs text-slate-400 hover:text-rose-300"
              >
                清空队列
              </button>
            )}
            {listTab === "idle" && (
              <div className="flex items-center gap-2.5">
                {onOpenPlaylists && (
                  <button
                    onClick={onOpenPlaylists}
                    className="rounded-lg border border-amber-300/30 bg-amber-400/12 px-2.5 py-1 text-xs font-medium text-amber-200 hover:bg-amber-400/20"
                  >
                    歌单中心管理
                  </button>
                )}
                {snapshot.idle_playlist.length > 0 && (
                  <button
                    onClick={() => fireflyApi.clearIdlePlaylist()}
                    className="text-xs text-slate-400 hover:text-rose-300"
                  >
                    清空空闲歌单
                  </button>
                )}
              </div>
            )}
          </div>

          {listTab === "queue" && (manualOnly || deferVideos || rowFeedback) && (
            <div
              className={`mb-3 flex flex-wrap items-center justify-between gap-2 rounded-2xl border px-3.5 py-2 text-xs ${
                rowFeedback?.kind === "err"
                  ? "border-rose-400/40 bg-rose-500/15 text-rose-200"
                  : rowFeedback
                  ? "border-emerald-400/40 bg-emerald-500/15 text-emerald-200"
                  : deferVideos
                  ? "border-sky-400/35 bg-sky-500/12 text-sky-100"
                  : "border-violet-400/30 bg-violet-500/12 text-violet-100"
              }`}
            >
              <div className="flex items-center gap-2">
                {rowFeedback ? (
                  <Check className="h-3.5 w-3.5 shrink-0" />
                ) : deferVideos ? (
                  <Film className="h-3.5 w-3.5 shrink-0 text-sky-300" />
                ) : (
                  <Hand className="h-3.5 w-3.5 shrink-0 text-violet-300" />
                )}
                <span>
                  {rowFeedback
                    ? rowFeedback.label
                    : deferVideos
                    ? `仅歌曲自动播 · 视频暂存模式：歌曲会自动略过视频连播；当前暂存 ${deferredVideoCount} 个视频，点击即可播放或浏览器打开`
                    : "不自动播放模式已开启：点击普通歌曲复制歌名自己去平台搜 · 点击 B 站 BV 视频直接打开浏览器跳转"}
                </span>
              </div>
              {!rowFeedback && (
                <button
                  onClick={() => fireflyApi.setAutoPlayMode("auto_all")}
                  className="shrink-0 rounded-lg border border-white/15 bg-white/5 px-2 py-0.5 text-[11px] text-slate-300 hover:text-white"
                >
                  切回全部自动
                </button>
              )}
            </div>
          )}

          <div className="min-h-0 flex-1 space-y-2 overflow-y-auto pr-1">
            {listTab === "queue" &&
              (snapshot.queue.length > 0 ? (
                snapshot.queue.map((item, idx) => renderQueueRow(item, idx, "queue"))
              ) : (
                <div className="flex h-48 flex-col items-center justify-center text-sm text-slate-500">
                  <ListMusic className="mb-2 h-8 w-8 opacity-40" />
                  待播队列为空，观众发弹幕「点歌 歌名」或「点视频 BV号」将自动进入这里
                </div>
              ))}

            {listTab === "idle" && (
              <div className="space-y-3">
                {/* Multi-playlist switcher */}
                <div className="flex flex-wrap items-center gap-1.5 rounded-2xl border border-white/[0.06] bg-black/25 p-2">
                  {snapshot.saved_playlists.map((pl) => {
                    const active = pl.id === snapshot.active_playlist_id;
                    return (
                      <div
                        key={pl.id}
                        className={`inline-flex items-center gap-1 rounded-xl border px-2.5 py-1 text-xs transition-colors ${
                          active
                            ? "border-amber-300/40 bg-amber-400/20 text-amber-100"
                            : "border-white/10 bg-white/5 text-slate-400 hover:text-slate-200"
                        }`}
                      >
                        <button onClick={() => fireflyApi.setActivePlaylist(pl.id)}>
                          {pl.name} <span className="font-mono text-[10px] opacity-75">({pl.items.length})</span>
                        </button>
                        {snapshot.saved_playlists.length > 1 && (
                          <button
                            onClick={() => fireflyApi.deletePlaylist(pl.id)}
                            className="ml-0.5 text-slate-500 hover:text-rose-300"
                            title="删除该歌单"
                          >
                            ×
                          </button>
                        )}
                      </div>
                    );
                  })}
                  <div className="ml-auto flex items-center gap-1">
                    <input
                      value={newPlName}
                      onChange={(e) => setNewPlName(e.target.value)}
                      onKeyDown={async (e) => {
                        if (e.key === "Enter" && newPlName.trim()) {
                          await fireflyApi.createPlaylist(newPlName.trim());
                          setNewPlName("");
                        }
                      }}
                      placeholder="新歌单名..."
                      className="w-24 rounded-lg border border-white/10 bg-black/40 px-2 py-1 text-[11px] text-white outline-none focus:border-amber-300/40"
                    />
                    <button
                      onClick={async () => {
                        if (!newPlName.trim()) return;
                        await fireflyApi.createPlaylist(newPlName.trim());
                        setNewPlName("");
                      }}
                      className="inline-flex items-center gap-0.5 rounded-lg border border-amber-300/30 bg-amber-400/15 px-2 py-1 text-[11px] text-amber-200 hover:bg-amber-400/25"
                    >
                      <Plus className="h-3 w-3" /> 新建
                    </button>
                  </div>
                </div>

                {snapshot.idle_playlist.length > 0 ? (
                  snapshot.idle_playlist.map((item, idx) => renderQueueRow(item, idx, "idle"))
                ) : (
                  <div className="flex h-40 flex-col items-center justify-center text-sm text-slate-500">
                    当前歌单为空 — 前往「歌单中心」导入歌单或同步网易云每日推荐！
                  </div>
                )}
              </div>
            )}

            {listTab === "history" &&
              (snapshot.history.length > 0 ? (
                snapshot.history.map((item, idx) => renderQueueRow(item, idx, "history"))
              ) : (
                <div className="flex h-48 flex-col items-center justify-center text-sm text-slate-500">
                  暂无历史播放记录
                </div>
              ))}
          </div>
        </div>

        {/* Live Danmaku + Simulator Panel */}
        <div className="glass-panel flex h-[480px] min-h-0 min-w-0 flex-col overflow-hidden rounded-3xl p-5 xl:col-span-5">
          <div className="mb-3 flex shrink-0 items-center justify-between">
            <div className="flex items-center gap-2">
              <MessageSquare className="h-4 w-4 text-amber-300" />
              <span className="text-sm font-semibold text-white">实时弹幕与指令测试台</span>
            </div>
            <span className="text-[11px] text-slate-400">
              {snapshot.recent_danmaku.length} 条记录
            </span>
          </div>

          <div className="mb-3 min-h-0 flex-1 space-y-2 overflow-y-auto overscroll-contain rounded-2xl border border-white/[0.06] bg-black/25 p-3">
            {snapshot.recent_danmaku.length === 0 ? (
              <div className="flex h-full min-h-[160px] flex-col items-center justify-center text-center text-xs text-slate-500">
                连接直播间后弹幕会实时滚动显示；
                <br />
                未开播时也可以直接用下方模拟器测试点歌/点视频！
              </div>
            ) : (
              [...snapshot.recent_danmaku].reverse().map((dm, idx) => {
                const isDev = (snapshot.config.privileged_uids ?? []).includes(dm.user.uid);
                const guardBadge = getGuardBadge(dm.user.guard_level);
                return (
                  <div key={`${dm.timestamp_ms}-${idx}`} className="text-xs leading-relaxed">
                    {isDev && (
                      <span className="mr-1 rounded border border-violet-300/50 bg-violet-500/25 px-1.5 py-0.5 text-[10px] font-semibold text-violet-100">
                        开发者
                      </span>
                    )}
                    {dm.user.is_anchor && (
                      <span className="mr-1 rounded border border-amber-300/50 bg-amber-500/25 px-1.5 py-0.5 text-[10px] font-semibold text-amber-100">
                        主播
                      </span>
                    )}
                    {!dm.user.is_anchor && dm.user.is_admin && (
                      <span className="mr-1 rounded border border-sky-400/40 bg-sky-500/25 px-1.5 py-0.5 text-[10px] text-sky-100">
                        房管
                      </span>
                    )}
                    {dm.sc_price_cny != null && dm.sc_price_cny > 0 && (
                      <span className="mr-1 rounded border border-amber-300/45 bg-amber-500/25 px-1.5 py-0.5 font-mono text-[10px] font-semibold text-amber-100">
                        SC ¥{dm.sc_price_cny}
                      </span>
                    )}
                    {guardBadge && (
                      <span className={`mr-1 rounded border px-1.5 py-0.5 text-[10px] ${guardBadge.className}`}>
                        {guardBadge.label}
                      </span>
                    )}
                    {dm.user.medal && (
                      <span
                        className={`mr-1 rounded px-1.5 py-0.5 text-[10px] ${
                          dm.user.medal.is_lighted === false
                            ? "bg-slate-600/30 text-slate-400"
                            : dm.user.medal.is_current_room === false
                            ? "bg-slate-700/40 text-slate-300"
                            : "bg-emerald-400/18 text-emerald-200"
                        }`}
                        title={
                          dm.user.medal.is_lighted === false
                            ? "未点亮灰牌（不享灯牌优先权）"
                            : dm.user.medal.is_current_room === false
                            ? "其他主播粉丝牌（不享本房灯牌优先权）"
                            : "本直播间已点亮灯牌"
                        }
                      >
                        {dm.user.medal.name} {dm.user.medal.level}
                      </span>
                    )}
                    <span className="font-medium text-sky-300">{dm.user.name}：</span>
                    <span className="text-slate-100">{dm.text}</span>
                  </div>
                );
              })
            )}
          </div>

          {/* Mock Danmaku Tester */}
          <div className="shrink-0 space-y-2 rounded-2xl border border-white/[0.08] bg-white/[0.03] p-3">
            <div className="flex flex-wrap gap-1.5">
              {["点歌 夜曲", "点W歌 晴天", "点Q歌 稻香", "点伴奏 晴天", "点视频 BV1GJ411x7h7", "撤回点歌", "切歌", "音量调大"].map((preset) => (
                <button
                  key={preset}
                  onClick={() => {
                    setMockText(preset);
                    sendMock(preset);
                  }}
                  className="rounded-lg border border-white/10 bg-white/5 px-2 py-1 text-[11px] text-slate-300 hover:border-amber-300/35 hover:text-amber-200"
                >
                  {preset}
                </button>
              ))}
              {(() => {
                const scMin = Math.max(0, snapshot.config.diange.sc_min_price_cny ?? 30);
                const scAmt = Math.max(scMin, Number(mockScPrice) || scMin || 50);
                return (
                  <button
                    onClick={() => {
                      setMockText("点歌 晴天");
                      sendMock("点歌 晴天", scAmt);
                    }}
                    className="rounded-lg border border-amber-300/45 bg-amber-500/20 px-2 py-1 text-[11px] font-semibold text-amber-100 hover:bg-amber-500/30"
                    title="模拟发送一条达标 SC 点歌插队"
                  >
                    SC ¥{scAmt} 点歌插队
                  </button>
                );
              })()}
            </div>
            <div className="flex flex-wrap items-center gap-2">
              <input
                value={mockUser}
                onChange={(e) => setMockUser(e.target.value)}
                placeholder="模拟昵称"
                className="w-24 shrink-0 rounded-xl border border-white/10 bg-black/35 px-2.5 py-1.5 text-xs text-slate-100 outline-none focus:border-amber-300/40"
              />
              <select
                value={mockRole}
                onChange={(e) =>
                  setMockRole(
                    e.target.value as
                      | "normal"
                      | "medal"
                      | "captain"
                      | "admiral"
                      | "governor"
                      | "admin"
                      | "anchor"
                      | "developer"
                      | "sc",
                  )
                }
                className="shrink-0 rounded-xl border border-white/15 bg-[#0d111e] px-2 py-1.5 text-xs text-slate-100 outline-none focus:border-amber-300/45"
                title="选择模拟弹幕用户的优先权身份等级"
              >
                <option value="normal">无粉丝牌</option>
                <option value="medal">灯牌粉丝</option>
                <option value="captain">舰长</option>
                <option value="admiral">提督</option>
                <option value="governor">总督</option>
                <option value="admin">房管</option>
                <option value="sc">SC 留言</option>
                <option value="anchor">主播</option>
                <option value="developer">开发者</option>
              </select>
              {mockRole === "sc" && (
                <div className="flex shrink-0 items-center rounded-xl border border-amber-300/40 bg-black/40 px-2 py-1 text-xs text-amber-200">
                  <span className="mr-0.5 font-mono text-[11px]">¥</span>
                  <input
                    type="number"
                    min={1}
                    max={10000}
                    value={mockScPrice}
                    onChange={(e) => setMockScPrice(e.target.value)}
                    onBlur={() => {
                      const n = Math.round(Number(mockScPrice));
                      const clamped = Number.isFinite(n) && n >= 1 ? Math.min(10000, n) : 30;
                      setMockScPrice(String(clamped));
                    }}
                    className="w-11 bg-transparent font-mono text-xs text-amber-100 outline-none"
                  />
                </div>
              )}
              <input
                value={mockText}
                onChange={(e) => setMockText(e.target.value)}
                onKeyDown={(e) => e.key === "Enter" && sendMock()}
                placeholder="输入弹幕指令测试..."
                className="min-w-[140px] flex-1 rounded-xl border border-white/10 bg-black/35 px-3 py-1.5 text-xs text-slate-100 outline-none focus:border-amber-300/40"
              />
              <button
                onClick={() => sendMock()}
                className="inline-flex shrink-0 items-center gap-1 rounded-xl bg-amber-400 px-3 py-1.5 text-xs font-semibold text-slate-950 hover:bg-amber-300"
              >
                <Send className="h-3.5 w-3.5" /> 发送
              </button>
            </div>
          </div>
        </div>
      </div>
      </div>
    </div>
  );
};
