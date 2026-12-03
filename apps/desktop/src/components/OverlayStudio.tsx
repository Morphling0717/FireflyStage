import React, { useState } from "react";
import { Check, Copy, ExternalLink, Film, Music2, Sparkles } from "lucide-react";
import { fireflyApi } from "../api/bridge";
import type { NowPlaying, OverlayConfig, QueueItem, StageSnapshot } from "../types";
import { ObsOverlayView } from "./ObsOverlayView";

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
  const [demoScene, setDemoScene] = useState<"audio" | "video">("audio");
  const [copied, setCopied] = useState(false);

  const overlay = snapshot.config.overlay;
  const obsUrl = `http://127.0.0.1:${snapshot.config.server_port}/overlay.html`;

  const updateOverlay = (patch: Partial<OverlayConfig>) => {
    fireflyApi.updateConfig({
      ...snapshot.config,
      overlay: { ...overlay, ...patch },
    });
  };

  const copyObsUrl = async () => {
    await navigator.clipboard.writeText(obsUrl);
    setCopied(true);
    setTimeout(() => setCopied(false), 1800);
  };

  const demoNow = demoScene === "video" ? DEMO_VIDEO_NOW_PLAYING : DEMO_AUDIO_NOW_PLAYING;
  const previewNowPlaying = useDemoData && !snapshot.now_playing ? demoNow : snapshot.now_playing;
  const previewQueue = useDemoData && snapshot.queue.length === 0 ? DEMO_QUEUE : snapshot.queue;
  const previewStatus = useDemoData && !snapshot.now_playing ? "playing" : snapshot.status;

  return (
    <div className="flex h-full flex-col gap-5 overflow-y-auto p-6">
      {/* OBS URL Banner */}
      <div className="glass-panel flex flex-wrap items-center justify-between gap-4 rounded-3xl p-5">
        <div>
          <div className="flex items-center gap-2">
            <Sparkles className="h-4 w-4 text-amber-300" />
            <h2 className="text-base font-bold text-white">OBS 浏览器源一键接入</h2>
          </div>
          <p className="mt-1 text-xs text-slate-400">
            在 OBS / B站直播姬中添加「浏览器源」，粘贴下方链接（推荐宽 800 × 高 600，勾选「通过 OBS 控制音频」即可）
          </p>
        </div>

        <div className="flex items-center gap-2">
          <code className="rounded-xl border border-white/10 bg-black/40 px-3.5 py-2 font-mono text-xs text-amber-300">
            {obsUrl}
          </code>
          <button
            onClick={copyObsUrl}
            className="inline-flex items-center gap-1.5 rounded-xl bg-amber-400 px-4 py-2 text-xs font-semibold text-slate-950 hover:bg-amber-300"
          >
            {copied ? <Check className="h-3.5 w-3.5" /> : <Copy className="h-3.5 w-3.5" />}
            {copied ? "已复制" : "复制链接"}
          </button>
          <a
            href={obsUrl}
            target="_blank"
            rel="noreferrer"
            className="inline-flex items-center gap-1 rounded-xl border border-white/10 bg-white/5 px-3 py-2 text-xs text-slate-300 hover:text-white"
            title="在浏览器中打开"
          >
            <ExternalLink className="h-3.5 w-3.5" />
          </a>
        </div>
      </div>

      {/* WYSIWYG Studio Split */}
      <div className="grid flex-1 grid-cols-1 gap-5 xl:grid-cols-12">
        {/* Live Transparent Preview Canvas */}
        <div className="glass-panel flex flex-col rounded-3xl p-5 xl:col-span-7">
          <div className="mb-3 flex flex-wrap items-center justify-between gap-2">
            <span className="text-sm font-semibold text-white">所见即所得实时预览（棋盘格代表透明背景）</span>
            <div className="flex items-center gap-3">
              {useDemoData && !snapshot.now_playing && (
                <div className="inline-flex rounded-lg border border-white/10 bg-black/30 p-0.5 text-[11px]">
                  <button
                    onClick={() => setDemoScene("audio")}
                    className={`inline-flex items-center gap-1 rounded-md px-2 py-1 ${
                      demoScene === "audio" ? "bg-amber-400/20 text-amber-200" : "text-slate-400"
                    }`}
                  >
                    <Music2 className="h-3 w-3" /> 听歌演示
                  </button>
                  <button
                    onClick={() => setDemoScene("video")}
                    className={`inline-flex items-center gap-1 rounded-md px-2 py-1 ${
                      demoScene === "video" ? "bg-sky-400/20 text-sky-200" : "text-slate-400"
                    }`}
                  >
                    <Film className="h-3 w-3" /> BV 画面演示
                  </button>
                </div>
              )}
              <label className="flex cursor-pointer items-center gap-2 text-xs text-slate-300">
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

          <div className="checkerboard-bg flex min-h-[440px] flex-1 items-start justify-start overflow-auto rounded-2xl border border-white/10 p-6">
            <ObsOverlayView
              status={previewStatus}
              nowPlaying={previewNowPlaying}
              queue={previewQueue}
              overlay={overlay}
              volume={snapshot.config.volume}
              muted={true}
              isLiveObs={false}
              audioEnabled={false}
            />
          </div>
        </div>

        {/* Customization Controls */}
        <div className="glass-panel space-y-5 rounded-3xl p-5 xl:col-span-5">
          <div>
            <div className="mb-2.5 text-xs font-semibold tracking-wider uppercase text-slate-400">
              视觉主题皮肤（6 套精选）
            </div>
            <div className="grid grid-cols-2 gap-2.5">
              {THEMES.map((t) => (
                <button
                  key={t.id}
                  onClick={() => updateOverlay({ theme: t.id, accent_color: t.accent })}
                  className={`rounded-2xl border p-3 text-left transition-all ${
                    overlay.theme === t.id
                      ? "border-amber-300/45 bg-amber-400/15 text-white"
                      : "border-white/10 bg-white/[0.03] text-slate-300 hover:bg-white/[0.06]"
                  }`}
                >
                  <div className="flex items-center gap-2">
                    <span className="h-2.5 w-2.5 rounded-full" style={{ backgroundColor: t.accent }} />
                    <span className="text-xs font-semibold">{t.name}</span>
                  </div>
                  <div className="mt-1 text-[11px] text-slate-400">{t.desc}</div>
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

          {/* Sliders */}
          <div className="space-y-3">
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
                <span>整体缩放比例</span>
                <span className="font-mono text-amber-300">{overlay.scale.toFixed(2)}x</span>
              </div>
              <input
                type="range"
                min={0.6}
                max={1.5}
                step={0.05}
                value={overlay.scale}
                onChange={(e) => updateOverlay({ scale: Number(e.target.value) })}
                className="w-full accent-amber-400"
              />
            </div>

            <div className="grid grid-cols-2 gap-3">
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
              <div>
                <div className="mb-1 flex justify-between text-xs text-slate-300">
                  <span>字体缩放</span>
                  <span className="font-mono text-amber-300">{(overlay.font_scale ?? 1).toFixed(2)}x</span>
                </div>
                <input
                  type="range"
                  min={0.85}
                  max={1.25}
                  step={0.05}
                  value={overlay.font_scale ?? 1}
                  onChange={(e) => updateOverlay({ font_scale: Number(e.target.value) })}
                  className="w-full accent-amber-400"
                />
              </div>
            </div>
          </div>

          {/* Video Layout */}
          <div>
            <div className="mb-2 text-xs font-semibold text-slate-300">BV 视频画面布局</div>
            <div className="grid grid-cols-3 gap-2">
              {[
                { id: "card", label: "精致卡片" },
                { id: "pip", label: "角落画中画" },
                { id: "fullscreen", label: "铺满画面" },
              ].map((l) => (
                <button
                  key={l.id}
                  onClick={() => updateOverlay({ video_layout: l.id })}
                  className={`rounded-xl border py-2 text-xs font-medium ${
                    overlay.video_layout === l.id
                      ? "border-sky-400/45 bg-sky-400/15 text-sky-200"
                      : "border-white/10 bg-white/5 text-slate-400"
                  }`}
                >
                  {l.label}
                </button>
              ))}
            </div>
          </div>

          {/* Display Toggles */}
          <div className="grid grid-cols-2 gap-2.5 text-xs text-slate-200">
            {[
              { key: "show_lyrics" as const, label: "显示同步歌词" },
              { key: "show_translation" as const, label: "显示歌词翻译" },
              { key: "show_queue" as const, label: "显示待播队列" },
              { key: "show_requester" as const, label: "显示点播观众" },
              { key: "enable_animations" as const, label: "粒子与入场动效" },
            ].map((item) => (
              <label
                key={item.key}
                className="flex cursor-pointer items-center justify-between rounded-xl border border-white/10 bg-white/[0.03] px-3 py-2"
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
