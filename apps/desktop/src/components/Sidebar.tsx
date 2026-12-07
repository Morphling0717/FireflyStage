import React from "react";
import {
  ArrowUpCircle,
  Cpu,
  LayoutDashboard,
  ListMusic,
  Palette,
  Radio,
  Search,
  ShieldCheck,
  Sparkles,
} from "lucide-react";
import pkg from "../../package.json";
import type {
  AudioBackendKind,
  ConnectionState,
  RoomStatusInfo,
  UpdateCheckResult,
} from "../types";

export type NavTab = "stage" | "search" | "playlists" | "overlay" | "room" | "rules";

interface SidebarProps {
  active: NavTab;
  onSelect: (tab: NavTab) => void;
  roomState: ConnectionState;
  roomId?: number | null;
  rooms: RoomStatusInfo[];
  queueCount: number;
  playlistCount: number;
  serverPort: number;
  audioBackend: AudioBackendKind;
  lastUpdate?: UpdateCheckResult | null;
  checkingUpdate: boolean;
  onCheckUpdate: () => void;
}

const NAV_ITEMS: { id: NavTab; label: string; desc: string; icon: React.ComponentType<{ className?: string }> }[] = [
  { id: "stage", label: "舞台总控", desc: "播放 · 审片 · 队列", icon: LayoutDashboard },
  { id: "search", label: "搜歌点播", desc: "全 9 源 · BV 直达", icon: Search },
  { id: "playlists", label: "歌单中心", desc: "多歌单 · 日推同步", icon: ListMusic },
  { id: "overlay", label: "OBS 视觉工坊", desc: "独立视频 · 歌词源", icon: Palette },
  { id: "room", label: "直播间与账号", desc: "多房 · 扫码登录", icon: Radio },
  { id: "rules", label: "规则与引擎", desc: "防搞事 · R128 · 托盘", icon: ShieldCheck },
];

export const Sidebar: React.FC<SidebarProps> = ({
  active,
  onSelect,
  roomState,
  roomId,
  rooms,
  queueCount,
  playlistCount,
  serverPort,
  audioBackend,
  lastUpdate,
  checkingUpdate,
  onCheckUpdate,
}) => {
  const connectedCount = rooms.filter((r) => r.state === "connected").length;
  const anyConnecting =
    rooms.some((r) => r.state === "connecting" || r.state === "reconnecting") ||
    roomState === "connecting" ||
    roomState === "reconnecting";
  const effectiveConnected = connectedCount > 0 || roomState === "connected";

  const statusDot = effectiveConnected
    ? "bg-emerald-400 shadow-[0_0_10px_#34d399]"
    : anyConnecting
    ? "bg-amber-400 animate-pulse"
    : "bg-slate-600";

  const roomLabel =
    connectedCount > 1
      ? `已挂载 ${connectedCount} 个直播间`
      : effectiveConnected
      ? `直播间 ${roomId || rooms.find((r) => r.state === "connected")?.room_id || "已连接"}`
      : anyConnecting
      ? "弹幕重连中..."
      : "未连接直播间";

  return (
    <aside className="flex w-52 shrink-0 flex-col overflow-hidden border-r border-white/[0.07] bg-[#0a0d18]/92 px-3 py-4 backdrop-blur-xl xl:w-60 xl:px-3.5 xl:py-5">
      {/* Brand Header */}
      <div className="mb-5 flex shrink-0 items-center gap-3 px-2">
        <div className="relative flex h-10 w-10 items-center justify-center rounded-2xl border border-amber-300/30 bg-gradient-to-br from-amber-300/25 via-amber-500/20 to-sky-400/20 shadow-[0_0_24px_rgba(245,185,95,0.22)]">
          <Sparkles className="h-5 w-5 text-amber-300" />
          <span className="animate-firefly absolute -right-0.5 -top-0.5 h-2 w-2 rounded-full bg-amber-300 shadow-[0_0_10px_#fcd34d]" />
        </div>
        <div>
          <div className="flex items-baseline gap-1.5">
            <span className="text-base font-bold tracking-tight text-white">萤幕</span>
            <span className="text-[11px] font-medium text-amber-300/90">FireflyStage</span>
          </div>
          <div className="text-[11px] text-slate-400">Rust 原生直播点播台</div>
        </div>
      </div>

      {/* Navigation */}
      <nav className="min-h-0 flex-1 space-y-1.5 overflow-y-auto pr-0.5">
        {NAV_ITEMS.map((item) => {
          const Icon = item.icon;
          const isActive = active === item.id;
          return (
            <button
              key={item.id}
              onClick={() => onSelect(item.id)}
              className={`group flex w-full items-center gap-3 rounded-xl px-3 py-2.5 text-left transition-all duration-200 ${
                isActive
                  ? "border border-amber-300/25 bg-gradient-to-r from-amber-400/18 via-amber-300/10 to-transparent text-white shadow-[inset_0_1px_0_rgba(255,255,255,0.08)]"
                  : "border border-transparent text-slate-400 hover:bg-white/[0.04] hover:text-slate-100"
              }`}
            >
              <Icon
                className={`h-4 w-4 shrink-0 transition-colors ${
                  isActive ? "text-amber-300" : "text-slate-500 group-hover:text-slate-300"
                }`}
              />
              <div className="min-w-0 flex-1">
                <div className="flex items-center justify-between">
                  <span className="text-sm font-medium">{item.label}</span>
                  {item.id === "stage" && queueCount > 0 && (
                    <span className="rounded-full bg-amber-400/20 px-1.5 py-0.5 font-mono text-[10px] font-semibold text-amber-300">
                      {queueCount}
                    </span>
                  )}
                  {item.id === "playlists" && playlistCount > 0 && (
                    <span className="rounded-full bg-sky-400/20 px-1.5 py-0.5 font-mono text-[10px] font-semibold text-sky-300">
                      {playlistCount}
                    </span>
                  )}
                  {item.id === "room" && connectedCount > 0 && (
                    <span className="rounded-full bg-emerald-400/20 px-1.5 py-0.5 font-mono text-[10px] font-semibold text-emerald-300">
                      {connectedCount}
                    </span>
                  )}
                </div>
                <div className="truncate text-[11px] text-slate-500">{item.desc}</div>
              </div>
            </button>
          );
        })}
      </nav>

      {/* Bottom Live Status & Version Pill */}
      <div className="mt-4 shrink-0 space-y-2 rounded-2xl border border-white/[0.07] bg-white/[0.03] p-3">
        <div className="flex items-center gap-2 text-xs">
          <span className={`h-2 w-2 shrink-0 rounded-full ${statusDot}`} />
          <span className="truncate font-medium text-slate-200">{roomLabel}</span>
        </div>
        <div className="flex items-center justify-between text-[11px] text-slate-400">
          <span>OBS 服务端口</span>
          <span className="font-mono text-amber-300/90">:{serverPort}</span>
        </div>
        <div className="flex items-center justify-between text-[11px] text-slate-400">
          <span className="inline-flex items-center gap-1">
            <Cpu className="h-3 w-3 text-sky-400" /> 音频内核
          </span>
          <span className="font-mono text-sky-300/90">
            {audioBackend === "mpv_ipc" ? "mpv IPC" : "Rust 原生"}
          </span>
        </div>
        <button
          onClick={onCheckUpdate}
          disabled={checkingUpdate}
          className={`mt-1 flex w-full items-center justify-between rounded-xl border px-2.5 py-1.5 text-[11px] transition-colors ${
            lastUpdate?.stage === "ready"
              ? "border-emerald-300/45 bg-emerald-400/18 text-emerald-200 hover:bg-emerald-400/28"
              : lastUpdate?.stage === "downloading" || lastUpdate?.stage === "verifying"
              ? "border-sky-300/45 bg-sky-400/18 text-sky-200 hover:bg-sky-400/28"
              : lastUpdate?.has_update
              ? "border-amber-300/40 bg-amber-400/15 text-amber-200 hover:bg-amber-400/25"
              : "border-white/[0.07] bg-white/[0.03] text-slate-400 hover:border-white/15 hover:text-slate-200"
          }`}
        >
          <span className="inline-flex items-center gap-1.5 truncate">
            <ArrowUpCircle
              className={`h-3.5 w-3.5 shrink-0 ${
                checkingUpdate || lastUpdate?.stage === "downloading" || lastUpdate?.stage === "verifying"
                  ? "animate-spin"
                  : ""
              }`}
            />
            <span className="truncate">
              {checkingUpdate
                ? "检查更新中..."
                : lastUpdate?.stage === "downloading"
                ? `下载更新 ${lastUpdate.percent ?? 0}%`
                : lastUpdate?.stage === "verifying"
                ? "校验安装包中..."
                : lastUpdate?.stage === "ready"
                ? `v${lastUpdate.latest_version} 已就绪 · 安装`
                : lastUpdate?.has_update
                ? `新版本 v${lastUpdate.latest_version}`
                : `v${lastUpdate?.current_version ?? pkg.version} · 检查更新`}
            </span>
          </span>
          {lastUpdate?.stage === "ready" ? (
            <span className="h-1.5 w-1.5 shrink-0 rounded-full bg-emerald-300 shadow-[0_0_8px_#6ee7b7]" />
          ) : lastUpdate?.has_update ? (
            <span className="h-1.5 w-1.5 shrink-0 rounded-full bg-amber-300 shadow-[0_0_8px_#fcd34d]" />
          ) : null}
        </button>
      </div>
    </aside>
  );
};
