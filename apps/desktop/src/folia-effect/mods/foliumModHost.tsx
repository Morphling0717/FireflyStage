import React, { useEffect, useMemo, useRef, useState } from "react";
import type {
  EffectModInfo,
  FoliumModVisualizerDescriptor,
  FoliumSettingField,
  FoliumSettingLocalized,
} from "../../types";
import type { Line, SubtitleContentMode, Theme, VisualizerMode } from "../vendor/types";
import { defineVisualizer, type VisualizerSharedProps } from "../vendor/components/visualizer/definition";
import {
  appendVisualizerEntry,
  removeVisualizerEntry,
} from "../vendor/components/visualizer/registry";
import VisualizerShell from "../vendor/components/visualizer/VisualizerShell";
import VisualizerSubtitleOverlay from "../vendor/components/visualizer/VisualizerSubtitleOverlay";
import {
  resolveThemeFontStack,
  resolveThemeFontWeight,
  resolveThemeTranslationFontStack,
} from "../vendor/utils/fontStacks";
import { resolveSingleTrackSubtitleMode } from "../vendor/utils/lyrics/alternateText";

/** Raw visualizer definition passed by third-party mods to `folium.registries.visualizers.register(def)`. */
export interface FoliumVisualizerModDef {
  id: string;
  label?: FoliumSettingLocalized;
  order?: number;
  settings?: FoliumSettingField[];
  hostLayers?: {
    background?: boolean;
    subtitleOverlay?: boolean;
  };
  mount: (container: HTMLElement, ctx: FoliumRuntimeStageContext) => void | (() => void);
}

interface FoliumRuntimeTheme extends Theme {
  isDaylight: boolean;
}

interface FoliumRuntimeDisplay {
  showText: boolean;
  lyricsFontScale: number;
  subtitleFontScale: number;
  subtitleOverlayOpacity: number;
  subtitleOverlayBackground: boolean;
  subtitleUpcomingLyricsBlur: boolean;
  showHarmonySubtitle: boolean;
  harmonySubtitleBackground: boolean;
  showSubtitleTranslation: boolean;
  hideTranslationSubtitle: boolean;
  subtitleContentMode: "translation" | "romanization" | "none";
  isPlayerChromeHidden: boolean;
  isPanelOpen: boolean;
  visualizerOpacity: number;
}

interface FoliumRuntimeAudio {
  getPower: () => number;
  getBands: () => {
    bass: number;
    lowMid: number;
    mid: number;
    vocal: number;
    treble: number;
  };
  getSpectrum: () => Uint8Array | null;
}

interface FoliumRuntimeStageContext {
  readonly lines: readonly {
    readonly fullText: string;
    readonly startTime: number;
    readonly endTime: number;
    readonly words: readonly {
      readonly text: string;
      readonly startTime: number;
      readonly endTime: number;
    }[];
    readonly translation?: string;
    readonly romanization?: string;
  }[];
  readonly song: { readonly title: string; readonly artist: string; readonly album: string };
  readonly staticMode: boolean;
  readonly staticLineIndex: number | null;
  readonly seed: string | null;
  readonly isPreview: boolean;
  readonly lyricTime: {
    get: () => number;
    on: (listener: (seconds: number) => void) => () => void;
  };
  getDuration: () => number;
  getLineIndex: () => number;
  isPaused: () => boolean;
  getTheme: () => FoliumRuntimeTheme;
  getSubtitleTheme: () => FoliumRuntimeTheme;
  getCoverUrl: () => string | null;
  getDisplay: () => FoliumRuntimeDisplay;
  getSettings: () => Record<string, unknown>;
  getSurface: () => { transparent: boolean; hostBackground: boolean };
  getLayout: () => {
    width: number;
    height: number;
    aspect: number;
    isPortrait: boolean;
    safeArea: { x: number; y: number; width: number; height: number };
  } | null;
  audio: FoliumRuntimeAudio;
  onFrame: (fn: (dtSeconds: number) => void) => () => void;
  onLyricTime: (fn: (seconds: number) => void) => () => void;
  onChange: (fn: () => void) => () => void;
  onResize: (fn: (size: { width: number; height: number }) => void) => () => void;
  every: (intervalMs: number, fn: () => void) => () => void;
  onDispose: (fn: () => void) => () => void;
}

export function resolveLocalizedModText(
  value: FoliumSettingLocalized | undefined | null,
  fallback: string,
): string {
  if (!value) return fallback;
  if (typeof value === "string") return value.trim() || fallback;
  if (typeof value === "object") {
    const preferred =
      value["zh-CN"] ?? value["zh"] ?? value["zh-Hans"] ?? value["en"] ?? Object.values(value)[0];
    if (typeof preferred === "string" && preferred.trim()) {
      return preferred.trim();
    }
  }
  return fallback;
}

function normalizeAudio01(value: number | undefined): number {
  if (typeof value !== "number" || !Number.isFinite(value) || value <= 0) return 0;
  return Math.min(1, value / 255);
}

function projectFoliumLines(lines: readonly Line[]) {
  return Object.freeze(
    lines.map((line) => {
      const words = Object.freeze(
        (line.words ?? []).map((w) =>
          Object.freeze({
            text: w.text,
            startTime: w.startTime,
            endTime: w.endTime,
          }),
        ),
      );
      return Object.freeze({
        fullText: line.fullText ?? words.map((w) => w.text).join(""),
        startTime: line.startTime,
        endTime: line.endTime,
        words,
        ...(line.translation ? { translation: line.translation } : {}),
        ...(line.romanization ? { romanization: line.romanization } : {}),
      });
    }),
  );
}

function buildDisplaySnapshot(props: VisualizerSharedProps): FoliumRuntimeDisplay {
  const showSubtitleTranslation = props.showSubtitleTranslation ?? true;
  const rawContentMode: SubtitleContentMode =
    props.subtitleContentMode ?? (showSubtitleTranslation ? "translation" : "none");
  return Object.freeze({
    showText: props.showText ?? true,
    lyricsFontScale: props.lyricsFontScale ?? 1,
    subtitleFontScale: props.subtitleFontScale ?? 1,
    subtitleOverlayOpacity: props.subtitleOverlayOpacity ?? 0.6,
    subtitleOverlayBackground: props.subtitleOverlayBackground ?? true,
    subtitleUpcomingLyricsBlur: props.subtitleUpcomingLyricsBlur ?? true,
    showHarmonySubtitle: props.showHarmonySubtitle ?? true,
    harmonySubtitleBackground: props.harmonySubtitleBackground ?? true,
    showSubtitleTranslation,
    hideTranslationSubtitle: props.hideTranslationSubtitle ?? false,
    subtitleContentMode: resolveSingleTrackSubtitleMode(rawContentMode),
    isPlayerChromeHidden: props.isPlayerChromeHidden ?? true,
    isPanelOpen: props.isPanelOpen ?? false,
    visualizerOpacity: props.visualizerOpacity ?? 1,
  });
}

interface FoliumModVisualizerViewProps {
  def: FoliumVisualizerModDef;
  mode: string;
  modId: string;
  defaultSettings: Record<string, unknown>;
  sharedProps: VisualizerSharedProps;
}

const FoliumModVisualizerView: React.FC<FoliumModVisualizerViewProps> = ({
  def,
  mode,
  modId,
  defaultSettings,
  sharedProps,
}) => {
  const containerRef = useRef<HTMLDivElement | null>(null);
  const propsRef = useRef<VisualizerSharedProps>(sharedProps);
  propsRef.current = sharedProps;

  const [mountError, setMountError] = useState<string | null>(null);
  const changeListenersRef = useRef<Set<() => void>>(new Set());

  const mergedSettings = useMemo(() => {
    const bundle = sharedProps.visualizerTunings as
      | Record<string, Record<string, unknown> | undefined>
      | undefined;
    const override = bundle?.[mode];
    if (!override || typeof override !== "object") {
      return defaultSettings;
    }
    return { ...defaultSettings, ...override };
  }, [defaultSettings, mode, sharedProps.visualizerTunings]);

  const settingsRef = useRef<Record<string, unknown>>(mergedSettings);
  settingsRef.current = mergedSettings;

  const displaySnapshot = useMemo(
    () => buildDisplaySnapshot(sharedProps),
    [
      sharedProps.showText,
      sharedProps.lyricsFontScale,
      sharedProps.subtitleFontScale,
      sharedProps.subtitleOverlayOpacity,
      sharedProps.subtitleOverlayBackground,
      sharedProps.subtitleUpcomingLyricsBlur,
      sharedProps.showHarmonySubtitle,
      sharedProps.harmonySubtitleBackground,
      sharedProps.showSubtitleTranslation,
      sharedProps.hideTranslationSubtitle,
      sharedProps.subtitleContentMode,
      sharedProps.isPlayerChromeHidden,
      sharedProps.isPanelOpen,
      sharedProps.visualizerOpacity,
    ],
  );
  const displayRef = useRef<FoliumRuntimeDisplay>(displaySnapshot);
  displayRef.current = displaySnapshot;

  const isTransparent = Boolean(sharedProps.background?.transparent);

  // Mount & dispose the mod visualizer whenever song/lines/staticMode/seed identity changes
  useEffect(() => {
    const container = containerRef.current;
    if (!container) return;

    setMountError(null);
    let disposed = false;
    const frameCallbacks = new Set<(dt: number) => void>();
    const changeCallbacks = changeListenersRef.current;
    changeCallbacks.clear();
    const disposeCallbacks: Array<() => void> = [];
    const intervals = new Set<number>();
    const unsubs: Array<() => void> = [];
    let resizeObserver: ResizeObserver | null = null;
    const resizeCallbacks = new Set<(size: { width: number; height: number }) => void>();

    let rafId: number | null = null;
    let lastRafMs = performance.now();

    const startRafIfNeeded = () => {
      if (rafId !== null || disposed || frameCallbacks.size === 0) return;
      lastRafMs = performance.now();
      const loop = (now: number) => {
        if (disposed || frameCallbacks.size === 0) {
          rafId = null;
          return;
        }
        const dt = Math.min(0.25, Math.max(0, (now - lastRafMs) / 1000));
        lastRafMs = now;
        for (const fn of Array.from(frameCallbacks)) {
          try {
            fn(dt);
          } catch (err) {
            console.error(`[FoliumMod:${modId}] onFrame error`, err);
          }
        }
        rafId = window.requestAnimationFrame(loop);
      };
      rafId = window.requestAnimationFrame(loop);
    };

    const cachedTheme = {
      src: null as Theme | null,
      day: false,
      val: Object.freeze({ ...propsRef.current.theme, isDaylight: Boolean(propsRef.current.isDaylight) }),
    };
    const readTheme = (t: Theme, isDay: boolean): FoliumRuntimeTheme => {
      if (cachedTheme.src !== t || cachedTheme.day !== isDay) {
        cachedTheme.src = t;
        cachedTheme.day = isDay;
        cachedTheme.val = Object.freeze({ ...t, isDaylight: isDay });
      }
      return cachedTheme.val;
    };

    const cachedSubTheme = {
      src: null as Theme | null,
      day: false,
      val: Object.freeze({
        ...(propsRef.current.subtitleTheme ?? propsRef.current.theme),
        isDaylight: Boolean(propsRef.current.isDaylight),
      }),
    };
    const readSubtitleTheme = (t: Theme, isDay: boolean): FoliumRuntimeTheme => {
      if (cachedSubTheme.src !== t || cachedSubTheme.day !== isDay) {
        cachedSubTheme.src = t;
        cachedSubTheme.day = isDay;
        cachedSubTheme.val = Object.freeze({ ...t, isDaylight: isDay });
      }
      return cachedSubTheme.val;
    };

    const bandsOut = { bass: 0, lowMid: 0, mid: 0, vocal: 0, treble: 0 };
    const audio: FoliumRuntimeAudio = Object.freeze({
      getPower: () => normalizeAudio01(propsRef.current.audioPower?.get()),
      getBands: () => {
        const b = propsRef.current.audioBands;
        bandsOut.bass = normalizeAudio01(b?.bass?.get());
        bandsOut.lowMid = normalizeAudio01(b?.lowMid?.get());
        bandsOut.mid = normalizeAudio01(b?.mid?.get());
        bandsOut.vocal = normalizeAudio01(b?.vocal?.get());
        bandsOut.treble = normalizeAudio01(b?.treble?.get());
        return bandsOut;
      },
      getSpectrum: () => {
        const s = propsRef.current.audioBands?.spectrum?.get();
        return s && s.length > 0 ? s : null;
      },
    });

    const ctx: FoliumRuntimeStageContext = Object.freeze({
      lines: projectFoliumLines(propsRef.current.lines),
      song: Object.freeze({
        title: propsRef.current.songTitle ?? "",
        artist: propsRef.current.songArtist ?? "",
        album: "",
      }),
      staticMode: Boolean(propsRef.current.staticMode),
      staticLineIndex: propsRef.current.staticMode ? propsRef.current.currentLineIndex : null,
      seed: propsRef.current.seed != null ? String(propsRef.current.seed) : null,
      isPreview: Boolean(propsRef.current.isPreviewMode),
      lyricTime: Object.freeze({
        get: () => propsRef.current.currentTime.get(),
        on: (listener: (seconds: number) => void) => {
          const safe = (v: number) => {
            try {
              listener(v);
            } catch (err) {
              console.error(`[FoliumMod:${modId}] lyricTime.on error`, err);
            }
          };
          const off = propsRef.current.currentTime.on("change", safe);
          unsubs.push(off);
          return off;
        },
      }),
      getDuration: () => propsRef.current.duration ?? 0,
      getLineIndex: () => propsRef.current.currentLineIndex,
      isPaused: () => Boolean(propsRef.current.paused),
      getTheme: () => readTheme(propsRef.current.theme, Boolean(propsRef.current.isDaylight)),
      getSubtitleTheme: () =>
        readSubtitleTheme(
          propsRef.current.subtitleTheme ?? propsRef.current.theme,
          Boolean(propsRef.current.isDaylight),
        ),
      getCoverUrl: () => propsRef.current.coverUrl ?? null,
      getDisplay: () => displayRef.current,
      getSettings: () => settingsRef.current,
      getSurface: () => {
        const trans = Boolean(propsRef.current.background?.transparent);
        return { transparent: trans, hostBackground: !trans };
      },
      getLayout: () => {
        const w = Math.max(1, container.clientWidth || window.innerWidth || 1920);
        const h = Math.max(1, container.clientHeight || window.innerHeight || 1080);
        const padX = Math.round(Math.max(24, w * 0.05));
        const padY = Math.round(Math.max(24, h * 0.06));
        return {
          width: w,
          height: h,
          aspect: w / h,
          isPortrait: h > w,
          safeArea: {
            x: padX,
            y: padY,
            width: Math.max(1, w - padX * 2),
            height: Math.max(1, h - padY * 2),
          },
        };
      },
      audio,
      onFrame: (fn: (dtSeconds: number) => void) => {
        if (disposed || typeof fn !== "function") return () => {};
        frameCallbacks.add(fn);
        startRafIfNeeded();
        return () => {
          frameCallbacks.delete(fn);
        };
      },
      onLyricTime: (fn: (seconds: number) => void) => {
        if (disposed || typeof fn !== "function") return () => {};
        return ctx.lyricTime.on(fn);
      },
      onChange: (fn: () => void) => {
        if (disposed || typeof fn !== "function") return () => {};
        changeCallbacks.add(fn);
        return () => {
          changeCallbacks.delete(fn);
        };
      },
      onResize: (fn: (size: { width: number; height: number }) => void) => {
        if (disposed || typeof fn !== "function") return () => {};
        resizeCallbacks.add(fn);
        // Immediately notify subscriber of current container dimensions
        try {
          fn({
            width: Math.max(1, Math.round(container.clientWidth || window.innerWidth || 1)),
            height: Math.max(1, Math.round(container.clientHeight || window.innerHeight || 1)),
          });
        } catch (err) {
          console.error(`[FoliumMod:${modId}] initial onResize error`, err);
        }
        if (!resizeObserver && typeof ResizeObserver !== "undefined") {
          resizeObserver = new ResizeObserver((entries) => {
            const rect = entries[0]?.contentRect;
            const size = {
              width: Math.max(1, Math.round(rect?.width ?? container.clientWidth)),
              height: Math.max(1, Math.round(rect?.height ?? container.clientHeight)),
            };
            for (const cb of Array.from(resizeCallbacks)) {
              try {
                cb(size);
              } catch (err) {
                console.error(`[FoliumMod:${modId}] onResize error`, err);
              }
            }
          });
          resizeObserver.observe(container);
        }
        return () => {
          resizeCallbacks.delete(fn);
          if (resizeCallbacks.size === 0 && resizeObserver) {
            resizeObserver.disconnect();
            resizeObserver = null;
          }
        };
      },
      every: (intervalMs: number, fn: () => void) => {
        if (disposed || typeof fn !== "function") return () => {};
        const clamped = Math.max(16, Number.isFinite(intervalMs) ? intervalMs : 1000);
        const id = window.setInterval(() => {
          if (disposed) return;
          try {
            fn();
          } catch (err) {
            console.error(`[FoliumMod:${modId}] every() error`, err);
          }
        }, clamped);
        intervals.add(id);
        return () => {
          window.clearInterval(id);
          intervals.delete(id);
        };
      },
      onDispose: (fn: () => void) => {
        if (typeof fn === "function") disposeCallbacks.push(fn);
        return () => {
          const idx = disposeCallbacks.indexOf(fn);
          if (idx >= 0) disposeCallbacks.splice(idx, 1);
        };
      },
    });

    let returnedCleanup: void | (() => void);
    try {
      returnedCleanup = def.mount(container, ctx);
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err);
      console.error(`[FoliumMod:${modId}] mount failed`, err);
      setMountError(msg);
    }

    return () => {
      disposed = true;
      if (rafId !== null) {
        window.cancelAnimationFrame(rafId);
        rafId = null;
      }
      frameCallbacks.clear();
      changeCallbacks.clear();
      resizeCallbacks.clear();
      resizeObserver?.disconnect();
      resizeObserver = null;
      for (const id of intervals) window.clearInterval(id);
      intervals.clear();
      for (const off of unsubs) {
        try {
          off();
        } catch {
          // ignore
        }
      }
      if (typeof returnedCleanup === "function") {
        try {
          returnedCleanup();
        } catch (err) {
          console.error(`[FoliumMod:${modId}] cleanup error`, err);
        }
      }
      for (const fn of disposeCallbacks.reverse()) {
        try {
          fn();
        } catch (err) {
          console.error(`[FoliumMod:${modId}] onDispose error`, err);
        }
      }
      container.replaceChildren();
    };
    // Re-mount ONLY when track / lyric / static identity changes (per Folium stageContext contract)
  }, [
    def,
    modId,
    sharedProps.lines,
    sharedProps.songTitle,
    sharedProps.songArtist,
    sharedProps.staticMode,
    sharedProps.seed,
    sharedProps.isPreviewMode,
    sharedProps.currentTime,
  ]);

  // Notify live `ctx.onChange` subscribers without remounting the mod
  const firstChangeRef = useRef(true);
  useEffect(() => {
    if (firstChangeRef.current) {
      firstChangeRef.current = false;
      return;
    }
    for (const fn of Array.from(changeListenersRef.current)) {
      try {
        fn();
      } catch (err) {
        console.error(`[FoliumMod:${modId}] onChange error`, err);
      }
    }
  }, [
    modId,
    sharedProps.currentLineIndex,
    sharedProps.paused,
    sharedProps.theme,
    sharedProps.isDaylight,
    sharedProps.subtitleTheme,
    sharedProps.coverUrl,
    sharedProps.duration,
    displaySnapshot,
    isTransparent,
    mergedSettings,
  ]);

  const activeLine =
    sharedProps.currentLineIndex >= 0 && sharedProps.currentLineIndex < sharedProps.lines.length
      ? sharedProps.lines[sharedProps.currentLineIndex]
      : null;
  const nextLines =
    sharedProps.currentLineIndex >= 0
      ? sharedProps.lines.slice(sharedProps.currentLineIndex + 1, sharedProps.currentLineIndex + 3)
      : sharedProps.lines.slice(0, 2);

  return (
    <VisualizerShell
      theme={sharedProps.theme}
      audioPower={sharedProps.audioPower}
      audioBands={sharedProps.audioBands}
      sharedProps={sharedProps}
      renderBackground={def.hostLayers?.background !== false}
    >
      <div
        ref={containerRef}
        className="absolute inset-0 h-full w-full overflow-hidden"
        style={{ pointerEvents: "none" }}
      />
      {mountError && (
        <div className="relative z-20 rounded-xl border border-amber-400/30 bg-black/70 px-4 py-2 text-xs text-amber-200">
          特效模组「{modId}」运行异常：{mountError}
        </div>
      )}
      {def.hostLayers?.subtitleOverlay !== false && (
        <VisualizerSubtitleOverlay
          showText={sharedProps.showText ?? true}
          activeLine={activeLine}
          recentCompletedLine={null}
          nextLines={nextLines}
          theme={sharedProps.theme}
          subtitleTheme={sharedProps.subtitleTheme}
          translationFontSize="clamp(0.9rem, 2.4vmin, 1.35rem)"
          upcomingFontSize="clamp(0.78rem, 1.85vmin, 1.05rem)"
          subtitleFontScale={sharedProps.subtitleFontScale}
          subtitleOverlayOpacity={sharedProps.subtitleOverlayOpacity}
          subtitleOverlayBackground={sharedProps.subtitleOverlayBackground}
          subtitleUpcomingLyricsBlur={sharedProps.subtitleUpcomingLyricsBlur}
          isPlayerChromeHidden={sharedProps.isPlayerChromeHidden}
          hideTranslationSubtitle={sharedProps.hideTranslationSubtitle}
          subtitleOverlayLayout={sharedProps.subtitleOverlayLayout}
        />
      )}
    </VisualizerShell>
  );
};

// ============================================================================
// Global Mod Loader & Sync Manager (runs ONLY inside /effect.html bundle)
// ============================================================================

const loadedModRevisions = new Map<string, number>();
const modesByModId = new Map<string, string[]>();
const modDisposersById = new Map<string, () => void>();
const descriptorsByMode = new Map<string, FoliumModVisualizerDescriptor>();
const errorsByModId = new Map<string, string>();
let syncInFlight: Promise<void> | null = null;
let hostStateVersion = 0;
let hostReadyOnce = false;
const hostSubscribers = new Set<() => void>();

function notifyHostSubscribers() {
  hostStateVersion += 1;
  for (const fn of Array.from(hostSubscribers)) {
    fn();
  }
}

function unregisterMod(modId: string) {
  const disposer = modDisposersById.get(modId);
  if (disposer) {
    modDisposersById.delete(modId);
    try {
      disposer();
    } catch (err) {
      console.error(`[FoliumMod:${modId}] deactivate/dispose error`, err);
    }
  }
  const prevModes = modesByModId.get(modId) ?? [];
  for (const mode of prevModes) {
    removeVisualizerEntry(mode as VisualizerMode);
    descriptorsByMode.delete(mode);
  }
  modesByModId.delete(modId);
  loadedModRevisions.delete(modId);
  errorsByModId.delete(modId);
}

function createExperimentalStub() {
  return new Proxy(
    {},
    {
      get(_target, _prop) {
        return {
          register: () => () => {},
          on: () => () => {},
          emit: () => {},
        };
      },
    },
  );
}

async function loadSingleMod(mod: EffectModInfo): Promise<void> {
  unregisterMod(mod.id);
  const encodedClient = mod.client
    .split("/")
    .map((seg) => encodeURIComponent(seg))
    .join("/");
  const url = `/effects/${encodeURIComponent(mod.id)}/${encodedClient}?v=${mod.revision}`;

  const registeredModes: string[] = [];
  const foliumApi = Object.freeze({
    env: Object.freeze({
      context: "obs",
      host: "firefly-stage",
      version: "0.5.0",
    }),
    theme: Object.freeze({
      resolveFontStack: resolveThemeFontStack,
      resolveFontWeight: resolveThemeFontWeight,
      resolveTranslationFontStack: resolveThemeTranslationFontStack,
    }),
    registries: Object.freeze({
      visualizers: Object.freeze({
        register: (def: FoliumVisualizerModDef) => {
          if (!def || typeof def.id !== "string" || !def.id.trim() || typeof def.mount !== "function") {
            throw new Error("模组注册的 visualizer 缺少有效 id 或 mount() 函数");
          }
          const cleanVisId = def.id.trim();
          const mode = `mod:${mod.id}:${cleanVisId}`;
          const label = resolveLocalizedModText(def.label, mod.name || cleanVisId);
          const settings = Array.isArray(def.settings) ? def.settings : [];
          const defaultSettings: Record<string, unknown> = {};
          for (const field of settings) {
            if (field && typeof field.key === "string" && field.defaultValue !== undefined) {
              defaultSettings[field.key] = field.defaultValue;
            }
          }
          const order = typeof def.order === "number" && Number.isFinite(def.order) ? def.order : 400;
          removeVisualizerEntry(mode as VisualizerMode);
          appendVisualizerEntry(
            defineVisualizer({
              mode: mode as VisualizerMode,
              order,
              labelKey: `mod.${mode}`,
              labelFallback: label,
              previewSeed: mode,
              previewStartOffset: 0,
              background: def.hostLayers?.background === false ? false : undefined,
              render: (props) => (
                <FoliumModVisualizerView
                  def={def}
                  mode={mode}
                  modId={mod.id}
                  defaultSettings={defaultSettings}
                  sharedProps={props}
                />
              ),
            }),
          );
          registeredModes.push(mode);
          descriptorsByMode.set(mode, {
            mode,
            modId: mod.id,
            modName: mod.name || mod.id,
            visualizerId: cleanVisId,
            label,
            order,
            settings,
          });
          return () => {
            removeVisualizerEntry(mode as VisualizerMode);
            descriptorsByMode.delete(mode);
          };
        },
      }),
      backgrounds: Object.freeze({
        register: () => () => {},
      }),
      stageLayers: Object.freeze({
        register: () => () => {},
      }),
    }),
    experimental: createExperimentalStub(),
  });

  try {
    const modModule = (await import(/* @vite-ignore */ url)) as {
      default?: (api: typeof foliumApi) => unknown;
      activate?: (api: typeof foliumApi) => unknown;
      deactivate?: () => void;
    };
    const activate = modModule.default ?? modModule.activate;
    if (typeof activate !== "function") {
      throw new Error(`入口脚本 ${mod.client} 未导出 default activate(folium) 函数`);
    }
    const maybeCleanup = await activate(foliumApi);
    if (typeof maybeCleanup === "function") {
      modDisposersById.set(mod.id, maybeCleanup as () => void);
    } else if (typeof modModule.deactivate === "function") {
      modDisposersById.set(mod.id, modModule.deactivate);
    }
    modesByModId.set(mod.id, registeredModes);
    loadedModRevisions.set(mod.id, mod.revision);
    errorsByModId.delete(mod.id);
  } catch (err) {
    unregisterMod(mod.id);
    const msg = err instanceof Error ? err.message : String(err);
    console.error(`[FoliumMod:${mod.id}] load failed`, err);
    errorsByModId.set(mod.id, msg);
    // Do NOT cache failed revision permanently so transient load errors recover on next sync
  }
}

export async function syncFoliumMods(): Promise<void> {
  if (syncInFlight) return syncInFlight;
  syncInFlight = (async () => {
    try {
      const res = await fetch("/api/effects/mods", { cache: "no-store" });
      if (!res.ok) return;
      const mods = (await res.json()) as EffectModInfo[];
      const enabledById = new Map<string, EffectModInfo>();
      for (const m of mods) {
        if (m.enabled && !m.error) {
          enabledById.set(m.id, m);
        }
      }

      let changed = false;

      // Remove deleted / disabled / outdated mods
      for (const loadedId of Array.from(loadedModRevisions.keys())) {
        const cur = enabledById.get(loadedId);
        if (!cur || cur.revision !== loadedModRevisions.get(loadedId)) {
          unregisterMod(loadedId);
          changed = true;
        }
      }

      // Load newly enabled / updated mods
      for (const mod of enabledById.values()) {
        if (loadedModRevisions.get(mod.id) !== mod.revision) {
          await loadSingleMod(mod);
          changed = true;
        }
      }

      if (!hostReadyOnce) {
        hostReadyOnce = true;
        changed = true;
      }
      if (changed) {
        notifyHostSubscribers();
      }
    } catch (err) {
      console.warn("[FoliumModHost] sync failed", err);
      if (!hostReadyOnce) {
        hostReadyOnce = true;
        notifyHostSubscribers();
      }
    } finally {
      syncInFlight = null;
    }
  })();
  return syncInFlight;
}

export function getRegisteredFoliumVisualizers(): FoliumModVisualizerDescriptor[] {
  return Array.from(descriptorsByMode.values()).sort((a, b) => a.order - b.order);
}

export function getFoliumModRuntimeErrors(): Record<string, string> {
  const out: Record<string, string> = {};
  for (const [k, v] of errorsByModId.entries()) {
    out[k] = v;
  }
  return out;
}

export function useFoliumModHost(syncTrigger: unknown) {
  const [, setTick] = useState(hostStateVersion);

  useEffect(() => {
    const onUpdate = () => setTick(hostStateVersion);
    hostSubscribers.add(onUpdate);
    return () => {
      hostSubscribers.delete(onUpdate);
    };
  }, []);

  useEffect(() => {
    void syncFoliumMods();
  }, [syncTrigger]);

  return {
    ready: hostReadyOnce,
    version: hostStateVersion,
    descriptors: getRegisteredFoliumVisualizers(),
    errors: getFoliumModRuntimeErrors(),
  };
}
