import React, { useState } from "react";
import { Check, Copy, ExternalLink, Film, Layout, Music2, Sparkles, Type } from "lucide-react";
import { fireflyApi } from "../api/bridge";
import type { NowPlaying, OverlayConfig, QueueItem, StageSnapshot } from "../types";
import { ObsOverlayView, type ObsWidgetMode } from "./ObsOverlayView";

interface OverlayStudioProps {
  snapshot: StageSnapshot;
}

const THEMES = [
  { id: "firefly", name: "萤火微光", desc: "暮夜深靛 + 暖琥珀微粒（默认）", accent: "#f5b95f" },
  { id: "glass", name: "极简毛玻璃", desc: "通透雾面玻璃 + 纯净排版", accent: "#e2e8f0" },
  { id: "vinyl", name: "黑胶唱片机", desc: "旋转圆盘 + 唱臂复古", accent: "#fb923c" },
  { id: "cyber", name: "赛博霓虹", desc: "冷青扫描线 + 电竞 HUD", accent: "#22d3ee" },
  { id: "sakura", name: "樱花和风", desc: "柔和樱粉微光 + 飘落樱瓣", accent: "#f472b6" },
  { id: "bar", name: "游戏极简条", desc: "超薄单行横条 · 零遮挡画面", accent: "#34d399" },
];

const ACCENT_PRESETS = ["#f5b95f", "#63c7ff", "#f472b6", "#34d399", "#a78bfa", "#fb7185"];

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
      meta: { provider: "netease", identifier: "1409311773" },
    },
    requester: { uid: "1", name: "萤火舰长", is_admin: false, guard_level: 3 },
    playback_mode: "audio_only",
    priority: "guard",
    requested_at_ms: 0,
    is_idle: false,
  },
  effective_mode: "audio_only",
  duration_secs: 261,
  position_secs: 94,
  lyrics: [],
  lyric_now: {
    now: { time: 94, text: "騒がしい日々に笑えない君に" },
    index: 12,
    total: 40,
    prev: [{ time: 90, text: "沈むように溶けてゆくように" }],
    next: [{ time: 98, text: "思い付く限り眩しい明日を" }],
  },
  lyric_trans: { time: 94, text: "向着喧嚣日常里无法展露笑颜的你" },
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
    priority: "guard",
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
];

export const OverlayStudio: React.FC<OverlayStudioProps> = ({ snapshot }) => {
  const [useDemoData, setUseDemoData] = useState(true);
  const [previewWidget, setPreviewWidget] = useState<"board" | "video" | "lyrics">("board");
  const [copiedKey, setCopiedKey] = useState<string | null>(null);

  const overlay = snapshot.config.overlay;
  const baseUrl = `http://127.0.0.1:${snapshot.config.server_port}/overlay.html`;
  const boardUrl = `${baseUrl}?widget=board`;
  const videoUrl = `${baseUrl}?widget=video`;
  const lyricsUrl = `${baseUrl}?widget=lyrics`;

  const separateVideo = overlay.separate_video_source !== false;
  const lyricsSeparate = overlay.lyrics_mode === "separate";

  const updateOverlay = (patch: Partial<OverlayConfig>) => {
    fireflyApi.updateConfig({
      ...snapshot.config,
      overlay: { ...overlay, ...patch },
    });
  };

  const copyUrl = async (key: string, url: string) => {
    await navigator.clipboard.writeText(url);
    setCopiedKey(key);
    setTimeout(() => setCopiedKey(null), 1800);
  };

  const demoNow = previewWidget === "video" ? DEMO_VIDEO_NOW_PLAYING : DEMO_AUDIO_NOW_PLAYING;
  const previewNowPlaying = useDemoData && !snapshot.now_playing ? demoNow : snapshot.now_playing;
  const previewQueue = useDemoData && snapshot.queue.length === 0 ? DEMO_QUEUE : snapshot.queue;
  const previewStatus = useDemoData && !snapshot.now_playing ? "playing" : snapshot.status;
  const effectivePreviewWidget: ObsWidgetMode =
    previewWidget === "board" && !separateVideo ? "all" : previewWidget;

  return (
    <div className="flex h-full flex-col gap-5 overflow-y-auto p-6">
      {/* Multi-Source OBS URL Cards */}
      <div className="glass-panel space-y-4 rounded-3xl p-5">
        <div className="flex flex-wrap items-center justify-between gap-3">
          <div>
            <div className="flex items-center gap-2">
              <Sparkles className="h-4 w-4 text-amber-300" />
              <h2 className="text-base font-bold text-white">OBS 独立多源一键接入（背景 100% 纯透明）</h2>
            </div>
            <p className="mt-1 text-xs text-slate-400">
              点歌板、BV 视频画面与独立滚动歌词现已支持完全拆分为独立 OBS 浏览器源，彼此实时联动且互不挤压错位
            </p>
          </div>

          <div className="flex flex-wrap items-center gap-2 text-xs">
            <label className="flex cursor-pointer items-center gap-2 rounded-xl border border-white/10 bg-white/[0.04] px-3 py-1.5 text-slate-200">
              <input
                type="checkbox"
                checked={separateVideo}
                onChange={(e) => updateOverlay({ separate_video_source: e.target.checked })}
                className="accent-sky-400"
              />
              视频与点歌板拆分为独立源（推荐）
            </label>
            <div className="inline-flex rounded-xl border border-white/10 bg-black/30 p-0.5 text-[11px]">
              <button
                onClick={() => updateOverlay({ lyrics_mode: "embedded" })}
                className={`rounded-lg px-2.5 py-1 font-medium ${
                  !lyricsSeparate ? "bg-amber-400/20 text-amber-200" : "text-slate-400 hover:text-slate-200"
                }`}
              >
                歌词内嵌点歌板
              </button>
              <button
                onClick={() => updateOverlay({ lyrics_mode: "separate" })}
                className={`rounded-lg px-2.5 py-1 font-medium ${
                  lyricsSeparate ? "bg-emerald-400/20 text-emerald-200" : "text-slate-400 hover:text-slate-200"
                }`}
              >
                歌词独立 OBS 源
              </button>
            </div>
          </div>
        </div>

        <div className="grid grid-cols-1 gap-3 lg:grid-cols-3">
          {[
            {
              key: "board",
              title: "1. 点歌板源（核心）",
              desc: `推荐画布 ${Math.round((overlay.card_width ?? 540) * (overlay.scale || 1) + 40)} × 700 · 仅展示点歌板与指令走马灯`,
              url: separateVideo ? boardUrl : baseUrl,
              tone: "border-amber-300/30 bg-amber-400/[0.06]",
              btnCls: "bg-amber-400 text-slate-950 hover:bg-amber-300",
            },
            {
              key: "video",
              title: "2. 独立 BV 视频源（联动）",
              desc: "推荐画布 1280 × 720 · 勾选「通过 OBS 控制音频」· 无视频时 100% 透明隐藏",
              url: videoUrl,
              tone: "border-sky-400/30 bg-sky-400/[0.06]",
              btnCls: "bg-sky-400 text-slate-950 hover:bg-sky-300",
            },
            {
              key: "lyrics",
              title: "3. 独立滚动歌词源（可选）",
              desc: `推荐画布 ${Math.round((overlay.lyrics_width ?? 780) * (overlay.scale || 1) + 40)} × 220 · 纯透明描边滚动双语歌词`,
              url: lyricsUrl,
              tone: lyricsSeparate
                ? "border-emerald-400/35 bg-emerald-400/[0.08]"
                : "border-white/10 bg-white/[0.03]",
              btnCls: "bg-emerald-400 text-slate-950 hover:bg-emerald-300",
            },
          ].map((src) => (
            <div key={src.key} className={`flex flex-col justify-between gap-2 rounded-2xl border p-3.5 ${src.tone}`}>
              <div>
                <div className="text-xs font-bold text-white">{src.title}</div>
                <div className="mt-0.5 text-[11px] text-slate-400">{src.desc}</div>
              </div>
              <div className="flex items-center gap-1.5">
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
                <a
                  href={src.url}
                  target="_blank"
                  rel="noreferrer"
                  className="rounded-lg border border-white/10 bg-white/5 p-1.5 text-slate-300 hover:text-white"
                  title="在浏览器打开预览"
                >
                  <ExternalLink className="h-3.5 w-3.5" />
                </a>
              </div>
            </div>
          ))}
        </div>
      </div>

      {/* WYSIWYG Studio Split */}
      <div className="grid flex-1 grid-cols-1 gap-5 xl:grid-cols-12">
        {/* Live Transparent Preview Canvas */}
        <div className="glass-panel flex flex-col rounded-3xl p-5 xl:col-span-7">
          <div className="mb-3 flex flex-wrap items-center justify-between gap-2">
            <span className="text-sm font-semibold text-white">所见即所得实时预览（棋盘格 = 100% 透明）</span>
            <div className="flex items-center gap-3">
              <div className="inline-flex rounded-lg border border-white/10 bg-black/30 p-0.5 text-[11px]">
                <button
                  onClick={() => setPreviewWidget("board")}
                  className={`inline-flex items-center gap-1 rounded-md px-2.5 py-1 ${
                    previewWidget === "board" ? "bg-amber-400/20 text-amber-200" : "text-slate-400"
                  }`}
                >
                  <Layout className="h-3 w-3" /> 点歌板源
                </button>
                <button
                  onClick={() => setPreviewWidget("video")}
                  className={`inline-flex items-center gap-1 rounded-md px-2.5 py-1 ${
                    previewWidget === "video" ? "bg-sky-400/20 text-sky-200" : "text-slate-400"
                  }`}
                >
                  <Film className="h-3 w-3" /> 独立视频源
                </button>
                <button
                  onClick={() => setPreviewWidget("lyrics")}
                  className={`inline-flex items-center gap-1 rounded-md px-2.5 py-1 ${
                    previewWidget === "lyrics" ? "bg-emerald-400/20 text-emerald-200" : "text-slate-400"
                  }`}
                >
                  <Music2 className="h-3 w-3" /> 独立歌词源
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

          <div className="checkerboard-bg flex min-h-[480px] flex-1 items-start justify-start overflow-auto rounded-2xl border border-white/10 p-6">
            <ObsOverlayView
              widget={effectivePreviewWidget}
              status={previewStatus}
              nowPlaying={previewNowPlaying}
              queue={previewQueue}
              overlay={overlay}
              diange={snapshot.config.diange}
              qiege={snapshot.config.qiege}
              volume={snapshot.config.volume}
              muted={true}
              isLiveObs={false}
              audioEnabled={false}
            />
          </div>
        </div>

        {/* Customization Controls */}
        <div className="glass-panel space-y-5 overflow-y-auto rounded-3xl p-5 xl:col-span-5">
          {/* Custom Title & Marquee */}
          <div className="space-y-3 rounded-2xl border border-white/10 bg-white/[0.025] p-3.5">
            <div className="flex items-center gap-1.5 text-xs font-semibold text-amber-200">
              <Type className="h-3.5 w-3.5" /> 自定义标题与底部指令走马灯
            </div>
            <div>
              <label className="mb-1 block text-xs text-slate-400">
                自定义点歌板标题（替换原软件名与 Logo，留空则隐藏标题栏）
              </label>
              <input
                value={overlay.board_title ?? "直播间点歌台"}
                onChange={(e) => updateOverlay({ board_title: e.target.value })}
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
                onChange={(e) => updateOverlay({ title_font_scale: Number(e.target.value) })}
                className="w-full accent-amber-400"
              />
            </div>
            <div className="grid grid-cols-1 gap-2 sm:grid-cols-2">
              <label className="flex cursor-pointer items-center justify-between rounded-xl border border-white/10 bg-white/[0.03] px-3 py-2 text-xs text-slate-200">
                <span>底部指令滚动走马灯</span>
                <input
                  type="checkbox"
                  checked={overlay.show_marquee !== false}
                  onChange={(e) => updateOverlay({ show_marquee: e.target.checked })}
                  className="accent-amber-400"
                />
              </label>
              <div className="flex flex-col justify-center rounded-xl border border-white/10 bg-white/[0.03] px-3 py-1.5 text-xs">
                <div className="flex justify-between text-[11px] text-slate-300">
                  <span>走马灯周期</span>
                  <span className="font-mono text-amber-300">{overlay.marquee_speed ?? 26}s</span>
                </div>
                <input
                  type="range"
                  min={10}
                  max={60}
                  step={2}
                  value={overlay.marquee_speed ?? 26}
                  onChange={(e) => updateOverlay({ marquee_speed: Number(e.target.value) })}
                  className="w-full accent-amber-400"
                />
              </div>
            </div>
            <div>
              <label className="mb-1 block text-[11px] text-slate-400">
                自定义走马灯文案（留空则自动实时同步全部已启用点歌/点视频指令）
              </label>
              <input
                value={overlay.marquee_custom_text ?? ""}
                onChange={(e) => updateOverlay({ marquee_custom_text: e.target.value })}
                placeholder="留空 = 自动滚动全部平台点歌指令..."
                className="w-full rounded-xl border border-white/10 bg-black/40 px-3 py-1.5 text-xs text-white outline-none focus:border-amber-300/45"
              />
            </div>
          </div>

          {/* Themes */}
          <div>
            <div className="mb-2 text-xs font-semibold tracking-wider uppercase text-slate-400">
              视觉主题皮肤（6 套精选）
            </div>
            <div className="grid grid-cols-2 gap-2">
              {THEMES.map((t) => (
                <button
                  key={t.id}
                  onClick={() => updateOverlay({ theme: t.id, accent_color: t.accent })}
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

          {/* Accent Colors */}
          <div>
            <div className="mb-2 text-xs font-semibold text-slate-300">主题强调色</div>
            <div className="flex items-center gap-2.5">
              {ACCENT_PRESETS.map((c) => (
                <button
                  key={c}
                  onClick={() => updateOverlay({ accent_color: c })}
                  className={`h-7 w-7 rounded-full border-2 transition-transform hover:scale-110 ${
                    overlay.accent_color === c ? "scale-110 border-white" : "border-transparent"
                  }`}
                  style={{ backgroundColor: c }}
                />
              ))}
              <input
                type="color"
                value={overlay.accent_color}
                onChange={(e) => updateOverlay({ accent_color: e.target.value })}
                className="h-7 w-9 cursor-pointer rounded bg-transparent"
              />
            </div>
          </div>

          {/* Dimensions & Typography Sliders */}
          <div className="space-y-3">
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
                  onChange={(e) => updateOverlay({ card_width: Number(e.target.value) })}
                  className="w-full accent-amber-400"
                />
              </div>
              <div>
                <div className="mb-1 flex justify-between text-xs text-slate-300">
                  <span>独立歌词宽度</span>
                  <span className="font-mono text-emerald-300">{overlay.lyrics_width ?? 780}px</span>
                </div>
                <input
                  type="range"
                  min={460}
                  max={1200}
                  step={20}
                  value={overlay.lyrics_width ?? 780}
                  onChange={(e) => updateOverlay({ lyrics_width: Number(e.target.value) })}
                  className="w-full accent-emerald-400"
                />
              </div>
            </div>

            <div className="grid grid-cols-2 gap-3">
              <div>
                <div className="mb-1 flex justify-between text-xs text-slate-300">
                  <span>字体缩放（实时生效）</span>
                  <span className="font-mono text-amber-300">{(overlay.font_scale ?? 1.15).toFixed(2)}x</span>
                </div>
                <input
                  type="range"
                  min={0.75}
                  max={2.0}
                  step={0.05}
                  value={overlay.font_scale ?? 1.15}
                  onChange={(e) => updateOverlay({ font_scale: Number(e.target.value) })}
                  className="w-full accent-amber-400"
                />
              </div>
              <div>
                <div className="mb-1 flex justify-between text-xs text-slate-300">
                  <span>整体画面缩放</span>
                  <span className="font-mono text-amber-300">{overlay.scale.toFixed(2)}x</span>
                </div>
                <input
                  type="range"
                  min={0.6}
                  max={2.0}
                  step={0.05}
                  value={overlay.scale}
                  onChange={(e) => updateOverlay({ scale: Number(e.target.value) })}
                  className="w-full accent-amber-400"
                />
              </div>
            </div>

            <div className="grid grid-cols-2 gap-3">
              <div>
                <div className="mb-1 flex justify-between text-xs text-slate-300">
                  <span>面板不透明度</span>
                  <span className="font-mono text-amber-300">{Math.round(overlay.opacity * 100)}%</span>
                </div>
                <input
                  type="range"
                  min={0.25}
                  max={1}
                  step={0.01}
                  value={overlay.opacity}
                  onChange={(e) => updateOverlay({ opacity: Number(e.target.value) })}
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
                  onChange={(e) => updateOverlay({ corner_radius: Number(e.target.value) })}
                  className="w-full accent-amber-400"
                />
              </div>
            </div>
          </div>

          {/* Element Visibility Toggles */}
          <div className="grid grid-cols-2 gap-2 text-xs">
            {[
              { key: "show_lyrics" as const, label: "显示同步歌词" },
              { key: "show_translation" as const, label: "显示歌词翻译" },
              { key: "show_queue" as const, label: "显示待播队列" },
              { key: "show_requester" as const, label: "显示点歌人" },
              { key: "enable_animations" as const, label: "微粒与动效" },
            ].map((item) => (
              <label
                key={item.key}
                className="flex cursor-pointer items-center justify-between rounded-xl border border-white/10 bg-white/[0.03] px-3 py-2 text-slate-200"
              >
                <span>{item.label}</span>
                <input
                  type="checkbox"
                  checked={item.key === "enable_animations" ? overlay.enable_animations !== false : Boolean(overlay[item.key])}
                  onChange={(e) => updateOverlay({ [item.key]: e.target.checked })}
                  className="accent-amber-400"
                />
              </label>
            ))}
          </div>
        </div>
      </div>
    </div>
  );
};
