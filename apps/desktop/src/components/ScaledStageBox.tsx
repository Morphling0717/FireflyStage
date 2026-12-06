import React, { useEffect, useLayoutEffect, useRef, useState } from "react";

export interface ScaledStageBoxProps {
  /** Explicit unscaled CSS width (px) for the inner widget content */
  widthPx: number;
  /** Optional explicit unscaled CSS height (px), e.g. for canvas-based spectrum */
  heightPx?: number;
  /** User-configured scale factor (e.g. `0.5` .. `2.0`) */
  scale: number;
  /**
   * When true (live OBS Browser Source), smoothly shrinks `effectiveScale` if the browser
   * source viewport becomes smaller than `naturalSize * scale` so UI NEVER clips or overlaps.
   * Never upscales beyond `scale`.
   */
  fitViewport?: boolean;
  /** Total horizontal/vertical viewport padding to reserve when `fitViewport` is enabled */
  viewportPadding?: number;
  /** Minimum auto-fit scale floor to keep text legible */
  minScale?: number;
  className?: string;
  children: React.ReactNode;
}

/**
 * Layout-accurate scaling container for OBS overlay widgets (`board`, `video`, `lyrics`, `spectrum`).
 *
 * Unlike raw `transform: scale(...)` (which leaves the DOM box at the untransformed size and causes
 * overlapping siblings or broken scrollbars), this box observes the untransformed natural dimensions
 * via `ResizeObserver`, reserves the exact scaled outer footprint, and optionally auto-fits inside
 * smaller OBS Browser Source viewports without distorting internal layout.
 */
export const ScaledStageBox: React.FC<ScaledStageBoxProps> = ({
  widthPx,
  heightPx,
  scale,
  fitViewport = false,
  viewportPadding = 16,
  minScale = 0.25,
  className = "",
  children,
}) => {
  const innerRef = useRef<HTMLDivElement | null>(null);
  const [naturalSize, setNaturalSize] = useState<{ w: number; h: number }>({
    w: widthPx,
    h: heightPx ?? 0,
  });
  const [viewport, setViewport] = useState<{ w: number; h: number }>(() =>
    typeof window !== "undefined"
      ? { w: window.innerWidth, h: window.innerHeight }
      : { w: 1920, h: 1080 },
  );

  useLayoutEffect(() => {
    const el = innerRef.current;
    if (!el) return;

    const measure = () => {
      const w = el.offsetWidth || widthPx;
      const h = el.offsetHeight || heightPx || 0;
      setNaturalSize((prev) => (prev.w === w && prev.h === h ? prev : { w, h }));
    };

    measure();
    if (typeof ResizeObserver === "undefined") return;
    const ro = new ResizeObserver(measure);
    ro.observe(el);
    return () => ro.disconnect();
  }, [widthPx, heightPx]);

  useEffect(() => {
    if (!fitViewport || typeof window === "undefined") return;
    const onResize = () => {
      setViewport({ w: window.innerWidth, h: window.innerHeight });
    };
    onResize();
    window.addEventListener("resize", onResize);
    return () => window.removeEventListener("resize", onResize);
  }, [fitViewport]);

  const safeUserScale = Number.isFinite(scale) && scale > 0 ? scale : 1;
  const natW = Math.max(1, naturalSize.w || widthPx);
  const natH = naturalSize.h || heightPx || 0;

  let effScale = safeUserScale;
  if (fitViewport && viewport.w > 0 && viewport.h > 0) {
    const availW = Math.max(80, viewport.w - viewportPadding);
    const availH = Math.max(60, viewport.h - viewportPadding);
    const fitW = availW / (natW * safeUserScale);
    const fitH = natH > 0 ? availH / (natH * safeUserScale) : 1;
    const fit = Math.min(1, fitW, fitH);
    effScale = Math.max(minScale, safeUserScale * fit);
  }

  const hasMeasuredH = natH > 0;
  const outerW = Math.ceil(natW * effScale);
  const outerH = hasMeasuredH ? Math.ceil(natH * effScale) : undefined;

  return (
    <div
      className={`relative shrink-0 ${className}`}
      style={{
        width: `${outerW}px`,
        height: outerH ? `${outerH}px` : undefined,
      }}
    >
      <div
        ref={innerRef}
        style={{
          position: hasMeasuredH ? "absolute" : "relative",
          top: 0,
          left: 0,
          width: `${widthPx}px`,
          height: heightPx ? `${heightPx}px` : undefined,
          transform: effScale === 1 ? undefined : `scale(${effScale})`,
          transformOrigin: "top left",
        }}
      >
        {children}
      </div>
    </div>
  );
};
