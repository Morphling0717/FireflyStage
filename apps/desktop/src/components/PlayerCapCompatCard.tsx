import React, { useEffect, useRef, useState } from "react";
import { Check, Copy, Plug, Radio, RefreshCw, Waves } from "lucide-react";
import { fireflyApi } from "../api/bridge";
import type { AppConfig, PlayerCapCompatConfig, PlayerCapRuntimeStatus } from "../types";

interface PlayerCapCompatCardProps {
  config: AppConfig;
  onUpdateConfig: (next: AppConfig) => void;
  compact?: boolean;
}

const DEFAULT_PLAYERCAP: PlayerCapCompatConfig = {
  enabled: false,
  port: 8765,
  allow_lan: false,
  expose_audio_ws: true,
};

export const PlayerCapCompatCard: React.FC<PlayerCapCompatCardProps> = ({
  config,
  onUpdateConfig,
  compact = false,
}) => {
  const pcCfg: PlayerCapCompatConfig = {
    ...DEFAULT_PLAYERCAP,
    ...(config.playercap_compat ?? {}),
  };

  const [portDraft, setPortDraft] = useState<string>(String(pcCfg.port || 8765));
  const [status, setStatus] = useState<PlayerCapRuntimeStatus | null>(null);
  const [refreshing, setRefreshing] = useState(false);
  const [copiedKey, setCopiedKey] = useState<string | null>(null);
  const copyTimerRef = useRef<number | null>(null);

  useEffect(() => {
    setPortDraft(String(pcCfg.port || 8765));
  }, [pcCfg.port]);

  const fetchStatus = async (showSpinner = false) => {
    if (showSpinner) setRefreshing(true);
    try {
      const st = await fireflyApi.getPlayerCapStatus();
      setStatus(st);
    } catch {
      // ignore transient errors
    } finally {
      if (showSpinner) setRefreshing(false);
    }
  };

  useEffect(() => {
    void fetchStatus(false);
    if (!pcCfg.enabled) return;
    const id = window.setInterval(() => {
      void fetchStatus(false);
    }, 2500);
    return () => window.clearInterval(id);
  }, [pcCfg.enabled, pcCfg.port, pcCfg.allow_lan, pcCfg.expose_audio_ws]);

  useEffect(() => {
    return () => {
      if (copyTimerRef.current !== null) window.clearTimeout(copyTimerRef.current);
    };
  }, []);

  const patchPlayerCap = (patch: Partial<PlayerCapCompatConfig>) => {
    const next: PlayerCapCompatConfig = { ...pcCfg, ...patch };
    onUpdateConfig({
      ...config,
      playercap_compat: next,
    });
    window.setTimeout(() => void fetchStatus(false), 350);
  };

  const commitPort = () => {
    const parsed = Math.round(Number(portDraft));
    const safePort = Number.isFinite(parsed) && parsed >= 1024 && parsed <= 65535 ? parsed : 8765;
    setPortDraft(String(safePort));
    if (safePort !== pcCfg.port) {
      patchPlayerCap({ port: safePort });
    }
  };

  const copyText = async (key: string, text: string) => {
    let ok = false;
    try {
      if (navigator.clipboard && navigator.clipboard.writeText) {
        await navigator.clipboard.writeText(text);
        ok = true;
      }
    } catch {
      // Fallback for non-HTTPS LAN browsers
    }
    if (!ok) {
      try {
        const ta = document.createElement("textarea");
        ta.value = text;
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
      if (copyTimerRef.current !== null) window.clearTimeout(copyTimerRef.current);
      copyTimerRef.current = window.setTimeout(() => {
        copyTimerRef.current = null;
        setCopiedKey(null);
      }, 1600);
    }
  };

  const activePort = status?.port || pcCfg.port || 8765;
  const httpUrl = `http://127.0.0.1:${activePort}/service-status`;
  const wsUrl = `ws://127.0.0.1:${activePort}/ws`;
  const audioWsUrl = `ws://127.0.0.1:${activePort}/audio-ws`;

  return (
    <div
      className={
        compact
          ? "space-y-3 rounded-2xl border border-cyan-400/25 bg-cyan-500/[0.045] p-3.5 text-xs"
          : "glass-panel space-y-4 rounded-3xl border border-cyan-400/20 p-5 text-xs"
      }
    >
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex items-center gap-2">
          <Plug className="h-4 w-4 text-cyan-300" />
          <div>
            <div className="font-bold text-white">
              PlayerCap v4 兼容服务（第三方挂件直连生态）
            </div>
            <div className="text-[11px] text-slate-400">
              纯 Rust 内置兼容监听（零 Node 依赖），让任意支持 PlayerCap v4 的第三方网页特效 / OBS 挂件直接读取萤幕歌词与频谱
            </div>
          </div>
        </div>

        <div className="flex items-center gap-2">
          {status?.running ? (
            <span className="inline-flex items-center gap-1 rounded-full border border-emerald-400/35 bg-emerald-500/15 px-2.5 py-0.5 text-[11px] font-medium text-emerald-200">
              <Radio className="h-3 w-3 animate-pulse" />
              运行中 :{activePort}
            </span>
          ) : pcCfg.enabled && status?.error ? (
            <span className="rounded-full border border-rose-400/40 bg-rose-500/15 px-2.5 py-0.5 text-[11px] text-rose-200">
              监听异常
            </span>
          ) : (
            <span className="rounded-full border border-white/10 bg-white/5 px-2.5 py-0.5 text-[11px] text-slate-400">
              未开启
            </span>
          )}

          <button
            type="button"
            onClick={() => void fetchStatus(true)}
            title="刷新 PlayerCap 兼容服务状态"
            className="rounded-lg border border-white/10 bg-white/5 p-1.5 text-slate-300 hover:text-cyan-200"
          >
            <RefreshCw className={`h-3.5 w-3.5 ${refreshing ? "animate-spin" : ""}`} />
          </button>

          <label className="flex cursor-pointer items-center gap-1.5 rounded-xl border border-cyan-400/30 bg-cyan-500/10 px-2.5 py-1 text-[11px] font-medium text-cyan-100">
            <input
              type="checkbox"
              checked={pcCfg.enabled}
              onChange={(e) => patchPlayerCap({ enabled: e.target.checked })}
              className="accent-cyan-400"
            />
            启用
          </label>
        </div>
      </div>

      {status?.error && pcCfg.enabled && (
        <div className="rounded-xl border border-rose-400/35 bg-rose-500/10 px-3 py-2 text-[11px] text-rose-200">
          端口 {activePort} 启动失败：{status.error}（如已同时运行原版 PlayerCap，可改用其他端口如 8766 或关闭其中一个）
        </div>
      )}

      <div className={compact ? "grid grid-cols-1 gap-2" : "grid grid-cols-1 gap-2 sm:grid-cols-3"}>
        <div className="flex items-center justify-between gap-2 rounded-xl border border-white/10 bg-black/30 px-3 py-2">
          <span className="whitespace-nowrap text-slate-300">兼容端口</span>
          <input
            type="number"
            min={1024}
            max={65535}
            value={portDraft}
            onChange={(e) => setPortDraft(e.target.value)}
            onBlur={commitPort}
            onKeyDown={(e) => e.key === "Enter" && commitPort()}
            className="w-20 rounded-lg border border-white/15 bg-black/45 px-2 py-0.5 text-right font-mono text-xs text-white outline-none focus:border-cyan-400/50"
          />
        </div>

        <label className="flex cursor-pointer items-center justify-between gap-2 rounded-xl border border-white/10 bg-black/30 px-3 py-2 text-slate-200">
          <span className="flex items-center gap-1.5 whitespace-nowrap">
            <Waves className="h-3.5 w-3.5 shrink-0 text-cyan-300" />
            推送 /audio-ws 频谱
          </span>
          <input
            type="checkbox"
            checked={pcCfg.expose_audio_ws !== false}
            onChange={(e) => patchPlayerCap({ expose_audio_ws: e.target.checked })}
            className="shrink-0 accent-cyan-400"
          />
        </label>

        <label className="flex cursor-pointer items-center justify-between gap-2 rounded-xl border border-white/10 bg-black/30 px-3 py-2 text-slate-200">
          <span className="whitespace-nowrap">允许局域网接入</span>
          <input
            type="checkbox"
            checked={Boolean(pcCfg.allow_lan)}
            onChange={(e) => patchPlayerCap({ allow_lan: e.target.checked })}
            className="shrink-0 accent-cyan-400"
          />
        </label>
      </div>

      {pcCfg.enabled && (
        <div className="space-y-1.5 rounded-xl border border-white/10 bg-black/25 p-2.5">
          <div className="flex flex-wrap items-center justify-between gap-2 text-[11px] text-slate-400">
            <span>
              当前映射源：
              <span className="ml-1 font-mono text-cyan-200">
                {status?.active_player || "空闲待机"}
              </span>
            </span>
            <span>
              WS 客户端：<strong className="font-mono text-white">{status?.ws_clients ?? 0}</strong>
              {" · "}
              频谱客户端：
              <strong className="font-mono text-white">{status?.audio_ws_clients ?? 0}</strong>
            </span>
          </div>

          <div className={compact ? "grid grid-cols-1 gap-1.5 pt-1" : "grid grid-cols-1 gap-1.5 pt-1 sm:grid-cols-3"}>
            {[
              { key: "http", label: "HTTP 状态", url: httpUrl, disabled: false },
              { key: "ws", label: "歌词 WS", url: wsUrl, disabled: false },
              {
                key: "audio",
                label: pcCfg.expose_audio_ws === false ? "频谱 WATV（已关闭）" : "频谱 WATV",
                url: audioWsUrl,
                disabled: pcCfg.expose_audio_ws === false,
              },
            ].map((ep) => (
              <button
                key={ep.key}
                type="button"
                disabled={ep.disabled}
                onClick={() => void copyText(ep.key, ep.url)}
                className={`flex items-center justify-between gap-1.5 rounded-lg border px-2.5 py-1.5 text-left transition-colors ${
                  ep.disabled
                    ? "cursor-not-allowed border-white/5 bg-white/[0.015] opacity-45"
                    : "border-white/10 bg-white/[0.03] hover:border-cyan-400/40 hover:bg-cyan-500/10"
                }`}
                title={ep.disabled ? "已关闭 /audio-ws 频谱推送" : `点击复制 ${ep.url}`}
              >
                <div className="min-w-0">
                  <div className="text-[10px] text-slate-400">{ep.label}</div>
                  <div className="truncate font-mono text-[10px] text-cyan-100">{ep.url}</div>
                </div>
                {copiedKey === ep.key ? (
                  <Check className="h-3.5 w-3.5 shrink-0 text-emerald-300" />
                ) : (
                  <Copy className="h-3.5 w-3.5 shrink-0 text-slate-400" />
                )}
              </button>
            ))}
          </div>
        </div>
      )}
    </div>
  );
};
