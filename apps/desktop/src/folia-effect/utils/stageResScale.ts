import { getPreviewBackingScale } from "../vendor/utils/lyricRenderQuality";

/**
 * Resolution scale factor relative to Folia's 1080p design baseline (minEdge = 1080).
 * - 1920x1080 (16:9) -> 1.000
 * - 1080x1920 (9:16) -> 1.000
 * - 2560x1600 (16:10) -> 1.481
 * - 3840x2160 (4K) -> 2.000
 * - 1280x720 (720p) -> 0.667
 */
export function getStageResScale(width?: number, height?: number): number {
  const w =
    typeof width === "number" && Number.isFinite(width) && width > 0
      ? width
      : typeof window !== "undefined"
      ? window.innerWidth
      : 1920;
  const h =
    typeof height === "number" && Number.isFinite(height) && height > 0
      ? height
      : typeof window !== "undefined"
      ? window.innerHeight
      : 1080;
  const minEdge = Math.max(1, Math.min(w, h));
  return Math.max(0.5, Math.min(2.5, minEdge / 1080));
}

/**
 * Live computed root `html` font size in pixels (tracks EffectStageApp's dynamic `16 * resScale`).
 */
export function getRootFontSizePx(): number {
  if (typeof window === "undefined" || typeof document === "undefined") {
    return 16;
  }
  const parsed = parseFloat(window.getComputedStyle(document.documentElement).fontSize);
  return Number.isFinite(parsed) && parsed > 0 ? parsed : 16;
}

/**
 * Clamp Canvas/WebGL/Pixi backing resolution so high-res OBS canvases (e.g. 2560x1600 @ 2x)
 * never exceed safe GPU texture pool buckets (<= 3840 max edge, avoiding Pixi 8192x8192 256MB RTs),
 * while Studio preview iframes running at true CSS 2560x1600 keep lightweight VRAM via `previewBackingScale`.
 */
export function clampBackingResolution(
  width: number,
  height: number,
  requestedRes: number,
  maxEdge = 3840,
): number {
  const safeW = Math.max(1, width || 1);
  const safeH = Math.max(1, height || 1);
  const maxDim = Math.max(safeW, safeH);
  const previewScale = getPreviewBackingScale();
  const effectiveMaxEdge =
    previewScale < 0.999
      ? Math.min(maxEdge, Math.max(1280, Math.min(2048, Math.ceil(maxDim * previewScale * 1.5))))
      : maxEdge;
  const edgeCap = effectiveMaxEdge / maxDim;
  return Math.max(0.5, Math.min(requestedRes, edgeCap));
}

/**
 * Safe PixiJS 8 CanvasSource factory:
 * Passing a fractional `resolution` directly to `new pixi.CanvasSource({ resource, resolution })`
 * causes PixiJS 8 to mutate `canvas.width`/`canvas.height` and wipe all previously painted 2D
 * strokes blank. Always construct with `resolution: 1`, then assign `source.resolution = resolution`.
 */
export function createPixiSafeCanvasSource<TPixi extends { CanvasSource: new (opts: any) => any }>(
  pixi: TPixi,
  canvas: HTMLCanvasElement,
  resolution: number,
  extraOptions: Record<string, unknown> = {},
): any {
  const source = new pixi.CanvasSource({
    ...extraOptions,
    resource: canvas,
    resolution: 1,
  });
  source.resolution = resolution;
  return source;
}

/**
 * Deterministic PRNG (FNV-1a 32-bit hash -> Mulberry32) so Studio preview and OBS CEF
 * always produce the exact same cover-derived dual theme palette for the same song.
 */
export function createSeededRandom(seedInput: string): () => number {
  let h = 0x811c9dc5;
  for (let i = 0; i < seedInput.length; i += 1) {
    h ^= seedInput.charCodeAt(i);
    h = Math.imul(h, 0x01000193);
  }
  let state = h >>> 0;
  return () => {
    state = (state + 0x6d2b79f5) >>> 0;
    let t = state;
    t = Math.imul(t ^ (t >>> 15), t | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}
