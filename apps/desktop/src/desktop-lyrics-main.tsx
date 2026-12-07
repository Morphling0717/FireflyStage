import React, { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import ReactDOM from "react-dom/client";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { GripHorizontal, Lock, Minus, Plus, RotateCcw, X } from "lucide-react";
import { fireflyApi, isTauriRuntime } from "./api/bridge";
import { LyricStage } from "./components/LyricStage";
import { applyEngineEvent } from "./utils/engineEvents";
import {
  resolveLyricsWidget,
  stageOutputToNowPlaying,
  type DesktopLyricsStatus,
  type EngineEvent,
  type LyricsWidgetConfig,
  type PlayerStatus,
  type StageSnapshot,
} from "./types";
import "./index.css";

interface TeleprompterPrefs {
  /** Number of upcoming lyric lines to preview (independent of OBS `show_prev_next`) */
  nextLines: 0 | 1 | 2;
  /** Whether to also show the previous sung line above current lyric */
  showPrev: boolean;
  /** Independent translation toggle */
  showTranslation: boolean;
  /** Independent romanization / pronunciation toggle */
  showRoma: boolean;
  /** Independent Japanese furigana toggle */
  showFurigana: boolean;
  /** Independent teleprompter font scale (0.7..1.8), decoupled from OBS canvas font_scale */
  fontScale: number;
}

const TELEPROMPTER_PREFS_KEY = "firefly_teleprompter_prefs_v1";

const DEFAULT_TELEPROMPTER_PREFS: TeleprompterPrefs = {
  nextLines: 2,
  showPrev: false,
  showTranslation: true,
  showRoma: true,
  showFurigana: true,
  fontScale: 1.05,
};

function loadTeleprompterPrefs(): TeleprompterPrefs {
  try {
    const raw = window.localStorage.getItem(TELEPROMPTER_PREFS_KEY);
    if (!raw) return DEFAULT_TELEPROMPTER_PREFS;
    const parsed = JSON.parse(raw) as Partial<TeleprompterPrefs>;
    const nextLines =
      parsed.nextLines === 0 || parsed.nextLines === 1 || parsed.nextLines === 2
        ? parsed.nextLines
        : DEFAULT_TELEPROMPTER_PREFS.nextLines;
    const fontScale =
      typeof parsed.fontScale === "number" && Number.isFinite(parsed.fontScale)
        ? Math.max(0.7, Math.min(1.8, Math.round(parsed.fontScale * 100) / 100))
        : DEFAULT_TELEPROMPTER_PREFS.fontScale;
    return {
      nextLines,
      showPrev:
        typeof parsed.showPrev === "boolean"
          ? parsed.showPrev
          : DEFAULT_TELEPROMPTER_PREFS.showPrev,
      showTranslation:
        typeof parsed.showTranslation === "boolean"
          ? parsed.showTranslation
          : DEFAULT_TELEPROMPTER_PREFS.showTranslation,
      showRoma:
        typeof parsed.showRoma === "boolean"
          ? parsed.showRoma
          : DEFAULT_TELEPROMPTER_PREFS.showRoma,
      showFurigana:
        typeof parsed.showFurigana === "boolean"
          ? parsed.showFurigana
          : DEFAULT_TELEPROMPTER_PREFS.showFurigana,
      fontScale,
    };
  } catch {
    return DEFAULT_TELEPROMPTER_PREFS;
  }
}

function saveTeleprompterPrefs(prefs: TeleprompterPrefs) {
  try {
    window.localStorage.setItem(TELEPROMPTER_PREFS_KEY, JSON.stringify(prefs));
  } catch {
    // ignore storage quota errors
  }
}

function buildFontStack(fontFamily?: string): string | undefined {
  const custom = (fontFamily || "").trim();
  if (!custom) return undefined;
  const escaped = custom.replace(/"/g, '\\"');
  return `"${escaped}", "PingFang SC", "Microsoft YaHei UI", "Noto Sans SC", system-ui, sans-serif`;
}

class TeleprompterErrorBoundary extends React.Component<
  { children: React.ReactNode },
  { error: string | null }
> {
  constructor(props: { children: React.ReactNode }) {
    super(props);
    this.state = { error: null };
  }

  static getDerivedStateFromError(err: unknown) {
    return { error: String(err) };
  }

  render() {
    if (this.state.error) {
      return (
        <div className="flex h-screen w-screen flex-col items-center justify-center rounded-2xl border border-rose-400/50 bg-slate-950/92 p-4 text-center text-xs text-rose-200">
          <div className="font-semibold">桌面提词窗渲染异常</div>
          <div className="mt-1 max-w-full truncate text-[11px] text-rose-300/80">
            {this.state.error}
          </div>
          <button
            onClick={() => fireflyApi.toggleDesktopLyrics().catch(() => {})}
            className="mt-2 rounded-lg border border-white/20 bg-white/10 px-3 py-1 text-white hover:bg-white/20"
          >
            关闭提词窗
          </button>
        </div>
      );
    }
    return this.props.children;
  }
}

const DesktopLyricsApp: React.FC = () => {
  const [snapshot, setSnapshot] = useState<StageSnapshot | null>(null);
  const [serverPort, setServerPort] = useState<number>(29580);
  const [winState, setWinState] = useState<DesktopLyricsStatus>({
    visible: true,
    click_through: false,
  });
  const [prefs, setPrefs] = useState<TeleprompterPrefs>(loadTeleprompterPrefs);
  const stageBoxRef = useRef<HTMLDivElement | null>(null);

  const updatePrefs = (patch: Partial<TeleprompterPrefs>) => {
    setPrefs((prev) => {
      const next: TeleprompterPrefs = {
        ...prev,
        ...patch,
        fontScale:
          patch.fontScale !== undefined
            ? Math.max(0.7, Math.min(1.8, Math.round(patch.fontScale * 100) / 100))
            : prev.fontScale,
      };
      saveTeleprompterPrefs(next);
      return next;
    });
  };
  const stageContentRef = useRef<HTMLDivElement | null>(null);
  const hasWsSnapshotRef = useRef(false);
  const serverPortLockedRef = useRef(false);
  const [stageFitScale, setStageFitScale] = useState(1);

  // Layer 1: Hold a lightweight WebLock while mounted so Windows Edge WebView2 never suspends
  // or intensively throttles this unfocused/click-through floating window (see Tauri #5250).
  // Guards against React StrictMode unmount-before-grant race so the lock never leaks.
  useEffect(() => {
    let released = false;
    let releaseLock: (() => void) | null = null;
    try {
      const locks = (navigator as Navigator & {
        locks?: { request: (name: string, cb: () => Promise<void>) => Promise<void> };
      }).locks;
      if (locks && typeof locks.request === "function") {
        locks
          .request(
            "firefly-desktop-lyrics-keepalive",
            () =>
              new Promise<void>((resolve) => {
                if (released) {
                  resolve();
                } else {
                  releaseLock = resolve;
                }
              }),
          )
          .catch(() => {});
      }
    } catch {
      // ignore if WebLocks unavailable
    }
    return () => {
      released = true;
      if (releaseLock) {
        releaseLock();
        releaseLock = null;
      }
    };
  }, []);

  // Layer 2: Bootstrap initial snapshot & Tauri window click-through state
  useEffect(() => {
    let alive = true;

    const loadInitial = async () => {
      try {
        const snap = await fireflyApi.getSnapshot();
        if (alive) {
          if (!hasWsSnapshotRef.current) {
            setSnapshot(snap);
          }
          if (!serverPortLockedRef.current && snap.config?.server_port) {
            serverPortLockedRef.current = true;
            setServerPort(snap.config.server_port);
          }
        }
      } catch {
        const fallbackOrigin =
          window.location.protocol === "http:" &&
          window.location.host &&
          !window.location.host.endsWith("tauri.localhost") &&
          !window.location.host.endsWith("localhost:1420")
            ? window.location.origin
            : "http://127.0.0.1:29580";
        try {
          const res = await fetch(`${fallbackOrigin}/api/snapshot`, { cache: "no-store" });
          if (res.ok) {
            const snap = (await res.json()) as StageSnapshot;
            if (alive) {
              if (!hasWsSnapshotRef.current) {
                setSnapshot(snap);
              }
              if (!serverPortLockedRef.current && snap.config?.server_port) {
                serverPortLockedRef.current = true;
                setServerPort(snap.config.server_port);
              }
            }
          }
        } catch {
          // ignore
        }
      }
    };

    loadInitial();
    fireflyApi
      .getDesktopLyricsState()
      .then((st) => {
        if (alive) setWinState(st);
      })
      .catch(() => {});

    const unsubWin = fireflyApi.subscribeDesktopLyricsState((st) => {
      setWinState(st);
    });

    const onVis = () => {
      if (document.visibilityState === "visible") {
        loadInitial();
      }
    };
    document.addEventListener("visibilitychange", onVis);

    return () => {
      alive = false;
      unsubWin();
      document.removeEventListener("visibilitychange", onVis);
    };
  }, []);

  // Layer 3: Subscribe directly to the local Axum WebSocket `ws://127.0.0.1:{port}/ws`
  // (exact same dedicated transport as OBS! Completely bypasses Tauri UI-thread ExecuteScript
  // contention AND keeps Chromium's network event loop continuously awake while playing!).
  useEffect(() => {
    let closed = false;
    let ws: WebSocket | null = null;
    let retryTimer: number | null = null;

    const applyEvent = (ev: EngineEvent) => {
      if (ev.event === "snapshot") {
        hasWsSnapshotRef.current = true;
        // Freeze runtime WS port once locked so changing server_port in Settings (restart-only)
        // never breaks the live teleprompter WebSocket mid-session!
        if (!serverPortLockedRef.current && ev.data.config?.server_port) {
          serverPortLockedRef.current = true;
          setServerPort(ev.data.config.server_port);
        }
      }
      setSnapshot((prev) => applyEngineEvent(prev, ev));
    };

    const wsUrl =
      !isTauriRuntime() &&
      window.location.protocol.startsWith("http") &&
      window.location.host &&
      !window.location.host.endsWith("localhost:1420") &&
      !window.location.host.endsWith("tauri.localhost")
        ? `${window.location.protocol === "https:" ? "wss:" : "ws:"}//${window.location.host}/ws`
        : `ws://127.0.0.1:${serverPort}/ws`;

    const connect = () => {
      if (closed) return;
      try {
        ws = new WebSocket(wsUrl);
      } catch {
        retryTimer = window.setTimeout(connect, 1500);
        return;
      }
      ws.onmessage = (msg) => {
        try {
          applyEvent(JSON.parse(msg.data) as EngineEvent);
        } catch {
          // ignore malformed payload
        }
      };
      ws.onclose = () => {
        // Reset WS snapshot lock so `visibilitychange` can resync cleanly if WS dropped while hidden!
        hasWsSnapshotRef.current = false;
        if (!closed) {
          retryTimer = window.setTimeout(connect, 1500);
        }
      };
      ws.onerror = () => {
        ws?.close();
      };
    };

    connect();

    return () => {
      closed = true;
      if (retryTimer) window.clearTimeout(retryTimer);
      if (ws) ws.close();
    };
  }, [serverPort]);

  const startDrag = (e: React.MouseEvent) => {
    if (winState.click_through) return;
    if (e.button !== 0) return;
    if ((e.target as HTMLElement).closest("button")) return;
    if (isTauriRuntime()) {
      getCurrentWindow()
        .startDragging()
        .catch(() => {});
    }
  };

  const adjustOffset = (deltaMs: number | null) => {
    const cur = snapshot?.config.lyric_offset_ms ?? 0;
    const next = deltaMs === null ? 0 : Math.max(-2000, Math.min(2000, cur + deltaMs));
    setSnapshot((prev) =>
      prev ? { ...prev, config: { ...prev.config, lyric_offset_ms: next } } : prev,
    );
    fireflyApi.setLyricOffsetMs(next).catch(() => {});
  };

  const obsLyricsCfg = useMemo(
    () =>
      snapshot?.config.overlay
        ? resolveLyricsWidget(snapshot.config.overlay)
        : resolveLyricsWidget({
            theme: "firefly",
            opacity: 0.95,
            scale: 1,
            corner_radius: 18,
            accent_color: "#f5b95f",
            show_lyrics: true,
            show_translation: true,
            show_queue: true,
            max_visible_queue: 5,
            show_requester: true,
            video_layout: "card",
          }),
    [snapshot?.config.overlay],
  );

  // Decouple singer teleprompter readability from OBS viewer overlay toggles:
  // turning off OBS `show_prev_next` / `show_translation` / `show_roma`, shrinking OBS font_scale,
  // left-aligning OBS, or picking `apple_depth` blur will NEVER hide or blur upcoming singer cues!
  const lyricsCfg = useMemo<LyricsWidgetConfig>(
    () => ({
      ...obsLyricsCfg,
      theme: "transparent",
      align: "center",
      scale: 1.0,
      opacity: 1.0,
      font_scale: prefs.fontScale,
      show_prev_next: prefs.nextLines > 0 || prefs.showPrev,
      show_translation: prefs.showTranslation,
      show_roma: prefs.showRoma,
      show_furigana: prefs.showFurigana,
      effect_style:
        obsLyricsCfg.effect_style === "apple_depth"
          ? "karaoke_sweep"
          : obsLyricsCfg.effect_style,
      stroke_width: Math.max(2, obsLyricsCfg.stroke_width ?? 2),
    }),
    [obsLyricsCfg, prefs],
  );

  const externalActiveView =
    snapshot?.stage_output && snapshot.stage_output.source !== "internal"
      ? snapshot.stage_output
      : null;
  const activeNp = useMemo(
    () => (externalActiveView ? stageOutputToNowPlaying(externalActiveView) : snapshot?.now_playing ?? null),
    [externalActiveView, snapshot?.now_playing],
  );
  const activeStatus: PlayerStatus = externalActiveView
    ? externalActiveView.status
    : snapshot?.status ?? "idle";
  const activeRate = externalActiveView
    ? externalActiveView.playback_rate ?? 1
    : snapshot?.now_playing?.effective_mode === "video_stage"
      ? (snapshot.config.video_playback_rate ?? 1)
      : 1;

  const lyricCapability = useMemo(() => {
    const np = activeNp;
    if (!np) return { label: "待命中", tone: "slate" as const, hasLyrics: false };
    const primary = (np.lyrics ?? []).find(
      (t) => t.lang !== "trans" && t.lang !== "roma" && t.lines.length > 0,
    );
    if (!primary) {
      return { label: "无时间轴歌词", tone: "slate" as const, hasLyrics: false };
    }
    const hasWords = primary.lines.some((l) => (l.words?.length ?? 0) > 0);
    if (hasWords) {
      return { label: "逐字卡拉OK", tone: "emerald" as const, hasLyrics: true };
    }
    return { label: "逐行歌词", tone: "amber" as const, hasLyrics: true };
  }, [activeNp]);

  const offsetMs = snapshot?.config.lyric_offset_ms ?? 0;
  const locked = winState.click_through;
  const np = activeNp;

  // Auto-fit lyric stage inside the middle flex region whenever the teleprompter window is shrunk
  // so lyrics NEVER clip or overlap the top control bar or bottom guidance hint!
  useLayoutEffect(() => {
    const box = stageBoxRef.current;
    const content = stageContentRef.current;
    if (!box || !content) return;

    const recompute = () => {
      const boxW = box.clientWidth;
      const boxH = box.clientHeight;
      const contentW = content.scrollWidth || content.offsetWidth;
      const contentH = content.offsetHeight;
      if (boxW <= 0 || boxH <= 0 || contentH <= 0) return;
      const fitW = contentW > boxW ? boxW / contentW : 1;
      const fitH = contentH > boxH ? boxH / contentH : 1;
      const next = Math.max(0.2, Math.min(1, fitW, fitH));
      const rounded = Math.round(next * 100) / 100;
      setStageFitScale((prev) => (Math.abs(prev - rounded) > 0.015 ? rounded : prev));
    };

    recompute();
    if (typeof ResizeObserver === "undefined") return;
    const ro = new ResizeObserver(recompute);
    ro.observe(box);
    ro.observe(content);
    return () => ro.disconnect();
  }, [
    np?.item.id,
    np?.lyric_now?.now.text,
    lyricsCfg.font_scale,
    lyricsCfg.effect_style,
    lyricsCfg.show_prev_next,
    lyricsCfg.show_roma,
    lyricsCfg.show_translation,
    lyricsCfg.show_furigana,
    prefs.nextLines,
    prefs.showPrev,
    prefs.fontScale,
  ]);

  return (
    <div
      onMouseDown={startDrag}
      className={`relative flex h-screen w-screen flex-col overflow-hidden px-3 py-2 [@media(max-height:175px)]:py-1 transition-colors duration-200 ${
        locked
          ? "bg-transparent"
          : "cursor-move rounded-2xl border border-amber-300/35 bg-slate-950/78 shadow-[0_12px_40px_rgba(0,0,0,0.65)] backdrop-blur-md"
      }`}
    >
      {/* Normal-flow compact control bar (opacity-0 when locked -> ZERO vertical jump & ZERO overlap with lyrics!) */}
      <div
        aria-hidden={locked}
        className={`flex shrink-0 items-center justify-between gap-1.5 rounded-full border border-white/15 bg-slate-900/92 px-2.5 py-1 text-[11px] text-slate-200 shadow-lg transition-opacity duration-200 ${
          locked ? "pointer-events-none select-none opacity-0" : "opacity-100"
        }`}
      >
        <div className="flex min-w-0 items-center gap-1.5">
          <span
            className="inline-flex shrink-0 cursor-move items-center gap-1 font-medium text-amber-200"
            title="按住空白区域即可拖拽提词窗，拖到合适位置后点击「锁定穿透」"
          >
            <GripHorizontal className="h-3.5 w-3.5" />
            <span className="hidden sm:inline">桌面提词窗</span>
          </span>
          {externalActiveView && (
            <span className="truncate rounded-full border border-amber-300/45 bg-amber-400/20 px-1.5 py-0.2 text-[10px] font-semibold text-amber-100">
              {externalActiveView.source_label}
              {externalActiveView.routing_state.state === "holding"
                ? ` · 宽限 ${Math.max(1, Math.ceil(externalActiveView.routing_state.remaining_ms / 1000))}s`
                : ""}
            </span>
          )}
          <span
            className={`hidden truncate rounded-full border px-1.5 py-0.2 text-[10px] font-medium lg:inline ${
              lyricCapability.tone === "emerald"
                ? "border-emerald-400/40 bg-emerald-500/15 text-emerald-200"
                : lyricCapability.tone === "amber"
                ? "border-amber-300/35 bg-amber-400/12 text-amber-200"
                : "border-white/15 bg-white/5 text-slate-400"
            }`}
            title={
              lyricCapability.tone === "emerald"
                ? "当前歌曲包含逐字时间戳，支持逐字扫光与弹跳发光"
                : lyricCapability.tone === "amber"
                ? "当前歌曲仅有逐行 LRC 歌词，自动以整行高亮呈现（无逐字弹跳）"
                : "当前暂无时间轴歌词"
            }
          >
            {lyricCapability.label}
          </span>
        </div>

        <div className="flex shrink-0 items-center gap-0.5 sm:gap-1">
          {/* Independent teleprompter display controls (never affected by OBS lyrics widget settings) */}
          <button
            onClick={() =>
              updatePrefs({
                nextLines: prefs.nextLines === 2 ? 1 : prefs.nextLines === 1 ? 0 : 2,
              })
            }
            className={`whitespace-nowrap rounded-full border px-1.5 py-0.5 text-[10px] font-semibold transition-colors ${
              prefs.nextLines > 0
                ? "border-emerald-400/45 bg-emerald-500/20 text-emerald-100 hover:bg-emerald-500/30"
                : "border-white/15 bg-white/5 text-slate-400 hover:bg-white/10 hover:text-white"
            }`}
            title="独立控制提词窗「下一句」预览行数（点击切换 2句 / 1句 / 关；不受 OBS 歌词上下句开关影响）"
          >
            {prefs.nextLines === 2 ? "下句×2" : prefs.nextLines === 1 ? "下句×1" : "下句关"}
          </button>

          <button
            onClick={() => updatePrefs({ showPrev: !prefs.showPrev })}
            className={`hidden whitespace-nowrap rounded-full border px-1.5 py-0.5 text-[10px] font-medium transition-colors sm:inline-flex ${
              prefs.showPrev
                ? "border-sky-400/40 bg-sky-500/20 text-sky-100 hover:bg-sky-500/30"
                : "border-white/10 bg-white/5 text-slate-400 hover:bg-white/10 hover:text-white"
            }`}
            title="在提词窗独立显示/隐藏上一句歌词"
          >
            上句
          </button>

          <button
            onClick={() => updatePrefs({ showTranslation: !prefs.showTranslation })}
            className={`rounded-full border px-1.5 py-0.5 text-[10px] font-medium transition-colors ${
              prefs.showTranslation
                ? "border-amber-300/40 bg-amber-400/18 text-amber-100 hover:bg-amber-400/28"
                : "border-white/10 bg-white/5 text-slate-400 hover:bg-white/10 hover:text-white"
            }`}
            title="在提词窗独立显示/隐藏双语翻译"
          >
            译
          </button>

          <button
            onClick={() => updatePrefs({ showRoma: !prefs.showRoma })}
            className={`rounded-full border px-1.5 py-0.5 text-[10px] font-medium transition-colors ${
              prefs.showRoma
                ? "border-amber-300/40 bg-amber-400/18 text-amber-100 hover:bg-amber-400/28"
                : "border-white/10 bg-white/5 text-slate-400 hover:bg-white/10 hover:text-white"
            }`}
            title="在提词窗独立显示/隐藏罗马音 / 音译"
          >
            音
          </button>

          <button
            onClick={() => updatePrefs({ fontScale: prefs.fontScale - 0.1 })}
            className="hidden rounded-md px-1 py-0.5 font-mono text-[10px] text-slate-300 hover:bg-white/10 hover:text-white md:inline-flex"
            title={`缩小提词字号（当前 ${Math.round(prefs.fontScale * 100)}%，独立于 OBS 字号）`}
          >
            A-
          </button>
          <button
            onClick={() => updatePrefs({ fontScale: prefs.fontScale + 0.1 })}
            className="hidden rounded-md px-1 py-0.5 font-mono text-[10px] text-slate-300 hover:bg-white/10 hover:text-white md:inline-flex"
            title={`放大提词字号（当前 ${Math.round(prefs.fontScale * 100)}%，独立于 OBS 字号）`}
          >
            A+
          </button>

          <span className="mx-0.5 h-3 w-px bg-white/15" />

          <button
            onClick={() => adjustOffset(-100)}
            className="rounded-md px-1 py-0.5 text-slate-300 hover:bg-white/10 hover:text-white"
            title="歌词延后 100ms"
          >
            <Minus className="h-3 w-3" />
          </button>
          <button
            onClick={() => adjustOffset(null)}
            className="inline-flex items-center gap-0.5 rounded-md px-1 py-0.5 font-mono text-[10px] text-amber-200 hover:bg-white/10"
            title="点击重置歌词提前量为 0ms"
          >
            {offsetMs >= 0 ? `+${offsetMs}` : offsetMs}ms
            {offsetMs !== 0 && <RotateCcw className="h-2.5 w-2.5 opacity-75" />}
          </button>
          <button
            onClick={() => adjustOffset(100)}
            className="rounded-md px-1 py-0.5 text-slate-300 hover:bg-white/10 hover:text-white"
            title="歌词提前 100ms"
          >
            <Plus className="h-3 w-3" />
          </button>

          <span className="mx-0.5 h-3 w-px bg-white/15" />

          <button
            onClick={() => fireflyApi.setDesktopLyricsClickThrough(true).catch(() => {})}
            className="inline-flex items-center gap-1 whitespace-nowrap rounded-full border border-amber-300/45 bg-amber-400/20 px-2 py-0.5 font-semibold text-amber-100 hover:bg-amber-400/30"
            title="锁定后隐去背景框并完全穿透鼠标点击（主控台顶栏或系统托盘右键可随时解锁）"
          >
            <Lock className="h-3 w-3" /> 锁定穿透
          </button>

          <button
            onClick={() => fireflyApi.toggleDesktopLyrics().catch(() => {})}
            className="rounded-full p-1 text-slate-400 hover:bg-rose-500/25 hover:text-rose-200"
            title="隐藏桌面提词窗"
          >
            <X className="h-3.5 w-3.5" />
          </button>
        </div>
      </div>

      {/* 60fps Karaoke Lyric Stage (auto-fits cleanly into available vertical & horizontal space) */}
      <div
        ref={stageBoxRef}
        className="flex min-h-0 flex-1 w-full items-center justify-center overflow-hidden px-1 py-1"
      >
        <div
          ref={stageContentRef}
          className="w-full"
          style={{
            transform: stageFitScale < 1 ? `scale(${stageFitScale})` : undefined,
            transformOrigin: "center center",
          }}
        >
          {np && !lyricCapability.hasLyrics ? (
            <div className="px-4 py-2 text-center select-none">
              <div className="truncate text-lg font-bold text-amber-200 drop-shadow-[0_2px_6px_rgba(0,0,0,0.9)]">
                ♪ {np.item.media.title}
              </div>
              <div className="mt-1 text-xs text-slate-300/85 drop-shadow-[0_1px_4px_rgba(0,0,0,0.9)]">
                {np.item.media.artist ? `${np.item.media.artist} · ` : ""}当前曲目暂无时间轴歌词
              </div>
            </div>
          ) : (
            <LyricStage
              status={activeStatus}
              nowPlaying={activeNp}
              lyricsCfg={lyricsCfg}
              lyricOffsetMs={offsetMs}
              videoPlaybackRate={activeRate}
              isLiveObs={false}
              isDesktopTeleprompter={true}
              teleprompter={{
                prevCount: prefs.showPrev ? 1 : 0,
                nextCount: prefs.nextLines,
              }}
              fontFamily={buildFontStack(lyricsCfg.font_family)}
            />
          )}
        </div>
      </div>

      {/* Single-line normal-flow unlock guidance footer (hidden on ultra-short <=175px windows so lyrics get full room) */}
      <div
        aria-hidden={locked}
        className={`pointer-events-none shrink-0 truncate px-2 text-center text-[10px] leading-4 text-slate-400/90 transition-opacity duration-200 [@media(max-height:175px)]:hidden ${
          locked ? "select-none opacity-0" : "opacity-100"
        }`}
      >
        提词窗下一句/翻译/字号已独立于 OBS 歌词源 · 拖拽空白处移动 / 拖边角缩放 · 点「锁定穿透」后隐去边框且不挡鼠标
      </div>
    </div>
  );
};

ReactDOM.createRoot(document.getElementById("desktop-lyrics-root")!).render(
  <React.StrictMode>
    <TeleprompterErrorBoundary>
      <DesktopLyricsApp />
    </TeleprompterErrorBoundary>
  </React.StrictMode>,
);
