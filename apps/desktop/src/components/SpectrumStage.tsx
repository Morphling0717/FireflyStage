import React, { useEffect, useRef } from "react";
import { isTauriRuntime } from "../api/bridge";
import { ScaledStageBox } from "./ScaledStageBox";
import type {
  ObsSourceParam,
  SpectrumColorMode,
  SpectrumFrame,
  SpectrumStyle,
  SpectrumWidgetConfig,
} from "../types";
import type { CoverPalette } from "../utils/coverColor";

function buildSpectrumWsUrl(serverPort = 29580, source: ObsSourceParam = "auto"): string {
  const qs = source && source !== "auto" ? `?source=${encodeURIComponent(source)}` : "?source=auto";
  // On Windows Tauri v2, window.location is `http://tauri.localhost/` (NOT the Axum server!).
  // Always route directly to the local FireflyStage server when inside Tauri or Vite dev.
  if (typeof window !== "undefined" && !isTauriRuntime()) {
    const { protocol, host } = window.location;
    const isLocalDevOrTauri =
      !host ||
      host.endsWith("localhost:1420") ||
      host.endsWith("tauri.localhost") ||
      host === "tauri.localhost";
    if ((protocol === "http:" || protocol === "https:") && !isLocalDevOrTauri) {
      const wsProto = protocol === "https:" ? "wss:" : "ws:";
      return `${wsProto}//${host}/ws/spectrum${qs}`;
    }
  }
  return `ws://127.0.0.1:${serverPort}/ws/spectrum${qs}`;
}

/**
 * Subscribe to the Drop-Oldest `/ws/spectrum` channel into a mutable ref (zero React re-renders per frame!).
 */
function useSpectrumStreamRef(
  enabled: boolean,
  serverPort = 29580,
  source: ObsSourceParam = "auto",
  onFrameRef?: React.MutableRefObject<(() => void) | null>,
) {
  const frameRef = useRef<SpectrumFrame>({
    ts_ms: 0,
    bands: new Array(32).fill(0),
    rms: 0,
    peak_l: 0,
    peak_r: 0,
    active: false,
  });
  const lastRecvPerfRef = useRef(0);
  const connectedRef = useRef(false);

  useEffect(() => {
    // Reset stale energy whenever source/port changes so frames never bleed across sources
    frameRef.current = {
      ts_ms: 0,
      bands: new Array(32).fill(0),
      rms: 0,
      peak_l: 0,
      peak_r: 0,
      active: false,
    };
    lastRecvPerfRef.current = 0;

    if (!enabled) {
      connectedRef.current = false;
      return;
    }

    let closed = false;
    let ws: WebSocket | null = null;
    let retryTimer: number | null = null;

    const connect = () => {
      if (closed) return;
      try {
        ws = new WebSocket(buildSpectrumWsUrl(serverPort, source));
      } catch {
        retryTimer = window.setTimeout(connect, 1800);
        return;
      }

      ws.onopen = () => {
        connectedRef.current = true;
      };
      ws.onmessage = (evt) => {
        try {
          const parsed = JSON.parse(evt.data) as SpectrumFrame;
          if (parsed && Array.isArray(parsed.bands)) {
            frameRef.current = parsed;
            lastRecvPerfRef.current = performance.now();
            onFrameRef?.current?.();
          }
        } catch {
          // ignore malformed frame
        }
      };
      ws.onclose = () => {
        connectedRef.current = false;
        if (!closed) {
          retryTimer = window.setTimeout(connect, 1800);
        }
      };
      ws.onerror = () => {
        ws?.close();
      };
    };

    connect();

    return () => {
      closed = true;
      connectedRef.current = false;
      if (retryTimer) window.clearTimeout(retryTimer);
      if (ws) ws.close();
    };
  }, [enabled, serverPort, source]);

  return { frameRef, lastRecvPerfRef, connectedRef };
}

function clamp(v: number, lo: number, hi: number): number {
  if (!Number.isFinite(v)) return lo;
  return v < lo ? lo : v > hi ? hi : v;
}

function sampleBands(raw: number[], count: number, sensitivity: number, targetOut: Float32Array) {
  const srcLen = raw.length || 32;
  for (let i = 0; i < count; i++) {
    const f = (i / Math.max(1, count - 1)) * (srcLen - 1);
    const i0 = Math.floor(f);
    const i1 = Math.min(srcLen - 1, i0 + 1);
    const frac = f - i0;
    const v = ((raw[i0] ?? 0) * (1 - frac) + (raw[i1] ?? 0) * frac) / 255;
    targetOut[i] = clamp(v * sensitivity, 0, 1);
  }
}

function synthesizeDemoBands(nowSec: number, count: number, out: Float32Array): number {
  const beat = 0.55 + 0.45 * Math.pow(Math.max(0, Math.sin(nowSec * 3.8)), 3);
  let rmsAcc = 0;
  for (let i = 0; i < count; i++) {
    const t = i / Math.max(1, count - 1);
    const bass = Math.exp(-t * 3.4) * beat * 0.88;
    const mid = Math.sin(nowSec * 5.2 + i * 0.55) * 0.25 + 0.32;
    const sparkle = Math.cos(nowSec * 8.4 - i * 0.9) * 0.14 + 0.16;
    const val = clamp(bass + mid * (1 - t * 0.55) * 0.58 + sparkle * t * 0.65, 0.04, 0.96);
    out[i] = val;
    rmsAcc += val;
  }
  return clamp(rmsAcc / count, 0, 1);
}

function drawRoundedRect(
  ctx: CanvasRenderingContext2D,
  x: number,
  y: number,
  w: number,
  h: number,
  r: number,
) {
  const radius = Math.min(r, w / 2, h / 2);
  ctx.beginPath();
  ctx.moveTo(x + radius, y);
  ctx.arcTo(x + w, y, x + w, y + h, radius);
  ctx.arcTo(x + w, y + h, x, y + h, radius);
  ctx.arcTo(x, y + h, x, y, radius);
  ctx.arcTo(x, y, x + w, y, radius);
  ctx.closePath();
}

export interface SpectrumStageProps {
  config: SpectrumWidgetConfig;
  isPlaying: boolean;
  coverPalette?: CoverPalette | null;
  serverPort?: number;
  stageSource?: ObsSourceParam;
  isLiveObs?: boolean;
  demoPreview?: boolean;
  surfaceClassName?: string;
}

export const SpectrumStage: React.FC<SpectrumStageProps> = ({
  config,
  isPlaying,
  coverPalette = null,
  serverPort = 29580,
  stageSource = "auto",
  isLiveObs = false,
  demoPreview = false,
  surfaceClassName = "",
}) => {
  const canvasRef = useRef<HTMLCanvasElement | null>(null);
  const wakeRef = useRef<(() => void) | null>(null);
  // Always connect to live `/ws/spectrum` in OBS or whenever audio is playing (even if demoPreview is on,
  // live audio automatically takes precedence over synthetic demo waves!).
  const { frameRef, lastRecvPerfRef } = useSpectrumStreamRef(
    isLiveObs || isPlaying || !demoPreview,
    serverPort,
    stageSource,
    wakeRef,
  );

  const style = (config.style || "mirror") as SpectrumStyle;
  const theme = config.theme || "transparent";
  const isTransparent = theme === "transparent";
  const width = clamp(config.width ?? 760, 240, 1800);
  const height = clamp(config.height ?? 120, 60, 520);
  const barCount = clamp(Math.round(config.bar_count ?? 32), 12, 64);
  const colorMode = (config.color_mode || "accent") as SpectrumColorMode;
  const sensitivity = clamp(config.sensitivity ?? 1.0, 0.4, 2.2);
  const opacity = clamp(config.opacity ?? 0.95, 0.2, 1.0);
  const scale = clamp(config.scale ?? 1.0, 0.5, 2.0);
  const glow = config.glow !== false;
  const radius = `${config.corner_radius ?? 16}px`;

  const primaryColor =
    colorMode === "cover_auto" && coverPalette?.primary
      ? coverPalette.primary
      : config.accent_color || "#f5b95f";
  const secondaryColor =
    colorMode === "cover_auto" && coverPalette?.secondary
      ? coverPalette.secondary
      : config.secondary_color || "#38bdf8";

  const cfgRef = useRef({
    style,
    width,
    height,
    barCount,
    colorMode,
    primaryColor,
    secondaryColor,
    sensitivity,
    glow,
    isPlaying,
    demoPreview,
    stageSource,
  });
  cfgRef.current = {
    style,
    width,
    height,
    barCount,
    colorMode,
    primaryColor,
    secondaryColor,
    sensitivity,
    glow,
    isPlaying,
    demoPreview,
    stageSource,
  };

  useEffect(() => {
    const canvas = canvasRef.current;
    if (!canvas) return;
    const ctx = canvas.getContext("2d");
    if (!ctx) return;

    const smoothed = new Float32Array(64);
    const peaks = new Float32Array(64);
    const target = new Float32Array(64);
    let smoothRms = 0;
    let rafId = 0;
    let disposed = false;
    let lastStyle = cfgRef.current.style;

    const render = (nowMs: number) => {
      rafId = 0;
      if (disposed) return;
      const c = cfgRef.current;
      if (c.style !== lastStyle) {
        smoothed.fill(0);
        peaks.fill(0);
        smoothRms = 0;
        lastStyle = c.style;
      }
      const dpr = Math.min(2, window.devicePixelRatio || 1);
      const targetW = Math.round(c.width * dpr);
      const targetH = Math.round(c.height * dpr);
      if (canvas.width !== targetW || canvas.height !== targetH) {
        canvas.width = targetW;
        canvas.height = targetH;
      }

      ctx.save();
      ctx.scale(dpr, dpr);
      ctx.clearRect(0, 0, c.width, c.height);

      const frame = frameRef.current;
      const lastPerf = lastRecvPerfRef.current;
      const isFresh = lastPerf > 0 && nowMs - lastPerf < 1800;
      const allowLiveSource = c.stageSource === "wesing" ? c.isPlaying : true;
      const hasBandEnergy =
        allowLiveSource && isFresh && (frame.active || frame.bands.some((v) => v > 1));

      // Mirror mode maps the FULL 32-band spectrum onto `halfCount` mirrored slots (center = bass, outer = treble)
      const effectiveSlots =
        c.style === "mirror" ? Math.max(6, Math.floor(c.barCount / 2)) : c.barCount;

      let targetRms = 0;
      if (hasBandEnergy) {
        sampleBands(frame.bands, effectiveSlots, c.sensitivity, target);
        targetRms = clamp((frame.rms / 255) * c.sensitivity, 0, 1);
      } else if (c.demoPreview) {
        targetRms = synthesizeDemoBands(nowMs / 1000, effectiveSlots, target);
      } else {
        target.fill(0);
        targetRms = 0;
      }

      // 60fps smooth envelope & peak hold decay
      let maxEnergy = 0;
      for (let i = 0; i < effectiveSlots; i++) {
        const tv = target[i];
        const prev = smoothed[i];
        smoothed[i] = tv > prev ? prev + (tv - prev) * 0.52 : prev + (tv - prev) * 0.18;
        if (smoothed[i] < 0.004) smoothed[i] = 0;
        if (smoothed[i] > peaks[i]) {
          peaks[i] = smoothed[i];
        } else {
          peaks[i] = Math.max(0, peaks[i] - 0.013);
        }
        if (smoothed[i] > maxEnergy) maxEnergy = smoothed[i];
        if (peaks[i] > maxEnergy) maxEnergy = peaks[i];
      }
      smoothRms =
        targetRms > smoothRms
          ? smoothRms + (targetRms - smoothRms) * 0.35
          : smoothRms + (targetRms - smoothRms) * 0.14;
      if (smoothRms < 0.002) smoothRms = 0;

      const makeLinearGrad = (x0: number, y0: number, x1: number, y1: number) => {
        const g = ctx.createLinearGradient(x0, y0, x1, y1);
        if (c.colorMode === "rainbow") {
          g.addColorStop(0, "#fb7185");
          g.addColorStop(0.25, "#f5b95f");
          g.addColorStop(0.5, "#34d399");
          g.addColorStop(0.75, "#38bdf8");
          g.addColorStop(1, "#a78bfa");
        } else {
          g.addColorStop(0, c.primaryColor);
          g.addColorStop(1, c.secondaryColor);
        }
        return g;
      };

      if (c.glow) {
        ctx.shadowColor = c.colorMode === "rainbow" ? "#38bdf8" : c.primaryColor;
        ctx.shadowBlur = 12;
      }

      const padX = 12;
      const padY = 10;
      const drawW = Math.max(40, c.width - padX * 2);
      const drawH = Math.max(24, c.height - padY * 2);

      if (c.style === "mirror") {
        // Default Style: Symmetric center-out mirrored energy capsules (both X & Y mirrored!)
        const halfCount = Math.max(6, Math.floor(c.barCount / 2));
        const centerX = c.width / 2;
        const centerY = c.height / 2;
        const halfSpan = drawW / 2;
        const slotW = halfSpan / halfCount;
        const barW = Math.max(1.5, Math.min(slotW * 0.68, Math.max(1.5, slotW - 0.8)));
        const maxHalfH = drawH * 0.46;
        // Hoist identical vertical gradient once per frame instead of allocating per bar
        const sharedMirroredGrad =
          c.colorMode === "rainbow"
            ? null
            : makeLinearGrad(centerX, centerY - maxHalfH, centerX, centerY + maxHalfH);

        for (let i = 0; i < halfCount; i++) {
          const val = smoothed[i];
          const pk = peaks[i];
          const h = Math.max(2.5, val * maxHalfH);
          const offset = i * slotW + (slotW - barW) / 2;

          let fill: string | CanvasGradient;
          if (c.colorMode === "rainbow") {
            const hue = (i / halfCount) * 260 + 20;
            fill = `hsl(${hue}, 92%, 64%)`;
          } else {
            fill = sharedMirroredGrad!;
          }
          ctx.fillStyle = fill;

          // Right mirrored bar
          drawRoundedRect(ctx, centerX + offset, centerY - h, barW, h * 2, barW / 2);
          ctx.fill();
          // Left mirrored bar
          drawRoundedRect(ctx, centerX - offset - barW, centerY - h, barW, h * 2, barW / 2);
          ctx.fill();

          // Peak micro sparks above & below when active
          if (pk > 0.08) {
            const py = pk * maxHalfH + 4;
            ctx.globalAlpha = 0.85;
            drawRoundedRect(ctx, centerX + offset, centerY - py - 2, barW, 2.5, 1.25);
            ctx.fill();
            drawRoundedRect(ctx, centerX + offset, centerY + py, barW, 2.5, 1.25);
            ctx.fill();
            drawRoundedRect(ctx, centerX - offset - barW, centerY - py - 2, barW, 2.5, 1.25);
            ctx.fill();
            drawRoundedRect(ctx, centerX - offset - barW, centerY + py, barW, 2.5, 1.25);
            ctx.fill();
            ctx.globalAlpha = 1;
          }
        }
      } else if (c.style === "bars") {
        // Classic bottom-rising equalizer bars + falling peak caps
        const slotW = drawW / c.barCount;
        const barW = Math.max(1.5, Math.min(slotW * 0.72, Math.max(1.5, slotW - 0.8)));
        const baseY = c.height - padY;
        const sharedBarsGrad =
          c.colorMode === "rainbow" ? null : makeLinearGrad(0, baseY, 0, padY);

        for (let i = 0; i < c.barCount; i++) {
          const val = smoothed[i];
          const pk = peaks[i];
          const h = Math.max(3, val * drawH);
          const x = padX + i * slotW + (slotW - barW) / 2;

          if (c.colorMode === "rainbow") {
            const hue = (i / c.barCount) * 300;
            ctx.fillStyle = `hsl(${hue}, 90%, 62%)`;
          } else {
            ctx.fillStyle = sharedBarsGrad!;
          }

          drawRoundedRect(ctx, x, baseY - h, barW, h, Math.min(barW / 2, 5));
          ctx.fill();

          if (pk > 0.06) {
            const capY = baseY - pk * drawH - 4;
            ctx.fillStyle = "#ffffff";
            ctx.globalAlpha = 0.88;
            drawRoundedRect(ctx, x, Math.max(padY, capY), barW, 3, 1.5);
            ctx.fill();
            ctx.globalAlpha = 1;
          }
        }
      } else if (c.style === "wave") {
        // Silky dual-mirrored quadratic Bezier acoustic ribbon
        const centerY = c.height / 2;
        const maxAmp = drawH * 0.46;
        const step = drawW / Math.max(1, c.barCount - 1);

        const grad = makeLinearGrad(padX, 0, padX + drawW, 0);
        ctx.beginPath();
        ctx.moveTo(padX, centerY);
        for (let i = 0; i < c.barCount; i++) {
          const x = padX + i * step;
          const y = centerY - smoothed[i] * maxAmp;
          if (i === 0) {
            ctx.lineTo(x, y);
          } else {
            const prevX = padX + (i - 1) * step;
            const prevY = centerY - smoothed[i - 1] * maxAmp;
            const midX = (prevX + x) / 2;
            ctx.quadraticCurveTo(prevX, prevY, midX, (prevY + y) / 2);
          }
        }
        ctx.lineTo(padX + drawW, centerY);
        for (let i = c.barCount - 1; i >= 0; i--) {
          const x = padX + i * step;
          const y = centerY + smoothed[i] * maxAmp * 0.85;
          if (i === c.barCount - 1) {
            ctx.lineTo(x, y);
          } else {
            const nextX = padX + (i + 1) * step;
            const nextY = centerY + smoothed[i + 1] * maxAmp * 0.85;
            const midX = (nextX + x) / 2;
            ctx.quadraticCurveTo(nextX, nextY, midX, (nextY + y) / 2);
          }
        }
        ctx.closePath();
        ctx.fillStyle = grad;
        ctx.globalAlpha = 0.38;
        ctx.fill();
        ctx.globalAlpha = 0.96;
        ctx.lineWidth = 2.5;
        ctx.strokeStyle = grad;
        ctx.stroke();
        ctx.globalAlpha = 1;
      } else {
        // Circular radial halo spectrum ("ring")
        const cx = c.width / 2;
        const cy = c.height / 2;
        const minDim = Math.min(c.width, c.height);
        const glowPad = c.glow ? 8 : 2;
        const usableDim = Math.max(24, minDim - glowPad * 2);
        const baseR = usableDim * 0.26 + smoothRms * usableDim * 0.05;
        const maxLen = usableDim * 0.2;

        // Inner breathing ring
        ctx.beginPath();
        ctx.arc(cx, cy, Math.max(4, baseR - 2), 0, Math.PI * 2);
        ctx.strokeStyle = makeLinearGrad(cx - baseR, cy - baseR, cx + baseR, cy + baseR);
        ctx.lineWidth = Math.min(2, Math.max(1, usableDim * 0.025));
        ctx.globalAlpha = 0.55 + smoothRms * 0.4;
        ctx.stroke();
        ctx.globalAlpha = 1;

        for (let i = 0; i < c.barCount; i++) {
          const angle = (i / c.barCount) * Math.PI * 2 - Math.PI / 2;
          const len = Math.max(2, smoothed[i] * maxLen);
          const x0 = cx + Math.cos(angle) * baseR;
          const y0 = cy + Math.sin(angle) * baseR;
          const x1 = cx + Math.cos(angle) * (baseR + len);
          const y1 = cy + Math.sin(angle) * (baseR + len);

          if (c.colorMode === "rainbow") {
            ctx.strokeStyle = `hsl(${(i / c.barCount) * 360}, 92%, 64%)`;
          } else {
            ctx.strokeStyle = i % 2 === 0 ? c.primaryColor : c.secondaryColor;
          }
          ctx.lineWidth = Math.min(6, Math.max(1.5, ((baseR * 2 * Math.PI) / c.barCount) * 0.52));
          ctx.lineCap = "round";
          ctx.beginPath();
          ctx.moveTo(x0, y0);
          ctx.lineTo(x1, y1);
          ctx.stroke();
        }
      }

      ctx.restore();
      // Pause rAF cleanly when idle and all bars/peaks have decayed to 0 to save GPU/CPU;
      // incoming WS frames or config/play state updates immediately wake the loop via `wakeRef`.
      if (hasBandEnergy || c.demoPreview || c.isPlaying || maxEnergy > 0.001 || smoothRms > 0.001) {
        rafId = requestAnimationFrame(render);
      }
    };

    const wake = () => {
      if (!disposed && rafId === 0) {
        rafId = requestAnimationFrame(render);
      }
    };
    wakeRef.current = wake;
    wake();
    return () => {
      disposed = true;
      wakeRef.current = null;
      if (rafId !== 0) cancelAnimationFrame(rafId);
    };
  }, [frameRef, lastRecvPerfRef]);

  useEffect(() => {
    wakeRef.current?.();
  }, [
    isPlaying,
    demoPreview,
    stageSource,
    style,
    width,
    height,
    barCount,
    colorMode,
    primaryColor,
    secondaryColor,
    sensitivity,
    glow,
  ]);

  return (
    <ScaledStageBox
      widthPx={width}
      heightPx={height}
      scale={scale}
      fitViewport={isLiveObs}
    >
      <div
        className={`relative select-none ${
          isTransparent ? "" : `overflow-hidden border ${surfaceClassName}`
        }`}
        style={{
          width: `${width}px`,
          height: `${height}px`,
          opacity,
          borderRadius: isTransparent ? undefined : radius,
          background: isTransparent ? "transparent" : undefined,
        }}
      >
        <canvas
          ref={canvasRef}
          style={{ width: `${width}px`, height: `${height}px`, display: "block" }}
        />
      </div>
    </ScaledStageBox>
  );
};

/**
 * Compact 5-bar live FFT mini-equalizer for the Song Board card header.
 * Uses real `/ws/spectrum` energy in live OBS when playing, and gracefully falls back to
 * subtle CSS animation when disconnected or previewing!
 */
export const MiniSpectrumBars: React.FC<{
  accent: string;
  isPlaying: boolean;
  isLiveObs: boolean;
  serverPort?: number;
  stageSource?: ObsSourceParam;
}> = ({ accent, isPlaying, isLiveObs, serverPort = 29580, stageSource = "auto" }) => {
  const canvasRef = useRef<HTMLCanvasElement | null>(null);
  const { frameRef, lastRecvPerfRef } = useSpectrumStreamRef(
    isLiveObs && isPlaying,
    serverPort,
    stageSource,
  );

  useEffect(() => {
    if (!isLiveObs || !isPlaying) return;
    const canvas = canvasRef.current;
    if (!canvas) return;
    const ctx = canvas.getContext("2d");
    if (!ctx) return;

    const smooth = new Float32Array(5);
    const idxs = [2, 7, 14, 21, 27];
    let rafId = 0;

    const tick = (nowMs: number) => {
      const dpr = Math.min(2, window.devicePixelRatio || 1);
      const targetW = Math.round(26 * dpr);
      const targetH = Math.round(16 * dpr);
      if (canvas.width !== targetW || canvas.height !== targetH) {
        canvas.width = targetW;
        canvas.height = targetH;
      }
      const f = frameRef.current;
      const lastPerf = lastRecvPerfRef.current;
      const live = lastPerf > 0 && nowMs - lastPerf < 1800 && f.active;
      ctx.save();
      ctx.scale(dpr, dpr);
      ctx.clearRect(0, 0, 26, 16);
      ctx.fillStyle = accent;

      for (let i = 0; i < 5; i++) {
        const raw = live
          ? (f.bands[idxs[i]] ?? 0) / 255
          : 0.25 + 0.55 * Math.abs(Math.sin(nowMs / 240 + i * 0.9));
        smooth[i] = raw > smooth[i] ? smooth[i] + (raw - smooth[i]) * 0.5 : smooth[i] + (raw - smooth[i]) * 0.2;
        const h = Math.max(3, Math.min(15, smooth[i] * 15));
        drawRoundedRect(ctx, i * 5.2, 16 - h, 3.4, h, 1.7);
        ctx.fill();
      }
      ctx.restore();
      rafId = requestAnimationFrame(tick);
    };

    rafId = requestAnimationFrame(tick);
    return () => cancelAnimationFrame(rafId);
  }, [accent, isLiveObs, isPlaying, frameRef, lastRecvPerfRef]);

  if (isLiveObs && isPlaying) {
    return <canvas ref={canvasRef} width={26} height={16} className="h-4 w-[26px]" />;
  }

  return (
    <span className="flex h-4 items-end gap-0.5">
      <span
        className={`w-1 rounded-full ${isPlaying ? "animate-eq-1 h-4" : "h-1.5 opacity-40"}`}
        style={{ backgroundColor: accent }}
      />
      <span
        className={`w-1 rounded-full ${isPlaying ? "animate-eq-2 h-3" : "h-1.5 opacity-40"}`}
        style={{ backgroundColor: accent }}
      />
      <span
        className={`w-1 rounded-full ${isPlaying ? "animate-eq-3 h-4" : "h-1.5 opacity-40"}`}
        style={{ backgroundColor: accent }}
      />
    </span>
  );
};
