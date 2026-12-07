import React, { useEffect, useMemo, useRef, useState } from "react";
import { clearCache as clearPretextCache, setLocale as setPretextLocale } from "@chenglou/pretext";
import {
  DEFAULT_EFFECT_WIDGET,
  resolveEffectWidget,
  type EffectWidgetConfig,
  type EngineEvent,
  type ObsSourceParam,
  type SpectrumFrame,
  type StageOutputView,
  type StageSnapshot,
} from "../types";
import { applyEngineEvent } from "../utils/engineEvents";
import VisualizerRenderer from "./vendor/components/visualizer/VisualizerRenderer";
import { hasVisualizerMode } from "./vendor/components/visualizer/registry";
import { LyricRenderQualityGlobalContext } from "./vendor/components/visualizer/renderQuality/lyricRenderQualityPin";
import { syncFoliumMods, useFoliumModHost } from "./mods/foliumModHost";
import type { VisualizerBackgroundConfig } from "./vendor/components/visualizer/backgrounds/definition";
import { buildVisualizerTheme } from "./vendor/components/app/presentation/buildVisualizerTheme";
import { generateBuiltinDualTheme } from "./vendor/utils/builtinTheme/generateBuiltinDualTheme";
import { extractColors } from "./vendor/utils/colorExtractor";
import { NO_LYRIC_LINES } from "./vendor/utils/lyrics/noLyricLines";
import {
  DEFAULT_CLASSIC_TUNING,
  DEFAULT_DIORAMA_TUNING,
  DEFAULT_LUMIERE_TUNING,
  DEFAULT_PARTITA_TUNING,
  DEFAULT_SONNET_TUNING,
  DEFAULT_TEMPERA_TUNING,
  type ClassicTuning,
  type DioramaTuning,
  type DualTheme,
  type LumiereTuning,
  type LyricAntialias,
  type LyricRenderQuality,
  type LyricRenderScale,
  type PartitaTuning,
  type SonnetTuning,
  type SubtitleContentMode,
  type SubtitleOverlayLayout,
  type TemperaTuning,
  type Theme,
  type VisualizerBackgroundMode,
  type VisualizerMode,
} from "./vendor/types";
import {
  audioBands,
  audioPower,
  bass,
  currentTime as sharedCurrentTime,
  lowMid,
  lyricCurrentTime,
  mid,
  spectrum,
  treble,
  vocal,
} from "./vendor/stores/motionSignals";
import {
  configureFireflyBeatBridge,
  pushFireflyRustBeatFrame,
  resetFireflyBeatTrack,
} from "./vendor/services/beatFx/beatFxLive";
import { useVisualizerSettingsStore } from "./vendor/stores/useVisualizerSettingsStore";
import { resolveThemeFontStack } from "./vendor/utils/fontStacks";
import { setPreviewBackingScale } from "./vendor/utils/lyricRenderQuality";
import { createSeededRandom, getStageResScale } from "./utils/stageResScale";
import {
  buildCustomEffectTheme,
  EFFECT_PREVIEW_DEMO_DURATION,
  EFFECT_PREVIEW_DEMO_LYRICS,
  findLatestActiveLineIndex,
  mapFireflyLyricsToFolia,
  rewriteCoverUrlForCors,
} from "./adapter/fireflyEffectAdapter";

interface EffectErrorBoundaryProps {
  mode: string;
  trackKey: string | null;
  children: React.ReactNode;
}

class EffectErrorBoundary extends React.Component<
  EffectErrorBoundaryProps,
  { error: string | null }
> {
  state = { error: null as string | null };

  static getDerivedStateFromError(err: unknown) {
    return { error: err instanceof Error ? err.message : String(err) };
  }

  componentDidUpdate(prevProps: EffectErrorBoundaryProps) {
    if (
      this.state.error &&
      (prevProps.mode !== this.props.mode || prevProps.trackKey !== this.props.trackKey)
    ) {
      this.setState({ error: null });
    }
  }

  render() {
    if (this.state.error) {
      return (
        <div className="flex h-full w-full items-center justify-center p-6 text-center text-xs text-amber-200/80">
          特效模式「{this.props.mode}」渲染异常，已安全隔离：{this.state.error}
        </div>
      );
    }
    return this.props.children;
  }
}

function parseQueryParams(): {
  source: ObsSourceParam;
  preview: boolean;
  forceDemo: boolean;
  previewMode: string | null;
  previewTransparent: boolean | null;
  previewBg: string | null;
  previewSubtitle: string | null;
  previewCard: boolean | null;
} {
  const params = new URLSearchParams(window.location.search);
  const s = (params.get("source") || "").trim().toLowerCase();
  const source: ObsSourceParam =
    s === "internal" || s === "wesing" ? s : "auto";
  const preview = params.get("preview") === "1";
  const forceDemo = params.get("demo") === "1";
  const previewMode = preview ? (params.get("mode") || "").trim() || null : null;
  const rawTrans = preview ? params.get("transparent") : null;
  const previewTransparent =
    rawTrans === "0" || rawTrans === "false"
      ? false
      : rawTrans === "1" || rawTrans === "true"
      ? true
      : null;
  const previewBg = preview ? (params.get("bg") || "").trim() || null : null;
  const previewSubtitle = preview ? (params.get("subtitle") || "").trim() || null : null;
  const rawCard = preview ? params.get("card") : null;
  const previewCard =
    rawCard === "1" || rawCard === "true"
      ? true
      : rawCard === "0" || rawCard === "false"
      ? false
      : null;
  return {
    source,
    preview,
    forceDemo,
    previewMode,
    previewTransparent,
    previewBg,
    previewSubtitle,
    previewCard,
  };
}

function snapRenderScale(v: number): LyricRenderScale {
  const tiers: LyricRenderScale[] = [0.5, 0.75, 1, 1.5, 2];
  let best: LyricRenderScale = 1;
  let minDist = Infinity;
  for (const t of tiers) {
    const d = Math.abs(t - v);
    if (d < minDist) {
      minDist = d;
      best = t;
    }
  }
  return best;
}

function expand32BandsTo128(bands: number[] | undefined, target: Uint8Array<ArrayBuffer>) {
  if (!bands || bands.length === 0) {
    target.fill(0);
    return;
  }
  const n = bands.length;
  for (let i = 0; i < target.length; i += 1) {
    const pos = (i / (target.length - 1)) * (n - 1);
    const i0 = Math.floor(pos);
    const i1 = Math.min(n - 1, i0 + 1);
    const frac = pos - i0;
    const val = bands[i0] * (1 - frac) + bands[i1] * frac;
    target[i] = Math.max(0, Math.min(255, Math.round(val)));
  }
}

const DEFAULT_COVER_PALETTE = ["#f5b95f", "#38bdf8", "#a78bfa", "#f472b6", "#0f172a"];

export const EffectStageApp: React.FC = () => {
  const query = useMemo(() => parseQueryParams(), []);
  const [snapshot, setSnapshot] = useState<StageSnapshot | null>(null);
  const [previewOverride, setPreviewOverride] = useState<EffectWidgetConfig | null>(null);
  const [previewOffsetMsOverride, setPreviewOffsetMsOverride] = useState<number | null>(null);
  const [previewVisualScale, setPreviewVisualScale] = useState<number>(query.preview ? 0.35 : 1);
  const [previewDemoFlag, setPreviewDemoFlag] = useState<boolean>(query.forceDemo);
  const [modSyncNonce, setModSyncNonce] = useState<number>(0);
  const [currentLineIndex, setCurrentLineIndex] = useState<number>(-1);
  const [resolvedFontMeta, setResolvedFontMeta] = useState<{
    requested: string;
    primary: string | null;
    fallbacks: string[];
  }>({ requested: "", primary: null, fallbacks: [] });
  const [builtinDualTheme, setBuiltinDualTheme] = useState<DualTheme>(() =>
    generateBuiltinDualTheme({
      coverColors: DEFAULT_COVER_PALETTE,
      random: createSeededRandom("firefly-init-palette"),
    }),
  );
  const modsHost = useFoliumModHost(modSyncNonce);

  // Pin Pretext locale & synchronize 1080p-baseline root `html` font-size so all `rem` modes
  // (Classic, Partita, Tilt, Still, Monet, SubtitleOverlay, HarmonyOverlay, corner card) keep
  // identical visual text proportions across 720p, 1080p, 2560x1600, and 4K in both Preview & OBS.
  useEffect(() => {
    setPretextLocale("zh-CN");
    const syncRootScale = () => {
      const w = Math.max(1, window.innerWidth || 1920);
      const h = Math.max(1, window.innerHeight || 1080);
      const resScale = getStageResScale(w, h);
      document.documentElement.style.fontSize = `${(16 * resScale).toFixed(4)}px`;
      document.documentElement.style.setProperty("--ff-res-scale", resScale.toFixed(4));
    };
    syncRootScale();
    window.addEventListener("resize", syncRootScale);
    return () => {
      window.removeEventListener("resize", syncRootScale);
      document.documentElement.style.fontSize = "";
      document.documentElement.style.removeProperty("--ff-res-scale");
    };
  }, []);

  // Synchronize lightweight preview backing scale (keeps 100% identical true-resolution CSS layout
  // inside Studio preview iframe while capping backing Canvas/WebGL VRAM usage).
  useEffect(() => {
    const dpr = typeof window !== "undefined" ? Math.max(1, window.devicePixelRatio || 1) : 1;
    const backing = query.preview ? Math.max(0.25, Math.min(1, previewVisualScale * dpr)) : 1;
    setPreviewBackingScale(backing);
    useVisualizerSettingsStore.setState({ previewBackingScale: backing });
    return () => {
      if (query.preview) {
        setPreviewBackingScale(1);
      }
    };
  }, [query.preview, previewVisualScale]);

  // Report registered Folium visualizer mods + setting schemas back to OverlayStudio preview host
  useEffect(() => {
    if (!query.preview || !modsHost.ready) return;
    try {
      window.parent?.postMessage(
        {
          type: "firefly-effect-mods-registered",
          descriptors: modsHost.descriptors,
          errors: modsHost.errors,
        },
        "*",
      );
    } catch {
      // ignore
    }
  }, [query.preview, modsHost.ready, modsHost.version]);

  // Listen to live draft config messages from OverlayStudio iframe parent (dev, LAN, or Tauri WebView)
  useEffect(() => {
    if (!query.preview) return;
    const isTrustedLocalOrigin = (origin: string) => {
      if (origin === window.location.origin) return true;
      return /^(?:https?:\/\/(?:tauri\.localhost|localhost(?::\d+)?|127\.0\.0\.1(?::\d+)?)|tauri:\/\/localhost)$/i.test(
        origin,
      );
    };
    const onMessage = (evt: MessageEvent) => {
      if (!isTrustedLocalOrigin(evt.origin)) return;
      const data = evt.data as {
        type?: string;
        config?: EffectWidgetConfig;
        useDemo?: boolean;
        lyricOffsetMs?: number;
        previewVisualScale?: number;
      } | null;
      if (!data) return;
      if (data.type === "firefly-effect-mods-sync") {
        // Increment nonce once (useFoliumModHost triggers syncFoliumMods without double fetch)
        setModSyncNonce((n) => n + 1);
        return;
      }
      if (data.type !== "firefly-effect-preview-config") return;
      if (data.config) setPreviewOverride(data.config);
      if (typeof data.useDemo === "boolean") setPreviewDemoFlag(data.useDemo);
      if (typeof data.lyricOffsetMs === "number" && Number.isFinite(data.lyricOffsetMs)) {
        setPreviewOffsetMsOverride(data.lyricOffsetMs);
      }
      if (
        typeof data.previewVisualScale === "number" &&
        Number.isFinite(data.previewVisualScale) &&
        data.previewVisualScale > 0
      ) {
        setPreviewVisualScale(data.previewVisualScale);
      }
    };
    window.addEventListener("message", onMessage);
    // Notify parent that iframe is ready to receive initial draft
    try {
      window.parent?.postMessage({ type: "firefly-effect-preview-ready" }, "*");
    } catch {
      // ignore
    }
    return () => window.removeEventListener("message", onMessage);
  }, [query.preview]);

  // Connect to FireflyStage Rust core `/ws`
  useEffect(() => {
    let closed = false;
    let reconnectTimer: number | null = null;
    let fallbackTimer: number | null = null;
    let gotSnap = false;
    let ws: WebSocket | null = null;

    const fetchSnap = async () => {
      try {
        const res = await fetch("/api/snapshot", { cache: "no-store" });
        if (res.ok && !closed) {
          const snap = (await res.json()) as StageSnapshot;
          setSnapshot(snap);
        }
      } catch {
        // ignore transient errors
      }
    };

    const connect = () => {
      if (closed) return;
      gotSnap = false;
      const proto = window.location.protocol === "https:" ? "wss:" : "ws:";
      const host = window.location.host || "127.0.0.1:29580";
      ws = new WebSocket(`${proto}//${host}/ws`);
      ws.onopen = () => {
        if (fallbackTimer) window.clearTimeout(fallbackTimer);
        fallbackTimer = window.setTimeout(() => {
          if (!closed && !gotSnap) void fetchSnap();
        }, 450);
      };
      ws.onmessage = (evt) => {
        try {
          const ev = JSON.parse(evt.data) as EngineEvent;
          if (ev.event === "snapshot") {
            const firstSnap = !gotSnap;
            gotSnap = true;
            if (firstSnap) setModSyncNonce((n) => n + 1);
          }
          setSnapshot((prev) => applyEngineEvent(prev, ev));
        } catch {
          // ignore malformed payload
        }
      };
      ws.onclose = () => {
        if (!closed) reconnectTimer = window.setTimeout(connect, 2000);
      };
    };

    connect();
    return () => {
      closed = true;
      if (reconnectTimer) window.clearTimeout(reconnectTimer);
      if (fallbackTimer) window.clearTimeout(fallbackTimer);
      ws?.close();
    };
  }, []);

  const effectCfg: EffectWidgetConfig = useMemo(() => {
    const base = previewOverride
      ? { ...DEFAULT_EFFECT_WIDGET, ...previewOverride }
      : snapshot?.config?.overlay
      ? resolveEffectWidget(snapshot.config.overlay)
      : DEFAULT_EFFECT_WIDGET;
    if (!previewOverride && query.preview) {
      return {
        ...base,
        ...(query.previewMode ? { mode: query.previewMode } : {}),
        ...(query.previewTransparent !== null ? { transparent: query.previewTransparent } : {}),
        ...(query.previewBg ? { background_mode: query.previewBg } : {}),
        ...(query.previewSubtitle ? { subtitle_content_mode: query.previewSubtitle } : {}),
        ...(query.previewCard !== null ? { show_now_playing_card: query.previewCard } : {}),
      };
    }
    return base;
  }, [
    previewOverride,
    snapshot?.config?.overlay,
    query.preview,
    query.previewMode,
    query.previewTransparent,
    query.previewBg,
    query.previewSubtitle,
    query.previewCard,
  ]);

  // Sync minimal Zustand shim store & Rust beat bridge configuration
  useEffect(() => {
    const rq: LyricRenderQuality = {
      scale: snapRenderScale(effectCfg.render_scale),
      antialias: (effectCfg.antialias === "on" || effectCfg.antialias === "off"
        ? effectCfg.antialias
        : "auto") as LyricAntialias,
    };
    useVisualizerSettingsStore.setState({
      visualizerMode: effectCfg.mode as VisualizerMode,
      visualizerOpacity: effectCfg.opacity,
      effectTransparent: Boolean(effectCfg.transparent),
      lyricRenderQuality: rq,
      smartBeat: {
        mode: effectCfg.audio_reactive ? "on" : "off",
        effects: {},
      },
    });
    configureFireflyBeatBridge(
      effectCfg.audio_reactive && !effectCfg.static_mode,
      effectCfg.beat_strength,
    );
  }, [
    effectCfg.mode,
    effectCfg.opacity,
    effectCfg.transparent,
    effectCfg.render_scale,
    effectCfg.antialias,
    effectCfg.audio_reactive,
    effectCfg.beat_strength,
    effectCfg.static_mode,
  ]);

  // Resolve active stage view according to `?source=auto|internal|wesing`.
  // Crucial sync invariant: when active source is `"internal"` (under BOTH `auto` and `internal`),
  // derive directly from live `snapshot.now_playing` + `snapshot.status` (matching `overlay-main`
  // & `desktop-lyrics-main`) so 4Hz `progress_tick`, seeks, and duration updates NEVER go stale,
  // and `video_playback_rate` NEVER leaks onto plain AudioOnly tracks!
  const activeView: StageOutputView | null = useMemo(() => {
    if (!snapshot) return null;
    if (query.source === "wesing") {
      return snapshot.wesing_output ?? null;
    }
    const buildInternalView = (): StageOutputView | null => {
      const np = snapshot.now_playing;
      if (!np) return null;
      return {
        source: "internal",
        source_id: "internal",
        source_label: "萤幕点歌台",
        routing_state: { state: "active" },
        status: snapshot.status,
        track_key: np.item.id,
        title: np.item.media.title,
        artist: np.item.media.artist,
        album: np.item.media.album,
        cover_url: np.item.media.cover.url,
        requester_name: np.item.requester.name,
        duration_secs: np.duration_secs,
        position_secs: np.position_secs,
        position_at_ms: np.position_at_ms,
        playback_rate:
          np.effective_mode === "video_stage"
            ? snapshot.config.video_playback_rate ?? 1.0
            : 1.0,
        lyrics: np.lyrics,
        lyric_now: np.lyric_now,
        lyric_trans: np.lyric_trans,
        lyric_roma: np.lyric_roma,
      };
    };
    if (query.source === "internal") {
      return buildInternalView();
    }
    const routed = snapshot.stage_output ?? null;
    if (routed && routed.source !== "internal") {
      return routed;
    }
    if (snapshot.now_playing && snapshot.status !== "idle") {
      return buildInternalView();
    }
    return routed;
  }, [snapshot, query.source]);

  // Only show demo lyrics when user explicitly checked "演示数据" AND no real song is playing
  // (or when forced via `?demo=1` with idle backend), matching the other 4 Studio widgets!
  const useDemo =
    query.preview &&
    previewDemoFlag &&
    (!activeView || activeView.status === "idle");

  // Map Firefly 5D lyrics -> Folia LyricData
  const lyricData = useMemo(() => {
    if (useDemo) return EFFECT_PREVIEW_DEMO_LYRICS;
    if (!activeView) return null;
    return mapFireflyLyricsToFolia(
      activeView.lyrics,
      activeView.duration_secs,
      activeView.title,
      activeView.artist,
    );
  }, [useDemo, activeView?.track_key, activeView?.lyrics, activeView?.duration_secs, activeView?.title, activeView?.artist]);

  const trackKey = useDemo ? "demo-yoasobi" : activeView?.track_key ?? null;
  const coverUrl = useMemo(
    () => (useDemo ? null : rewriteCoverUrlForCors(activeView?.cover_url)),
    [useDemo, activeView?.cover_url],
  );

  // Reset rolling beat tracker on song change
  useEffect(() => {
    resetFireflyBeatTrack(trackKey);
  }, [trackKey]);

  // Cover-derived 5-color palette via SSRF-guarded `/proxy/image` with deterministic PRNG
  // so Studio preview and OBS CEF always render the exact same colors for the same song.
  useEffect(() => {
    if (effectCfg.color_mode === "custom") return;
    let cancelled = false;
    const applySeeded = (colors: string[]) => {
      const seedStr = `${trackKey ?? "idle"}|${colors.join(",")}`;
      setBuiltinDualTheme(
        generateBuiltinDualTheme({
          coverColors: colors,
          random: createSeededRandom(seedStr),
        }),
      );
    };
    if (!coverUrl) {
      applySeeded(DEFAULT_COVER_PALETTE);
      return;
    }
    void extractColors(coverUrl, 5)
      .then((colors) => {
        if (!cancelled) {
          applySeeded(colors.length > 0 ? colors : DEFAULT_COVER_PALETTE);
        }
      })
      .catch(() => {
        if (!cancelled) applySeeded(DEFAULT_COVER_PALETTE);
      });
    return () => {
      cancelled = true;
    };
  }, [coverUrl, trackKey, effectCfg.color_mode]);

  // Serve custom host system font via `/api/fonts/face` (plus DirectWrite aliases via `/api/fonts/aliases`)
  // and flush Pretext + Canvas/Pixi/Three text caches once the font face is loaded.
  useEffect(() => {
    const family = (effectCfg.font_family || "").trim();
    const STYLE_ID = "firefly-custom-font-face";
    let cancelled = false;

    const flushFontCaches = () => {
      if (cancelled) return;
      clearPretextCache();
      useVisualizerSettingsStore.setState((s) => ({ fontRevision: s.fontRevision + 1 }));
    };

    if (!family) {
      document.getElementById(STYLE_ID)?.remove();
      setResolvedFontMeta({ requested: "", primary: null, fallbacks: [] });
      if (typeof document !== "undefined" && document.fonts?.ready) {
        void document.fonts.ready.then(flushFontCaches);
      } else {
        flushFontCaches();
      }
      return () => {
        cancelled = true;
      };
    }

    void (async () => {
      let aliases: string[] = [];
      let hasFile = false;
      try {
        const res = await fetch(`/api/fonts/aliases?family=${encodeURIComponent(family)}`, {
          cache: "no-store",
        });
        if (res.ok) {
          const info = (await res.json()) as { aliases?: string[]; has_file?: boolean };
          if (Array.isArray(info.aliases)) aliases = info.aliases.filter(Boolean);
          hasFile = Boolean(info.has_file);
        }
      } catch {
        // Fallback gracefully to direct local font name
      }
      if (cancelled) return;

      const existing = document.getElementById(STYLE_ID);
      if (hasFile) {
        const faceUrl = `/api/fonts/face?family=${encodeURIComponent(family)}`;
        const css = `@font-face {\n  font-family: "__FireflyCustomFont__";\n  src: url("${faceUrl}");\n  font-weight: 100 900;\n  font-style: normal;\n  font-display: swap;\n}`;
        let styleEl = existing as HTMLStyleElement | null;
        if (!styleEl) {
          styleEl = document.createElement("style");
          styleEl.id = STYLE_ID;
          document.head.appendChild(styleEl);
        }
        if (styleEl.textContent !== css) {
          styleEl.textContent = css;
        }
        setResolvedFontMeta({
          requested: family,
          primary: "__FireflyCustomFont__",
          fallbacks: [family, ...aliases],
        });
        try {
          await document.fonts.load(
            `${effectCfg.font_weight || 600} 32px "__FireflyCustomFont__"`,
            "萤幕歌词Lyrics",
          );
        } catch {
          // ignore transient font load failure
        }
      } else {
        existing?.remove();
        setResolvedFontMeta({
          requested: family,
          primary: family,
          fallbacks: aliases,
        });
        try {
          await document.fonts.load(
            `${effectCfg.font_weight || 600} 32px "${family.replace(/["\\]/g, "\\$&")}"`,
            "萤幕歌词Lyrics",
          );
        } catch {
          // ignore
        }
      }
      if (cancelled) return;
      if (document.fonts?.ready) {
        await document.fonts.ready;
      }
      flushFontCaches();
    })();

    return () => {
      cancelled = true;
    };
  }, [effectCfg.font_family, effectCfg.font_weight]);

  // High-precision, jitter-damped, monotonic 60fps lyric clock matching `LyricStage.tsx`:
  // - Clamps transport age to `0..500ms` (prevents Dual-PC clock skew jumps & stale-anchor snaps)
  // - Applies asymmetric hysteresis (`+0.35s / -0.90s`) and gentle `0.35` pull on small drift so
  //   4Hz external-player jitter NEVER triggers backward micro-jumps or resets Folia beatFx/words
  // - Decouples `lyricOffsetMs` from anchor re-initialization (applied live per frame) so saving
  //   any config or tuning offset NEVER snaps playback position backwards!
  // - Caps dead-reckoning at 15s on WS drop + provides 50ms interval fallback when rAF stalls.
  const clockRef = useRef({
    trackKey: null as string | null,
    posSec: 0,
    durSec: 0,
    anchoredAtPerf: performance.now(),
    playing: false,
    rate: 1.0,
    lastEmittedSec: 0,
  });
  const linesRef = useRef(lyricData?.lines ?? NO_LYRIC_LINES);
  linesRef.current = lyricData?.lines ?? NO_LYRIC_LINES;

  const lyricOffsetMs = previewOffsetMsOverride ?? snapshot?.config?.lyric_offset_ms ?? 0;
  const offsetSecRef = useRef(lyricOffsetMs / 1000);
  offsetSecRef.current = lyricOffsetMs / 1000;

  useEffect(() => {
    if (useDemo) return;
    const nowPerf = performance.now();
    if (!activeView) {
      clockRef.current = {
        trackKey: null,
        posSec: 0,
        durSec: 0,
        anchoredAtPerf: nowPerf,
        playing: false,
        rate: 1.0,
        lastEmittedSec: 0,
      };
      return;
    }
    const prev = clockRef.current;
    const isPlaying = activeView.status === "playing";
    const rate =
      activeView.playback_rate && Number.isFinite(activeView.playback_rate) && activeView.playback_rate > 0
        ? Math.max(0.5, Math.min(2.0, activeView.playback_rate))
        : 1.0;
    const durSec = Math.max(0, activeView.duration_secs || 0);
    const nowWall = Date.now();
    // Tight 500ms transport-age cap (matches `LyricStage.tsx` & stays safe across Dual-PC clocks)
    const serverAgeMs =
      isPlaying && activeView.position_at_ms && activeView.position_at_ms > 0
        ? Math.max(0, Math.min(500, nowWall - activeView.position_at_ms))
        : 0;
    const incomingRaw = Math.max(
      0,
      activeView.position_secs + (isPlaying ? (serverAgeMs / 1000) * rate : 0),
    );
    const incoming = durSec > 0 ? Math.min(durSec, incomingRaw) : incomingRaw;

    const trackChanged = prev.trackKey !== activeView.track_key;
    const playStateChanged = prev.playing !== isPlaying;
    const rateChanged = Math.abs(prev.rate - rate) > 0.01;

    if (trackChanged || !isPlaying || playStateChanged) {
      clockRef.current = {
        trackKey: activeView.track_key,
        posSec: incoming,
        durSec,
        anchoredAtPerf: nowPerf,
        playing: isPlaying,
        rate,
        lastEmittedSec: incoming,
      };
      return;
    }

    // Continuous playback tick: compute current local estimate & apply jitter hysteresis
    const elapsedSec = Math.max(0, Math.min(15, (nowPerf - prev.anchoredAtPerf) / 1000));
    const localEst = prev.posSec + elapsedSec * prev.rate;
    const drift = incoming - localEst;

    let nextAnchor = localEst;
    let nextEmitted = prev.lastEmittedSec;
    if (drift > 0.35 || drift < -0.90) {
      // Genuine seek or major resync -> snap cleanly
      nextAnchor = incoming;
      nextEmitted = incoming;
    } else if (drift > 0.04) {
      // Slightly behind server -> pull forward smoothly
      nextAnchor = localEst + drift * 0.45;
    } else if (drift < -0.06) {
      // Slightly ahead of server -> gently damp without snapping backwards
      nextAnchor = Math.max(prev.lastEmittedSec, localEst + drift * 0.35);
    } else if (rateChanged) {
      nextAnchor = localEst;
    }

    clockRef.current = {
      trackKey: activeView.track_key,
      posSec: Math.max(0, nextAnchor),
      durSec,
      anchoredAtPerf: nowPerf,
      playing: true,
      rate,
      lastEmittedSec: Math.max(0, nextEmitted),
    };
  }, [
    useDemo,
    activeView?.track_key,
    activeView?.position_secs,
    activeView?.position_at_ms,
    activeView?.duration_secs,
    activeView?.status,
    activeView?.playback_rate,
  ]);

  const activeLineIdxRef = useRef(-1);
  const demoStartPerfRef = useRef(performance.now());
  const demoBeatSeqRef = useRef(0);
  const specBufRef = useRef<Uint8Array<ArrayBuffer>>(new Uint8Array(128));

  // Connect to pure-Rust `/ws/spectrum?source=...` when audio_reactive is enabled
  const latestSpecRef = useRef<SpectrumFrame | null>(null);
  useEffect(() => {
    if (useDemo || !effectCfg.audio_reactive || effectCfg.static_mode) {
      latestSpecRef.current = null;
      return;
    }
    let closed = false;
    let timer: number | null = null;
    let ws: WebSocket | null = null;
    const connect = () => {
      if (closed) return;
      const proto = window.location.protocol === "https:" ? "wss:" : "ws:";
      const host = window.location.host || "127.0.0.1:29580";
      ws = new WebSocket(`${proto}//${host}/ws/spectrum?source=${encodeURIComponent(query.source)}`);
      ws.onmessage = (evt) => {
        try {
          latestSpecRef.current = JSON.parse(evt.data) as SpectrumFrame;
        } catch {
          // ignore
        }
      };
      ws.onclose = () => {
        latestSpecRef.current = null;
        if (!closed) timer = window.setTimeout(connect, 2000);
      };
    };
    connect();
    return () => {
      closed = true;
      if (timer) window.clearTimeout(timer);
      ws?.close();
    };
  }, [useDemo, effectCfg.audio_reactive, effectCfg.static_mode, query.source]);

  // 60fps master rAF loop (+ 50ms fallback interval under DWM/OBS throttling) driving clock,
  // active line, Rust 5-band audioSignals & beat pulses
  useEffect(() => {
    let rafId = 0;
    let lastTickPerf = performance.now();

    const advanceFrame = (nowPerf: number) => {
      lastTickPerf = nowPerf;
      let tSec = 0;
      let isPlaying = false;

      if (useDemo) {
        isPlaying = !effectCfg.static_mode;
        tSec = ((nowPerf - demoStartPerfRef.current) / 1000) % EFFECT_PREVIEW_DEMO_DURATION;
        // Gentle synthetic musical beat for preview mode
        if (effectCfg.audio_reactive && !effectCfg.static_mode) {
          const beatPhase = (tSec * 2.15) % 1; // ~129 BPM
          const pulse = Math.pow(Math.max(0, 1 - beatPhase * 3.2), 2);
          const curBeatCount = Math.floor(tSec * 2.15) + 1;
          const isDownbeat = curBeatCount % 4 === 0;
          const b = 0.25 + 0.65 * pulse;
          const lm = 0.22 + 0.45 * Math.sin(tSec * 3.1) ** 2;
          const m = 0.28 + 0.4 * Math.sin(tSec * 5.3) ** 2;
          const v = 0.35 + 0.45 * Math.sin(tSec * 4.2 + 0.7) ** 2;
          const tr = 0.18 + 0.42 * Math.sin(tSec * 7.4) ** 2;
          // Folia visualizers expect Web Audio AnalyserNode byte scale (0..255)
          audioPower.set((0.3 + 0.55 * pulse) * 255);
          bass.set(b * 255);
          lowMid.set(lm * 255);
          mid.set(m * 255);
          vocal.set(v * 255);
          treble.set(tr * 255);
          const buf = specBufRef.current;
          for (let i = 0; i < buf.length; i += 1) {
            const wave = Math.sin(tSec * 4 + i * 0.18) * 0.5 + 0.5;
            buf[i] = Math.round((0.18 + 0.72 * pulse * wave) * 255);
          }
          spectrum.set(buf);
          if (curBeatCount !== demoBeatSeqRef.current) {
            demoBeatSeqRef.current = curBeatCount;
          }
          pushFireflyRustBeatFrame(
            {
              active: true,
              bass: b,
              mid: m,
              vocal: v,
              treble: tr,
              beatPulse: pulse,
              downbeatPulse: isDownbeat ? pulse : pulse * 0.35,
              beatSeq: curBeatCount,
              downbeatSeq: Math.floor(curBeatCount / 4),
              vocalOnsetSeq: Math.floor(tSec * 3.5),
            },
            tSec,
            true,
            nowPerf,
          );
        }
      } else {
        const clk = clockRef.current;
        isPlaying = clk.playing;
        const elapsed = Math.max(0, Math.min(15, (nowPerf - clk.anchoredAtPerf) / 1000));
        const raw = clk.playing ? clk.posSec + elapsed * clk.rate : clk.posSec;
        const clamped = clk.durSec > 0 ? Math.min(clk.durSec, Math.max(0, raw)) : Math.max(0, raw);
        const mono = clk.playing ? Math.max(clk.lastEmittedSec, clamped) : clamped;
        clk.lastEmittedSec = mono;
        tSec = Math.max(0, mono + offsetSecRef.current);

        const spec = latestSpecRef.current;
        if (spec && spec.active && effectCfg.audio_reactive && !effectCfg.static_mode) {
          const rms255 = spec.rms ?? 0;
          const b255 = spec.bass ?? spec.bands[1] ?? 0;
          const lm255 = spec.low_mid ?? spec.bands[6] ?? 0;
          const m255 = spec.mid ?? spec.bands[12] ?? 0;
          const v255 = spec.vocal ?? spec.bands[18] ?? 0;
          const tr255 = spec.treble ?? spec.bands[26] ?? 0;
          // Folia visualizers expect Web Audio AnalyserNode byte scale (0..255)
          audioPower.set(rms255);
          bass.set(b255);
          lowMid.set(lm255);
          mid.set(m255);
          vocal.set(v255);
          treble.set(tr255);
          expand32BandsTo128(spec.bands, specBufRef.current);
          spectrum.set(specBufRef.current);
          pushFireflyRustBeatFrame(
            {
              active: true,
              bass: b255 / 255,
              mid: m255 / 255,
              vocal: v255 / 255,
              treble: tr255 / 255,
              beatPulse: (spec.beat_pulse ?? 0) / 255,
              downbeatPulse: (spec.downbeat_pulse ?? 0) / 255,
              beatSeq: spec.beat_seq ?? 0,
              downbeatSeq: spec.downbeat_seq ?? 0,
              vocalOnsetSeq: spec.vocal_onset_seq ?? 0,
            },
            tSec,
            isPlaying,
            nowPerf,
          );
        } else {
          // Smoothly decay signals to zero when idle / silent / disabled
          audioPower.set(audioPower.get() * 0.85);
          bass.set(bass.get() * 0.85);
          lowMid.set(lowMid.get() * 0.85);
          mid.set(mid.get() * 0.85);
          vocal.set(vocal.get() * 0.85);
          treble.set(treble.get() * 0.85);
          pushFireflyRustBeatFrame(
            {
              active: false,
              bass: 0,
              mid: 0,
              vocal: 0,
              treble: 0,
              beatPulse: 0,
              downbeatPulse: 0,
              beatSeq: spec?.beat_seq ?? 0,
              downbeatSeq: spec?.downbeat_seq ?? 0,
              vocalOnsetSeq: spec?.vocal_onset_seq ?? 0,
            },
            tSec,
            false,
            nowPerf,
          );
        }
      }

      sharedCurrentTime.set(tSec);
      lyricCurrentTime.set(tSec);

      const lines = linesRef.current;
      const idx = lines.length > 0 ? findLatestActiveLineIndex(lines, tSec) : -1;
      if (idx !== activeLineIdxRef.current) {
        activeLineIdxRef.current = idx;
        setCurrentLineIndex(idx);
      }
    };

    const step = (nowPerf: number) => {
      advanceFrame(nowPerf);
      rafId = window.requestAnimationFrame(step);
    };

    rafId = window.requestAnimationFrame(step);
    const fallbackTimer = window.setInterval(() => {
      const now = performance.now();
      if (now - lastTickPerf > 90) {
        advanceFrame(now);
      }
    }, 50);

    return () => {
      window.cancelAnimationFrame(rafId);
      window.clearInterval(fallbackTimer);
    };
  }, [useDemo, effectCfg.audio_reactive, effectCfg.static_mode]);

  const baseTheme: Theme = useMemo(() => {
    if (effectCfg.color_mode === "custom") return buildCustomEffectTheme(effectCfg);
    return effectCfg.is_daylight ? builtinDualTheme.light : builtinDualTheme.dark;
  }, [effectCfg, builtinDualTheme]);

  const { visualizerTheme, visualizerSubtitleTheme } = useMemo(() => {
    const requested = (effectCfg.font_family || "").trim();
    const matchedMeta = resolvedFontMeta.requested === requested;
    const primaryFont = matchedMeta ? resolvedFontMeta.primary : requested || null;
    const fallbackFonts =
      matchedMeta && resolvedFontMeta.fallbacks.length > 0
        ? resolvedFontMeta.fallbacks
        : undefined;
    return buildVisualizerTheme({
      appStyle: {},
      theme: baseTheme,
      lyricsFontStyle: baseTheme.fontStyle,
      lyricsFontWeight: effectCfg.font_weight,
      lyricsCustomFontFamily: primaryFont,
      lyricsFontFallbackFamilies: fallbackFonts,
      subtitleFontInheritsLyrics: true,
      visualizerMode: effectCfg.mode as VisualizerMode,
    });
  }, [baseTheme, effectCfg.font_family, effectCfg.font_weight, effectCfg.mode, resolvedFontMeta]);

  const backgroundConfig: VisualizerBackgroundConfig = useMemo(
    () => ({
      mode: (effectCfg.background_mode || "latent") as VisualizerBackgroundMode,
      transparent: effectCfg.transparent,
      common: {
        useCoverColorBg: effectCfg.color_mode !== "custom",
        opacity: 1,
        disableGeometricBackground: false,
        disableVignette: false,
      },
    }),
    [effectCfg.background_mode, effectCfg.transparent, effectCfg.color_mode],
  );

  const renderQuality: LyricRenderQuality = useMemo(
    () => ({
      scale: snapRenderScale(effectCfg.render_scale),
      antialias: (effectCfg.antialias === "on" || effectCfg.antialias === "off"
        ? effectCfg.antialias
        : "auto") as LyricAntialias,
    }),
    [effectCfg.render_scale, effectCfg.antialias],
  );

  // Merge per-mode quick tuning overrides from `effectCfg.mode_tunings` with Folia defaults
  const classicTuning = useMemo<ClassicTuning>(() => {
    const raw = effectCfg.mode_tunings?.classic;
    return raw && typeof raw === "object"
      ? { ...DEFAULT_CLASSIC_TUNING, ...(raw as Partial<ClassicTuning>) }
      : DEFAULT_CLASSIC_TUNING;
  }, [effectCfg.mode_tunings?.classic]);

  const partitaTuning = useMemo<PartitaTuning>(() => {
    const raw = effectCfg.mode_tunings?.partita;
    return raw && typeof raw === "object"
      ? { ...DEFAULT_PARTITA_TUNING, ...(raw as Partial<PartitaTuning>) }
      : DEFAULT_PARTITA_TUNING;
  }, [effectCfg.mode_tunings?.partita]);

  const sonnetTuning = useMemo<SonnetTuning>(() => {
    const raw = effectCfg.mode_tunings?.sonnet;
    return raw && typeof raw === "object"
      ? { ...DEFAULT_SONNET_TUNING, ...(raw as Partial<SonnetTuning>) }
      : DEFAULT_SONNET_TUNING;
  }, [effectCfg.mode_tunings?.sonnet]);

  const temperaTuning = useMemo<TemperaTuning>(() => {
    const raw = effectCfg.mode_tunings?.tempera;
    return raw && typeof raw === "object"
      ? { ...DEFAULT_TEMPERA_TUNING, ...(raw as Partial<TemperaTuning>) }
      : DEFAULT_TEMPERA_TUNING;
  }, [effectCfg.mode_tunings?.tempera]);

  const lumiereTuning = useMemo<LumiereTuning>(() => {
    const raw = effectCfg.mode_tunings?.lumiere;
    return raw && typeof raw === "object"
      ? { ...DEFAULT_LUMIERE_TUNING, ...(raw as Partial<LumiereTuning>) }
      : DEFAULT_LUMIERE_TUNING;
  }, [effectCfg.mode_tunings?.lumiere]);

  const dioramaTuning = useMemo<DioramaTuning>(() => {
    const raw = effectCfg.mode_tunings?.diorama;
    return raw && typeof raw === "object"
      ? { ...DEFAULT_DIORAMA_TUNING, ...(raw as Partial<DioramaTuning>) }
      : DEFAULT_DIORAMA_TUNING;
  }, [effectCfg.mode_tunings?.diorama]);

  const isIdleHidden = !useDemo && (!activeView || activeView.status === "idle");
  const isModMode = effectCfg.mode.startsWith("mod:");
  const waitingForMod = isModMode && !hasVisualizerMode(effectCfg.mode) && !modsHost.ready;
  const effectiveMode: VisualizerMode =
    isModMode && !hasVisualizerMode(effectCfg.mode)
      ? ("classic" as VisualizerMode)
      : (effectCfg.mode as VisualizerMode);
  const paused = useDemo ? effectCfg.static_mode : activeView?.status !== "playing";
  const songTitle = useDemo ? EFFECT_PREVIEW_DEMO_LYRICS.title ?? null : activeView?.title ?? null;
  const songArtist = useDemo ? EFFECT_PREVIEW_DEMO_LYRICS.artist ?? null : activeView?.artist ?? null;
  const durationSec = useDemo ? EFFECT_PREVIEW_DEMO_DURATION : activeView?.duration_secs ?? 0;

  const subtitleOverlayLayout: SubtitleOverlayLayout =
    effectCfg.subtitle_content_mode === "romanization"
      ? "romanization"
      : effectCfg.subtitle_content_mode === "both"
      ? "translation+romanization"
      : effectCfg.subtitle_content_mode === "none"
      ? "translation|only"
      : "translation";

  return (
    <div
      className="relative h-full w-full overflow-hidden select-none"
      style={{
        backgroundColor: effectCfg.transparent ? "transparent" : visualizerTheme.backgroundColor,
        color: visualizerTheme.primaryColor,
      }}
    >
      {!isIdleHidden && !waitingForMod && (
        <EffectErrorBoundary mode={effectiveMode} trackKey={trackKey}>
          <LyricRenderQualityGlobalContext.Provider value={renderQuality}>
            <VisualizerRenderer
              mode={effectiveMode}
              visualizerTunings={effectCfg.mode_tunings}
              classicTuning={classicTuning}
              partitaTuning={partitaTuning}
              sonnetTuning={sonnetTuning}
              temperaTuning={temperaTuning}
              lumiereTuning={lumiereTuning}
              dioramaTuning={dioramaTuning}
              currentTime={lyricCurrentTime}
              duration={durationSec}
              currentLineIndex={currentLineIndex}
              lines={lyricData?.lines ?? NO_LYRIC_LINES}
              theme={visualizerTheme}
              subtitleTheme={visualizerSubtitleTheme}
              isDaylight={effectCfg.is_daylight}
              audioPower={audioPower}
              audioBands={audioBands}
              songTitle={songTitle}
              songArtist={songArtist}
              coverUrl={coverUrl}
              showText={true}
              seed={trackKey || "firefly-effect-stage"}
              paused={paused}
              staticMode={effectCfg.static_mode}
              visualizerOpacity={effectCfg.opacity}
              background={backgroundConfig}
              lyricsFontScale={effectCfg.lyrics_font_scale}
              subtitleFontScale={effectCfg.subtitle_font_scale}
              subtitleOverlayBackground={effectCfg.subtitle_overlay_background}
              subtitleUpcomingLyricsBlur={true}
              subtitleOverlayOpacity={0.78}
              showHarmonySubtitle={true}
              harmonySubtitleBackground={false}
              hideTranslationSubtitle={effectCfg.subtitle_content_mode === "none"}
              showSubtitleTranslation={effectCfg.subtitle_content_mode !== "none"}
              subtitleContentMode={effectCfg.subtitle_content_mode as SubtitleContentMode}
              subtitleOverlayLayout={subtitleOverlayLayout}
              isPlayerChromeHidden={true}
            />
          </LyricRenderQualityGlobalContext.Provider>
        </EffectErrorBoundary>
      )}
      {!isIdleHidden && effectCfg.show_now_playing_card && songTitle && (
        <div
          className="pointer-events-none absolute left-5 top-5 z-30 flex max-w-[min(86%,24rem)] items-center gap-3 rounded-2xl border px-3.5 py-2.5 backdrop-blur-md"
          style={{
            fontFamily: resolveThemeFontStack(visualizerTheme),
            borderColor: `${visualizerTheme.accentColor}40`,
            backgroundColor: effectCfg.is_daylight
              ? "rgba(255,255,255,0.78)"
              : "rgba(9,13,26,0.72)",
            color: visualizerTheme.primaryColor,
            boxShadow: "0 8px 28px rgba(0,0,0,0.35)",
          }}
        >
          {coverUrl && (
            <img
              src={coverUrl}
              alt=""
              className="h-10 w-10 shrink-0 rounded-lg object-cover shadow"
            />
          )}
          <div className="min-w-0">
            <div className="truncate text-sm font-semibold leading-tight">{songTitle}</div>
            {songArtist && (
              <div className="mt-0.5 truncate text-xs opacity-75">{songArtist}</div>
            )}
          </div>
        </div>
      )}
    </div>
  );
};

export default EffectStageApp;
