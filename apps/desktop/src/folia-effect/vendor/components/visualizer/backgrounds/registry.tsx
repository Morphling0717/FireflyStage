import React from "react";
import {
  DEFAULT_MONET_BACKGROUND_TUNING,
  DEFAULT_NOMAND_BACKGROUND_TUNING,
  type MonetBackgroundImage,
  type MonetBackgroundTuning,
  type NomandBackgroundTuning,
  type VisualizerBackgroundMode,
} from "../../../types";
import { getOriginalCoverUrl } from "../../../utils/coverUrl";
import {
  defineVisualizerBackground,
  type VisualizerBackgroundRegistryEntry,
} from "./definition";

// Keep URL resolvers inline so MonetBackgroundLayer & NomandBackgroundLayer (and @paper-design/shaders)
// stay 100% lazy-loaded and never bloat initial transparent OBS loads.
const resolveMonetSourceUrl = (
  coverUrl: string | null | undefined,
  monetBackgroundImage: MonetBackgroundImage | null | undefined,
  tuning: MonetBackgroundTuning,
) =>
  tuning.backgroundSource === "uploaded-global"
    ? monetBackgroundImage?.url ?? coverUrl ?? null
    : coverUrl ?? monetBackgroundImage?.url ?? null;

const resolveNomandSourceUrl = (
  coverUrl: string | null | undefined,
  monetBackgroundImage: MonetBackgroundImage | null | undefined,
  tuning: NomandBackgroundTuning,
) =>
  tuning.imageSource === "uploaded-global"
    ? monetBackgroundImage?.url ?? coverUrl ?? null
    : coverUrl ?? monetBackgroundImage?.url ?? null;

// Lazy-load all 6 background renderers so transparent OBS sources pay ZERO shader/canvas overhead
const FluidBackground = React.lazy(() => import("./common/FluidBackground"));
const GeometricBackground = React.lazy(() => import("./common/GeometricBackground"));
const LatentBackground = React.lazy(() => import("./latent/LatentBackground"));
const MonetBackgroundLayer = React.lazy(() => import("./monet/MonetBackgroundLayer"));
const NomandBackgroundLayer = React.lazy(() => import("./nomand/NomandBackgroundLayer"));
const SoraBackground = React.lazy(() => import("./sora/SoraBackground"));
const UrlBackgroundLayer = React.lazy(() => import("./url/UrlBackgroundLayer"));

export const DEFAULT_VISUALIZER_BACKGROUND_MODE: VisualizerBackgroundMode = "latent";

const fullCover = (coverUrl: string | null | undefined) =>
  coverUrl ? getOriginalCoverUrl(coverUrl) : coverUrl;

const BUILTIN_BACKGROUNDS: VisualizerBackgroundRegistryEntry[] = [
  defineVisualizerBackground({
    mode: "common",
    order: 10,
    labelKey: "options.visualizerBackgroundModeCommon",
    labelFallback: "通用几何",
    song: ({ config, coverUrl, seed, staticMode }) => [
      staticMode ? null : seed ?? null,
      config?.common?.useCoverColorBg ? coverUrl ?? null : null,
    ],
    render: ({ config, theme, coverUrl, audioPower, audioBands, seed, staticMode, paused }) => {
      if (config?.transparent) return null;
      const common = config?.common;
      const useCoverColorBg = common?.useCoverColorBg ?? false;
      return (
        <React.Suspense fallback={null}>
          {useCoverColorBg && (
            <div className="absolute inset-0 z-0">
              <FluidBackground coverUrl={coverUrl} theme={theme} />
            </div>
          )}
          <div
            className="absolute inset-0 z-0 transition-all duration-1000"
            style={{
              backgroundColor: theme.backgroundColor,
              opacity: useCoverColorBg ? common?.opacity ?? 0.75 : 1,
            }}
          />
          {!staticMode && (
            <div className="absolute inset-0 z-0">
              <GeometricBackground
                theme={theme}
                audioPower={audioPower}
                audioBands={audioBands}
                seed={seed}
                hideShapes={common?.disableGeometricBackground ?? false}
                disableVignette={common?.disableVignette ?? false}
                paused={paused}
              />
            </div>
          )}
        </React.Suspense>
      );
    },
  }),
  defineVisualizerBackground({
    mode: "monet",
    order: 20,
    labelKey: "options.visualizerBackgroundModeMonet",
    labelFallback: "莫奈",
    song: ({ config, coverUrl }) => [
      resolveMonetSourceUrl(
        fullCover(coverUrl),
        config?.customImage,
        config?.monet?.tuning ?? DEFAULT_MONET_BACKGROUND_TUNING,
      ),
    ],
    render: ({ config, coverUrl, theme, isDaylight, staticMode }) => {
      if (config?.transparent) return null;
      return (
        <React.Suspense fallback={null}>
          <MonetBackgroundLayer
            coverUrl={fullCover(coverUrl)}
            monetBackgroundImage={config?.customImage}
            theme={theme}
            isDaylight={isDaylight}
            tuning={config?.monet?.tuning}
            transparentBackground={config?.transparent}
            staticMode={staticMode}
          />
        </React.Suspense>
      );
    },
  }),
  defineVisualizerBackground({
    mode: "nomand",
    order: 30,
    labelKey: "options.visualizerBackgroundModeNomand",
    labelFallback: "漫游",
    song: ({ config, coverUrl }) => [
      resolveNomandSourceUrl(fullCover(coverUrl), config?.customImage, {
        ...DEFAULT_NOMAND_BACKGROUND_TUNING,
        ...config?.nomand?.tuning,
      }) ?? null,
    ],
    render: ({ config, coverUrl, theme, isDaylight }) => {
      if (config?.transparent) return null;
      return (
        <React.Suspense fallback={null}>
          <NomandBackgroundLayer
            coverUrl={fullCover(coverUrl)}
            monetBackgroundImage={config?.customImage}
            tuning={config?.nomand?.tuning}
            theme={theme}
            isDaylight={isDaylight}
          />
        </React.Suspense>
      );
    },
  }),
  defineVisualizerBackground({
    mode: "latent",
    order: 35,
    labelKey: "options.visualizerBackgroundModeLatent",
    labelFallback: "隐现",
    render: ({
      config,
      theme,
      coverUrl,
      audioPower,
      audioBands,
      staticMode,
      paused,
      blendMs,
      blendProgress,
    }) => {
      if (config?.transparent) return null;
      return (
        <React.Suspense fallback={null}>
          <LatentBackground
            theme={theme}
            coverUrl={coverUrl}
            audioPower={audioPower}
            audioBands={audioBands}
            staticMode={staticMode}
            paused={paused}
            tuning={config?.latent?.tuning}
            blendMs={blendMs}
            blendProgress={blendProgress}
          />
        </React.Suspense>
      );
    },
  }),
  defineVisualizerBackground({
    mode: "url",
    order: 40,
    labelKey: "options.visualizerBackgroundModeUrl",
    labelFallback: "网页嵌入",
    render: ({ config }) => {
      if (config?.transparent) return null;
      return (
        <React.Suspense fallback={null}>
          <UrlBackgroundLayer
            urlBackgroundList={config?.url?.items}
            urlBackgroundSelectedId={config?.url?.selectedId}
          />
        </React.Suspense>
      );
    },
  }),
  defineVisualizerBackground({
    mode: "sora",
    order: 50,
    labelKey: "options.visualizerBackgroundModeSora",
    labelFallback: "星空",
    render: ({ config, theme, isDaylight, paused, staticMode, blendMs, blendProgress }) => {
      if (config?.transparent) return null;
      return (
        <React.Suspense fallback={null}>
          <div
            className="absolute inset-0 z-0"
            style={{ backgroundColor: isDaylight ? "#ffffff" : "#000000" }}
          >
            {!config?.sora?.tuning?.blank && (
              <SoraBackground
                theme={theme}
                isDaylight={isDaylight}
                paused={paused || staticMode}
                blendMs={blendMs}
                blendProgress={blendProgress}
              />
            )}
          </div>
        </React.Suspense>
      );
    },
  }),
];

const VISUALIZER_BACKGROUND_REGISTRY: VisualizerBackgroundRegistryEntry[] = [
  ...BUILTIN_BACKGROUNDS,
].sort((a, b) => a.order - b.order);

const VISUALIZER_BACKGROUND_REGISTRY_BY_MODE: Partial<
  Record<string, VisualizerBackgroundRegistryEntry>
> = {};
for (const entry of VISUALIZER_BACKGROUND_REGISTRY) {
  VISUALIZER_BACKGROUND_REGISTRY_BY_MODE[entry.mode] = entry;
}

export { VISUALIZER_BACKGROUND_REGISTRY };

export const hasVisualizerBackgroundMode = (
  mode: unknown,
): mode is VisualizerBackgroundMode =>
  typeof mode === "string" && Boolean(VISUALIZER_BACKGROUND_REGISTRY_BY_MODE[mode]);

export const getVisualizerBackgroundRegistryEntry = (
  mode: VisualizerBackgroundMode | null | undefined,
): VisualizerBackgroundRegistryEntry =>
  (mode ? VISUALIZER_BACKGROUND_REGISTRY_BY_MODE[mode] : undefined) ??
  VISUALIZER_BACKGROUND_REGISTRY_BY_MODE[DEFAULT_VISUALIZER_BACKGROUND_MODE]!;

export const getVisualizerBackgroundModeLabel = (
  mode: VisualizerBackgroundMode,
  t: (key: string) => string,
) => {
  const entry = getVisualizerBackgroundRegistryEntry(mode);
  const translated = t(entry.labelKey);
  return !translated || translated === entry.labelKey ? entry.labelFallback : translated;
};

export const appendVisualizerBackgroundEntry = (
  entry: VisualizerBackgroundRegistryEntry,
): boolean => {
  if (VISUALIZER_BACKGROUND_REGISTRY_BY_MODE[entry.mode]) return false;
  VISUALIZER_BACKGROUND_REGISTRY_BY_MODE[entry.mode] = entry;
  VISUALIZER_BACKGROUND_REGISTRY.push(entry);
  VISUALIZER_BACKGROUND_REGISTRY.sort((a, b) => a.order - b.order);
  return true;
};

export const removeVisualizerBackgroundEntry = (
  mode: VisualizerBackgroundMode,
): boolean => {
  if (!VISUALIZER_BACKGROUND_REGISTRY_BY_MODE[mode]) return false;
  delete VISUALIZER_BACKGROUND_REGISTRY_BY_MODE[mode];
  const idx = VISUALIZER_BACKGROUND_REGISTRY.findIndex((e) => e.mode === mode);
  if (idx >= 0) VISUALIZER_BACKGROUND_REGISTRY.splice(idx, 1);
  return true;
};
