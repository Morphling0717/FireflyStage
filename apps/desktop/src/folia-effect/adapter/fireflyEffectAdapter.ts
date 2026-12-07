import type {
  EffectWidgetConfig,
  LyricLine as FireflyLyricLine,
  Lyrics as FireflyLyrics,
} from "../../types";
import type { Line, LyricAlternateText, LyricData, LyricSyllable, Theme, Word } from "../vendor/types";

const INTERLUDE_GAP_SECS = 3.2;
const LAST_LINE_FALLBACK_SECS = 6.0;

/**
 * Rewrite external HTTP(S) album covers through FireflyStage's SSRF-guarded `/proxy/image`
 * (which returns `Access-Control-Allow-Origin: *`) so Canvas `extractColors` works cleanly
 * inside OBS CEF without CORS taint errors. Local `/api/capture/cover/...` & `data:` pass through.
 */
export function rewriteCoverUrlForCors(rawUrl: string | null | undefined): string | null {
  const trimmed = (rawUrl ?? "").trim();
  if (!trimmed) return null;
  if (
    trimmed.startsWith("/") ||
    trimmed.startsWith("data:") ||
    trimmed.startsWith("blob:")
  ) {
    return trimmed;
  }
  // Rewrite FireflyStage local capture covers (`http://127.0.0.1:{port}/api/capture/cover/{token}`)
  // to same-origin relative paths so `/proxy/image` SSRF guard never rejects them with HTTP 400
  // and Dual-PC LAN OBS setups resolve them against the FireflyStage host cleanly!
  const capMatch = trimmed.match(/^https?:\/\/(?:127\.0\.0\.1|localhost|\[::1\])(?::\d+)?(\/api\/capture\/cover\/[^\s?#]+)/i);
  if (capMatch) {
    return capMatch[1];
  }
  if (/^https?:\/\//i.test(trimmed)) {
    return `/proxy/image?url=${encodeURIComponent(trimmed)}`;
  }
  return null;
}

function findMatchingTrackLine(
  trackLines: FireflyLyricLine[],
  targetTime: number,
  maxDeltaSec: number,
): FireflyLyricLine | null {
  if (trackLines.length === 0) return null;
  let best: FireflyLyricLine | null = null;
  let bestDelta = maxDeltaSec + 1e-6;
  for (const line of trackLines) {
    const dt = Math.abs(line.time - targetTime);
    if (dt < bestDelta) {
      bestDelta = dt;
      best = line;
    }
  }
  return best && best.text.trim() ? best : null;
}

function selectPrimaryTrack(tracks: FireflyLyrics[]): FireflyLyrics | null {
  if (!tracks || tracks.length === 0) return null;
  const nonEmpty = tracks.filter((t) => t.lines && t.lines.length > 0);
  if (nonEmpty.length === 0) return null;
  const main = nonEmpty.find((t) => {
    const l = (t.lang || "").toLowerCase();
    return l !== "trans" && l !== "translation" && l !== "roma" && l !== "romanization";
  });
  return main ?? nonEmpty[0];
}

function selectTrackByKind(tracks: FireflyLyrics[], kind: "trans" | "roma"): FireflyLyricLine[] {
  const hit = tracks.find((t) => {
    const l = (t.lang || "").toLowerCase();
    if (kind === "trans") return l === "trans" || l === "translation" || l === "tlyric";
    return l === "roma" || l === "romanization" || l === "romalrc";
  });
  return hit?.lines ?? [];
}

/**
 * Convert FireflyStage's 5-dimensional `Lyrics[]` (original + word timings + translation +
 * romanization + Japanese furigana) into Folia's `LyricData` with monotonic convergence
 * and automatic `……` interlude markers across gaps > 3.2s.
 */
export function mapFireflyLyricsToFolia(
  tracks: FireflyLyrics[] | undefined | null,
  durationSecs: number,
  title?: string,
  artist?: string,
): LyricData | null {
  if (!tracks || tracks.length === 0) return null;
  const primary = selectPrimaryTrack(tracks);
  if (!primary) return null;

  const usable = primary.lines.filter((l) => Number.isFinite(l.time) && l.text.trim().length > 0);
  if (usable.length === 0) return null;

  const transLines = selectTrackByKind(tracks, "trans");
  const romaLines = selectTrackByKind(tracks, "roma");

  // Preserve authentic start timestamps (only clamp against previous line's START so duet/sustained
  // word tails never cascade cumulative multi-second lag onto subsequent lines!)
  const starts: number[] = [];
  let prevStart = 0;
  for (const l of usable) {
    const baseStart =
      l.words && l.words.length > 0
        ? Math.min(l.time, l.words[0].start)
        : l.time;
    const start = Math.max(0, baseStart, prevStart);
    starts.push(start);
    prevStart = start;
  }

  const outLines: Line[] = [];
  let hasAnyWordTiming = false;

  for (let i = 0; i < usable.length; i += 1) {
    const src = usable[i];
    const startTime = starts[i];
    const nextStart = i + 1 < starts.length ? starts[i + 1] : undefined;

    // Anchor window: ≤ 0.50s and ≤ 45% of gap to adjacent line (matches Rust align_active_lyrics)
    const prevGap = i > 0 ? startTime - starts[i - 1] : 2.0;
    const nextGap = nextStart !== undefined ? nextStart - startTime : 2.0;
    const anchorWindow = Math.min(0.5, Math.max(0.15, Math.min(prevGap, nextGap) * 0.45));

    const matchedTrans = findMatchingTrackLine(transLines, src.time, anchorWindow);
    const matchedRoma = findMatchingTrackLine(romaLines, src.time, anchorWindow);

    const hasWords = Boolean(src.words && src.words.length > 0);
    if (hasWords) hasAnyWordTiming = true;

    let rawEnd: number;
    if (hasWords && src.words) {
      rawEnd = src.words.reduce(
        (acc, w) => Math.max(acc, w.start + Math.max(0.04, w.duration)),
        startTime + 0.3,
      );
    } else if (src.end_time && src.end_time > startTime) {
      rawEnd = src.end_time;
    } else if (nextStart !== undefined) {
      const gap = nextStart - startTime;
      const readingCap = src.text.length * 0.45 + 2.2;
      rawEnd = gap > readingCap && gap > 5.0 ? startTime + readingCap : nextStart;
    } else {
      rawEnd =
        durationSecs > startTime + 0.5
          ? Math.min(durationSecs, startTime + LAST_LINE_FALLBACK_SECS)
          : startTime + LAST_LINE_FALLBACK_SECS;
    }

    let endTime: number;
    if (nextStart === undefined) {
      endTime = Math.max(startTime + 0.2, rawEnd);
    } else if (rawEnd >= nextStart || nextStart - rawEnd <= INTERLUDE_GAP_SECS) {
      endTime = Math.max(startTime + 0.15, nextStart);
    } else {
      endTime = Math.max(startTime + 0.2, rawEnd);
    }

    const words: Word[] =
      hasWords && src.words
        ? src.words.map((w) => {
            const ws = Math.max(startTime, w.start);
            const we = Math.max(ws + 0.04, w.start + Math.max(0.04, w.duration));
            const syllable: LyricSyllable = {
              text: w.text,
              startTime: ws,
              endTime: we,
              endsWithSpace: /\s$/.test(w.text),
            };
            return {
              text: w.text,
              startTime: ws,
              endTime: we,
              syllables: [syllable],
            };
          })
        : [{ text: src.text, startTime, endTime }];

    const translation = matchedTrans?.text.trim() || undefined;
    const romanization =
      matchedRoma?.text.trim() ||
      (src.roma_words && src.roma_words.length > 0
        ? src.roma_words.map((w) => w.text).join("").trim()
        : undefined);

    const alternateTexts: LyricAlternateText[] = [];
    if (translation) {
      alternateTexts.push({ role: "translation", text: translation });
    }
    if (romanization) {
      alternateTexts.push({ role: "romanization", text: romanization });
    }

    outLines.push({
      id: `ff-line-${i}`,
      words,
      startTime,
      endTime,
      fullText: src.text,
      translation,
      romanization,
      alternateTexts: alternateTexts.length > 0 ? alternateTexts : undefined,
    });

    // Insert interlude line when gap before next lyric exceeds INTERLUDE_GAP_SECS
    if (nextStart !== undefined && nextStart - endTime > INTERLUDE_GAP_SECS) {
      outLines.push({
        id: `ff-interlude-${i}`,
        words: [{ text: "……", startTime: endTime, endTime: nextStart }],
        startTime: endTime,
        endTime: nextStart,
        fullText: "……",
      });
    }
  }

  return {
    lines: outLines,
    title: title?.trim() || undefined,
    artist: artist?.trim() || undefined,
    isWordByWord: hasAnyWordTiming,
  };
}

/**
 * Fast binary search locating the active lyric line at `timeSec`.
 */
export function findLatestActiveLineIndex(lines: readonly Line[], timeSec: number): number {
  if (!lines || lines.length === 0) return -1;
  let lo = 0;
  let hi = lines.length - 1;
  let ans = -1;
  while (lo <= hi) {
    const mid = (lo + hi) >> 1;
    if (lines[mid].startTime <= timeSec + 0.02) {
      ans = mid;
      lo = mid + 1;
    } else {
      hi = mid - 1;
    }
  }
  return ans;
}

/**
 * Build custom Theme when user selects `color_mode === "custom"`.
 */
export function buildCustomEffectTheme(cfg: EffectWidgetConfig): Theme {
  return {
    name: "FireflyCustom",
    backgroundColor: cfg.background_color || "#090d1a",
    primaryColor: cfg.primary_color || "#f8fafc",
    accentColor: cfg.accent_color || "#f5b95f",
    secondaryColor: cfg.secondary_color || "#38bdf8",
    fontStyle: "sans",
    fontFamily: cfg.font_family || undefined,
    fontWeight: cfg.font_weight || 600,
    animationIntensity: "normal",
    lyricsIcons: ["Sparkles", "Music", "Star", "Disc3", "Feather"],
  };
}

/**
 * Looping demo song (word-by-word karaoke + Chinese translation + romanization)
 * used in OverlayStudio preview when no real song is playing.
 */
export const EFFECT_PREVIEW_DEMO_DURATION = 20.0;

export const EFFECT_PREVIEW_DEMO_LYRICS: LyricData = {
  title: "夜に駆ける (Into The Night)",
  artist: "YOASOBI",
  isWordByWord: true,
  lines: [
    {
      id: "demo-0",
      startTime: 0.2,
      endTime: 4.8,
      fullText: "沈むように溶けてゆくように",
      translation: "仿佛下沉般 仿佛融化般",
      romanization: "shizumu you ni tokete yuku you ni",
      words: [
        { text: "沈", startTime: 0.2, endTime: 0.7 },
        { text: "む", startTime: 0.7, endTime: 1.0 },
        { text: "よ", startTime: 1.0, endTime: 1.3 },
        { text: "う", startTime: 1.3, endTime: 1.6 },
        { text: "に", startTime: 1.6, endTime: 2.0 },
        { text: "溶", startTime: 2.0, endTime: 2.5 },
        { text: "け", startTime: 2.5, endTime: 2.85 },
        { text: "て", startTime: 2.85, endTime: 3.2 },
        { text: "ゆ", startTime: 3.2, endTime: 3.55 },
        { text: "く", startTime: 3.55, endTime: 3.9 },
        { text: "よ", startTime: 3.9, endTime: 4.2 },
        { text: "う", startTime: 4.2, endTime: 4.5 },
        { text: "に", startTime: 4.5, endTime: 4.8 },
      ],
    },
    {
      id: "demo-1",
      startTime: 4.9,
      endTime: 9.6,
      fullText: "二人だけの空が広がる夜に",
      translation: "在只属于两人的星空舒展的夜里",
      romanization: "futari dake no sora ga hirogaru yoru ni",
      words: [
        { text: "二", startTime: 4.9, endTime: 5.3 },
        { text: "人", startTime: 5.3, endTime: 5.7 },
        { text: "だ", startTime: 5.7, endTime: 6.0 },
        { text: "け", startTime: 6.0, endTime: 6.3 },
        { text: "の", startTime: 6.3, endTime: 6.6 },
        { text: "空", startTime: 6.6, endTime: 7.1 },
        { text: "が", startTime: 7.1, endTime: 7.4 },
        { text: "広", startTime: 7.4, endTime: 7.85 },
        { text: "が", startTime: 7.85, endTime: 8.2 },
        { text: "る", startTime: 8.2, endTime: 8.55 },
        { text: "夜", startTime: 8.55, endTime: 9.1 },
        { text: "に", startTime: 9.1, endTime: 9.6 },
      ],
    },
    {
      id: "demo-2",
      startTime: 9.8,
      endTime: 14.8,
      fullText: "騒がしい日々に笑えない君に",
      translation: "向着喧嚣日常里无法展露笑颜的你",
      romanization: "sawagashii hibi ni waraenai kimi ni",
      words: [
        { text: "騒", startTime: 9.8, endTime: 10.2 },
        { text: "が", startTime: 10.2, endTime: 10.5 },
        { text: "し", startTime: 10.5, endTime: 10.8 },
        { text: "い", startTime: 10.8, endTime: 11.1 },
        { text: "日", startTime: 11.1, endTime: 11.5 },
        { text: "々", startTime: 11.5, endTime: 11.9 },
        { text: "に", startTime: 11.9, endTime: 12.2 },
        { text: "笑", startTime: 12.2, endTime: 12.65 },
        { text: "え", startTime: 12.65, endTime: 13.0 },
        { text: "な", startTime: 13.0, endTime: 13.35 },
        { text: "い", startTime: 13.35, endTime: 13.7 },
        { text: "君", startTime: 13.7, endTime: 14.25 },
        { text: "に", startTime: 14.25, endTime: 14.8 },
      ],
    },
    {
      id: "demo-3",
      startTime: 15.0,
      endTime: 19.6,
      fullText: "思い付く限り眩しい明日を",
      translation: "献上所能想象到的最耀眼的明天",
      romanization: "omoitsuku kagiri mabushii asu wo",
      words: [
        { text: "思", startTime: 15.0, endTime: 15.45 },
        { text: "い", startTime: 15.45, endTime: 15.75 },
        { text: "付", startTime: 15.75, endTime: 16.15 },
        { text: "く", startTime: 16.15, endTime: 16.5 },
        { text: "限", startTime: 16.5, endTime: 16.95 },
        { text: "り", startTime: 16.95, endTime: 17.3 },
        { text: "眩", startTime: 17.3, endTime: 17.75 },
        { text: "し", startTime: 17.75, endTime: 18.1 },
        { text: "い", startTime: 18.1, endTime: 18.45 },
        { text: "明", startTime: 18.45, endTime: 18.9 },
        { text: "日", startTime: 18.9, endTime: 19.25 },
        { text: "を", startTime: 19.25, endTime: 19.6 },
      ],
    },
  ],
};
