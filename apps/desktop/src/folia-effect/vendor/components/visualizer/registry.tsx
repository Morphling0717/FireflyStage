import React from "react";
import type { VisualizerMode } from "../../types";
import { defineVisualizer, type VisualizerRegistryEntry } from "./definition";
import { fumeBackgroundConfig } from "./fume/backgroundConfig";
import { nebbiaBackgroundConfig, nebbiaShowsBackground } from "./nebbia/nebbiaBehind";
import hanabiTuning from "./hanabi/tuning";
import nebbiaTuning from "./nebbia/tuning";
import metaphorTuning from "./metaphor/tuning";
import machiTuning from "./machi/tuning";

export type {
  VisualizerRegistryEntry,
  VisualizerSettingsPanelProps,
  VisualizerSharedProps,
} from "./definition";

// Wave 1: DOM & Canvas 2D (10 modes)
const VisualizerClassic = React.lazy(() => import("./classic/Visualizer"));
const VisualizerPartita = React.lazy(() => import("./partita/VisualizerPartita"));
const VisualizerTilt = React.lazy(() => import("./tilt/VisualizerTilt"));
const VisualizerCladdagh = React.lazy(() => import("./claddagh/VisualizerCladdagh"));
const VisualizerCappella = React.lazy(() => import("./cappella/VisualizerCappella"));
const VisualizerStill = React.lazy(() => import("./still/VisualizerStill"));
const VisualizerCadenza = React.lazy(() => import("./cadenza/VisualizerCadenza"));
const VisualizerFume = React.lazy(() => import("./fume/VisualizerFume"));
const VisualizerMonet = React.lazy(() => import("./monet/VisualizerMonet"));
const VisualizerPendolo = React.lazy(() => import("./pendolo/VisualizerPendolo"));

// Wave 2: PixiJS 8 (4 modes), Raw WebGL (1 mode), Three.js / R3F 3D (3 modes)
const VisualizerSonnet = React.lazy(() => import("./sonnet/VisualizerSonnet"));
const VisualizerTempera = React.lazy(() => import("./tempera/VisualizerTempera"));
const VisualizerLumiere = React.lazy(() => import("./lumiere/VisualizerLumiere"));
const VisualizerHanabi = React.lazy(() => import("./hanabi/VisualizerHanabi"));
const VisualizerNebbia = React.lazy(() => import("./nebbia/VisualizerNebbia"));
const VisualizerMetaphor = React.lazy(() => import("./metaphor/VisualizerMetaphor"));
const VisualizerMachi = React.lazy(() => import("./machi/VisualizerMachi"));
const VisualizerDiorama = React.lazy(() => import("./diorama/VisualizerDiorama"));

export const DEFAULT_VISUALIZER_MODE: VisualizerMode = "fume";

/**
 * Safely materialize a complete tuning object from partial user overrides in `visualizerTunings`.
 * Falls back to `adapter.defaults` when no override is present (preserving reference stability).
 */
function readNormalizedTuning<T>(
  adapter: { mode: string; defaults: T; storage?: { read: (stored: unknown) => T } },
  bundle: unknown,
): T {
  const raw = (bundle as Record<string, unknown> | undefined)?.[adapter.mode];
  if (!raw || typeof raw !== "object" || Object.keys(raw as Record<string, unknown>).length === 0) {
    return adapter.defaults;
  }
  if (adapter.storage?.read) {
    try {
      return adapter.storage.read(raw);
    } catch {
      return adapter.defaults;
    }
  }
  return { ...adapter.defaults, ...(raw as Partial<T>) };
}

const BUILTIN_ENTRIES: VisualizerRegistryEntry[] = [
  defineVisualizer({
    mode: "sonnet",
    order: 10,
    labelKey: "ui.visualizerSonnet",
    labelFallback: "商籁",
    previewSeed: "sonnet",
    previewStartOffset: 0,
    usesWordSegmentation: true,
    render: (props) => <VisualizerSonnet {...props} />,
  }),
  defineVisualizer({
    mode: "tempera",
    order: 20,
    labelKey: "ui.visualizerTempera",
    labelFallback: "凝彩",
    previewSeed: "tempera",
    previewStartOffset: 0,
    render: (props) => <VisualizerTempera {...props} />,
  }),
  defineVisualizer({
    mode: "lumiere",
    order: 25,
    labelKey: "ui.visualizerLumiere",
    labelFallback: "绘光",
    previewSeed: "lumiere",
    previewStartOffset: 0,
    render: (props) => <VisualizerLumiere {...props} />,
  }),
  defineVisualizer({
    mode: "hanabi",
    order: 26,
    labelKey: "ui.visualizerHanabi",
    labelFallback: "花火",
    previewSeed: "hanabi",
    previewStartOffset: 0,
    render: (props) => (
      <VisualizerHanabi
        {...props}
        hanabiTuning={readNormalizedTuning(hanabiTuning, props.visualizerTunings)}
      />
    ),
  }),
  defineVisualizer({
    mode: "machi",
    order: 27,
    labelKey: "ui.visualizerMachi",
    labelFallback: "町景",
    previewSeed: "machi",
    previewStartOffset: 0,
    background: false,
    render: (props) => (
      <VisualizerMachi
        {...props}
        machiTuning={readNormalizedTuning(machiTuning, props.visualizerTunings)}
      />
    ),
  }),
  defineVisualizer({
    mode: "nebbia",
    order: 29,
    labelKey: "ui.visualizerNebbia",
    labelFallback: "雾笺",
    previewSeed: "nebbia",
    previewStartOffset: 0,
    background: nebbiaBackgroundConfig,
    showsBackground: nebbiaShowsBackground,
    render: (props) => (
      <VisualizerNebbia
        {...props}
        nebbiaTuning={readNormalizedTuning(nebbiaTuning, props.visualizerTunings)}
      />
    ),
  }),
  defineVisualizer({
    mode: "metaphor",
    order: 29.5,
    labelKey: "ui.visualizerMetaphor",
    labelFallback: "隐喻",
    previewSeed: "metaphor",
    previewStartOffset: 0,
    background: false,
    render: (props) => (
      <VisualizerMetaphor
        {...props}
        metaphorTuning={readNormalizedTuning(metaphorTuning, props.visualizerTunings)}
      />
    ),
  }),
  defineVisualizer({
    mode: "classic",
    order: 30,
    labelKey: "ui.visualizerClassic",
    labelFallback: "流光",
    previewSeed: "classic",
    previewStartOffset: 0,
    render: (props) => <VisualizerClassic {...props} />,
  }),
  defineVisualizer({
    mode: "cadenza",
    order: 40,
    labelKey: "ui.visualizerCadenza",
    labelFallback: "心象",
    previewSeed: "cadenza",
    previewStartOffset: 0,
    render: (props) => <VisualizerCadenza {...props} />,
  }),
  defineVisualizer({
    mode: "partita",
    order: 50,
    labelKey: "ui.visualizerPartita",
    labelFallback: "云阶",
    previewSeed: "partita",
    previewStartOffset: 0,
    render: (props) => <VisualizerPartita {...props} />,
  }),
  defineVisualizer({
    mode: "fume",
    order: 60,
    labelKey: "ui.visualizerFume",
    labelFallback: "浮名",
    previewSeed: "fume",
    previewStartOffset: 18.4,
    background: fumeBackgroundConfig,
    render: (props) => <VisualizerFume {...props} />,
  }),
  defineVisualizer({
    mode: "tilt",
    order: 70,
    labelKey: "ui.visualizerTilt",
    labelFallback: "倾诉",
    previewSeed: "tilt",
    previewStartOffset: 0,
    render: (props) => <VisualizerTilt {...props} />,
  }),
  defineVisualizer({
    mode: "claddagh",
    order: 80,
    labelKey: "ui.visualizerCladdagh",
    labelFallback: "回环",
    previewSeed: "claddagh",
    previewStartOffset: 0,
    render: (props) => <VisualizerCladdagh {...props} />,
  }),
  defineVisualizer({
    mode: "monet",
    order: 90,
    labelKey: "ui.visualizerMonet",
    labelFallback: "莫奈",
    previewSeed: "monet",
    previewStartOffset: 0,
    render: (props) => <VisualizerMonet {...props} />,
  }),
  defineVisualizer({
    mode: "pendolo",
    order: 100,
    labelKey: "ui.visualizerPendolo",
    labelFallback: "时计",
    previewSeed: "pendolo",
    previewStartOffset: 0,
    render: (props) => <VisualizerPendolo {...props} />,
  }),
  defineVisualizer({
    mode: "cappella",
    order: 110,
    labelKey: "ui.visualizerCappella",
    labelFallback: "群唱",
    previewSeed: "cappella",
    previewStartOffset: 0,
    render: (props) => <VisualizerCappella {...props} />,
  }),
  defineVisualizer({
    mode: "diorama",
    order: 120,
    labelKey: "ui.visualizerDiorama",
    labelFallback: "镜台",
    previewSeed: "diorama",
    previewStartOffset: 0,
    render: (props) => <VisualizerDiorama {...props} />,
  }),
  defineVisualizer({
    mode: "still",
    order: 130,
    labelKey: "ui.visualizerStill",
    labelFallback: "静止",
    previewSeed: "still",
    previewStartOffset: 0,
    background: false,
    render: (props) => <VisualizerStill {...props} />,
  }),
];

const VISUALIZER_REGISTRY: VisualizerRegistryEntry[] = [...BUILTIN_ENTRIES].sort(
  (a, b) => a.order - b.order,
);
const VISUALIZER_REGISTRY_BY_MODE: Partial<Record<VisualizerMode, VisualizerRegistryEntry>> = {};
for (const entry of VISUALIZER_REGISTRY) {
  VISUALIZER_REGISTRY_BY_MODE[entry.mode] = entry;
}

export { VISUALIZER_REGISTRY };

export const hasVisualizerMode = (mode: string | null | undefined): mode is VisualizerMode =>
  Boolean(mode && VISUALIZER_REGISTRY_BY_MODE[mode as VisualizerMode]);

export const getVisualizerRegistryEntry = (mode: VisualizerMode): VisualizerRegistryEntry =>
  VISUALIZER_REGISTRY_BY_MODE[mode] ??
  VISUALIZER_REGISTRY_BY_MODE[DEFAULT_VISUALIZER_MODE] ??
  VISUALIZER_REGISTRY[0]!;

export const getVisualizerModeLabel = (mode: VisualizerMode, t: (key: string) => string) => {
  const entry = getVisualizerRegistryEntry(mode);
  const translated = t(entry.labelKey);
  return !translated || translated === entry.labelKey ? entry.labelFallback : translated;
};

export const appendVisualizerEntry = (entry: VisualizerRegistryEntry): boolean => {
  if (VISUALIZER_REGISTRY_BY_MODE[entry.mode]) return false;
  VISUALIZER_REGISTRY_BY_MODE[entry.mode] = entry;
  VISUALIZER_REGISTRY.push(entry);
  VISUALIZER_REGISTRY.sort((a, b) => a.order - b.order);
  return true;
};

export const removeVisualizerEntry = (mode: VisualizerMode): boolean => {
  if (!VISUALIZER_REGISTRY_BY_MODE[mode]) return false;
  delete VISUALIZER_REGISTRY_BY_MODE[mode];
  const idx = VISUALIZER_REGISTRY.findIndex((e) => e.mode === mode);
  if (idx >= 0) VISUALIZER_REGISTRY.splice(idx, 1);
  return true;
};
