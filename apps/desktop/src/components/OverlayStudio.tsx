import React, { useEffect, useMemo, useRef, useState } from "react";
import {
  Activity,
  AlignCenter,
  AlignLeft,
  AlignRight,
  Check,
  Copy,
  Eye,
  EyeOff,
  ExternalLink,
  Film,
  Layout,
  Loader2,
  Music2,
  Palette,
  Plug,
  RefreshCw,
  RotateCcw,
  Search,
  Sparkles,
  Type,
  Wand2,
} from "lucide-react";
import { fireflyApi, isTauriRuntime } from "../api/bridge";
import {
  REDACTED_OBS_PASSWORD,
  resolveLyricsWidget,
  resolveSpectrumWidget,
  resolveVideoWidget,
  stageOutputToNowPlaying,
  type AppConfig,
  type LyricsWidgetConfig,
  type NowPlaying,
  type ObsProbeStatus,
  type ObsSourceParam,
  type OverlayConfig,
  type PlayerStatus,
  type QueueItem,
  type SpectrumWidgetConfig,
  type StageSnapshot,
  type VideoWidgetConfig,
} from "../types";
import { ObsOverlayView, type ObsWidgetMode } from "./ObsOverlayView";

interface OverlayStudioProps {
  snapshot: StageSnapshot;
}

const BOARD_THEMES = [
  { id: "firefly", name: "萤火微光", desc: "暮夜深靛 + 暖琥珀微粒（默认）", accent: "#f5b95f" },
  { id: "glass", name: "极简毛玻璃", desc: "通透雾面玻璃 + 纯净排版", accent: "#e2e8f0" },
  { id: "vinyl", name: "黑胶唱片机", desc: "旋转圆盘 + 唱臂复古", accent: "#fb923c" },
  { id: "cyber", name: "赛博霓虹", desc: "冷青扫描线 + 电竞 HUD", accent: "#22d3ee" },
  { id: "sakura", name: "樱花和风", desc: "柔和樱粉微光 + 飘落樱瓣", accent: "#f472b6" },
  { id: "bar", name: "游戏极简条", desc: "超薄单行横条 · 零遮挡画面", accent: "#34d399" },
];

const VIDEO_THEMES = [
  { id: "minimal", name: "纯净无框", desc: "无边框满屏视频，零额外装饰", accent: "#38bdf8" },
  { id: "firefly", name: "萤火微光", desc: "暖琥珀微光描边框架", accent: "#f5b95f" },
  { id: "glass", name: "极简毛玻璃", desc: "通透银白细边框", accent: "#e2e8f0" },
  { id: "vinyl", name: "黑胶暖调", desc: "复古暖棕影院边框", accent: "#fb923c" },
  { id: "cyber", name: "赛博霓虹", desc: "青蓝霓虹边框 + 轻扫描线", accent: "#22d3ee" },
  { id: "sakura", name: "樱花和风", desc: "柔粉渐变影院边框", accent: "#f472b6" },
];

const LYRICS_THEMES = [
  { id: "transparent", name: "纯透明描边", desc: "无底板纯文字高对比描边（默认）", accent: "#f5b95f" },
  { id: "pill", name: "柔光字幕条", desc: "轻暗半透明胶囊底衬，复杂背景更清晰", accent: "#63c7ff" },
  { id: "firefly", name: "萤火微光", desc: "深靛底板 + 萤火微粒", accent: "#f5b95f" },
  { id: "glass", name: "极简毛玻璃", desc: "银白清透字幕卡", accent: "#e2e8f0" },
  { id: "vinyl", name: "黑胶暖调", desc: "复古暖暗底字幕卡", accent: "#fb923c" },
  { id: "cyber", name: "赛博霓虹", desc: "霓虹青框 + 扫描线底纹", accent: "#22d3ee" },
  { id: "sakura", name: "樱花和风", desc: "柔粉字幕底 + 飘落花瓣", accent: "#f472b6" },
];

const LYRICS_EFFECT_PRESETS = [
  {
    id: "karaoke_sweep",
    name: "卡拉OK渐进扫光",
    desc: "60fps 逐字平滑填色，经典流畅",
    needsWordTiming: true,
  },
  {
    id: "spring_glow",
    name: "逐字弹跳发光",
    desc: "当前唱到的字轻盈跃起并伴随辉光",
    needsWordTiming: true,
  },
  {
    id: "apple_depth",
    name: "Apple Music 景深",
    desc: "5 行纵深微虚化滚动，沉浸感拉满（全曲通用）",
    needsWordTiming: false,
  },
  {
    id: "neon_stroke",
    name: "霓虹渐变描边",
    desc: "高饱和双层发光，夜场/赛博风绝配",
    needsWordTiming: true,
  },
  {
    id: "clean_broadcast",
    name: "高对比清晰字幕",
    desc: "锐利描边零干扰，适合高动态游戏画面（全曲通用）",
    needsWordTiming: false,
  },
] as const;

const SPECTRUM_STYLES = [
  { id: "mirror", name: "居中镜面对称（默认）", desc: "低频居中向两侧与上下优雅对称扩散" },
  { id: "bars", name: "经典律动频谱柱", desc: "32 段对数听觉能量柱 + 缓慢下落峰值帽" },
  { id: "wave", name: "丝滑能量声波", desc: "双面对称贝塞尔声波丝带，柔和不刺眼" },
  { id: "ring", name: "圆形脉冲星环", desc: "360° 放射光环随重低音呼吸律动" },
] as const;

const SPECTRUM_THEMES = [
  { id: "transparent", name: "纯透明悬浮（推荐）", desc: "无背景纯频谱直浮直播画面", accent: "#f5b95f" },
  { id: "firefly", name: "萤火微光底板", desc: "深靛玻璃圆角底框", accent: "#f5b95f" },
  { id: "glass", name: "极简毛玻璃", desc: "通透雾面玻璃卡片", accent: "#e2e8f0" },
  { id: "cyber", name: "赛博霓虹", desc: "电光青冷色扫描底框", accent: "#22d3ee" },
  { id: "sakura", name: "樱夜绯云", desc: "粉紫柔光底框", accent: "#f472b6" },
] as const;

const ACCENT_PRESETS = ["#f5b95f", "#38bdf8", "#f472b6", "#34d399", "#a78bfa", "#fb7185", "#ffffff"];

const DEMO_AUDIO_NOW_PLAYING: NowPlaying = {
  item: {
    id: "demo-audio",
    media: {
      title: "夜に駆ける (Into The Night)",
      artist: "YOASOBI",
      artists: ["YOASOBI"],
      album: "THE BOOK",
      cover: { url: "" },
      duration_secs: 261,
      media_kind: "audio",
      meta: { provider: "qq", identifier: "000akynZ2Rbro5" },
    },
    requester: { uid: "1", name: "萤火舰长", is_admin: false, guard_level: 3 },
    playback_mode: "audio_only",
    priority: "captain",
    requested_at_ms: 0,
    is_idle: false,
  },
  effective_mode: "audio_only",
  duration_secs: 261,
  position_secs: 94.0,
  lyrics: [],
  lyric_now: {
    now: {
      time: 94.0,
      end_time: 97.6,
      text: "騒がしい日々に笑えない君に",
      words: [
        { start: 94.0, duration: 0.35, text: "騒" },
        { start: 94.35, duration: 0.25, text: "が" },
        { start: 94.6, duration: 0.25, text: "し" },
        { start: 94.85, duration: 0.22, text: "い" },
        { start: 95.07, duration: 0.28, text: "日" },
        { start: 95.35, duration: 0.28, text: "々" },
        { start: 95.63, duration: 0.22, text: "に" },
        { start: 95.85, duration: 0.35, text: "笑" },
        { start: 96.2, duration: 0.25, text: "え" },
        { start: 96.45, duration: 0.25, text: "な" },
        { start: 96.7, duration: 0.25, text: "い" },
        { start: 96.95, duration: 0.38, text: "君" },
        { start: 97.33, duration: 0.27, text: "に" },
      ],
      roma_words: [
        { start: 94.0, duration: 0.35, text: "sawa" },
        { start: 94.35, duration: 0.25, text: "ga" },
        { start: 94.6, duration: 0.25, text: "shi" },
        { start: 94.85, duration: 0.22, text: "i " },
        { start: 95.07, duration: 0.28, text: "hi" },
        { start: 95.35, duration: 0.28, text: "bi " },
        { start: 95.63, duration: 0.22, text: "ni " },
        { start: 95.85, duration: 0.35, text: "wara" },
        { start: 96.2, duration: 0.25, text: "e" },
        { start: 96.45, duration: 0.25, text: "na" },
        { start: 96.7, duration: 0.25, text: "i " },
        { start: 96.95, duration: 0.38, text: "kimi " },
        { start: 97.33, duration: 0.27, text: "ni" },
      ],
      furigana: [
        { text: "騒", ruby: "さわ" },
        { text: "がしい" },
        { text: "日々", ruby: "ひび" },
        { text: "に" },
        { text: "笑", ruby: "わら" },
        { text: "えない" },
        { text: "君", ruby: "きみ" },
        { text: "に" },
      ],
    },
    index: 12,
    total: 40,
    prev: [
      { time: 86, text: "二人だけの空が広がる夜に" },
      { time: 90, text: "沈むように溶けてゆくように" },
    ],
    next: [
      { time: 98, text: "思い付く限り眩しい明日を" },
      { time: 102, text: "明けない夜に落ちてゆく前に" },
    ],
  },
  lyric_trans: { time: 94.0, text: "向着喧嚣日常里无法展露笑颜的你" },
  lyric_roma: {
    time: 94.0,
    end_time: 97.6,
    text: "sawagashii hibi ni waraenai kimi ni",
    words: [
      { start: 94.0, duration: 0.35, text: "sawa" },
      { start: 94.35, duration: 0.25, text: "ga" },
      { start: 94.6, duration: 0.25, text: "shi" },
      { start: 94.85, duration: 0.22, text: "i " },
      { start: 95.07, duration: 0.28, text: "hi" },
      { start: 95.35, duration: 0.28, text: "bi " },
      { start: 95.63, duration: 0.22, text: "ni " },
      { start: 95.85, duration: 0.35, text: "wara" },
      { start: 96.2, duration: 0.25, text: "e" },
      { start: 96.45, duration: 0.25, text: "na" },
      { start: 96.7, duration: 0.25, text: "i " },
      { start: 96.95, duration: 0.38, text: "kimi " },
      { start: 97.33, duration: 0.27, text: "ni" },
    ],
  },
};

const DEMO_VIDEO_NOW_PLAYING: NowPlaying = {
  item: {
    id: "demo-video",
    media: {
      title: "【4K60FPS】周杰伦 - 晴天 Live 现场版",
      artist: "Bilibili Music",
      artists: ["Bilibili Music"],
      album: "Bilibili",
      cover: { url: "" },
      duration_secs: 270,
      media_kind: "video",
      meta: { provider: "bilibili-video", identifier: "BV1GJ411x7h7" },
    },
    requester: { uid: "2", name: "熬夜观众A", is_admin: false, guard_level: 3 },
    playback_mode: "video_stage",
    priority: "captain",
    requested_at_ms: 0,
    is_idle: false,
  },
  effective_mode: "video_stage",
  proxy_url: null,
  duration_secs: 270,
  position_secs: 76,
  lyrics: [],
};

const DEMO_QUEUE: QueueItem[] = [
  {
    id: "q1",
    media: {
      title: "【4K60FPS】周杰伦 - 晴天 Live 现场版",
      artist: "Bilibili Music",
      artists: ["Bilibili Music"],
      album: "Bilibili",
      cover: { url: "" },
      duration_secs: 270,
      media_kind: "video",
      meta: { provider: "bilibili-video", identifier: "BV1GJ411x7h7" },
    },
    requester: { uid: "2", name: "熬夜观众A", is_admin: false, guard_level: 0 },
    playback_mode: "video_stage",
    priority: "normal",
    requested_at_ms: 0,
    is_idle: false,
  },
  {
    id: "q2",
    media: {
      title: "打上花火",
      artist: "DAOKO / 米津玄師",
      artists: ["DAOKO", "米津玄師"],
      album: "打上花火",
      cover: { url: "" },
      duration_secs: 289,
      media_kind: "audio",
      meta: { provider: "qq", identifier: "001" },
    },
    requester: { uid: "3", name: "路过听歌酱", is_admin: false, guard_level: 0 },
    playback_mode: "audio_only",
    priority: "normal",
    requested_at_ms: 0,
    is_idle: false,
  },
  {
    id: "q3",
    media: {
      title: "晴天",
      artist: "周杰伦",
      artists: ["周杰伦"],
      album: "叶惠美",
      cover: { url: "" },
      duration_secs: 269,
      media_kind: "audio",
      meta: { provider: "netease", identifier: "186016" },
    },
    requester: { uid: "4", name: "奶茶不加糖", is_admin: false, guard_level: 0 },
    playback_mode: "audio_only",
    priority: "normal",
    requested_at_ms: 0,
    is_idle: false,
  },
  {
    id: "q4",
    media: {
      title: "富士山下",
      artist: "陈奕迅",
      artists: ["陈奕迅"],
      album: "What's Going On...?",
      cover: { url: "" },
      duration_secs: 259,
      media_kind: "audio",
      meta: { provider: "kuwo", identifier: "004" },
    },
    requester: { uid: "5", name: "深夜单曲循环", is_admin: false, guard_level: 0 },
    playback_mode: "audio_only",
    priority: "normal",
    requested_at_ms: 0,
    is_idle: false,
  },
  {
    id: "q5",
    media: {
      title: "Lemon",
      artist: "米津玄師",
      artists: ["米津玄師"],
      album: "Lemon",
      cover: { url: "" },
      duration_secs: 255,
      media_kind: "audio",
      meta: { provider: "netease", identifier: "536622304" },
    },
    requester: { uid: "6", name: "摸鱼听歌人", is_admin: false, guard_level: 0 },
    playback_mode: "audio_only",
    priority: "normal",
    requested_at_ms: 0,
    is_idle: false,
  },
  {
    id: "q6",
    media: {
      title: "起风了",
      artist: "买辣椒也用券",
      artists: ["买辣椒也用券"],
      album: "起风了",
      cover: { url: "" },
      duration_secs: 325,
      media_kind: "audio",
      meta: { provider: "kugou", identifier: "006" },
    },
    requester: { uid: "7", name: "第6位排队的观众", is_admin: false, guard_level: 0 },
    playback_mode: "audio_only",
    priority: "normal",
    requested_at_ms: 0,
    is_idle: false,
  },
];

interface FontFamilyPickerProps {
  label: string;
  value: string;
  fonts: string[];
  loading: boolean;
  accentTone: "amber" | "sky" | "emerald";
  onRefresh: () => void;
  onChange: (family: string) => void;
}

const FontFamilyPicker: React.FC<FontFamilyPickerProps> = ({
  label,
  value,
  fonts,
  loading,
  accentTone,
  onRefresh,
  onChange,
}) => {
  const [filter, setFilter] = useState("");
  const filtered = useMemo(() => {
    const q = filter.trim().toLowerCase();
    if (!q) return fonts;
    return fonts.filter((f) => f.toLowerCase().includes(q));
  }, [fonts, filter]);

  const activeCls =
    accentTone === "sky"
      ? "border-sky-400/50 bg-sky-400/20 text-sky-100"
      : accentTone === "emerald"
      ? "border-emerald-400/50 bg-emerald-400/20 text-emerald-100"
      : "border-amber-300/50 bg-amber-400/20 text-amber-100";

  return (
    <div className="space-y-2 rounded-2xl border border-white/10 bg-white/[0.025] p-3">
      <div className="flex items-center justify-between gap-2">
        <div className="flex items-center gap-1.5 text-xs font-semibold text-slate-200">
          <Type className="h-3.5 w-3.5 opacity-80" />
          <span>{label}</span>
          <span className="font-mono text-[10px] font-normal text-slate-400">
            ({fonts.length} 个本机字体)
          </span>
        </div>
        <div className="flex items-center gap-1">
          {value && (
            <button
              onClick={() => onChange("")}
              className="inline-flex items-center gap-1 rounded-lg border border-white/10 bg-white/5 px-2 py-0.5 text-[11px] text-slate-300 hover:text-white"
              title="恢复软件默认字体"
            >
              <RotateCcw className="h-3 w-3" /> 恢复默认
            </button>
          )}
          <button
            onClick={onRefresh}
            disabled={loading}
            className="rounded-lg border border-white/10 bg-white/5 p-1 text-slate-400 hover:text-white disabled:opacity-50"
            title="重新扫描电脑已安装字体"
          >
            <RefreshCw className={`h-3 w-3 ${loading ? "animate-spin" : ""}`} />
          </button>
        </div>
      </div>

      <div className="flex flex-wrap items-center gap-2">
        <div className="relative min-w-[160px] flex-1">
          <Search className="pointer-events-none absolute left-2.5 top-1/2 h-3 w-3 -translate-y-1/2 text-slate-500" />
          <input
            value={filter}
            onChange={(e) => setFilter(e.target.value)}
            placeholder="搜索已安装字体（如 微软雅黑 / 楷体 / 思源 / 霞鹜）..."
            className="w-full rounded-xl border border-white/10 bg-black/40 py-1.5 pl-7 pr-2.5 text-xs text-white outline-none focus:border-white/30"
          />
        </div>
        <select
          value={value}
          onChange={(e) => onChange(e.target.value)}
          style={value ? { fontFamily: `"${value}", sans-serif` } : undefined}
          className="max-w-[160px] rounded-xl border border-white/10 bg-[#0d111e] px-2.5 py-1.5 text-xs text-slate-100 outline-none focus:border-white/30"
        >
          <option value="" className="bg-[#0d111e]">
            默认系统字体
          </option>
          {value && !fonts.includes(value) && (
            <option value={value} className="bg-[#0d111e]">
              {value}
            </option>
          )}
          {filtered.map((f) => (
            <option key={f} value={f} className="bg-[#0d111e]">
              {f}
            </option>
          ))}
        </select>
      </div>

      {filtered.length > 0 && (
        <div className="flex max-h-24 flex-wrap gap-1.5 overflow-y-auto pr-1 pt-0.5">
          <button
            onClick={() => onChange("")}
            className={`rounded-lg border px-2 py-1 text-[11px] transition-colors ${
              !value
                ? activeCls
                : "border-white/10 bg-black/25 text-slate-300 hover:border-white/25 hover:text-white"
            }`}
          >
            默认字体
          </button>
          {filtered.slice(0, 60).map((f) => (
            <button
              key={f}
              onClick={() => onChange(f)}
              style={{ fontFamily: `"${f}", "Microsoft YaHei UI", sans-serif` }}
              className={`rounded-lg border px-2 py-1 text-[11px] transition-colors ${
                value === f
                  ? activeCls
                  : "border-white/10 bg-black/25 text-slate-300 hover:border-white/25 hover:text-white"
              }`}
              title={`点击应用本机字体：${f}`}
            >
              {f}
            </button>
          ))}
        </div>
      )}
    </div>
  );
};

export const OverlayStudio: React.FC<OverlayStudioProps> = ({ snapshot }) => {
  const [useDemoData, setUseDemoData] = useState(true);
  const [activeWidget, setActiveWidget] = useState<"board" | "video" | "lyrics" | "spectrum">("board");
  const [urlSourceMode, setUrlSourceMode] = useState<ObsSourceParam>("auto");
  const [copiedKey, setCopiedKey] = useState<string | null>(null);
  const [systemFonts, setSystemFonts] = useState<string[]>([]);
  const [loadingFonts, setLoadingFonts] = useState(false);

  // OBS process detection & OBS WebSocket v5 one-click source injection
  const obsHasSavedPw = snapshot.config.obs_ws?.password === REDACTED_OBS_PASSWORD;
  const [obsHost, setObsHost] = useState(snapshot.config.obs_ws?.host || "127.0.0.1");
  const [obsPort, setObsPort] = useState(String(snapshot.config.obs_ws?.port || 4455));
  const [obsPassword, setObsPassword] = useState(
    obsHasSavedPw ? "" : snapshot.config.obs_ws?.password || "",
  );
  const [showObsPw, setShowObsPw] = useState(false);
  const [obsStatus, setObsStatus] = useState<ObsProbeStatus | null>(null);
  const [probingObs, setProbingObs] = useState(false);
  const [selectedScene, setSelectedScene] = useState<string>("");
  const [injectBoard, setInjectBoard] = useState(true);
  const [injectVideo, setInjectVideo] = useState(true);
  const [injectLyrics, setInjectLyrics] = useState(snapshot.config.overlay.lyrics_mode === "separate");
  const [injectSpectrum, setInjectSpectrum] = useState(true);
  const [injectingObs, setInjectingObs] = useState(false);
  const [refreshingObs, setRefreshingObs] = useState(false);
  const [obsActionMsg, setObsActionMsg] = useState<{ tone: "ok" | "err" | "info"; text: string } | null>(null);
  const [sliderDrafts, setSliderDrafts] = useState<Record<string, number>>({});
  const sliderTimersRef = useRef<Record<string, number>>({});
  const sliderPendingRef = useRef<Record<string, () => void>>({});
  const copyTimerRef = useRef<number | null>(null);
  const [overlayDraft, setOverlayDraft] = useState<OverlayConfig | null>(null);
  const pendingOverlayRef = useRef<OverlayConfig | null>(null);
  const overlayTimerRef = useRef<number | null>(null);
  const previewHostRef = useRef<HTMLDivElement | null>(null);
  const previewInnerRef = useRef<HTMLDivElement | null>(null);
  const [previewHostW, setPreviewHostW] = useState<number>(0);
  const [previewContentSize, setPreviewContentSize] = useState<{ w: number; h: number }>({ w: 0, h: 0 });
  const cfgRef = useRef<AppConfig>(snapshot.config);
  cfgRef.current = snapshot.config;

  useEffect(() => {
    const host = previewHostRef.current;
    const inner = previewInnerRef.current;
    if (!host && !inner) return;
    const measure = () => {
      if (host) setPreviewHostW(host.clientWidth);
      if (inner) {
        const w = inner.offsetWidth;
        const h = inner.offsetHeight;
        setPreviewContentSize((prev) =>
          Math.abs(prev.w - w) < 1 && Math.abs(prev.h - h) < 1 ? prev : { w, h },
        );
      }
    };
    measure();
    if (typeof ResizeObserver === "undefined") return;
    const ro = new ResizeObserver(measure);
    if (host) ro.observe(host);
    if (inner) ro.observe(inner);
    return () => ro.disconnect();
  }, [activeWidget]);

  useEffect(() => {
    if (overlayTimerRef.current === null) {
      setOverlayDraft(null);
    }
  }, [snapshot.config.overlay]);

  const flushPendingOverlay = async () => {
    Object.entries(sliderTimersRef.current).forEach(([k, id]) => {
      window.clearTimeout(id);
      delete sliderTimersRef.current[k];
      const fn = sliderPendingRef.current[k];
      delete sliderPendingRef.current[k];
      if (fn) fn();
    });
    if (overlayTimerRef.current !== null) {
      window.clearTimeout(overlayTimerRef.current);
      overlayTimerRef.current = null;
    }
    if (pendingOverlayRef.current) {
      const toSave = pendingOverlayRef.current;
      pendingOverlayRef.current = null;
      await fireflyApi
        .updateConfig({ ...cfgRef.current, overlay: toSave })
        .catch(() => {});
    }
  };

  useEffect(() => {
    return () => {
      if (copyTimerRef.current !== null) {
        window.clearTimeout(copyTimerRef.current);
        copyTimerRef.current = null;
      }
      void flushPendingOverlay();
    };
  }, []);

  const scheduleSlider = (
    key: string,
    val: number,
    commit: (latest: AppConfig, v: number) => void,
  ) => {
    setSliderDrafts((prev) => ({ ...prev, [key]: val }));
    if (sliderTimersRef.current[key]) {
      window.clearTimeout(sliderTimersRef.current[key]);
    }
    const runCommit = () => {
      delete sliderTimersRef.current[key];
      delete sliderPendingRef.current[key];
      commit(cfgRef.current, val);
    };
    sliderPendingRef.current[key] = runCommit;
    sliderTimersRef.current[key] = window.setTimeout(() => {
      runCommit();
      setSliderDrafts((prev) => {
        if (!(key in prev)) return prev;
        const next = { ...prev };
        delete next[key];
        return next;
      });
    }, 100);
  };

  const parseObsPort = (raw: string): number => {
    const n = Math.round(Number(raw));
    return Number.isFinite(n) && n >= 1 && n <= 65535 ? n : 4455;
  };

  const resolveEffectiveObsPw = (overridePw?: string): string | undefined => {
    const pw = overridePw !== undefined ? overridePw : obsPassword;
    if (pw === "" && obsHasSavedPw) return undefined;
    return pw;
  };

  const loadSystemFonts = async () => {
    setLoadingFonts(true);
    try {
      const list = await fireflyApi.listSystemFonts();
      setSystemFonts(list);
    } catch {
      // ignore
    } finally {
      setLoadingFonts(false);
    }
  };

  const runProbeObs = async (override?: { host?: string; port?: number; password?: string }) => {
    setProbingObs(true);
    try {
      const parsedPort = parseObsPort(obsPort);
      const st = await fireflyApi.probeObs(
        override?.host ?? obsHost,
        override?.port ?? parsedPort,
        resolveEffectiveObsPw(override?.password),
      );
      setObsStatus(st);
      if (st.current_scene && (!selectedScene || !st.scenes.includes(selectedScene))) {
        setSelectedScene(st.current_scene);
      } else if (st.scenes.length > 0 && !selectedScene) {
        setSelectedScene(st.scenes[0]);
      }
    } catch (e) {
      setObsActionMsg({ tone: "err", text: `检测 OBS 失败：${String(e)}` });
    } finally {
      setProbingObs(false);
    }
  };

  const handleInjectObs = async () => {
    const widgets: string[] = [];
    if (injectBoard) widgets.push("board");
    if (injectVideo) widgets.push("video");
    if (injectLyrics) widgets.push("lyrics");
    if (injectSpectrum) widgets.push("spectrum");
    if (widgets.length === 0) {
      setObsActionMsg({ tone: "err", text: "请至少勾选一个要添加的 OBS 源" });
      return;
    }
    setInjectingObs(true);
    setObsActionMsg(null);
    try {
      await flushPendingOverlay();
      const parsedPort = parseObsPort(obsPort);
      const res = await fireflyApi.injectObsSources(
        selectedScene || null,
        widgets,
        obsHost,
        parsedPort,
        resolveEffectiveObsPw(),
        urlSourceMode,
      );
      setObsActionMsg({ tone: "ok", text: res.message });
      await runProbeObs();
    } catch (e) {
      setObsActionMsg({ tone: "err", text: `自动添加失败：${String(e)}` });
    } finally {
      setInjectingObs(false);
    }
  };

  const handleRefreshObs = async () => {
    setRefreshingObs(true);
    setObsActionMsg(null);
    try {
      const parsedPort = parseObsPort(obsPort);
      const list = await fireflyApi.refreshObsSources(obsHost, parsedPort, resolveEffectiveObsPw());
      setObsActionMsg(
        list.length > 0
          ? { tone: "ok", text: `已远程刷新 ${list.length} 个 OBS 源缓存：${list.join("、")}` }
          : { tone: "info", text: "OBS 中暂未找到萤幕浏览器源，可先点击「一键自动添加到 OBS」" },
      );
    } catch (e) {
      setObsActionMsg({ tone: "err", text: `刷新缓存失败：${String(e)}` });
    } finally {
      setRefreshingObs(false);
    }
  };

  useEffect(() => {
    setObsHost(snapshot.config.obs_ws?.host || "127.0.0.1");
    setObsPort(String(snapshot.config.obs_ws?.port || 4455));
    const pw = snapshot.config.obs_ws?.password || "";
    setObsPassword(pw === REDACTED_OBS_PASSWORD ? "" : pw);
  }, [
    snapshot.config.obs_ws?.host,
    snapshot.config.obs_ws?.port,
    snapshot.config.obs_ws?.password,
  ]);

  useEffect(() => {
    setInjectLyrics(snapshot.config.overlay.lyrics_mode === "separate");
  }, [snapshot.config.overlay.lyrics_mode]);

  useEffect(() => {
    loadSystemFonts();
    const initialPw = snapshot.config.obs_ws?.password || "";
    runProbeObs({
      host: snapshot.config.obs_ws?.host || "127.0.0.1",
      port: snapshot.config.obs_ws?.port || 4455,
      password: initialPw === REDACTED_OBS_PASSWORD ? undefined : initialPw,
    });
  }, []);

  const overlay = overlayDraft ?? snapshot.config.overlay;
  const videoCfg = resolveVideoWidget(overlay);
  const lyricsCfg = resolveLyricsWidget(overlay);
  const spectrumCfg = resolveSpectrumWidget(overlay);

  const baseUrl =
    !isTauriRuntime() &&
    typeof window !== "undefined" &&
    /^https?:$/i.test(window.location.protocol) &&
    window.location.port !== "1420"
      ? `${window.location.origin}/overlay.html`
      : `http://127.0.0.1:${snapshot.config.server_port}/overlay.html`;
  const sourceSuffix = urlSourceMode === "auto" ? "" : `&source=${urlSourceMode}`;
  const combinedUrl = urlSourceMode === "auto" ? baseUrl : `${baseUrl}?source=${urlSourceMode}`;
  const boardUrl = `${baseUrl}?widget=board${sourceSuffix}`;
  const videoUrl = `${baseUrl}?widget=video`;
  const lyricsUrl = `${baseUrl}?widget=lyrics${sourceSuffix}`;
  const spectrumUrl = `${baseUrl}?widget=spectrum${sourceSuffix}`;

  const separateVideo = overlay.separate_video_source !== false;
  const lyricsSeparate = overlay.lyrics_mode === "separate";

  const commitOverlayDebounced = (nextOverlay: OverlayConfig) => {
    setOverlayDraft(nextOverlay);
    pendingOverlayRef.current = nextOverlay;
    if (overlayTimerRef.current !== null) {
      window.clearTimeout(overlayTimerRef.current);
    }
    overlayTimerRef.current = window.setTimeout(() => {
      overlayTimerRef.current = null;
      const toSave = pendingOverlayRef.current;
      pendingOverlayRef.current = null;
      if (toSave) {
        fireflyApi
          .updateConfig({
            ...cfgRef.current,
            overlay: toSave,
          })
          .catch(() => {});
      }
    }, 90);
  };

  const updateBoard = (patch: Partial<OverlayConfig>, _baseCfg: AppConfig = cfgRef.current) => {
    const baseOverlay = pendingOverlayRef.current ?? cfgRef.current.overlay;
    commitOverlayDebounced({ ...baseOverlay, ...patch });
  };

  const updateVideo = (patch: Partial<VideoWidgetConfig>, _baseCfg: AppConfig = cfgRef.current) => {
    const baseOverlay = pendingOverlayRef.current ?? cfgRef.current.overlay;
    const curVideo = resolveVideoWidget(baseOverlay);
    commitOverlayDebounced({
      ...baseOverlay,
      video: { ...curVideo, ...patch },
    });
  };

  const updateLyrics = (
    patch: Partial<LyricsWidgetConfig>,
    _baseCfg: AppConfig = cfgRef.current,
  ) => {
    const baseOverlay = pendingOverlayRef.current ?? cfgRef.current.overlay;
    const nextLyrics = { ...resolveLyricsWidget(baseOverlay), ...patch };
    commitOverlayDebounced({
      ...baseOverlay,
      lyrics_width: nextLyrics.width,
      lyrics: nextLyrics,
    });
  };

  const updateSpectrum = (
    patch: Partial<SpectrumWidgetConfig>,
    _baseCfg: AppConfig = cfgRef.current,
  ) => {
    const baseOverlay = pendingOverlayRef.current ?? cfgRef.current.overlay;
    const curSpectrum = resolveSpectrumWidget(baseOverlay);
    commitOverlayDebounced({
      ...baseOverlay,
      spectrum: { ...curSpectrum, ...patch },
    });
  };

  const copyUrl = async (key: string, url: string) => {
    let ok = false;
    try {
      if (navigator.clipboard && navigator.clipboard.writeText) {
        await navigator.clipboard.writeText(url);
        ok = true;
      }
    } catch {
      // Fallback for non-HTTPS LAN browsers
    }
    if (!ok) {
      try {
        const ta = document.createElement("textarea");
        ta.value = url;
        ta.style.position = "fixed";
        ta.style.opacity = "0";
        ta.style.left = "-9999px";
        document.body.appendChild(ta);
        ta.focus();
        ta.select();
        ok = document.execCommand("copy");
        document.body.removeChild(ta);
      } catch {
        ok = false;
      }
    }
    if (ok) {
      setCopiedKey(key);
      if (copyTimerRef.current !== null) {
        window.clearTimeout(copyTimerRef.current);
      }
      copyTimerRef.current = window.setTimeout(() => {
        copyTimerRef.current = null;
        setCopiedKey(null);
      }, 1800);
    }
  };

  // Follow exact same stage routing as live `overlay-main.tsx` so WYSIWYG preview matches OBS!
  let routedLiveNp: NowPlaying | null = snapshot.now_playing ?? null;
  let routedLiveStatus: PlayerStatus = snapshot.status;
  let routedLiveRate =
    routedLiveNp?.effective_mode === "video_stage" ? snapshot.config.video_playback_rate ?? 1 : 1;

  if (activeWidget !== "video") {
    if (urlSourceMode === "wesing") {
      if (snapshot.wesing_output) {
        routedLiveNp = stageOutputToNowPlaying(snapshot.wesing_output);
        routedLiveStatus = snapshot.wesing_output.status;
        routedLiveRate = snapshot.wesing_output.playback_rate ?? 1;
      } else {
        routedLiveNp = null;
        routedLiveStatus = "idle";
      }
    } else if (urlSourceMode === "auto" && snapshot.stage_output) {
      const isExt = snapshot.stage_output.source !== "internal";
      const allowExt =
        activeWidget === "lyrics" ||
        activeWidget === "spectrum" ||
        snapshot.config.capture?.show_external_on_board !== false;
      if (isExt && allowExt) {
        routedLiveNp = stageOutputToNowPlaying(snapshot.stage_output);
        routedLiveStatus = snapshot.stage_output.status;
        routedLiveRate = snapshot.stage_output.playback_rate ?? 1;
      }
    }
  }

  const demoNow = activeWidget === "video" ? DEMO_VIDEO_NOW_PLAYING : DEMO_AUDIO_NOW_PLAYING;
  const needVideoDemoFallback =
    useDemoData &&
    activeWidget === "video" &&
    routedLiveNp?.effective_mode !== "video_stage";
  const previewNowPlaying =
    (useDemoData && !routedLiveNp) || needVideoDemoFallback ? demoNow : routedLiveNp;
  const previewQueue = useDemoData && snapshot.queue.length === 0 ? DEMO_QUEUE : snapshot.queue;
  const previewStatus: PlayerStatus =
    (useDemoData && !routedLiveNp) || needVideoDemoFallback ? "playing" : routedLiveStatus;
  const effectivePreviewWidget: ObsWidgetMode =
    activeWidget === "board" && !separateVideo ? "all" : activeWidget;

  return (
    <div className="h-full overflow-y-auto p-4 sm:p-6">
      <div className="flex flex-col gap-5">
      {/* Multi-Source OBS URL Cards */}
      <div className="glass-panel space-y-4 rounded-3xl p-5">
        <div className="flex flex-wrap items-center justify-between gap-3">
          <div>
            <div className="flex items-center gap-2">
              <Sparkles className="h-4 w-4 text-amber-300" />
              <h2 className="text-base font-bold text-white">OBS 独立多源一键接入（各源外观完全独立调试）</h2>
            </div>
            <p className="mt-1 text-xs text-slate-400">
              点击下方任意源卡片即可切换实时预览与专属外观调试面板——点歌板、独立视频源、独立歌词源的主题、字号、尺寸互不干扰
            </p>
          </div>

          <div className="flex flex-wrap items-center gap-2 text-xs">
            <label className="flex cursor-pointer items-center gap-2 rounded-xl border border-white/10 bg-white/[0.04] px-3 py-1.5 text-slate-200">
              <input
                type="checkbox"
                checked={separateVideo}
                onChange={(e) => updateBoard({ separate_video_source: e.target.checked })}
                className="accent-sky-400"
              />
              视频与点歌板拆分为独立源（推荐）
            </label>
            <div className="inline-flex rounded-xl border border-white/10 bg-black/30 p-0.5 text-[11px]">
              {(
                [
                  { id: "auto", label: "路由：自动融合" },
                  { id: "internal", label: "锁点歌台" },
                  { id: "wesing", label: "锁全民K歌" },
                ] as const
              ).map((opt) => (
                <button
                  key={opt.id}
                  onClick={() => setUrlSourceMode(opt.id)}
                  title="切换下方复制的 OBS 链接所绑定的音源（?source=auto|internal|wesing）"
                  className={`rounded-lg px-2 py-1 font-medium ${
                    urlSourceMode === opt.id
                      ? "bg-fuchsia-400/20 text-fuchsia-100"
                      : "text-slate-400 hover:text-slate-200"
                  }`}
                >
                  {opt.label}
                </button>
              ))}
            </div>
            <div className="inline-flex rounded-xl border border-white/10 bg-black/30 p-0.5 text-[11px]">
              <button
                onClick={() => updateBoard({ lyrics_mode: "embedded" })}
                className={`rounded-lg px-2.5 py-1 font-medium ${
                  !lyricsSeparate ? "bg-amber-400/20 text-amber-200" : "text-slate-400 hover:text-slate-200"
                }`}
              >
                歌词内嵌点歌板
              </button>
              <button
                onClick={() => updateBoard({ lyrics_mode: "separate" })}
                className={`rounded-lg px-2.5 py-1 font-medium ${
                  lyricsSeparate ? "bg-emerald-400/20 text-emerald-200" : "text-slate-400 hover:text-slate-200"
                }`}
              >
                歌词独立 OBS 源
              </button>
            </div>
          </div>
        </div>

        {/* OBS Process Detection + OBS WebSocket v5 One-Click Auto-Inject Panel */}
        <div className="rounded-2xl border border-indigo-400/25 bg-gradient-to-r from-indigo-500/[0.09] via-sky-500/[0.05] to-transparent p-3.5">
          <div className="flex flex-wrap items-center justify-between gap-2.5">
            <div className="flex flex-wrap items-center gap-2">
              <span className="inline-flex items-center gap-1.5 text-xs font-bold text-white">
                <Wand2 className="h-3.5 w-3.5 text-sky-300" />
                自动检测本地 OBS · 一键加入场景源
              </span>
              {obsStatus && (
                <span
                  className={`inline-flex items-center gap-1.5 rounded-full border px-2.5 py-0.5 text-[11px] font-medium ${
                    obsStatus.ws_authenticated
                      ? "border-emerald-400/40 bg-emerald-500/15 text-emerald-200"
                      : obsStatus.obs_running
                      ? "border-amber-300/40 bg-amber-400/15 text-amber-200"
                      : "border-white/15 bg-white/5 text-slate-400"
                  }`}
                >
                  <span
                    className={`h-1.5 w-1.5 rounded-full ${
                      obsStatus.ws_authenticated
                        ? "bg-emerald-400 shadow-[0_0_8px_#34d399]"
                        : obsStatus.obs_running
                        ? "bg-amber-300"
                        : "bg-slate-500"
                    }`}
                  />
                  {obsStatus.ws_authenticated
                    ? `已连接 ${obsStatus.obs_version ? `OBS ${obsStatus.obs_version}` : "OBS"}`
                    : obsStatus.obs_running
                    ? `已检测到 ${obsStatus.obs_process_name || "OBS"} 正在运行`
                    : "未检测到已打开的 OBS"}
                </span>
              )}
              {obsStatus?.ws_authenticated && obsStatus.existing_firefly_sources.length > 0 && (
                <span className="rounded-full border border-sky-400/30 bg-sky-400/10 px-2 py-0.5 text-[10px] text-sky-200">
                  已有 {obsStatus.existing_firefly_sources.length} 个萤幕源
                </span>
              )}
            </div>

            {/* Compact OBS WebSocket Connection Inputs */}
            <div className="flex flex-wrap items-center gap-1.5 text-xs">
              <input
                value={obsHost}
                onChange={(e) => setObsHost(e.target.value)}
                placeholder="127.0.0.1"
                title="OBS WebSocket 主机地址"
                className="w-24 rounded-xl border border-white/10 bg-black/40 px-2.5 py-1 font-mono text-[11px] text-slate-200 outline-none focus:border-sky-400/45"
              />
              <input
                value={obsPort}
                onChange={(e) => setObsPort(e.target.value)}
                placeholder="4455"
                title="OBS WebSocket 端口（OBS 28+ 默认 4455）"
                className="w-16 rounded-xl border border-white/10 bg-black/40 px-2 py-1 font-mono text-[11px] text-slate-200 outline-none focus:border-sky-400/45"
              />
              <div className="relative">
                <input
                  type={showObsPw ? "text" : "password"}
                  value={obsPassword}
                  onChange={(e) => setObsPassword(e.target.value)}
                  onKeyDown={(e) => e.key === "Enter" && runProbeObs()}
                  placeholder={
                    obsHasSavedPw ? "已保存密码（留空沿用）" : "WebSocket 密码（如开启）"
                  }
                  className="w-40 rounded-xl border border-white/10 bg-black/40 py-1 pl-2.5 pr-7 text-[11px] text-white outline-none focus:border-sky-400/45"
                />
                <button
                  type="button"
                  onClick={() => setShowObsPw((v) => !v)}
                  className="absolute right-2 top-1/2 -translate-y-1/2 text-slate-400 hover:text-white"
                  title={showObsPw ? "隐藏密码" : "显示密码"}
                >
                  {showObsPw ? <EyeOff className="h-3 w-3" /> : <Eye className="h-3 w-3" />}
                </button>
              </div>
              <button
                onClick={() => runProbeObs()}
                disabled={probingObs}
                className="inline-flex items-center gap-1 rounded-xl border border-sky-400/35 bg-sky-500/15 px-3 py-1 text-[11px] font-medium text-sky-200 hover:bg-sky-500/25 disabled:opacity-50"
              >
                {probingObs ? (
                  <Loader2 className="h-3 w-3 animate-spin" />
                ) : (
                  <Plug className="h-3 w-3" />
                )}
                检测并连接
              </button>
            </div>
          </div>

          {obsStatus?.ws_authenticated ? (
            <div className="mt-3 flex flex-wrap items-center justify-between gap-3 border-t border-white/[0.07] pt-3">
              <div className="flex flex-wrap items-center gap-3 text-xs">
                <div className="flex items-center gap-1.5">
                  <span className="text-[11px] text-slate-400">目标 OBS 场景</span>
                  <select
                    value={selectedScene}
                    onChange={(e) => setSelectedScene(e.target.value)}
                    className="rounded-xl border border-white/15 bg-[#0d111e] px-2.5 py-1 text-xs text-white outline-none focus:border-sky-400/45"
                  >
                    {obsStatus.scenes.map((s) => (
                      <option key={s} value={s} className="bg-[#0d111e]">
                        {s}
                        {s === obsStatus.current_scene ? "（当前场景）" : ""}
                      </option>
                    ))}
                  </select>
                </div>

                <label className="inline-flex cursor-pointer items-center gap-1.5 text-[11px] text-slate-200">
                  <input
                    type="checkbox"
                    checked={injectBoard}
                    onChange={(e) => setInjectBoard(e.target.checked)}
                    className="accent-amber-400"
                  />
                  点歌板源
                </label>
                <label className="inline-flex cursor-pointer items-center gap-1.5 text-[11px] text-slate-200">
                  <input
                    type="checkbox"
                    checked={injectVideo}
                    onChange={(e) => setInjectVideo(e.target.checked)}
                    className="accent-sky-400"
                  />
                  独立视频源（自动勾 OBS 控音）
                </label>
                <label className="inline-flex cursor-pointer items-center gap-1.5 text-[11px] text-slate-200">
                  <input
                    type="checkbox"
                    checked={injectLyrics}
                    onChange={(e) => setInjectLyrics(e.target.checked)}
                    className="accent-emerald-400"
                  />
                  独立歌词源
                </label>
                <label className="inline-flex cursor-pointer items-center gap-1.5 text-[11px] text-slate-200">
                  <input
                    type="checkbox"
                    checked={injectSpectrum}
                    onChange={(e) => setInjectSpectrum(e.target.checked)}
                    className="accent-fuchsia-400"
                  />
                  音频频谱源
                </label>
              </div>

              <div className="flex flex-wrap items-center gap-2">
                <button
                  onClick={handleInjectObs}
                  disabled={injectingObs}
                  className="inline-flex items-center gap-1.5 rounded-xl bg-gradient-to-r from-sky-400 to-indigo-400 px-3.5 py-1.5 text-xs font-semibold text-slate-950 shadow-[0_4px_16px_rgba(56,189,248,0.28)] hover:brightness-105 disabled:opacity-50"
                >
                  {injectingObs ? (
                    <Loader2 className="h-3.5 w-3.5 animate-spin" />
                  ) : (
                    <Wand2 className="h-3.5 w-3.5" />
                  )}
                  一键添加到 OBS（已有则自动更新）
                </button>
                <button
                  onClick={handleRefreshObs}
                  disabled={refreshingObs}
                  className="inline-flex items-center gap-1 rounded-xl border border-white/15 bg-white/5 px-3 py-1.5 text-xs text-slate-200 hover:border-amber-300/40 hover:text-amber-200 disabled:opacity-50"
                  title="远程触发 OBS 内全部萤幕浏览器源的「刷新当前页面缓存」"
                >
                  <RefreshCw className={`h-3.5 w-3.5 ${refreshingObs ? "animate-spin" : ""}`} />
                  一键刷新源缓存
                </button>
              </div>
            </div>
          ) : (
            <div className="mt-2 text-[11px] leading-relaxed text-slate-300/90">
              {obsStatus?.message ||
                "点击「检测并连接」自动识别正在运行的 OBS 28+；若未开启，请在 OBS 顶部菜单点「工具 → WebSocket 服务器设置 → 勾选开启 WebSocket 服务器」，将端口与密码填在上方保存后即可永久一键添加。"}
            </div>
          )}

          {obsActionMsg && (
            <div
              className={`mt-2.5 rounded-xl border px-3 py-1.5 text-[11px] ${
                obsActionMsg.tone === "err"
                  ? "border-rose-400/35 bg-rose-500/15 text-rose-200"
                  : obsActionMsg.tone === "ok"
                  ? "border-emerald-400/35 bg-emerald-500/15 text-emerald-200"
                  : "border-sky-400/35 bg-sky-500/15 text-sky-200"
              }`}
            >
              {obsActionMsg.text}
            </div>
          )}
        </div>

        <div className="grid grid-cols-1 gap-3 md:grid-cols-2 2xl:grid-cols-4">
          {[
            {
              key: "board" as const,
              title: "1. 点歌板源（核心）",
              desc: `推荐画布 ${Math.round((overlay.card_width ?? 540) * (overlay.scale || 1) + 40)} × 700 · 独立主题/封面流光/真频谱微条`,
              url: separateVideo ? boardUrl : combinedUrl,
              activeTone: "border-amber-300/60 bg-amber-400/[0.12] ring-1 ring-amber-300/30",
              idleTone: "border-amber-300/25 bg-amber-400/[0.04] hover:border-amber-300/45",
              btnCls: "bg-amber-400 text-slate-950 hover:bg-amber-300",
              tagCls: "bg-amber-400/20 text-amber-200",
            },
            {
              key: "video" as const,
              title: "2. 独立 BV 视频源（联动）",
              desc: videoCfg.fill_canvas
                ? "推荐画布 1280 × 720（铺满适配）· 勾选「通过 OBS 控制音频」"
                : `固定宽度 ${Math.round(videoCfg.width * videoCfg.scale + 40)}px · 独立边框/HUD`,
              url: videoUrl,
              activeTone: "border-sky-400/60 bg-sky-400/[0.12] ring-1 ring-sky-400/30",
              idleTone: "border-sky-400/25 bg-sky-400/[0.04] hover:border-sky-400/45",
              btnCls: "bg-sky-400 text-slate-950 hover:bg-sky-300",
              tagCls: "bg-sky-400/20 text-sky-200",
            },
            {
              key: "lyrics" as const,
              title: "3. 60fps 特效歌词源",
              desc: (() => {
                const lw = Math.round(Math.max(420, Math.min(1600, lyricsCfg.width * Math.max(0.5, lyricsCfg.scale)))) + 40;
                let baseLh =
                  lyricsCfg.effect_style === "apple_depth"
                    ? 320
                    : lyricsCfg.show_prev_next
                    ? 230
                    : 160;
                if (lyricsCfg.show_translation) baseLh += 44;
                if (lyricsCfg.show_roma || lyricsCfg.show_furigana) baseLh += 42;
                const lh = Math.round(
                  Math.max(
                    220,
                    Math.min(
                      720,
                      baseLh *
                        Math.max(0.7, Math.min(2.0, lyricsCfg.font_scale)) *
                        Math.max(0.5, Math.min(2.0, lyricsCfg.scale)),
                    ),
                  ),
                );
                return `推荐画布 ${lw} × ${lh} · 5 套卡拉OK特效 + 振假名/音译`;
              })(),
              url: lyricsUrl,
              activeTone: "border-emerald-400/60 bg-emerald-400/[0.12] ring-1 ring-emerald-400/30",
              idleTone: "border-emerald-400/25 bg-emerald-400/[0.04] hover:border-emerald-400/45",
              btnCls: "bg-emerald-400 text-slate-950 hover:bg-emerald-300",
              tagCls: "bg-emerald-400/20 text-emerald-200",
            },
            {
              key: "spectrum" as const,
              title: "4. 真音频 FFT 频谱源",
              desc: `推荐画布 ${Math.round(spectrumCfg.width * spectrumCfg.scale + 32)} × ${Math.round(spectrumCfg.height * spectrumCfg.scale + 32)} · 默认 mirror 镜面`,
              url: spectrumUrl,
              activeTone: "border-fuchsia-400/60 bg-fuchsia-400/[0.12] ring-1 ring-fuchsia-400/30",
              idleTone: "border-fuchsia-400/25 bg-fuchsia-400/[0.04] hover:border-fuchsia-400/45",
              btnCls: "bg-fuchsia-400 text-slate-950 hover:bg-fuchsia-300",
              tagCls: "bg-fuchsia-400/20 text-fuchsia-200",
            },
          ].map((src) => {
            const selected = activeWidget === src.key;
            return (
              <div
                key={src.key}
                onClick={() => setActiveWidget(src.key)}
                className={`flex cursor-pointer flex-col justify-between gap-2 rounded-2xl border p-3.5 transition-all ${
                  selected ? src.activeTone : src.idleTone
                }`}
              >
                <div>
                  <div className="flex items-center justify-between gap-2">
                    <span className="text-xs font-bold text-white">{src.title}</span>
                    {selected && (
                      <span className={`rounded-full px-2 py-0.5 text-[10px] font-semibold ${src.tagCls}`}>
                        正在调试
                      </span>
                    )}
                  </div>
                  <div className="mt-0.5 text-[11px] text-slate-400">{src.desc}</div>
                </div>
                <div className="flex items-center gap-1.5" onClick={(e) => e.stopPropagation()}>
                  <code className="min-w-0 flex-1 truncate rounded-lg border border-white/10 bg-black/45 px-2.5 py-1.5 font-mono text-[11px] text-amber-200">
                    {src.url}
                  </code>
                  <button
                    onClick={() => copyUrl(src.key, src.url)}
                    className={`inline-flex shrink-0 items-center gap-1 rounded-lg px-2.5 py-1.5 text-[11px] font-semibold ${src.btnCls}`}
                  >
                    {copiedKey === src.key ? <Check className="h-3 w-3" /> : <Copy className="h-3 w-3" />}
                    {copiedKey === src.key ? "已复制" : "复制"}
                  </button>
                  <button
                    type="button"
                    onClick={() => fireflyApi.openExternalUrl(src.url).catch(() => {})}
                    className="rounded-lg border border-white/10 bg-white/5 p-1.5 text-slate-300 hover:text-white"
                    title="在系统浏览器打开预览"
                  >
                    <ExternalLink className="h-3.5 w-3.5" />
                  </button>
                </div>
              </div>
            );
          })}
        </div>
      </div>

      {/* WYSIWYG Studio Split */}
      <div className="grid grid-cols-1 gap-5 xl:grid-cols-12">
        {/* Live Transparent Preview Canvas */}
        <div className="glass-panel flex min-w-0 flex-col rounded-3xl p-5 xl:col-span-7">
          <div className="mb-3 flex flex-wrap items-center justify-between gap-2">
            <div className="flex flex-wrap items-center gap-2">
              <span className="text-sm font-semibold text-white">所见即所得实时预览（棋盘格 = 100% 透明）</span>
              {(() => {
                const availW = Math.max(0, previewHostW - 40);
                const contentW = previewContentSize.w;
                if (availW > 80 && contentW > availW + 2) {
                  const pct = Math.round(Math.max(0.3, Math.min(1, availW / contentW)) * 100);
                  return (
                    <span className="rounded-full border border-white/15 bg-white/[0.06] px-2 py-0.5 font-mono text-[10px] text-slate-300">
                      预览自适应 {pct}%
                    </span>
                  );
                }
                return null;
              })()}
            </div>
            <div className="flex flex-wrap items-center gap-2.5">
              <div className="inline-flex flex-wrap rounded-lg border border-white/10 bg-black/30 p-0.5 text-[11px]">
                <button
                  onClick={() => setActiveWidget("board")}
                  className={`inline-flex items-center gap-1 rounded-md px-2.5 py-1 ${
                    activeWidget === "board" ? "bg-amber-400/20 font-medium text-amber-200" : "text-slate-400 hover:text-slate-200"
                  }`}
                >
                  <Layout className="h-3 w-3" /> 点歌板源
                </button>
                <button
                  onClick={() => setActiveWidget("video")}
                  className={`inline-flex items-center gap-1 rounded-md px-2.5 py-1 ${
                    activeWidget === "video" ? "bg-sky-400/20 font-medium text-sky-200" : "text-slate-400 hover:text-slate-200"
                  }`}
                >
                  <Film className="h-3 w-3" /> 独立视频源
                </button>
                <button
                  onClick={() => setActiveWidget("lyrics")}
                  className={`inline-flex items-center gap-1 rounded-md px-2.5 py-1 ${
                    activeWidget === "lyrics" ? "bg-emerald-400/20 font-medium text-emerald-200" : "text-slate-400 hover:text-slate-200"
                  }`}
                >
                  <Music2 className="h-3 w-3" /> 特效歌词
                </button>
                <button
                  onClick={() => setActiveWidget("spectrum")}
                  className={`inline-flex items-center gap-1 rounded-md px-2.5 py-1 ${
                    activeWidget === "spectrum" ? "bg-fuchsia-400/20 font-medium text-fuchsia-200" : "text-slate-400 hover:text-slate-200"
                  }`}
                >
                  <Activity className="h-3 w-3" /> 音频频谱
                </button>
              </div>
              <label className="flex cursor-pointer items-center gap-1.5 text-xs text-slate-300">
                <input
                  type="checkbox"
                  checked={useDemoData}
                  onChange={(e) => setUseDemoData(e.target.checked)}
                  className="accent-amber-400"
                />
                演示数据
              </label>
            </div>
          </div>

          <div
            ref={previewHostRef}
            className="checkerboard-bg flex min-h-[420px] flex-1 items-start justify-center overflow-auto rounded-2xl border border-white/10 p-5"
          >
            {(() => {
              const isFluidVideo = effectivePreviewWidget === "video" && videoCfg.fill_canvas;
              const availW = Math.max(0, previewHostW - 40);
              const fitScale =
                !isFluidVideo && availW > 80 && previewContentSize.w > availW + 2
                  ? Math.max(0.3, Math.min(1, availW / previewContentSize.w))
                  : 1;
              return (
                <div
                  className={isFluidVideo ? "w-full" : undefined}
                  style={
                    !isFluidVideo && fitScale < 0.999 && previewContentSize.w > 0
                      ? {
                          width: `${Math.ceil(previewContentSize.w * fitScale)}px`,
                          height:
                            previewContentSize.h > 0
                              ? `${Math.ceil(previewContentSize.h * fitScale)}px`
                              : undefined,
                          flexShrink: 0,
                        }
                      : undefined
                  }
                >
                  <div
                    ref={previewInnerRef}
                    className={isFluidVideo ? "w-full" : "inline-block"}
                    style={
                      !isFluidVideo && fitScale < 0.999
                        ? {
                            transform: `scale(${fitScale})`,
                            transformOrigin: "top left",
                          }
                        : undefined
                    }
                  >
                    <ObsOverlayView
                      widget={effectivePreviewWidget}
                      stageSource={urlSourceMode}
                      status={previewStatus}
                      nowPlaying={previewNowPlaying}
                      queue={previewQueue}
                      overlay={overlay}
                      diange={snapshot.config.diange}
                      qiege={snapshot.config.qiege}
                      volume={snapshot.config.volume}
                      muted={true}
                      pauseFadeEnabled={snapshot.config.pause_fade_enabled !== false}
                      pauseFadeMs={snapshot.config.pause_fade_ms ?? 450}
                      videoPlaybackRate={routedLiveRate}
                      lyricOffsetMs={sliderDrafts.lyric_offset_ms ?? snapshot.config.lyric_offset_ms ?? 0}
                      serverPort={snapshot.config.server_port}
                      demoClockLoop={
                        useDemoData &&
                        ((activeWidget === "lyrics" && !routedLiveNp) ||
                          (activeWidget === "spectrum" && routedLiveStatus !== "playing"))
                      }
                      isLiveObs={false}
                      audioEnabled={false}
                    />
                  </div>
                </div>
              );
            })()}
          </div>
        </div>

        {/* Independent Per-Source Customization Inspector */}
        <div className="glass-panel flex min-w-0 flex-col gap-4 rounded-3xl p-5 xl:col-span-5">
          {/* Inspector Active Widget Header & Isolation Notice */}
          <div className="space-y-2.5">
            <div className="grid grid-cols-2 gap-1 rounded-2xl border border-white/10 bg-black/30 p-1 text-[11px] sm:grid-cols-4 sm:text-xs">
              <button
                onClick={() => setActiveWidget("board")}
                className={`inline-flex items-center justify-center gap-1 rounded-xl py-2 font-semibold transition-all ${
                  activeWidget === "board"
                    ? "bg-amber-400/20 text-amber-200 shadow-inner"
                    : "text-slate-400 hover:text-slate-200"
                }`}
              >
                <Layout className="h-3.5 w-3.5" /> 点歌板
              </button>
              <button
                onClick={() => setActiveWidget("video")}
                className={`inline-flex items-center justify-center gap-1 rounded-xl py-2 font-semibold transition-all ${
                  activeWidget === "video"
                    ? "bg-sky-400/20 text-sky-200 shadow-inner"
                    : "text-slate-400 hover:text-slate-200"
                }`}
              >
                <Film className="h-3.5 w-3.5" /> 视频源
              </button>
              <button
                onClick={() => setActiveWidget("lyrics")}
                className={`inline-flex items-center justify-center gap-1 rounded-xl py-2 font-semibold transition-all ${
                  activeWidget === "lyrics"
                    ? "bg-emerald-400/20 text-emerald-200 shadow-inner"
                    : "text-slate-400 hover:text-slate-200"
                }`}
              >
                <Music2 className="h-3.5 w-3.5" /> 歌词源
              </button>
              <button
                onClick={() => setActiveWidget("spectrum")}
                className={`inline-flex items-center justify-center gap-1 rounded-xl py-2 font-semibold transition-all ${
                  activeWidget === "spectrum"
                    ? "bg-fuchsia-400/20 text-fuchsia-200 shadow-inner"
                    : "text-slate-400 hover:text-slate-200"
                }`}
              >
                <Activity className="h-3.5 w-3.5" /> 频谱源
              </button>
            </div>

            <div
              className={`flex items-center justify-between gap-2 rounded-2xl border px-3.5 py-2 text-[11px] ${
                activeWidget === "board"
                  ? "border-amber-300/30 bg-amber-400/10 text-amber-100"
                  : activeWidget === "video"
                  ? "border-sky-400/30 bg-sky-400/10 text-sky-100"
                  : activeWidget === "lyrics"
                  ? "border-emerald-400/30 bg-emerald-400/10 text-emerald-100"
                  : "border-fuchsia-400/30 bg-fuchsia-400/10 text-fuchsia-100"
              }`}
            >
              <span>
                {activeWidget === "board"
                  ? "当前仅修改【点歌板源】，不影响视频 / 歌词 / 频谱源"
                  : activeWidget === "video"
                  ? "当前仅修改【独立视频源】，不影响点歌板 / 歌词 / 频谱源"
                  : activeWidget === "lyrics"
                  ? "当前仅修改【特效歌词源】，同时同步应用于桌面提词窗"
                  : "当前仅修改【音频频谱源】，2048点真 FFT + EMA-AGC 实时驱动"}
              </span>
              {activeWidget !== "board" && (
                <button
                  onClick={() => {
                    if (activeWidget === "video") {
                      updateVideo({
                        theme: overlay.theme === "bar" ? "firefly" : overlay.theme,
                        accent_color: overlay.accent_color,
                      });
                    } else if (activeWidget === "lyrics") {
                      updateLyrics({
                        accent_color: overlay.accent_color,
                      });
                    } else {
                      updateSpectrum({
                        accent_color: overlay.accent_color,
                      });
                    }
                  }}
                  className="inline-flex shrink-0 items-center gap-1 rounded-lg border border-white/15 bg-white/10 px-2 py-0.5 text-[10px] text-white hover:bg-white/20"
                  title="手动将点歌板当前的主题强调色同步过来（非自动绑定）"
                >
                  <Palette className="h-3 w-3" /> 同步点歌板配色
                </button>
              )}
            </div>
          </div>

          {/* ======================== 1. BOARD INSPECTOR ======================== */}
          {activeWidget === "board" && (
            <div className="space-y-4">
              {/* Custom Title & Marquee */}
              <div className="space-y-3 rounded-2xl border border-white/10 bg-white/[0.025] p-3.5">
                <div className="flex items-center gap-1.5 text-xs font-semibold text-amber-200">
                  <Type className="h-3.5 w-3.5" /> 自定义点歌板标题与底部指令走马灯
                </div>
                <div>
                  <label className="mb-1 block text-xs text-slate-400">
                    自定义点歌板标题（替换软件名与 Logo，留空则隐藏标题栏）
                  </label>
                  <input
                    value={overlay.board_title ?? "直播间点歌台"}
                    onChange={(e) => updateBoard({ board_title: e.target.value })}
                    placeholder="例如：阿水直播间点歌台 ♪"
                    className="w-full rounded-xl border border-white/10 bg-black/40 px-3 py-2 text-xs text-white outline-none focus:border-amber-300/45"
                  />
                </div>
                <div>
                  <div className="mb-1 flex justify-between text-xs text-slate-300">
                    <span>标题字号倍率（默认高于正文作为大标题）</span>
                    <span className="font-mono text-amber-300">{(overlay.title_font_scale ?? 1.35).toFixed(2)}x</span>
                  </div>
                  <input
                    type="range"
                    min={0.9}
                    max={1.8}
                    step={0.05}
                    value={overlay.title_font_scale ?? 1.35}
                    onChange={(e) => updateBoard({ title_font_scale: Number(e.target.value) })}
                    className="w-full accent-amber-400"
                  />
                </div>
                <div className="grid grid-cols-1 gap-2 sm:grid-cols-2 2xl:grid-cols-3">
                  <label className="flex cursor-pointer items-center justify-between gap-2 rounded-xl border border-white/10 bg-white/[0.03] px-3 py-2 text-xs text-slate-200">
                    <span>底部指令走马灯</span>
                    <input
                      type="checkbox"
                      checked={overlay.show_marquee !== false}
                      onChange={(e) => updateBoard({ show_marquee: e.target.checked })}
                      className="shrink-0 accent-amber-400"
                    />
                  </label>
                  <div className="flex flex-col justify-center rounded-xl border border-white/10 bg-white/[0.03] px-3 py-1.5 text-xs">
                    <div className="flex justify-between text-[11px] text-slate-300">
                      <span>走马灯字体</span>
                      <span className="font-mono text-amber-300">
                        {overlay.marquee_font_size ?? 15}px
                      </span>
                    </div>
                    <input
                      type="range"
                      min={10}
                      max={40}
                      step={1}
                      value={overlay.marquee_font_size ?? 15}
                      onChange={(e) => updateBoard({ marquee_font_size: Number(e.target.value) })}
                      className="w-full accent-amber-400"
                    />
                  </div>
                  <div className="flex flex-col justify-center rounded-xl border border-white/10 bg-white/[0.03] px-3 py-1.5 text-xs sm:col-span-2 2xl:col-span-1">
                    <div className="flex justify-between text-[11px] text-slate-300">
                      <span>走马灯周期</span>
                      <span className="font-mono text-amber-300">
                        {overlay.marquee_speed ?? 26}s
                      </span>
                    </div>
                    <input
                      type="range"
                      min={10}
                      max={60}
                      step={2}
                      value={overlay.marquee_speed ?? 26}
                      onChange={(e) => updateBoard({ marquee_speed: Number(e.target.value) })}
                      className="w-full accent-amber-400"
                    />
                  </div>
                </div>
                <div>
                  <label className="mb-1 block text-[11px] text-slate-400">
                    自定义走马灯文案（留空自动滚动全部已启用点歌/点视频指令）
                  </label>
                  <input
                    value={overlay.marquee_custom_text ?? ""}
                    onChange={(e) => updateBoard({ marquee_custom_text: e.target.value })}
                    placeholder="留空 = 自动滚动全部平台点歌指令..."
                    className="w-full rounded-xl border border-white/10 bg-black/40 px-3 py-1.5 text-xs text-white outline-none focus:border-amber-300/45"
                  />
                </div>
              </div>

              {/* Board System Font Family */}
              <FontFamilyPicker
                label="点歌板字体（本机已安装字体）"
                value={overlay.font_family ?? ""}
                fonts={systemFonts}
                loading={loadingFonts}
                accentTone="amber"
                onRefresh={loadSystemFonts}
                onChange={(font_family) => updateBoard({ font_family })}
              />

              {/* Board Themes */}
              <div>
                <div className="mb-2 text-xs font-semibold tracking-wider uppercase text-slate-400">
                  点歌板主题皮肤（6 套精选）
                </div>
                <div className="grid grid-cols-2 gap-2">
                  {BOARD_THEMES.map((t) => (
                    <button
                      key={t.id}
                      onClick={() => updateBoard({ theme: t.id, accent_color: t.accent })}
                      className={`rounded-2xl border p-2.5 text-left transition-all ${
                        overlay.theme === t.id
                          ? "border-amber-300/45 bg-amber-400/15 text-white"
                          : "border-white/10 bg-white/[0.03] text-slate-300 hover:bg-white/[0.06]"
                      }`}
                    >
                      <div className="flex items-center gap-2">
                        <span className="h-2.5 w-2.5 rounded-full" style={{ backgroundColor: t.accent }} />
                        <span className="text-xs font-semibold">{t.name}</span>
                      </div>
                      <div className="mt-0.5 text-[11px] text-slate-400">{t.desc}</div>
                    </button>
                  ))}
                </div>
              </div>

              {/* Board Accent Color */}
              <div>
                <div className="mb-2 text-xs font-semibold text-slate-300">点歌板强调色</div>
                <div className="flex flex-wrap items-center gap-2.5">
                  {ACCENT_PRESETS.map((c) => (
                    <button
                      key={c}
                      onClick={() => updateBoard({ accent_color: c })}
                      className={`h-7 w-7 rounded-full border-2 transition-transform hover:scale-110 ${
                        overlay.accent_color === c ? "scale-110 border-white" : "border-transparent"
                      }`}
                      style={{ backgroundColor: c }}
                    />
                  ))}
                  <input
                    type="color"
                    value={overlay.accent_color}
                    onChange={(e) => updateBoard({ accent_color: e.target.value })}
                    className="h-7 w-9 cursor-pointer rounded bg-transparent"
                  />
                </div>
              </div>

              {/* Board Dimensions & Typography */}
              <div className="grid grid-cols-2 gap-3">
                <div>
                  <div className="mb-1 flex justify-between text-xs text-slate-300">
                    <span>点歌板宽度</span>
                    <span className="font-mono text-amber-300">{overlay.card_width ?? 540}px</span>
                  </div>
                  <input
                    type="range"
                    min={380}
                    max={920}
                    step={10}
                    value={overlay.card_width ?? 540}
                    onChange={(e) => updateBoard({ card_width: Number(e.target.value) })}
                    className="w-full accent-amber-400"
                  />
                </div>
                <div>
                  <div className="mb-1 flex justify-between text-xs text-slate-300">
                    <span>点歌板字体缩放</span>
                    <span className="font-mono text-amber-300">{(overlay.font_scale ?? 1.15).toFixed(2)}x</span>
                  </div>
                  <input
                    type="range"
                    min={0.75}
                    max={2.0}
                    step={0.05}
                    value={overlay.font_scale ?? 1.15}
                    onChange={(e) => updateBoard({ font_scale: Number(e.target.value) })}
                    className="w-full accent-amber-400"
                  />
                </div>
                <div>
                  <div className="mb-1 flex justify-between text-xs text-slate-300">
                    <span>整体缩放</span>
                    <span className="font-mono text-amber-300">{overlay.scale.toFixed(2)}x</span>
                  </div>
                  <input
                    type="range"
                    min={0.6}
                    max={2.0}
                    step={0.05}
                    value={overlay.scale}
                    onChange={(e) => updateBoard({ scale: Number(e.target.value) })}
                    className="w-full accent-amber-400"
                  />
                </div>
                <div>
                  <div className="mb-1 flex justify-between text-xs text-slate-300">
                    <span>不透明度</span>
                    <span className="font-mono text-amber-300">{Math.round(overlay.opacity * 100)}%</span>
                  </div>
                  <input
                    type="range"
                    min={0.25}
                    max={1}
                    step={0.01}
                    value={overlay.opacity}
                    onChange={(e) => updateBoard({ opacity: Number(e.target.value) })}
                    className="w-full accent-amber-400"
                  />
                </div>
                <div>
                  <div className="mb-1 flex justify-between text-xs text-slate-300">
                    <span>卡片圆角</span>
                    <span className="font-mono text-amber-300">{overlay.corner_radius}px</span>
                  </div>
                  <input
                    type="range"
                    min={0}
                    max={32}
                    step={2}
                    value={overlay.corner_radius}
                    onChange={(e) => updateBoard({ corner_radius: Number(e.target.value) })}
                    className="w-full accent-amber-400"
                  />
                </div>
                <div>
                  <div className="mb-1 flex justify-between text-xs text-slate-300">
                    <span>最多显示队列数</span>
                    <span className="font-mono text-amber-300">{overlay.max_visible_queue} 首</span>
                  </div>
                  <input
                    type="range"
                    min={1}
                    max={10}
                    step={1}
                    value={overlay.max_visible_queue}
                    onChange={(e) => updateBoard({ max_visible_queue: Number(e.target.value) })}
                    className="w-full accent-amber-400"
                  />
                </div>
              </div>

              {/* Board Visibility Toggles */}
              <div className="grid grid-cols-2 gap-2 text-xs">
                {[
                  { key: "show_lyrics" as const, label: "点歌板内嵌歌词" },
                  { key: "show_translation" as const, label: "内嵌歌词翻译" },
                  { key: "show_queue" as const, label: "显示待播队列" },
                  { key: "queue_auto_scroll" as const, label: "队列超限自动滚动" },
                  { key: "show_requester" as const, label: "显示点歌人" },
                  { key: "enable_animations" as const, label: "微粒与切歌动效" },
                  { key: "cover_ambient_glow" as const, label: "封面主色动态流光" },
                ].map((item) => (
                  <label
                    key={item.key}
                    className="flex cursor-pointer items-center justify-between rounded-xl border border-white/10 bg-white/[0.03] px-3 py-2 text-slate-200"
                  >
                    <span>{item.label}</span>
                    <input
                      type="checkbox"
                      checked={
                        item.key === "enable_animations"
                          ? overlay.enable_animations !== false
                          : item.key === "queue_auto_scroll"
                          ? overlay.queue_auto_scroll !== false
                          : item.key === "cover_ambient_glow"
                          ? overlay.cover_ambient_glow !== false
                          : Boolean(overlay[item.key])
                      }
                      onChange={(e) => updateBoard({ [item.key]: e.target.checked })}
                      className="accent-amber-400"
                    />
                  </label>
                ))}
              </div>
            </div>
          )}

          {/* ======================== 2. VIDEO INSPECTOR ======================== */}
          {activeWidget === "video" && (
            <div className="space-y-4">
              {/* Video System Font Family */}
              <FontFamilyPicker
                label="独立视频源信息栏字体（本机已安装字体）"
                value={videoCfg.font_family ?? ""}
                fonts={systemFonts}
                loading={loadingFonts}
                accentTone="sky"
                onRefresh={loadSystemFonts}
                onChange={(font_family) => updateVideo({ font_family })}
              />

              {/* Video Themes */}
              <div>
                <div className="mb-2 text-xs font-semibold tracking-wider uppercase text-slate-400">
                  独立视频源边框主题（6 套独立皮肤）
                </div>
                <div className="grid grid-cols-2 gap-2">
                  {VIDEO_THEMES.map((t) => (
                    <button
                      key={t.id}
                      onClick={() => updateVideo({ theme: t.id, accent_color: t.accent })}
                      className={`rounded-2xl border p-2.5 text-left transition-all ${
                        videoCfg.theme === t.id
                          ? "border-sky-400/50 bg-sky-400/15 text-white"
                          : "border-white/10 bg-white/[0.03] text-slate-300 hover:bg-white/[0.06]"
                      }`}
                    >
                      <div className="flex items-center gap-2">
                        <span className="h-2.5 w-2.5 rounded-full" style={{ backgroundColor: t.accent }} />
                        <span className="text-xs font-semibold">{t.name}</span>
                      </div>
                      <div className="mt-0.5 text-[11px] text-slate-400">{t.desc}</div>
                    </button>
                  ))}
                </div>
              </div>

              {/* Video Accent Color */}
              <div>
                <div className="mb-2 text-xs font-semibold text-slate-300">视频源 HUD 强调色（进度条与标签）</div>
                <div className="flex flex-wrap items-center gap-2.5">
                  {ACCENT_PRESETS.map((c) => (
                    <button
                      key={c}
                      onClick={() => updateVideo({ accent_color: c })}
                      className={`h-7 w-7 rounded-full border-2 transition-transform hover:scale-110 ${
                        videoCfg.accent_color === c ? "scale-110 border-white" : "border-transparent"
                      }`}
                      style={{ backgroundColor: c }}
                    />
                  ))}
                  <input
                    type="color"
                    value={videoCfg.accent_color}
                    onChange={(e) => updateVideo({ accent_color: e.target.value })}
                    className="h-7 w-9 cursor-pointer rounded bg-transparent"
                  />
                </div>
              </div>

              {/* Fill Canvas vs Custom Width */}
              <div className="space-y-2.5 rounded-2xl border border-white/10 bg-white/[0.025] p-3.5">
                <label className="flex cursor-pointer items-center justify-between text-xs text-slate-200">
                  <div>
                    <div className="font-semibold">铺满 OBS 浏览器源画布（推荐）</div>
                    <div className="text-[11px] text-slate-400">
                      开启后直接在 OBS 中拉红框即可自由缩放 16:9 画面；关闭后按下方固定像素宽度渲染
                    </div>
                  </div>
                  <input
                    type="checkbox"
                    checked={videoCfg.fill_canvas}
                    onChange={(e) => updateVideo({ fill_canvas: e.target.checked })}
                    className="accent-sky-400"
                  />
                </label>

                {!videoCfg.fill_canvas && (
                  <div className="grid grid-cols-2 gap-3 pt-1">
                    <div>
                      <div className="mb-1 flex justify-between text-xs text-slate-300">
                        <span>固定视频宽度</span>
                        <span className="font-mono text-sky-300">{videoCfg.width}px</span>
                      </div>
                      <input
                        type="range"
                        min={480}
                        max={1920}
                        step={20}
                        value={videoCfg.width}
                        onChange={(e) => updateVideo({ width: Number(e.target.value) })}
                        className="w-full accent-sky-400"
                      />
                    </div>
                    <div>
                      <div className="mb-1 flex justify-between text-xs text-slate-300">
                        <span>视频画面缩放</span>
                        <span className="font-mono text-sky-300">{videoCfg.scale.toFixed(2)}x</span>
                      </div>
                      <input
                        type="range"
                        min={0.5}
                        max={2.0}
                        step={0.05}
                        value={videoCfg.scale}
                        onChange={(e) => updateVideo({ scale: Number(e.target.value) })}
                        className="w-full accent-sky-400"
                      />
                    </div>
                  </div>
                )}
              </div>

              {/* Video Typography, Opacity, Radius */}
              <div className="grid grid-cols-2 gap-3">
                <div>
                  <div className="mb-1 flex justify-between text-xs text-slate-300">
                    <span>视频信息栏字号缩放</span>
                    <span className="font-mono text-sky-300">{videoCfg.font_scale.toFixed(2)}x</span>
                  </div>
                  <input
                    type="range"
                    min={0.65}
                    max={2.2}
                    step={0.05}
                    value={videoCfg.font_scale}
                    onChange={(e) => updateVideo({ font_scale: Number(e.target.value) })}
                    className="w-full accent-sky-400"
                  />
                </div>
                <div>
                  <div className="mb-1 flex justify-between text-xs text-slate-300">
                    <span>视频源不透明度</span>
                    <span className="font-mono text-sky-300">{Math.round(videoCfg.opacity * 100)}%</span>
                  </div>
                  <input
                    type="range"
                    min={0.3}
                    max={1}
                    step={0.01}
                    value={videoCfg.opacity}
                    onChange={(e) => updateVideo({ opacity: Number(e.target.value) })}
                    className="w-full accent-sky-400"
                  />
                </div>
                <div className="col-span-2">
                  <div className="mb-1 flex justify-between text-xs text-slate-300">
                    <span>视频边框圆角</span>
                    <span className="font-mono text-sky-300">{videoCfg.corner_radius}px</span>
                  </div>
                  <input
                    type="range"
                    min={0}
                    max={32}
                    step={2}
                    value={videoCfg.corner_radius}
                    onChange={(e) => updateVideo({ corner_radius: Number(e.target.value) })}
                    className="w-full accent-sky-400"
                  />
                </div>
              </div>

              {/* Video Toggles */}
              <div className="grid grid-cols-2 gap-2 text-xs">
                {[
                  { key: "show_hud" as const, label: "显示底部标题 HUD" },
                  { key: "show_requester" as const, label: "显示点视频观众" },
                  { key: "show_progress" as const, label: "显示视频进度条" },
                  { key: "enable_animations" as const, label: "切视频进场动效" },
                ].map((item) => (
                  <label
                    key={item.key}
                    className="flex cursor-pointer items-center justify-between rounded-xl border border-white/10 bg-white/[0.03] px-3 py-2 text-slate-200"
                  >
                    <span>{item.label}</span>
                    <input
                      type="checkbox"
                      checked={Boolean(videoCfg[item.key])}
                      onChange={(e) => updateVideo({ [item.key]: e.target.checked })}
                      className="accent-sky-400"
                    />
                  </label>
                ))}
              </div>
            </div>
          )}

          {/* ======================== 3. LYRICS INSPECTOR ======================== */}
          {activeWidget === "lyrics" && (
            <div className="space-y-4">
              {/* Lyrics System Font Family */}
              <FontFamilyPicker
                label="独立歌词源字体（本机已安装字体）"
                value={lyricsCfg.font_family ?? ""}
                fonts={systemFonts}
                loading={loadingFonts}
                accentTone="emerald"
                onRefresh={loadSystemFonts}
                onChange={(font_family) => updateLyrics({ font_family })}
              />

              {/* 60fps Karaoke & Stage Effect Presets */}
              <div>
                <div className="mb-2 text-xs font-semibold tracking-wider uppercase text-emerald-300">
                  60fps 特效字幕模式（5 套实机引擎预设）
                </div>
                <div className="grid grid-cols-1 gap-2 sm:grid-cols-2">
                  {LYRICS_EFFECT_PRESETS.map((ef) => {
                    const active = (lyricsCfg.effect_style || "karaoke_sweep") === ef.id;
                    return (
                      <button
                        key={ef.id}
                        onClick={() => updateLyrics({ effect_style: ef.id })}
                        className={`rounded-2xl border p-2.5 text-left transition-all ${
                          active
                            ? "border-emerald-400/55 bg-emerald-400/18 text-white shadow-[0_0_16px_rgba(52,211,153,0.14)]"
                            : "border-white/10 bg-white/[0.03] text-slate-300 hover:bg-white/[0.06]"
                        }`}
                      >
                        <div className="flex items-center justify-between gap-1.5">
                          <span className="text-xs font-semibold">{ef.name}</span>
                          {ef.needsWordTiming && (
                            <span className="shrink-0 rounded-full border border-amber-300/35 bg-amber-400/12 px-1.5 py-0.2 text-[9px] font-medium text-amber-200">
                              需逐字词源
                            </span>
                          )}
                        </div>
                        <div className="mt-0.5 text-[11px] text-slate-400">{ef.desc}</div>
                      </button>
                    );
                  })}
                </div>
                <div className="mt-2 rounded-xl border border-amber-300/25 bg-amber-400/[0.07] px-3 py-2 text-[11px] leading-relaxed text-amber-100/90">
                  <span className="font-semibold text-amber-200">逐字特效适用说明：</span>
                  「卡拉OK渐进扫光」「逐字弹跳发光」等逐字动效依赖歌曲的<strong>逐字时间轴歌词</strong>
                  （QQ QRC / 网易云 YRC / 酷狗 KRC，切歌时也会自动尝试跨平台补全）。若个别歌曲仅提供普通逐行 LRC 歌词（无逐字时间戳），系统会自动平滑降级为<strong>整行高亮切换</strong>，不影响正常显示。
                </div>
              </div>

              {/* Lyrics Themes */}
              <div>
                <div className="mb-2 text-xs font-semibold tracking-wider uppercase text-slate-400">
                  独立歌词源风格皮肤（7 套独立样式）
                </div>
                <div className="grid grid-cols-2 gap-2">
                  {LYRICS_THEMES.map((t) => (
                    <button
                      key={t.id}
                      onClick={() => updateLyrics({ theme: t.id, accent_color: t.accent })}
                      className={`rounded-2xl border p-2.5 text-left transition-all ${
                        lyricsCfg.theme === t.id
                          ? "border-emerald-400/50 bg-emerald-400/15 text-white"
                          : "border-white/10 bg-white/[0.03] text-slate-300 hover:bg-white/[0.06]"
                      }`}
                    >
                      <div className="flex items-center gap-2">
                        <span className="h-2.5 w-2.5 rounded-full" style={{ backgroundColor: t.accent }} />
                        <span className="text-xs font-semibold">{t.name}</span>
                      </div>
                      <div className="mt-0.5 text-[11px] text-slate-400">{t.desc}</div>
                    </button>
                  ))}
                </div>
              </div>

              {/* Lyrics Colors & Alignment */}
              <div className="space-y-3 rounded-2xl border border-white/10 bg-white/[0.025] p-3.5">
                <div>
                  <div className="mb-2 text-xs font-semibold text-slate-300">当前高亮歌词颜色</div>
                  <div className="flex flex-wrap items-center gap-2.5">
                    {ACCENT_PRESETS.map((c) => (
                      <button
                        key={c}
                        onClick={() => updateLyrics({ accent_color: c })}
                        className={`h-7 w-7 rounded-full border-2 transition-transform hover:scale-110 ${
                          lyricsCfg.accent_color === c ? "scale-110 border-white" : "border-transparent"
                        }`}
                        style={{ backgroundColor: c }}
                      />
                    ))}
                    <input
                      type="color"
                      value={lyricsCfg.accent_color}
                      onChange={(e) => updateLyrics({ accent_color: e.target.value })}
                      className="h-7 w-9 cursor-pointer rounded bg-transparent"
                    />
                  </div>
                </div>

                <div className="flex flex-wrap items-center justify-between gap-3 pt-1">
                  <div className="flex items-center gap-2">
                    <span className="text-xs text-slate-300">翻译与上下句文字色</span>
                    <input
                      type="color"
                      value={lyricsCfg.text_color}
                      onChange={(e) => updateLyrics({ text_color: e.target.value })}
                      className="h-7 w-9 cursor-pointer rounded bg-transparent"
                    />
                  </div>

                  <div className="inline-flex rounded-xl border border-white/10 bg-black/35 p-0.5 text-xs">
                    {[
                      { id: "left", label: "左对齐", icon: AlignLeft },
                      { id: "center", label: "居中", icon: AlignCenter },
                      { id: "right", label: "右对齐", icon: AlignRight },
                    ].map((al) => {
                      const Icon = al.icon;
                      return (
                        <button
                          key={al.id}
                          onClick={() => updateLyrics({ align: al.id })}
                          className={`inline-flex items-center gap-1 rounded-lg px-2.5 py-1 ${
                            lyricsCfg.align === al.id
                              ? "bg-emerald-400/20 font-medium text-emerald-200"
                              : "text-slate-400 hover:text-slate-200"
                          }`}
                        >
                          <Icon className="h-3.5 w-3.5" /> {al.label}
                        </button>
                      );
                    })}
                  </div>
                </div>
              </div>

              {/* Lyrics Dimensions & Typography */}
              <div className="grid grid-cols-2 gap-3">
                <div>
                  <div className="mb-1 flex justify-between text-xs text-slate-300">
                    <span>独立歌词宽度</span>
                    <span className="font-mono text-emerald-300">{lyricsCfg.width}px</span>
                  </div>
                  <input
                    type="range"
                    min={360}
                    max={1400}
                    step={20}
                    value={lyricsCfg.width}
                    onChange={(e) => updateLyrics({ width: Number(e.target.value) })}
                    className="w-full accent-emerald-400"
                  />
                </div>
                <div>
                  <div className="mb-1 flex justify-between text-xs text-slate-300">
                    <span>歌词字体缩放</span>
                    <span className="font-mono text-emerald-300">{lyricsCfg.font_scale.toFixed(2)}x</span>
                  </div>
                  <input
                    type="range"
                    min={0.65}
                    max={2.4}
                    step={0.05}
                    value={lyricsCfg.font_scale}
                    onChange={(e) => updateLyrics({ font_scale: Number(e.target.value) })}
                    className="w-full accent-emerald-400"
                  />
                </div>
                <div>
                  <div className="mb-1 flex justify-between text-xs text-slate-300">
                    <span>歌词整体缩放</span>
                    <span className="font-mono text-emerald-300">{lyricsCfg.scale.toFixed(2)}x</span>
                  </div>
                  <input
                    type="range"
                    min={0.5}
                    max={2.0}
                    step={0.05}
                    value={lyricsCfg.scale}
                    onChange={(e) => updateLyrics({ scale: Number(e.target.value) })}
                    className="w-full accent-emerald-400"
                  />
                </div>
                <div>
                  <div className="mb-1 flex justify-between text-xs text-slate-300">
                    <span>歌词不透明度</span>
                    <span className="font-mono text-emerald-300">{Math.round(lyricsCfg.opacity * 100)}%</span>
                  </div>
                  <input
                    type="range"
                    min={0.25}
                    max={1}
                    step={0.01}
                    value={lyricsCfg.opacity}
                    onChange={(e) => updateLyrics({ opacity: Number(e.target.value) })}
                    className="w-full accent-emerald-400"
                  />
                </div>
                <div>
                  <div className="mb-1 flex justify-between text-xs text-slate-300">
                    <span>文字描边粗细</span>
                    <span className="font-mono text-emerald-300">{lyricsCfg.stroke_width ?? 2}px</span>
                  </div>
                  <input
                    type="range"
                    min={0}
                    max={6}
                    step={1}
                    value={lyricsCfg.stroke_width ?? 2}
                    onChange={(e) => updateLyrics({ stroke_width: Number(e.target.value) })}
                    className="w-full accent-emerald-400"
                  />
                </div>
                <div>
                  <div className="mb-1 flex justify-between text-xs text-slate-300">
                    <span>歌词提前量（全局）</span>
                    <span className="font-mono text-emerald-300">
                      {(sliderDrafts.lyric_offset_ms ?? snapshot.config.lyric_offset_ms ?? 0) >= 0
                        ? `+${sliderDrafts.lyric_offset_ms ?? snapshot.config.lyric_offset_ms ?? 0}`
                        : sliderDrafts.lyric_offset_ms ?? snapshot.config.lyric_offset_ms ?? 0}
                      ms
                    </span>
                  </div>
                  <input
                    type="range"
                    min={-2000}
                    max={2000}
                    step={50}
                    value={sliderDrafts.lyric_offset_ms ?? snapshot.config.lyric_offset_ms ?? 0}
                    onChange={(e) =>
                      scheduleSlider("lyric_offset_ms", Number(e.target.value), (_latest, v) => {
                        fireflyApi.setLyricOffsetMs(v).catch(() => {});
                      })
                    }
                    className="w-full accent-emerald-400"
                  />
                </div>
                {lyricsCfg.theme !== "transparent" && (
                  <div className="col-span-2">
                    <div className="mb-1 flex justify-between text-xs text-slate-300">
                      <span>字幕底板圆角</span>
                      <span className="font-mono text-emerald-300">{lyricsCfg.corner_radius}px</span>
                    </div>
                    <input
                      type="range"
                      min={0}
                      max={36}
                      step={2}
                      value={lyricsCfg.corner_radius}
                      onChange={(e) => updateLyrics({ corner_radius: Number(e.target.value) })}
                      className="w-full accent-emerald-400"
                    />
                  </div>
                )}
              </div>

              {/* Lyrics Toggles */}
              <div className="grid grid-cols-2 gap-2 text-xs">
                {[
                  { key: "show_furigana" as const, label: "日语振假名 (<ruby>)" },
                  { key: "show_roma" as const, label: "显示逐字/逐行音译" },
                  { key: "show_translation" as const, label: "显示双语翻译" },
                  { key: "show_prev_next" as const, label: "显示上下句歌词" },
                  { key: "active_glow" as const, label: "激活高亮柔光晕" },
                  { key: "enable_animations" as const, label: "逐字弹跳与切行动画" },
                ].map((item) => (
                  <label
                    key={item.key}
                    className="flex cursor-pointer items-center justify-between rounded-xl border border-white/10 bg-white/[0.03] px-3 py-2 text-slate-200"
                  >
                    <span>{item.label}</span>
                    <input
                      type="checkbox"
                      checked={lyricsCfg[item.key] !== false}
                      onChange={(e) => updateLyrics({ [item.key]: e.target.checked })}
                      className="accent-emerald-400"
                    />
                  </label>
                ))}
              </div>
            </div>
          )}

          {/* ======================== 4. SPECTRUM INSPECTOR ======================== */}
          {activeWidget === "spectrum" && (
            <div className="space-y-4">
              {/* 4 Visual Spectrum Styles */}
              <div>
                <div className="mb-2 text-xs font-semibold tracking-wider uppercase text-fuchsia-300">
                  频谱波形形态（4 套 60fps 真实 2048 点 FFT 渲染）
                </div>
                <div className="grid grid-cols-2 gap-2">
                  {SPECTRUM_STYLES.map((st) => {
                    const active = (spectrumCfg.style || "mirror") === st.id;
                    return (
                      <button
                        key={st.id}
                        onClick={() => updateSpectrum({ style: st.id })}
                        className={`rounded-2xl border p-2.5 text-left transition-all ${
                          active
                            ? "border-fuchsia-400/55 bg-fuchsia-400/18 text-white shadow-[0_0_16px_rgba(232,121,249,0.16)]"
                            : "border-white/10 bg-white/[0.03] text-slate-300 hover:bg-white/[0.06]"
                        }`}
                      >
                        <div className="text-xs font-semibold">{st.name}</div>
                        <div className="mt-0.5 text-[11px] text-slate-400">{st.desc}</div>
                      </button>
                    );
                  })}
                </div>
                <div className="mt-2 rounded-xl border border-fuchsia-400/25 bg-fuchsia-500/[0.07] px-3 py-2 text-[11px] leading-relaxed text-fuchsia-100/90">
                  <span className="font-semibold text-fuchsia-200">频谱音源说明：</span>
                  支持<strong>双路真 2048 点 FFT</strong>：播放点歌台内置音乐时直采音频引擎；当<strong>全民K歌</strong>或外部音乐播放器（QQ / 网易云 / 酷狗 / 酷我 / Apple Music / 汽水 / Spotify）开播时，Win10 2004+ 自动启用<strong>进程树独占 WASAPI 回环</strong>精准抓音，彻底屏蔽麦克风人声与游戏杂音。仅在 B站独立视频画面（OBS 内播）或外部 mpv 后端下保持安静待命。
                </div>
              </div>

              {/* Color Mode & Palette */}
              <div className="space-y-3 rounded-2xl border border-white/10 bg-white/[0.025] p-3.5">
                <div className="flex flex-wrap items-center justify-between gap-2">
                  <span className="text-xs font-semibold text-slate-200">配色驱动模式</span>
                  <div className="inline-flex rounded-xl border border-white/10 bg-black/35 p-0.5 text-[11px]">
                    {[
                      { id: "accent", label: "双色渐变" },
                      { id: "cover_auto", label: "封面取色" },
                      { id: "rainbow", label: "炫彩流光" },
                    ].map((cm) => (
                      <button
                        key={cm.id}
                        onClick={() => updateSpectrum({ color_mode: cm.id })}
                        className={`rounded-lg px-2.5 py-1 transition-all ${
                          (spectrumCfg.color_mode || "accent") === cm.id
                            ? "bg-fuchsia-400/25 font-medium text-fuchsia-100"
                            : "text-slate-400 hover:text-slate-200"
                        }`}
                      >
                        {cm.label}
                      </button>
                    ))}
                  </div>
                </div>

                {spectrumCfg.color_mode !== "rainbow" && (
                  <div className="flex flex-wrap items-center justify-between gap-3">
                    <div className="flex items-center gap-2">
                      <span className="text-xs text-slate-300">主色</span>
                      <input
                        type="color"
                        value={spectrumCfg.accent_color}
                        onChange={(e) => updateSpectrum({ accent_color: e.target.value })}
                        className="h-7 w-9 cursor-pointer rounded bg-transparent"
                      />
                    </div>
                    <div className="flex items-center gap-2">
                      <span className="text-xs text-slate-300">副色渐变</span>
                      <input
                        type="color"
                        value={spectrumCfg.secondary_color}
                        onChange={(e) => updateSpectrum({ secondary_color: e.target.value })}
                        className="h-7 w-9 cursor-pointer rounded bg-transparent"
                      />
                    </div>
                    <div className="flex items-center gap-1.5">
                      {ACCENT_PRESETS.slice(0, 5).map((c) => (
                        <button
                          key={c}
                          onClick={() => updateSpectrum({ accent_color: c })}
                          className="h-5 w-5 rounded-full border border-white/25 transition-transform hover:scale-110"
                          style={{ backgroundColor: c }}
                        />
                      ))}
                    </div>
                  </div>
                )}
              </div>

              {/* Container Theme */}
              <div>
                <div className="mb-2 text-xs font-semibold tracking-wider uppercase text-slate-400">
                  频谱源底板风格
                </div>
                <div className="grid grid-cols-2 gap-2">
                  {SPECTRUM_THEMES.map((t) => (
                    <button
                      key={t.id}
                      onClick={() => updateSpectrum({ theme: t.id })}
                      className={`rounded-2xl border p-2.5 text-left transition-all ${
                        spectrumCfg.theme === t.id
                          ? "border-fuchsia-400/50 bg-fuchsia-400/15 text-white"
                          : "border-white/10 bg-white/[0.03] text-slate-300 hover:bg-white/[0.06]"
                      }`}
                    >
                      <div className="text-xs font-semibold">{t.name}</div>
                      <div className="mt-0.5 text-[11px] text-slate-400">{t.desc}</div>
                    </button>
                  ))}
                </div>
              </div>

              {/* Spectrum Sliders */}
              <div className="grid grid-cols-2 gap-3">
                <div>
                  <div className="mb-1 flex justify-between text-xs text-slate-300">
                    <span>频谱宽度</span>
                    <span className="font-mono text-fuchsia-300">{spectrumCfg.width}px</span>
                  </div>
                  <input
                    type="range"
                    min={280}
                    max={1600}
                    step={20}
                    value={spectrumCfg.width}
                    onChange={(e) => updateSpectrum({ width: Number(e.target.value) })}
                    className="w-full accent-fuchsia-400"
                  />
                </div>
                <div>
                  <div className="mb-1 flex justify-between text-xs text-slate-300">
                    <span>频谱高度</span>
                    <span className="font-mono text-fuchsia-300">{spectrumCfg.height}px</span>
                  </div>
                  <input
                    type="range"
                    min={60}
                    max={420}
                    step={10}
                    value={spectrumCfg.height}
                    onChange={(e) => updateSpectrum({ height: Number(e.target.value) })}
                    className="w-full accent-fuchsia-400"
                  />
                </div>
                <div>
                  <div className="mb-1 flex justify-between text-xs text-slate-300">
                    <span>频段柱数量</span>
                    <span className="font-mono text-fuchsia-300">{spectrumCfg.bar_count} 根</span>
                  </div>
                  <input
                    type="range"
                    min={16}
                    max={64}
                    step={4}
                    value={spectrumCfg.bar_count}
                    onChange={(e) => updateSpectrum({ bar_count: Number(e.target.value) })}
                    className="w-full accent-fuchsia-400"
                  />
                </div>
                <div>
                  <div className="mb-1 flex justify-between text-xs text-slate-300">
                    <span>灵敏度增益</span>
                    <span className="font-mono text-fuchsia-300">{spectrumCfg.sensitivity.toFixed(2)}x</span>
                  </div>
                  <input
                    type="range"
                    min={0.5}
                    max={2.0}
                    step={0.05}
                    value={spectrumCfg.sensitivity}
                    onChange={(e) => updateSpectrum({ sensitivity: Number(e.target.value) })}
                    className="w-full accent-fuchsia-400"
                  />
                </div>
                <div>
                  <div className="mb-1 flex justify-between text-xs text-slate-300">
                    <span>整体缩放</span>
                    <span className="font-mono text-fuchsia-300">{spectrumCfg.scale.toFixed(2)}x</span>
                  </div>
                  <input
                    type="range"
                    min={0.5}
                    max={2.0}
                    step={0.05}
                    value={spectrumCfg.scale}
                    onChange={(e) => updateSpectrum({ scale: Number(e.target.value) })}
                    className="w-full accent-fuchsia-400"
                  />
                </div>
                <div>
                  <div className="mb-1 flex justify-between text-xs text-slate-300">
                    <span>不透明度</span>
                    <span className="font-mono text-fuchsia-300">{Math.round(spectrumCfg.opacity * 100)}%</span>
                  </div>
                  <input
                    type="range"
                    min={0.25}
                    max={1}
                    step={0.01}
                    value={spectrumCfg.opacity}
                    onChange={(e) => updateSpectrum({ opacity: Number(e.target.value) })}
                    className="w-full accent-fuchsia-400"
                  />
                </div>
              </div>

              <label className="flex cursor-pointer items-center justify-between rounded-xl border border-white/10 bg-white/[0.03] px-3 py-2 text-xs text-slate-200">
                <span>启用频谱霓虹发光晕</span>
                <input
                  type="checkbox"
                  checked={spectrumCfg.glow !== false}
                  onChange={(e) => updateSpectrum({ glow: e.target.checked })}
                  className="accent-fuchsia-400"
                />
              </label>
            </div>
          )}
        </div>
      </div>
      </div>
    </div>
  );
};
