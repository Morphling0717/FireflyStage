import React from "react";
import {
  LayoutDashboard,
  Palette,
  Radio,
  Search,
  ShieldCheck,
  Sparkles,
} from "lucide-react";
import type { ConnectionState } from "../types";

export type NavTab = "stage" | "search" | "overlay" | "room" | "rules";

interface SidebarProps {
  active: NavTab;
  onSelect: (tab: NavTab) => void;
  roomState: ConnectionState;
  roomId?: number | null;
  queueCount: number;
  serverPort: number;
}

const NAV_ITEMS: { id: NavTab; label: string; desc: string; icon: React.ComponentType<{ className?: string }> }[] = [
  { id: "stage", label: "舞台总控", desc: "播放 · 审片 · 队列", icon: LayoutDashboard },
  { id: "search", label: "搜歌点播", desc: "网易云 · QQ · BV", icon: Search },
  { id: "overlay", label: "OBS 视觉工坊", desc: "主题 · 实时预览", icon: Palette },
  { id: "room", label: "直播间与账号", desc: "弹幕 · 扫码登录", icon: Radio },
  { id: "rules", label: "规则与黑名单", desc: "权限 · 防搞事", icon: ShieldCheck },
];

export const Sidebar: React.FC<SidebarProps> = ({
  active,
  onSelect,
  roomState,
  roomId,
  queueCount,
  serverPort,
}) => {
  const statusDot =
    roomState === "connected"
      ? "bg-emerald-400 shadow-[0_0_10px_#34d399]"
      : roomState === "connecting" || roomState === "reconnecting"
      ? "bg-amber-400 animate-pulse"
      : "bg-slate-600";

  return (
    <aside className="flex w-60 shrink-0 flex-col border-r border-white/[0.07] bg-[#0a0d18]/90 px-3.5 py-5 backdrop-blur-xl">
      {/* Brand Header */}
      <div className="mb-6 flex items-center gap-3 px-2">
        <div className="relative flex h-10 w-10 items-center justify-center rounded-2xl bg-gradient-to-br from-amber-300/25 via-amber-500/20 to-sky-400/20 border border-amber-300/30 shadow-[0_0_24px_rgba(245,185,95,0.22)]">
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
      <nav className="flex-1 space-y-1.5">
        {NAV_ITEMS.map((item) => {
          const Icon = item.icon;
          const isActive = active === item.id;
          return (
            <button
              key={item.id}
              onClick={() => onSelect(item.id)}
              className={`group flex w-full items-center gap-3 rounded-xl px-3 py-2.5 text-left transition-all duration-200 ${
                isActive
                  ? "bg-gradient-to-r from-amber-400/18 via-amber-300/10 to-transparent border border-amber-300/25 text-white shadow-[inset_0_1px_0_rgba(255,255,255,0.08)]"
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
                </div>
                <div className="truncate text-[11px] text-slate-500">{item.desc}</div>
              </div>
            </button>
          );
        })}
      </nav>

      {/* Bottom Live Status Pill */}
      <div className="mt-4 space-y-2 rounded-2xl border border-white/[0.07] bg-white/[0.03] p-3">
        <div className="flex items-center gap-2 text-xs">
          <span className={`h-2 w-2 rounded-full ${statusDot}`} />
          <span className="font-medium text-slate-200">
            {roomState === "connected"
              ? `直播间 ${roomId}`
              : roomState === "connecting" || roomState === "reconnecting"
              ? "弹幕重连中..."
              : "未连接直播间"}
          </span>
        </div>
        <div className="flex items-center justify-between text-[11px] text-slate-400">
          <span>OBS 服务端口</span>
          <span className="font-mono text-amber-300/90">:{serverPort}</span>
        </div>
      </div>
    </aside>
  );
};
