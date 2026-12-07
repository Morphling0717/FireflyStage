import React, { useRef, useState } from "react";
import { Package, RefreshCw, Sparkles, Trash2, Upload } from "lucide-react";
import type { EffectModInfo, FoliumModVisualizerDescriptor } from "../types";

interface EffectModsManagerCardProps {
  mods: EffectModInfo[];
  descriptors: FoliumModVisualizerDescriptor[];
  runtimeErrors: Record<string, string>;
  activeMode: string;
  importing: boolean;
  actionMsg: { tone: "ok" | "err"; text: string } | null;
  onImportZip: (file: File) => void;
  onToggleMod: (id: string, enabled: boolean) => void;
  onDeleteMod: (id: string) => void;
  onSelectMode: (mode: string) => void;
  onRefresh: () => void;
}

function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return "0 B";
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(2)} MB`;
}

export const EffectModsManagerCard: React.FC<EffectModsManagerCardProps> = ({
  mods,
  descriptors,
  runtimeErrors,
  activeMode,
  importing,
  actionMsg,
  onImportZip,
  onToggleMod,
  onDeleteMod,
  onSelectMode,
  onRefresh,
}) => {
  const fileInputRef = useRef<HTMLInputElement | null>(null);
  const [dragging, setDragging] = useState(false);

  const handleFile = (file: File | null | undefined) => {
    if (!file) return;
    onImportZip(file);
  };

  return (
    <div
      onDragOver={(e) => {
        e.preventDefault();
        setDragging(true);
      }}
      onDragLeave={() => setDragging(false)}
      onDrop={(e) => {
        e.preventDefault();
        setDragging(false);
        const file = e.dataTransfer?.files?.[0];
        handleFile(file);
      }}
      className={`space-y-3 rounded-2xl border p-3.5 text-xs transition-colors ${
        dragging
          ? "border-violet-400/70 bg-violet-500/15"
          : "border-violet-400/25 bg-violet-500/[0.045]"
      }`}
    >
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex items-center gap-2">
          <Package className="h-4 w-4 text-violet-300" />
          <div>
            <div className="font-bold text-white">第三方特效模组（兼容 Folium ZIP）</div>
            <div className="text-[11px] text-slate-400">
              拖入或导入纯前端特效 ZIP（如 52Hz），自动隔离运行在特效源浏览器沙盒内，自动拦截含 Node 系统脚本的包
            </div>
          </div>
        </div>

        <div className="flex items-center gap-1.5">
          <button
            type="button"
            onClick={onRefresh}
            title="刷新模组列表"
            className="rounded-lg border border-white/10 bg-white/5 p-1.5 text-slate-300 hover:text-violet-200"
          >
            <RefreshCw className="h-3.5 w-3.5" />
          </button>
          <input
            ref={fileInputRef}
            type="file"
            accept=".zip,application/zip"
            className="hidden"
            onChange={(e) => {
              const f = e.target.files?.[0];
              handleFile(f);
              e.target.value = "";
            }}
          />
          <button
            type="button"
            disabled={importing}
            onClick={() => fileInputRef.current?.click()}
            className="inline-flex items-center gap-1.5 rounded-xl border border-violet-400/40 bg-violet-500/20 px-3 py-1.5 text-[11px] font-medium text-violet-100 hover:bg-violet-500/30 disabled:opacity-50"
          >
            <Upload className="h-3.5 w-3.5" />
            {importing ? "导入校验中..." : "导入模组 (.zip)"}
          </button>
        </div>
      </div>

      {actionMsg && (
        <div
          className={`rounded-xl border px-3 py-2 text-[11px] ${
            actionMsg.tone === "ok"
              ? "border-emerald-400/35 bg-emerald-500/10 text-emerald-200"
              : "border-rose-400/35 bg-rose-500/10 text-rose-200"
          }`}
        >
          {actionMsg.text}
        </div>
      )}

      {mods.length === 0 ? (
        <div className="rounded-xl border border-dashed border-white/15 bg-black/20 px-3 py-4 text-center text-[11px] text-slate-400">
          暂未安装第三方特效模组——可直接将 Folium 特效模组 `.zip` 文件拖放到此处导入
        </div>
      ) : (
        <div className="space-y-2">
          {mods.map((mod) => {
            const modVis = descriptors.filter((d) => d.modId === mod.id);
            const errText = mod.error || runtimeErrors[mod.id];
            return (
              <div
                key={mod.id}
                className="space-y-2 rounded-xl border border-white/10 bg-black/30 p-2.5"
              >
                <div className="flex items-start justify-between gap-2">
                  <div className="min-w-0">
                    <div className="flex flex-wrap items-center gap-1.5">
                      <span className="font-semibold text-white">{mod.name}</span>
                      <span className="rounded bg-white/10 px-1.5 py-0.5 font-mono text-[10px] text-slate-300">
                        v{mod.version}
                      </span>
                      <span className="font-mono text-[10px] text-slate-500">{mod.id}</span>
                    </div>
                    {mod.description && (
                      <div className="mt-0.5 text-[11px] text-slate-400">{mod.description}</div>
                    )}
                    <div className="mt-1 flex flex-wrap gap-2 text-[10px] text-slate-500">
                      {mod.author && <span>作者：{mod.author}</span>}
                      <span>{mod.file_count} 个文件</span>
                      <span>{formatBytes(mod.total_bytes)}</span>
                    </div>
                  </div>

                  <div className="flex shrink-0 items-center gap-2">
                    <label className="flex cursor-pointer items-center gap-1 text-[11px] text-slate-300">
                      <input
                        type="checkbox"
                        checked={mod.enabled}
                        onChange={(e) => onToggleMod(mod.id, e.target.checked)}
                        className="accent-violet-400"
                      />
                      启用
                    </label>
                    <button
                      type="button"
                      onClick={() => onDeleteMod(mod.id)}
                      title="卸载删除该模组"
                      className="rounded-lg border border-white/10 bg-white/5 p-1 text-slate-400 hover:border-rose-400/40 hover:text-rose-300"
                    >
                      <Trash2 className="h-3.5 w-3.5" />
                    </button>
                  </div>
                </div>

                {errText && (
                  <div className="rounded-lg border border-amber-400/30 bg-amber-500/10 px-2.5 py-1 text-[10px] text-amber-200">
                    加载异常：{errText}
                  </div>
                )}

                {mod.enabled && modVis.length > 0 && (
                  <div className="flex flex-wrap items-center gap-1.5 pt-0.5">
                    <span className="text-[10px] text-slate-400">已注册特效：</span>
                    {modVis.map((v) => {
                      const isCurrent = activeMode === v.mode;
                      return (
                        <button
                          key={v.mode}
                          type="button"
                          onClick={() => onSelectMode(v.mode)}
                          className={`inline-flex items-center gap-1 rounded-full border px-2.5 py-0.5 text-[11px] font-medium transition-all ${
                            isCurrent
                              ? "border-violet-400/70 bg-violet-500/30 text-violet-100"
                              : "border-white/15 bg-white/[0.04] text-slate-200 hover:border-violet-400/45 hover:text-white"
                          }`}
                        >
                          <Sparkles className="h-3 w-3 text-violet-300" />
                          {v.label}
                          {isCurrent && <span className="text-[9px] text-violet-200">· 使用中</span>}
                        </button>
                      );
                    })}
                  </div>
                )}
              </div>
            );
          })}
        </div>
      )}
    </div>
  );
};
