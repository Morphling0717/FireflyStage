import React, { useEffect, useMemo, useRef, useState } from "react";
import { ScaledStageBox } from "./ScaledStageBox";
import type {
  LyricEffectStyle,
  LyricLine,
  Lyrics,
  LyricsWidgetConfig,
  LyricWord,
  NowPlaying,
  PlayerStatus,
} from "../types";

export interface TeleprompterOptions {
  /** Number of previous lines to show in desktop teleprompter (0..2, default 0) */
  prevCount?: number;
  /** Number of upcoming lines to show in desktop teleprompter (0..2, default 2) */
  nextCount?: number;
}

export interface LyricStageProps {
  status: PlayerStatus;
  nowPlaying?: NowPlaying | null;
  lyricsCfg: LyricsWidgetConfig;
  lyricOffsetMs?: number;
  videoPlaybackRate?: number;
  isLiveObs?: boolean;
  /** True when rendering inside the standalone Tauri floating teleprompter window */
  isDesktopTeleprompter?: boolean;
  /** Independent line-preview overrides when `isDesktopTeleprompter` is true */
  teleprompter?: TeleprompterOptions;
  /** In OverlayStudio demo preview, loop a synthetic 60fps karaoke clock so effects animate live */
  demoClockLoop?: boolean;
  /** Optional custom font stack computed by caller */
  fontFamily?: string;
  /** Optional outer container surface className when theme != transparent */
  surfaceClassName?: string;
}

function clamp(v: number, lo: number, hi: number): number {
  if (!Number.isFinite(v)) return lo;
  return v < lo ? lo : v > hi ? hi : v;
}

function lineDisplayStart(line: LyricLine): number {
  const w0 = line.words?.[0];
  if (w0 && Number.isFinite(w0.start) && w0.start >= 0) {
    return Math.min(w0.start, line.time);
  }
  return line.time;
}

function findActiveIndex(lines: LyricLine[], t: number): number {
  if (!lines.length || !Number.isFinite(t)) return -1;
  let lo = 0;
  let hi = lines.length;
  while (lo < hi) {
    const mid = (lo + hi) >>> 1;
    if (lineDisplayStart(lines[mid]) <= t) {
      lo = mid + 1;
    } else {
      hi = mid;
    }
  }
  if (lo === 0) {
    return lineDisplayStart(lines[0]) <= t + 0.15 ? 0 : -1;
  }
  return lo - 1;
}

function findAlignedAuxLine(
  aux: Lyrics | undefined,
  primaryLines: LyricLine[],
  activeIdx: number,
): LyricLine | null {
  if (!aux || !aux.lines.length || activeIdx < 0 || activeIdx >= primaryLines.length) {
    return null;
  }
  const nowTime = primaryLines[activeIdx].time;
  const maxTol = 0.5;
  const prevTol =
    activeIdx > 0
      ? Math.min(Math.max(0, nowTime - primaryLines[activeIdx - 1].time) * 0.45, maxTol)
      : maxTol;
  const nextTol =
    activeIdx + 1 < primaryLines.length
      ? Math.min(Math.max(0, primaryLines[activeIdx + 1].time - nowTime) * 0.45, maxTol)
      : maxTol;

  const minT = nowTime - prevTol;
  const maxT = nowTime + nextTol;

  let lo = 0;
  let hi = aux.lines.length;
  while (lo < hi) {
    const mid = (lo + hi) >>> 1;
    if (aux.lines[mid].time < minT) lo = mid + 1;
    else hi = mid;
  }

  let best: LyricLine | null = null;
  let bestDist = Infinity;
  for (let i = lo; i < aux.lines.length; i++) {
    const cand = aux.lines[i];
    if (cand.time > maxT) break;
    if (!cand.text.trim()) continue;
    const dist = Math.abs(cand.time - nowTime);
    if (dist < bestDist) {
      bestDist = dist;
      best = cand;
    }
  }
  return best;
}

function hexToRgba(hex: string, alpha: number): string {
  const clean = hex.replace("#", "").trim();
  if (clean.length === 3) {
    const r = parseInt(clean[0] + clean[0], 16);
    const g = parseInt(clean[1] + clean[1], 16);
    const b = parseInt(clean[2] + clean[2], 16);
    return `rgba(${r}, ${g}, ${b}, ${alpha})`;
  }
  if (clean.length === 6) {
    const r = parseInt(clean.slice(0, 2), 16);
    const g = parseInt(clean.slice(2, 4), 16);
    const b = parseInt(clean.slice(4, 6), 16);
    if (Number.isFinite(r) && Number.isFinite(g) && Number.isFinite(b)) {
      return `rgba(${r}, ${g}, ${b}, ${alpha})`;
    }
  }
  return `rgba(255, 255, 255, ${alpha})`;
}

/**
 * 60fps interpolated playback clock hook:
 * Smoothly extrapolates between 4Hz ProgressTicks via requestAnimationFrame while playing,
 * freezes immediately when paused, snaps cleanly on track changes / seeks, and supports
 * looping demo preview in OverlayStudio.
 */
export function useInterpolatedPosition(
  trackId: string | null,
  anchorPos: number,
  duration: number,
  isPlaying: boolean,
  playbackRate: number,
  lyricOffsetMs: number,
  demoClockLoop: boolean,
  demoSpan: { start: number; end: number } | null,
  anchorAtMs?: number,
): number {
  const anchorRef = useRef({
    trackId,
    pos: anchorPos,
    perfMs: typeof performance !== "undefined" ? performance.now() : 0,
    rate: playbackRate,
    wasPlaying: isPlaying,
  });
  const lastEmittedRef = useRef(anchorPos);
  const [livePos, setLivePos] = useState(anchorPos);

  useEffect(() => {
    const nowPerf = performance.now();
    const cur = anchorRef.current;
    // Compensate for transport/poll age when backend reports `position_at_ms` (clamped 0..500ms)
    const ageSecs =
      isPlaying && anchorAtMs && Number.isFinite(anchorAtMs)
        ? clamp((Date.now() - anchorAtMs) / 1000, 0, 0.5)
        : 0;
    const rawCompensated = anchorPos + ageSecs * playbackRate;
    const compensatedAnchor =
      duration > 0 ? Math.min(duration, rawCompensated) : rawCompensated;

    // Integrate elapsed time using the PREVIOUS playing flag & rate (with the exact same 15s
    // watchdog cap as `advance()` so `est` and displayed `livePos` never diverge!).
    const elapsedSinceAnchor = cur.wasPlaying
      ? Math.min(Math.max(0, nowPerf - cur.perfMs) / 1000, 15)
      : 0;
    const est = cur.pos + elapsedSinceAnchor * cur.rate;

    const trackChanged = cur.trackId !== trackId;
    const playStateChanged = cur.wasPlaying !== isPlaying;
    const rateChanged = Math.abs(cur.rate - playbackRate) > 0.001;
    const drift = compensatedAnchor - est;
    // Asymmetric jump thresholds: snap forward past 350ms, snap backward on real user seeks (>0.9s),
    // eliminating 4Hz sawtooth stutter from external WeSing/GSMTC 250ms polling jitter while staying snappy on rewinds!
    const bigJump = drift > 0.35 || drift < -0.9;

    if (trackChanged || !isPlaying || bigJump) {
      const targetPos = isPlaying ? compensatedAnchor : anchorPos;
      anchorRef.current = {
        trackId,
        pos: targetPos,
        perfMs: nowPerf,
        rate: playbackRate,
        wasPlaying: isPlaying,
      };
      lastEmittedRef.current = targetPos;
      setLivePos(targetPos);
    } else if (playStateChanged || rateChanged) {
      // Re-anchor smoothly at `nowPerf` using the current extrapolated position (or anchorPos if ahead)
      const rebased = Math.max(est, compensatedAnchor);
      anchorRef.current = {
        trackId,
        pos: rebased,
        perfMs: nowPerf,
        rate: playbackRate,
        wasPlaying: isPlaying,
      };
      lastEmittedRef.current = rebased;
      setLivePos(rebased);
    } else if (drift > 0.012) {
      // Backend audio is slightly ahead of local extrapolation -> advance monotonically
      const nextPos = Math.max(lastEmittedRef.current, compensatedAnchor);
      anchorRef.current = {
        trackId,
        pos: nextPos,
        perfMs: nowPerf,
        rate: playbackRate,
        wasPlaying: isPlaying,
      };
      lastEmittedRef.current = nextPos;
      setLivePos(nextPos);
    } else if (drift < -0.045) {
      // Local clock ran slightly fast due to WASAPI / external player jitter:
      // absorb drift smoothly by sliding anchor slightly behind without snapping displayed time backwards!
      const dampedAnchor = est + drift * 0.35;
      anchorRef.current = {
        trackId,
        pos: dampedAnchor,
        perfMs: nowPerf,
        rate: playbackRate,
        wasPlaying: isPlaying,
      };
    } else {
      // In-sync sweet spot (-45ms..+12ms): ALWAYS refresh `perfMs` on every arriving tick!
      // Otherwise steady wall-clock sources (NetEase/QQ/Apple Music/Spotify GSMTC) never trip
      // the drift branches, causing `now - perfMs` to exceed 15s and freeze lyrics in `advance()`!
      const continuousPos = Math.max(lastEmittedRef.current, est);
      anchorRef.current = {
        trackId,
        pos: continuousPos,
        perfMs: nowPerf,
        rate: playbackRate,
        wasPlaying: isPlaying,
      };
    }
  }, [trackId, anchorPos, anchorAtMs, duration, isPlaying, playbackRate]);

  useEffect(() => {
    if (demoClockLoop && demoSpan && demoSpan.end > demoSpan.start) {
      let rafId = 0;
      const spanDur = demoSpan.end - demoSpan.start + 0.9;
      const startPerf = performance.now();
      const tick = (now: number) => {
        const elapsed = ((now - startPerf) / 1000) % spanDur;
        setLivePos(demoSpan.start + Math.min(elapsed, demoSpan.end - demoSpan.start + 0.3));
        rafId = requestAnimationFrame(tick);
      };
      rafId = requestAnimationFrame(tick);
      return () => cancelAnimationFrame(rafId);
    }

    if (!isPlaying || !trackId) {
      return;
    }

    let rafId = 0;
    let lastRafPerf = performance.now();

    const advance = (now: number) => {
      const { pos, perfMs } = anchorRef.current;
      const elapsed = Math.max(0, (now - perfMs) / 1000);
      const next = pos + Math.min(elapsed, 15) * playbackRate;
      const upper = duration > 0 ? Math.min(duration, next) : next;
      // Guarantee monotonic forward progress during normal playback (never micro-snap backwards)
      const monotonic = Math.max(lastEmittedRef.current, upper);
      lastEmittedRef.current = monotonic;
      setLivePos(monotonic);
    };

    const tick = (now: number) => {
      lastRafPerf = now;
      advance(now);
      rafId = requestAnimationFrame(tick);
    };
    rafId = requestAnimationFrame(tick);

    // Fallback watchdog: if Windows DWM / fullscreen game temporarily delays rAF (>90ms),
    // keep advancing smoothly via timer so the desktop teleprompter never freezes!
    const fallbackTimer = window.setInterval(() => {
      const now = performance.now();
      if (now - lastRafPerf > 90) {
        advance(now);
      }
    }, 50);

    return () => {
      cancelAnimationFrame(rafId);
      window.clearInterval(fallbackTimer);
    };
  }, [isPlaying, trackId, duration, playbackRate, demoClockLoop, demoSpan?.start, demoSpan?.end]);

  return Math.max(0, livePos + lyricOffsetMs / 1000);
}

interface RenderPiece {
  key: string;
  text: string;
  ruby?: string | null;
  start: number;
  duration: number;
}

/**
 * Fuse word-level karaoke timings (`line.words`) with Japanese `<ruby>` furigana segments
 * (`line.furigana`) so kanji ruby annotations highlight seamlessly at 60fps alongside plain words.
 */
function buildRenderPieces(
  line: LyricLine,
  showFurigana: boolean,
): { pieces: RenderPiece[]; hasWordTimings: boolean } {
  const words = line.words ?? [];
  const furi = showFurigana ? line.furigana ?? [] : [];

  // Case 1: Both furigana AND word timings exist -> fuse character ranges
  if (furi.length > 0 && words.length > 0) {
    const charWordMap: Array<{ start: number; end: number; wordIdx: number }> = [];
    for (let wi = 0; wi < words.length; wi++) {
      const w = words[wi];
      const wEnd = w.start + Math.max(0.03, w.duration);
      for (const _ch of Array.from(w.text)) {
        charWordMap.push({ start: w.start, end: wEnd, wordIdx: wi });
      }
    }

    const wordsJoined = words.map((w) => w.text).join("");
    const furiJoined = furi.map((s) => s.text).join("");
    const leadTrim = wordsJoined.length - wordsJoined.trimStart().length;

    if (
      charWordMap.length > 0 &&
      wordsJoined.trim() === furiJoined.trim() &&
      charWordMap.length >= leadTrim
    ) {
      let cursor = Array.from(wordsJoined.slice(0, leadTrim)).length;
      const pieces: RenderPiece[] = [];
      for (let si = 0; si < furi.length; si++) {
        const seg = furi[si];
        const segLen = Array.from(seg.text).length;
        if (segLen === 0) continue;

        if (seg.ruby) {
          const first = charWordMap[Math.min(cursor, charWordMap.length - 1)];
          const last = charWordMap[Math.min(cursor + segLen - 1, charWordMap.length - 1)];
          pieces.push({
            key: `f-${si}`,
            text: seg.text,
            ruby: seg.ruby,
            start: first.start,
            duration: Math.max(0.05, last.end - first.start),
          });
          cursor += segLen;
        } else {
          // Plain segment: break down by original LyricWord spans for crisp word-by-word motion
          let rem = segLen;
          let segCharOffset = 0;
          const segChars = Array.from(seg.text);
          while (rem > 0 && cursor < charWordMap.length) {
            const wi = charWordMap[cursor].wordIdx;
            let run = 1;
            while (
              run < rem &&
              cursor + run < charWordMap.length &&
              charWordMap[cursor + run].wordIdx === wi
            ) {
              run++;
            }
            const subText = segChars.slice(segCharOffset, segCharOffset + run).join("");
            const w = words[wi];
            pieces.push({
              key: `p-${si}-${cursor}`,
              text: subText,
              start: w.start,
              duration: Math.max(0.03, w.duration),
            });
            cursor += run;
            segCharOffset += run;
            rem -= run;
          }
          if (rem > 0) {
            const tail = segChars.slice(segCharOffset).join("");
            const lastW = words[words.length - 1];
            pieces.push({
              key: `pt-${si}`,
              text: tail,
              start: lastW.start,
              duration: Math.max(0.05, lastW.duration),
            });
          }
        }
      }
      if (pieces.length > 0) {
        return { pieces, hasWordTimings: true };
      }
    }
  }

  // Case 2: Furigana without word timings (or mismatched trim) -> whole-line timing
  if (furi.length > 0) {
    const dur = Math.max(0.6, (line.end_time ?? line.time + 3) - line.time);
    return {
      pieces: furi.map((seg, i) => ({
        key: `fo-${i}`,
        text: seg.text,
        ruby: seg.ruby,
        start: line.time,
        duration: dur,
      })),
      hasWordTimings: false,
    };
  }

  // Case 3: Word-level karaoke without furigana
  if (words.length > 0) {
    return {
      pieces: words.map((w, i) => ({
        key: `w-${i}`,
        text: w.text,
        start: w.start,
        duration: Math.max(0.03, w.duration),
      })),
      hasWordTimings: true,
    };
  }

  return { pieces: [], hasWordTimings: false };
}

function buildOutlineFilter(strokeWidth: number, glowColor: string | null): string | undefined {
  const parts: string[] = [];
  const sw = clamp(Math.round(strokeWidth), 0, 6);
  if (sw > 0) {
    const px = Math.max(1, sw * 0.75);
    parts.push(`drop-shadow(0 ${px}px ${Math.max(2, sw * 1.4)}px rgba(0,0,0,0.92))`);
    parts.push(`drop-shadow(0 0 ${Math.max(1, sw * 0.6)}px rgba(0,0,0,0.98))`);
    if (sw >= 2) {
      parts.push(`drop-shadow(${px * 0.6}px 0 0 rgba(0,0,0,0.85))`);
      parts.push(`drop-shadow(${-px * 0.6}px 0 0 rgba(0,0,0,0.85))`);
    }
  }
  if (glowColor) {
    parts.push(`drop-shadow(0 0 10px ${glowColor})`);
  }
  return parts.length > 0 ? parts.join(" ") : undefined;
}

export const LyricStage: React.FC<LyricStageProps> = ({
  status,
  nowPlaying,
  lyricsCfg,
  lyricOffsetMs = 0,
  videoPlaybackRate = 1.0,
  isLiveObs = false,
  isDesktopTeleprompter = false,
  teleprompter,
  demoClockLoop = false,
  fontFamily,
  surfaceClassName = "",
}) => {
  const lTheme = lyricsCfg.theme || "transparent";
  const lAccent = lyricsCfg.accent_color || "#f5b95f";
  const lText = lyricsCfg.text_color || "#ffffff";
  const lWidth = clamp(lyricsCfg.width ?? 780, 360, 1400);
  const lScale = clamp(lyricsCfg.scale ?? 1.0, 0.5, 2.0);
  const lFontScale = clamp(lyricsCfg.font_scale ?? 1.2, 0.65, 2.4);
  const lOpacity = clamp(lyricsCfg.opacity ?? 0.98, 0.2, 1.0);
  const lRadius = `${lyricsCfg.corner_radius ?? 18}px`;
  const lAnim = lyricsCfg.enable_animations !== false;
  const effectStyle = (lyricsCfg.effect_style || "karaoke_sweep") as LyricEffectStyle;
  const showRoma = lyricsCfg.show_roma !== false;
  const showFurigana = lyricsCfg.show_furigana !== false;
  const showTranslation = lyricsCfg.show_translation !== false;
  const showPrevNext = lyricsCfg.show_prev_next !== false;
  const strokeWidth = clamp(lyricsCfg.stroke_width ?? 2, 0, 6);
  const activeGlow = lyricsCfg.active_glow !== false;

  const isTransparent = lTheme === "transparent" || isDesktopTeleprompter;
  const alignCls =
    lyricsCfg.align === "left"
      ? "text-left"
      : lyricsCfg.align === "right"
      ? "text-right"
      : "text-center";
  const justifyCls =
    lyricsCfg.align === "left"
      ? "justify-start"
      : lyricsCfg.align === "right"
      ? "justify-end"
      : "justify-center";
  const fs = (basePx: number) => `${Math.round(basePx * lFontScale * 10) / 10}px`;

  const demoSpan = useMemo(() => {
    if (!demoClockLoop) return null;
    const w = nowPlaying?.lyric_now?.now?.words;
    if (!w || w.length === 0) return null;
    const first = w[0].start;
    const last = w[w.length - 1];
    return { start: first, end: last.start + Math.max(0.25, last.duration) };
  }, [demoClockLoop, nowPlaying?.lyric_now?.now]);

  const effectiveRate =
    nowPlaying?.effective_mode === "video_stage" || Math.abs(videoPlaybackRate - 1.0) > 0.001
      ? clamp(videoPlaybackRate, 0.5, 2.0)
      : 1.0;

  const lyricTime = useInterpolatedPosition(
    nowPlaying?.item.id ?? null,
    nowPlaying?.position_secs ?? 0,
    nowPlaying?.duration_secs ?? 0,
    status === "playing",
    effectiveRate,
    demoClockLoop ? 0 : lyricOffsetMs,
    demoClockLoop,
    demoSpan,
    nowPlaying?.position_at_ms,
  );

  // Resolve active line & 5-line context directly at 60fps when full `nowPlaying.lyrics` is present;
  // seamlessly fall back to `nowPlaying.lyric_now` for demo data or thin payloads.
  const resolved = useMemo(() => {
    const tracks = nowPlaying?.lyrics ?? [];
    const primary = tracks.find(
      (t) => t.lang !== "trans" && t.lang !== "roma" && t.lines.length > 0,
    );
    const transTrack = tracks.find((t) => t.lang === "trans" && t.lines.length > 0);
    const romaTrack = tracks.find((t) => t.lang === "roma" && t.lines.length > 0);

    if (primary && !demoClockLoop) {
      const idx = findActiveIndex(primary.lines, lyricTime);
      if (idx < 0) {
        // Instrumental intro before first timed line: preview the upcoming 1-2 lines
        // so both OBS lyrics and Desktop Teleprompter cue the singer cleanly!
        const upcoming: LyricLine[] = [];
        for (let n = 0; n < primary.lines.length && upcoming.length < 2; n++) {
          if (primary.lines[n].text.trim()) upcoming.push(primary.lines[n]);
        }
        return {
          active: null as LyricLine | null,
          activeKey: -1,
          prev: [] as LyricLine[],
          next: upcoming,
          trans: null as LyricLine | null,
          roma: null as LyricLine | null,
        };
      }
      const active = primary.lines[idx];
      const prev: LyricLine[] = [];
      for (let p = idx - 1; p >= 0 && prev.length < 2; p--) {
        if (primary.lines[p].text.trim()) prev.unshift(primary.lines[p]);
      }
      const next: LyricLine[] = [];
      for (let n = idx + 1; n < primary.lines.length && next.length < 2; n++) {
        if (primary.lines[n].text.trim()) next.push(primary.lines[n]);
      }

      const isBlank = !active.text.trim();
      const trans = isBlank ? null : findAlignedAuxLine(transTrack, primary.lines, idx);

      let roma: LyricLine | null = null;
      if (!isBlank) {
        if (active.roma_words && active.roma_words.length > 0) {
          const joined = active.roma_words.map((w) => w.text).join("").trim();
          if (joined) {
            roma = {
              time: active.time,
              end_time: active.end_time,
              text: joined,
              words: active.roma_words,
              roma_words: active.roma_words,
            };
          }
        }
        if (!roma) {
          roma = findAlignedAuxLine(romaTrack, primary.lines, idx);
        }
      }

      return { active, activeKey: idx, prev, next, trans, roma };
    }

    const ctx = nowPlaying?.lyric_now;
    const active = ctx?.now ?? null;
    return {
      active,
      activeKey: ctx?.index ?? 0,
      prev: ctx?.prev ?? [],
      next: ctx?.next ?? [],
      trans: nowPlaying?.lyric_trans ?? null,
      roma: nowPlaying?.lyric_roma ?? null,
    };
  }, [nowPlaying, lyricTime, demoClockLoop]);

  const activeLine = resolved.active;
  const curText = activeLine?.text ?? "";
  const prevCount = isDesktopTeleprompter
    ? clamp(Math.round(teleprompter?.prevCount ?? 0), 0, 2)
    : showPrevNext
    ? effectStyle === "apple_depth"
      ? 2
      : 1
    : 0;
  const nextCount = isDesktopTeleprompter
    ? clamp(Math.round(teleprompter?.nextCount ?? 2), 0, 2)
    : showPrevNext
    ? effectStyle === "apple_depth"
      ? 2
      : 1
    : 0;
  const prevLines = prevCount > 0 ? resolved.prev.slice(-prevCount) : [];
  const nextLines =
    nextCount > 0
      ? resolved.next.slice(0, nextCount)
      : !curText && resolved.next.length > 0
      ? resolved.next.slice(0, 1)
      : [];
  const romaLine = showRoma && curText.trim() ? resolved.roma : null;
  const transText = showTranslation && curText.trim() ? resolved.trans?.text || "" : "";

  const isEmpty = !nowPlaying || (!curText && prevLines.length === 0 && nextLines.length === 0);

  if (isEmpty) {
    if (isLiveObs) return null;
    const emptyInner = (
      <div
        className={`select-none ${alignCls} ${
          isTransparent ? "px-4 py-2" : `relative overflow-hidden border px-6 py-4 ${surfaceClassName}`
        }`}
        style={{
          width: isDesktopTeleprompter ? "100%" : `${lWidth}px`,
          opacity: lOpacity,
          borderRadius: isTransparent ? undefined : lRadius,
          background: isTransparent ? "transparent" : undefined,
          fontFamily,
        }}
      >
        <div
          className="font-semibold text-slate-200/80"
          style={{
            fontSize: fs(24),
            filter: buildOutlineFilter(strokeWidth, null),
          }}
        >
          等待歌曲歌词滚动中 ♪
        </div>
      </div>
    );
    return isDesktopTeleprompter ? (
      emptyInner
    ) : (
      <ScaledStageBox widthPx={lWidth} scale={lScale} fitViewport={isLiveObs}>
        {emptyInner}
      </ScaledStageBox>
    );
  }

  const { pieces, hasWordTimings } = activeLine
    ? buildRenderPieces(activeLine, showFurigana)
    : { pieces: [], hasWordTimings: false };

  const unfilledColor =
    effectStyle === "clean_broadcast"
      ? hexToRgba(lText, 0.94)
      : effectStyle === "neon_stroke"
      ? hexToRgba(lText, 0.72)
      : hexToRgba(lText, 0.48);

  const glowColor = activeGlow
    ? effectStyle === "neon_stroke"
      ? hexToRgba(lAccent, 0.85)
      : hexToRgba(lAccent, 0.45)
    : null;

  const activeFilter = buildOutlineFilter(
    effectStyle === "clean_broadcast" ? Math.max(2, strokeWidth) : strokeWidth,
    glowColor,
  );
  const subFilter = buildOutlineFilter(Math.max(1, Math.min(strokeWidth, 3)), null);

  const renderKaraokeWord = (
    p: RenderPiece,
    isRomaWord = false,
  ): React.ReactNode => {
    const progress = clamp((lyricTime - p.start) / Math.max(0.04, p.duration), 0, 1);
    const pct = Math.round(progress * 1000) / 10;
    const isActiveWord = progress > 0 && progress < 1;
    const isSung = progress >= 1;

    // Effect-specific per-word transforms & glow
    let transform: string | undefined;
    let extraFilter: string | undefined;
    if (!isRomaWord && lAnim) {
      if (effectStyle === "spring_glow" && isActiveWord) {
        const bell = Math.sin(progress * Math.PI);
        const lift = -(bell * 4.5);
        const sc = 1 + bell * 0.085;
        transform = `translateY(${lift.toFixed(2)}px) scale(${sc.toFixed(3)})`;
        if (activeGlow) {
          extraFilter = `drop-shadow(0 0 ${(6 + bell * 10).toFixed(1)}px ${hexToRgba(lAccent, 0.75)})`;
        }
      } else if (effectStyle === "neon_stroke" && (isActiveWord || isSung)) {
        if (activeGlow) {
          extraFilter = `drop-shadow(0 0 ${isActiveWord ? 14 : 7}px ${hexToRgba(lAccent, isActiveWord ? 0.95 : 0.55)})`;
        }
      }
    }

    const fillColor = isRomaWord ? hexToRgba(lAccent, 0.95) : lAccent;
    const baseColor = isRomaWord ? hexToRgba(lText, 0.52) : unfilledColor;

    const sweepStyle: React.CSSProperties =
      effectStyle === "neon_stroke" && !isRomaWord
        ? {
            backgroundImage: `linear-gradient(90deg, #ffffff 0%, ${fillColor} ${pct}%, ${baseColor} ${pct}%)`,
            WebkitBackgroundClip: "text",
            backgroundClip: "text",
            color: "transparent",
          }
        : {
            backgroundImage: `linear-gradient(90deg, ${fillColor} ${pct}%, ${baseColor} ${pct}%)`,
            WebkitBackgroundClip: "text",
            backgroundClip: "text",
            color: "transparent",
          };

    const inner = (
      <span
        style={{
          display: "inline-block",
          whiteSpace: "pre-wrap",
          ...sweepStyle,
          transform,
          filter: extraFilter,
          transition: isActiveWord ? undefined : "transform 160ms ease-out",
          willChange: isActiveWord ? "transform" : undefined,
        }}
      >
        {p.text}
      </span>
    );

    if (p.ruby) {
      return (
        <ruby key={p.key} className="firefly-ruby">
          {inner}
          <rt
            style={{
              color: progress > 0.05 ? lAccent : hexToRgba(lText, 0.72),
              transition: "color 140ms ease",
            }}
          >
            {p.ruby}
          </rt>
        </ruby>
      );
    }

    return <React.Fragment key={p.key}>{inner}</React.Fragment>;
  };

  const renderRoma = () => {
    if (!romaLine || !romaLine.text.trim()) return null;
    const rWords: LyricWord[] = romaLine.words ?? [];
    if (rWords.length > 0) {
      return (
        <div
          className={`relative mt-1.5 flex flex-wrap gap-y-0.5 ${justifyCls} font-semibold tracking-wide`}
          style={{
            fontSize: fs(16),
            lineHeight: 1.4,
            filter: subFilter,
          }}
        >
          {rWords.map((rw, idx) =>
            renderKaraokeWord(
              {
                key: `rw-${idx}`,
                text: rw.text,
                start: rw.start,
                duration: Math.max(0.04, rw.duration),
              },
              true,
            ),
          )}
        </div>
      );
    }
    return (
      <div
        className="relative mt-1 font-medium tracking-wide opacity-80"
        style={{
          color: hexToRgba(lText, 0.85),
          fontSize: fs(15),
          lineHeight: 1.35,
          filter: subFilter,
        }}
      >
        {romaLine.text}
      </div>
    );
  };

  const hasFuriganaOnActive = Boolean(showFurigana && activeLine?.furigana?.length);
  const activeLineHeight = hasFuriganaOnActive
    ? 1.95
    : effectStyle === "spring_glow"
    ? 1.55
    : 1.42;

  const stageNode = (
    <div
      className={`relative select-none ${alignCls} ${
        isTransparent ? "px-4 py-2.5" : `overflow-hidden border px-6 py-4 ${surfaceClassName}`
      }`}
      style={{
        width: isDesktopTeleprompter ? "100%" : `${lWidth}px`,
        opacity: lOpacity,
        borderRadius: isTransparent ? undefined : lRadius,
        background: isTransparent ? "transparent" : undefined,
        fontFamily,
      }}
    >
      {!isTransparent && lTheme === "cyber" && (
        <div className="cyber-scanlines pointer-events-none absolute inset-0 opacity-70" />
      )}
      {!isTransparent && lTheme === "sakura" && lAnim && (
        <span className="animate-petal pointer-events-none absolute right-8 top-2 h-2 w-3 rounded-full bg-pink-300/75" />
      )}
      {!isTransparent && lTheme === "firefly" && lAnim && (
        <span
          className="animate-firefly pointer-events-none absolute right-6 top-3 h-1.5 w-1.5 rounded-full"
          style={{ backgroundColor: lAccent }}
        />
      )}

      {/* Previous context line(s) */}
      {prevLines.map((pl, idx) => {
        const useDepth = !isDesktopTeleprompter && effectStyle === "apple_depth";
        const isFar = useDepth && prevLines.length === 2 && idx === 0;
        return (
          <div
            key={`prev-${pl.time}-${idx}`}
            className="relative mb-1 truncate font-medium transition-all duration-300"
            style={{
              color: lText,
              fontSize: fs(isDesktopTeleprompter ? 15 : isFar ? 14 : 16),
              lineHeight: 1.45,
              opacity: isDesktopTeleprompter
                ? 0.56
                : useDepth
                ? isFar
                  ? 0.28
                  : 0.56
                : 0.58,
              filter: [
                subFilter,
                useDepth ? `blur(${isFar ? 1.8 : 0.6}px)` : "",
              ]
                .filter(Boolean)
                .join(" "),
              transform: useDepth ? `scale(${isFar ? 0.9 : 0.95})` : undefined,
            }}
          >
            {pl.text}
          </div>
        );
      })}

      {/* Active Karaoke / Furigana Line */}
      <div
        key={`${nowPlaying.item.id}-${resolved.activeKey}`}
        className={`relative mt-1.5 py-1 font-extrabold tracking-wide ${
          lAnim ? "animate-track-enter" : ""
        }`}
        style={{
          fontSize: fs(effectStyle === "apple_depth" ? 32 : 30),
          lineHeight: activeLineHeight,
          filter: activeFilter,
        }}
      >
        {!curText ? (
          <span style={{ color: lAccent }}>
            {(() => {
              const firstNext = nextLines[0];
              const remain =
                isDesktopTeleprompter && firstNext
                  ? Math.ceil(firstNext.time - lyricTime)
                  : 0;
              const isIntro = resolved.prev.length === 0 && nextLines.length > 0;
              if (isDesktopTeleprompter && remain >= 1 && remain <= 60) {
                return isIntro
                  ? `♪ 前奏 · ${remain}s 后开唱 ♪`
                  : `♪ 间奏 · ${remain}s 后进唱 ♪`;
              }
              return isIntro ? "♪ 前奏 · 即将开唱 ♪" : "♪ 间奏中 ♪";
            })()}
          </span>
        ) : hasWordTimings && pieces.length > 0 ? (
          <div className={`flex flex-wrap items-baseline ${justifyCls}`}>
            {pieces.map((p) => renderKaraokeWord(p, false))}
          </div>
        ) : pieces.length > 0 ? (
          <div className={`flex flex-wrap items-baseline ${justifyCls}`} style={{ color: lAccent }}>
            {pieces.map((p) =>
              p.ruby ? (
                <ruby key={p.key} className="firefly-ruby">
                  <span>{p.text}</span>
                  <rt style={{ color: hexToRgba(lText, 0.86) }}>{p.ruby}</rt>
                </ruby>
              ) : (
                <span key={p.key}>{p.text}</span>
              ),
            )}
          </div>
        ) : (
          <span style={{ color: lAccent }}>{curText}</span>
        )}
      </div>

      {/* Romanization / Word-Level Pronunciation Track */}
      {renderRoma()}

      {/* Bilingual Chinese Translation Track */}
      {transText && (
        <div
          className="relative mt-1 font-semibold opacity-95"
          style={{
            color: lText,
            fontSize: fs(19),
            lineHeight: 1.4,
            filter: subFilter,
          }}
        >
          {transText}
        </div>
      )}

      {/* Next context line(s) */}
      {nextLines.map((nl, idx) => {
        if (isDesktopTeleprompter) {
          const isImmediateNext = idx === 0;
          return (
            <div
              key={`next-${nl.time}-${idx}`}
              className={`relative transition-all duration-200 ${
                isImmediateNext
                  ? "mt-2 flex flex-wrap items-center justify-center gap-1.5 break-words font-semibold"
                  : "mt-1 truncate font-medium"
              }`}
              style={{
                color: lText,
                fontSize: fs(isImmediateNext ? 20 : 15),
                lineHeight: 1.4,
                opacity: isImmediateNext ? 0.92 : 0.62,
                filter: subFilter,
              }}
            >
              {isImmediateNext && (
                <span
                  className="inline-flex shrink-0 items-center rounded border px-1.5 py-0.5 font-mono text-[10px] font-bold tracking-wider uppercase"
                  style={{
                    color: lAccent,
                    borderColor: hexToRgba(lAccent, 0.45),
                    backgroundColor: "rgba(15, 23, 42, 0.68)",
                  }}
                >
                  下一句
                </span>
              )}
              <span>{nl.text}</span>
            </div>
          );
        }

        const isFar = effectStyle === "apple_depth" && idx === 1;
        return (
          <div
            key={`next-${nl.time}-${idx}`}
            className="relative mt-1.5 truncate font-medium transition-all duration-300"
            style={{
              color: lText,
              fontSize: fs(isFar ? 14 : 16),
              lineHeight: 1.45,
              opacity: effectStyle === "apple_depth" ? (isFar ? 0.28 : 0.56) : 0.68,
              filter: [
                subFilter,
                effectStyle === "apple_depth" ? `blur(${isFar ? 1.8 : 0.6}px)` : "",
              ]
                .filter(Boolean)
                .join(" "),
              transform: effectStyle === "apple_depth" ? `scale(${isFar ? 0.9 : 0.95})` : undefined,
            }}
          >
            {nl.text}
          </div>
        );
      })}
    </div>
  );

  return isDesktopTeleprompter ? (
    stageNode
  ) : (
    <ScaledStageBox widthPx={lWidth} scale={lScale} fitViewport={isLiveObs}>
      {stageNode}
    </ScaledStageBox>
  );
};
