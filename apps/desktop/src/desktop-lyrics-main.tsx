import React, { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import ReactDOM from "react-dom/client";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { GripHorizontal, Lock, Minus, Plus, RotateCcw, X } from "lucide-react";
import { fireflyApi, isTauriRuntime } from "./api/bridge";
import { LyricStage } from "./components/LyricStage";
import {
  resolveLyricsWidget,
  type DesktopLyricsStatus,
  type EngineEvent,
  type StageSnapshot,
} from "./types";
import "./index.css";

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
  const stageBoxRef = useRef<HTMLDivElement | null>(null);
  const stageContentRef = useRef<HTMLDivElement | null>(null);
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
          setSnapshot(snap);
          if (snap.config?.server_port) {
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
              setSnapshot(snap);
              if (snap.config?.server_port) {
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
      switch (ev.event) {
        case "snapshot":
          setSnapshot(ev.data);
          if (ev.data.config?.server_port) {
            setServerPort(ev.data.config.server_port);
          }
          break;
        case "status_changed":
          setSnapshot((prev) => (prev ? { ...prev, status: ev.data } : prev));
          break;
        case "now_playing_changed":
          setSnapshot((prev) => (prev ? { ...prev, now_playing: ev.data } : prev));
          break;
        case "progress_tick":
          setSnapshot((prev) => {
            if (!prev || !prev.now_playing) return prev;
            const nextStatus =
              ev.data.is_paused === true
                ? "paused"
                : ev.data.is_paused === false && prev.status === "paused"
                ? "playing"
                : prev.status;
            return {
              ...prev,
              status: nextStatus,
              now_playing: {
                ...prev.now_playing,
                position_secs: ev.data.position_secs,
                position_at_ms: ev.data.server_ts_ms ?? prev.now_playing.position_at_ms,
                duration_secs: ev.data.duration_secs,
                lyric_now: ev.data.lyric_now,
                lyric_trans: ev.data.lyric_trans,
                lyric_roma: ev.data.lyric_roma,
              },
            };
          });
          break;
        case "video_seek":
          setSnapshot((prev) =>
            prev && prev.now_playing && prev.now_playing.item.id === ev.data.track_id
              ? {
                  ...prev,
                  now_playing: {
                    ...prev.now_playing,
                    position_secs: ev.data.position_secs,
                  },
                }
              : prev,
          );
          break;
        case "video_playback_rate_changed":
          setSnapshot((prev) =>
            prev
              ? {
                  ...prev,
                  config: { ...prev.config, video_playback_rate: ev.data },
                }
              : prev,
          );
          break;
        case "config_updated":
          setSnapshot((prev) => (prev ? { ...prev, config: ev.data } : prev));
          // Do NOT switch `serverPort` mid-session — port changes only take effect after restart,
          // so switching it live would break the active WebSocket connection!
          break;
        default:
          break;
      }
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
    if (!snapshot) return;
    const cur = snapshot.config.lyric_offset_ms ?? 0;
    const next = deltaMs === null ? 0 : Math.max(-2000, Math.min(2000, cur + deltaMs));
    fireflyApi.updateConfig({
      ...snapshot.config,
      lyric_offset_ms: next,
    });
  };

  const lyricsCfg = snapshot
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
      });

  const lyricCapability = useMemo(() => {
    const np = snapshot?.now_playing;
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
  }, [snapshot?.now_playing]);

  const offsetMs = snapshot?.config.lyric_offset_ms ?? 0;
  const locked = winState.click_through;
  const np = snapshot?.now_playing;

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
      const next = Math.max(0.35, Math.min(1, fitW, fitH));
      const rounded = Math.round(next * 100) / 100;
      setStageFitScale((prev) => (Math.abs(prev - rounded) > 0.015 ? rounded : prev));
    };

    recompute();
    if (typeof ResizeObserver === "undefined") return;
    const ro = new ResizeObserver(recompute);
    ro.observe(box);
    ro.observe(content);
    return () => ro.disconnect();
  }, [np?.item.id, np?.lyric_now?.now.text, lyricsCfg.font_scale, lyricsCfg.effect_style, lyricsCfg.show_prev_next]);

  return (
    <div
      onMouseDown={startDrag}
      className={`relative flex h-screen w-screen flex-col overflow-hidden px-3 py-2 transition-colors duration-200 ${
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
          <span
            className={`truncate rounded-full border px-1.5 py-0.2 text-[10px] font-medium ${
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
            onClick={() => fireflyApi.setDesktopLyricsClickThrough(true)}
            className="inline-flex items-center gap-1 whitespace-nowrap rounded-full border border-amber-300/45 bg-amber-400/20 px-2 py-0.5 font-semibold text-amber-100 hover:bg-amber-400/30"
            title="锁定后隐去背景框并完全穿透鼠标点击（主控台顶栏或系统托盘右键可随时解锁）"
          >
            <Lock className="h-3 w-3" /> 锁定穿透
          </button>

          <button
            onClick={() => fireflyApi.toggleDesktopLyrics()}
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
              status={snapshot?.status ?? "idle"}
              nowPlaying={snapshot?.now_playing}
              lyricsCfg={lyricsCfg}
              lyricOffsetMs={offsetMs}
              videoPlaybackRate={snapshot?.config.video_playback_rate ?? 1.0}
              isLiveObs={false}
              isDesktopTeleprompter={true}
              fontFamily={buildFontStack(lyricsCfg.font_family)}
            />
          )}
        </div>
      </div>

      {/* Single-line normal-flow unlock guidance footer (never wraps over lyrics) */}
      <div
        aria-hidden={locked}
        className={`pointer-events-none shrink-0 truncate px-2 text-center text-[10px] leading-4 text-slate-400/90 transition-opacity duration-200 ${
          locked ? "select-none opacity-0" : "opacity-100"
        }`}
      >
        拖拽空白处可移动位置 / 拖边角可缩放 · 点「锁定穿透」后隐去边框且不挡鼠标（托盘右键或主控台可随时解锁）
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
