import React, { useEffect, useRef, useState } from "react";
import {
  CheckCircle2,
  Download,
  ExternalLink,
  Loader2,
  RefreshCw,
  ShieldAlert,
  ShieldCheck,
  Sparkles,
  X,
} from "lucide-react";
import { fireflyApi, isTauriRuntime } from "./api/bridge";
import { OverlayStudio } from "./components/OverlayStudio";
import { PlaylistsPanel } from "./components/PlaylistsPanel";
import { RoomAccountPanel } from "./components/RoomAccountPanel";
import { RulesPanel } from "./components/RulesPanel";
import { SearchRequestPanel } from "./components/SearchRequestPanel";
import { Sidebar, type NavTab } from "./components/Sidebar";
import { StageDashboard } from "./components/StageDashboard";
import { applyEngineEvent } from "./utils/engineEvents";
import { getAutoPlayMode, type EngineEvent, type StageSnapshot, type ToastNotice, type UpdateCheckResult } from "./types";

function formatBytes(bytes?: number): string {
  if (!bytes || bytes <= 0) return "0 B";
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(2)} MB`;
}

export const App: React.FC = () => {
  const [tab, setTab] = useState<NavTab>("stage");
  const [snapshot, setSnapshot] = useState<StageSnapshot | null>(null);
  const [toasts, setToasts] = useState<ToastNotice[]>([]);
  const [updateModalOpen, setUpdateModalOpen] = useState(false);
  const [fallbackUpdate, setFallbackUpdate] = useState<UpdateCheckResult | null>(null);
  const [checkingUpdate, setCheckingUpdate] = useState(false);
  const [downloadingUpdate, setDownloadingUpdate] = useState(false);
  const [installingUpdate, setInstallingUpdate] = useState(false);
  const updateModalOpenRef = useRef(false);
  updateModalOpenRef.current = updateModalOpen;
  const [videoSeekSignal, setVideoSeekSignal] = useState<{
    seq: number;
    trackId: string;
    secs: number;
  } | null>(null);
  const snapshotRef = useRef<StageSnapshot | null>(null);
  snapshotRef.current = snapshot;

  useEffect(() => {
    let mounted = true;
    fireflyApi
      .getSnapshot()
      .then((snap) => {
        if (mounted) setSnapshot(snap);
      })
      .catch(() => {});

    const unsub = fireflyApi.subscribeEvents((ev: EngineEvent) => {
      if (!mounted) return;
      if (ev.event === "video_seek") {
        setVideoSeekSignal((prev) => ({
          seq: (prev?.seq ?? 0) + 1,
          trackId: ev.data.track_id,
          secs: ev.data.position_secs,
        }));
      } else if (ev.event === "toast") {
        setToasts((prev) => [...prev.slice(-3), ev.data]);
        window.setTimeout(() => {
          setToasts((prev) => prev.filter((t) => t.id !== ev.data.id));
        }, 4200);
        return;
      }
      setSnapshot((prev) => applyEngineEvent(prev, ev));
    });

    return () => {
      mounted = false;
      unsub();
    };
  }, []);

  // Streamer convenience keyboard shortcuts (inactive while typing in text inputs/textarea/select)
  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.repeat) return;
      if (
        updateModalOpenRef.current ||
        document.querySelector('[role="dialog"], [aria-modal="true"], .fixed.inset-0')
      ) {
        return;
      }
      const target = e.target as HTMLElement | null;
      const tag = target?.tagName?.toLowerCase();
      if (tag === "textarea" || tag === "select" || target?.isContentEditable) {
        return;
      }
      if (tag === "input") {
        const inputType = ((target as HTMLInputElement).type || "text").toLowerCase();
        const nonTextTypes = new Set(["range", "checkbox", "radio", "button", "submit", "reset", "color"]);
        if (!nonTextTypes.has(inputType)) {
          return;
        }
        // Let native buttons/checkboxes/radios handle Space themselves so we don't double-trigger
        if (e.code === "Space" && inputType !== "range") {
          return;
        }
      }
      if (tag === "button" && e.code === "Space") {
        return;
      }
      const snap = snapshotRef.current;
      if (!snap) return;

      if (e.code === "Space" && !e.altKey && !e.ctrlKey && !e.metaKey) {
        e.preventDefault();
        if (snap.now_playing && snap.status !== "error") {
          fireflyApi.togglePause().catch(() => {});
        } else if (getAutoPlayMode(snap.config.diange) !== "manual_all") {
          fireflyApi.playNext().catch(() => {});
        }
      } else if (e.altKey && e.code === "ArrowRight") {
        e.preventDefault();
        fireflyApi.playNext().catch(() => {});
      } else if (e.altKey && e.code === "ArrowUp") {
        e.preventDefault();
        fireflyApi.setVolume(Math.min(1, snap.config.volume + 0.05)).catch(() => {});
      } else if (e.altKey && e.code === "ArrowDown") {
        e.preventDefault();
        fireflyApi.setVolume(Math.max(0, snap.config.volume - 0.05)).catch(() => {});
      } else if (e.code === "KeyM" && !e.ctrlKey && !e.metaKey && !e.altKey) {
        e.preventDefault();
        fireflyApi.setMuted(!snap.config.muted).catch(() => {});
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, []);

  const pushLocalToast = (level: ToastNotice["level"], title: string, detail = "") => {
    const notice: ToastNotice = {
      id: `upd-${Date.now()}-${Math.random().toString(36).slice(2, 6)}`,
      level,
      title,
      detail,
      timestamp_ms: Date.now(),
    };
    setToasts((prev) => [...prev.slice(-3), notice]);
    window.setTimeout(() => {
      setToasts((prev) => prev.filter((t) => t.id !== notice.id));
    }, 4500);
  };

  const handleCheckUpdate = async () => {
    const currentUpd = snapshotRef.current?.last_update_check;
    if (
      currentUpd &&
      (currentUpd.stage === "downloading" ||
        currentUpd.stage === "verifying" ||
        currentUpd.stage === "ready")
    ) {
      setUpdateModalOpen(true);
      return;
    }
    setCheckingUpdate(true);
    try {
      const res = await fireflyApi.checkForUpdates();
      setFallbackUpdate(res);
      setUpdateModalOpen(true);
    } catch (e) {
      pushLocalToast("error", "检查更新失败", String(e));
    } finally {
      setCheckingUpdate(false);
    }
  };

  const handleDownloadUpdate = async () => {
    if (downloadingUpdate) return;
    setDownloadingUpdate(true);
    try {
      const res = await fireflyApi.downloadUpdate();
      setFallbackUpdate(res);
    } catch (e) {
      pushLocalToast("error", "下载更新失败", String(e));
    } finally {
      setDownloadingUpdate(false);
    }
  };

  const handleCancelUpdateDownload = async () => {
    try {
      await fireflyApi.cancelUpdateDownload();
    } catch {
      // ignore cancel race
    }
  };

  const handleInstallUpdate = async () => {
    if (installingUpdate) return;
    setInstallingUpdate(true);
    try {
      await fireflyApi.installDownloadedUpdate();
    } catch (e) {
      setInstallingUpdate(false);
      pushLocalToast("error", "启动安装程序失败", String(e));
    }
  };

  const activeUpdate: UpdateCheckResult | null =
    snapshot?.last_update_check ?? fallbackUpdate;

  if (!snapshot) {
    return (
      <div className="firefly-canvas flex h-screen w-screen flex-col items-center justify-center text-slate-300">
        <div className="h-10 w-10 animate-spin rounded-full border-2 border-amber-400/30 border-t-amber-300" />
        <p className="mt-4 text-sm text-slate-400">正在唤醒萤幕 FireflyStage Rust 内核...</p>
      </div>
    );
  }

  return (
    <div className="firefly-canvas flex h-screen w-screen overflow-hidden text-slate-100">
      <Sidebar
        active={tab}
        onSelect={setTab}
        roomState={snapshot.room_state}
        roomId={snapshot.room_id}
        rooms={snapshot.rooms ?? []}
        queueCount={snapshot.queue.length}
        playlistCount={(snapshot.saved_playlists ?? []).length}
        serverPort={snapshot.config.server_port}
        audioBackend={snapshot.active_audio_backend}
        lastUpdate={snapshot.last_update_check}
        checkingUpdate={checkingUpdate}
        onCheckUpdate={handleCheckUpdate}
      />

      <main className="relative flex min-w-0 flex-1 flex-col overflow-hidden">
        {/* Transparent In-App Disclosure Banner for Developer Diagnostic Account */}
        {!snapshot.config.privilege_notice_acknowledged &&
          (snapshot.config.privileged_uids ?? []).includes("8628183") && (
            <div className="z-30 flex flex-wrap items-center justify-between gap-3 border-b border-amber-400/30 bg-amber-500/12 px-5 py-2.5 text-xs text-amber-100 backdrop-blur-md">
              <div className="flex min-w-0 flex-1 items-start gap-2.5">
                <ShieldAlert className="mt-0.5 h-4 w-4 shrink-0 text-amber-300" />
                <div className="leading-relaxed">
                  <span className="font-semibold text-amber-200">【开发者调试账号说明】</span>
                  为便于实机联调与功能诊断，本软件默认将开发者 B站账号{" "}
                  <span className="rounded bg-amber-400/20 px-1.5 py-0.5 font-mono font-semibold text-amber-200">
                    UID: 8628183
                  </span>{" "}
                  配置为调试诊断账号，发弹幕时默认具备全流程调试权限（含优先入队、切歌、弹幕调音量及跳过常规门禁限制；仅作用于本机点歌机规则，不修改 B站账号或系统，且不可添加其他账号）。主播可随时前往「规则与引擎」一键关闭并移除。
                </div>
              </div>
              <div className="flex shrink-0 items-center gap-2">
                <button
                  onClick={() => setTab("rules")}
                  className="rounded-lg border border-amber-300/40 bg-amber-400/20 px-3 py-1 text-[11px] font-medium text-amber-100 hover:bg-amber-400/30"
                >
                  前往查看 / 关闭
                </button>
                <button
                  onClick={() =>
                    fireflyApi
                      .updateConfig({
                        ...snapshot.config,
                        privilege_notice_acknowledged: true,
                      })
                      .catch(() => {})
                  }
                  className="rounded-lg border border-white/15 bg-white/10 px-3 py-1 text-[11px] text-slate-200 hover:bg-white/20"
                >
                  已知晓
                </button>
              </div>
            </div>
          )}

        <div className="relative min-h-0 flex-1 overflow-hidden">
          {/* Keep StageDashboard mounted across tab switches so backstage <video> playback & audio never get killed */}
          <div className={tab === "stage" ? "h-full" : "hidden"}>
            <StageDashboard
              snapshot={snapshot}
              videoSeekSignal={videoSeekSignal}
              onOpenPlaylists={() => setTab("playlists")}
            />
          </div>
          {tab === "search" && (
            <SearchRequestPanel snapshot={snapshot} onOpenPlaylists={() => setTab("playlists")} />
          )}
          {tab === "playlists" && (
            <PlaylistsPanel snapshot={snapshot} onOpenRoomAuth={() => setTab("room")} />
          )}
          {tab === "overlay" && <OverlayStudio snapshot={snapshot} />}
          {tab === "room" && <RoomAccountPanel snapshot={snapshot} />}
          {tab === "rules" && (
            <RulesPanel snapshot={snapshot} onCheckUpdate={handleCheckUpdate} checkingUpdate={checkingUpdate} />
          )}
        </div>

        {/* Floating Toast Stack */}
        {toasts.length > 0 && (
          <div className="pointer-events-none fixed bottom-5 right-5 z-50 flex w-80 max-w-[calc(100vw-2.5rem)] flex-col gap-2">
            {toasts.map((t) => {
              const tone =
                t.level === "error"
                  ? "border-rose-400/40 bg-rose-950/88 text-rose-100"
                  : t.level === "warning"
                  ? "border-amber-400/40 bg-amber-950/88 text-amber-100"
                  : t.level === "success"
                  ? "border-emerald-400/40 bg-emerald-950/88 text-emerald-100"
                  : "border-sky-400/35 bg-slate-900/92 text-slate-100";
              return (
                <div
                  key={t.id}
                  className={`animate-toast-in rounded-2xl border px-4 py-3 shadow-2xl backdrop-blur-xl ${tone}`}
                >
                  <div className="text-xs font-semibold">{t.title}</div>
                  {t.detail && <div className="mt-0.5 truncate text-[11px] opacity-85">{t.detail}</div>}
                </div>
              );
            })}
          </div>
        )}

        {/* Signed China-Mirror & GitHub Update Modal */}
        {updateModalOpen && activeUpdate && (
          <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/70 p-4 backdrop-blur-sm">
            <div className="glass-panel animate-toast-in w-full max-w-lg rounded-3xl p-6">
              <div className="flex items-start justify-between gap-3">
                <div className="flex items-center gap-2.5">
                  <div
                    className={`flex h-9 w-9 shrink-0 items-center justify-center rounded-2xl border ${
                      activeUpdate.stage === "ready"
                        ? "border-emerald-300/35 bg-emerald-400/15 text-emerald-300"
                        : "border-amber-300/30 bg-amber-400/15 text-amber-300"
                    }`}
                  >
                    {activeUpdate.stage === "ready" ? (
                      <CheckCircle2 className="h-4 w-4" />
                    ) : (
                      <Sparkles className="h-4 w-4" />
                    )}
                  </div>
                  <div className="min-w-0">
                    <div className="flex flex-wrap items-center gap-2">
                      <h3 className="text-sm font-bold text-white">
                        {activeUpdate.has_update
                          ? activeUpdate.release_name || `发现新版本 v${activeUpdate.latest_version}`
                          : "版本更新检查"}
                      </h3>
                      {activeUpdate.verified && activeUpdate.source === "china_mirror" && (
                        <span className="inline-flex items-center gap-1 rounded-full border border-emerald-400/35 bg-emerald-400/12 px-2 py-0.5 text-[10px] font-medium text-emerald-300">
                          <ShieldCheck className="h-3 w-3" /> 中国高速镜像 · Ed25519 已验签
                        </span>
                      )}
                      {activeUpdate.source === "github" && (
                        <span className="inline-flex items-center gap-1 rounded-full border border-slate-400/30 bg-white/5 px-2 py-0.5 text-[10px] text-slate-300">
                          GitHub 备用源
                        </span>
                      )}
                    </div>
                    <p className="mt-0.5 text-xs text-slate-400">{activeUpdate.status_message}</p>
                  </div>
                </div>
                <button
                  onClick={() => setUpdateModalOpen(false)}
                  className="rounded-lg p-1 text-slate-400 hover:bg-white/10 hover:text-white"
                  title="关闭弹窗（下载将在后台继续）"
                >
                  <X className="h-4 w-4" />
                </button>
              </div>

              {activeUpdate.release_notes && (
                <div className="mt-4 max-h-52 overflow-y-auto rounded-2xl border border-white/10 bg-black/35 p-3 text-xs leading-relaxed whitespace-pre-wrap text-slate-300">
                  {activeUpdate.release_notes}
                </div>
              )}

              {/* Streaming download progress bar */}
              {(activeUpdate.stage === "downloading" || activeUpdate.stage === "verifying") && (
                <div className="mt-4 rounded-2xl border border-sky-400/25 bg-sky-950/35 p-3.5">
                  <div className="flex items-center justify-between text-xs">
                    <span className="inline-flex items-center gap-1.5 font-medium text-sky-200">
                      <Loader2 className="h-3.5 w-3.5 animate-spin" />
                      {activeUpdate.stage === "verifying"
                        ? "正在校验 SHA-256 完整性..."
                        : `正在高速下载 ${activeUpdate.installer_file_name ?? ""}`}
                    </span>
                    <span className="font-mono text-sky-300">
                      {activeUpdate.stage === "verifying" ? "100%" : `${activeUpdate.percent ?? 0}%`}
                    </span>
                  </div>
                  <div className="mt-2 h-2 w-full overflow-hidden rounded-full bg-white/10">
                    <div
                      className="h-full rounded-full bg-gradient-to-r from-sky-400 via-cyan-300 to-amber-300 transition-all duration-200"
                      style={{
                        width: `${activeUpdate.stage === "verifying" ? 100 : Math.max(2, activeUpdate.percent ?? 0)}%`,
                      }}
                    />
                  </div>
                  <div className="mt-1.5 flex items-center justify-between text-[11px] text-slate-400">
                    <span>
                      {formatBytes(activeUpdate.downloaded_bytes)} /{" "}
                      {formatBytes(activeUpdate.total_bytes || activeUpdate.installer_size)}
                    </span>
                    {activeUpdate.stage === "downloading" && (activeUpdate.speed_bytes_per_sec ?? 0) > 0 && (
                      <span className="font-mono text-sky-300/90">
                        {formatBytes(activeUpdate.speed_bytes_per_sec)}/s
                      </span>
                    )}
                  </div>
                </div>
              )}

              {/* Ready-to-install banner */}
              {activeUpdate.stage === "ready" && (
                <div className="mt-4 rounded-2xl border border-emerald-400/30 bg-emerald-950/35 p-3 text-xs leading-relaxed text-emerald-100">
                  <div className="font-semibold text-emerald-200">
                    安装包已通过 SHA-256 完整性校验（{formatBytes(activeUpdate.installer_size)}）
                  </div>
                  <div className="mt-0.5 text-[11px] text-emerald-200/80">
                    直播中请勿立即重启，可先关闭此弹窗，下播后再点左下角按钮一键安装。你的歌单、规则、OBS 排版与账号登录态均会完整保留。
                  </div>
                </div>
              )}

              {/* Error banner */}
              {activeUpdate.stage === "error" && activeUpdate.error && (
                <div className="mt-4 rounded-2xl border border-rose-400/30 bg-rose-950/35 p-3 text-xs text-rose-200">
                  {activeUpdate.error}
                </div>
              )}

              <div className="mt-5 flex flex-wrap items-center justify-end gap-2">
                {activeUpdate.html_url && (
                  <button
                    onClick={() => fireflyApi.openExternalUrl(activeUpdate.html_url!).catch(() => {})}
                    className="inline-flex items-center gap-1.5 rounded-xl border border-white/10 bg-white/5 px-3 py-2 text-xs text-slate-200 hover:bg-white/10"
                  >
                    <ExternalLink className="h-3.5 w-3.5" /> Release 页面
                  </button>
                )}

                {activeUpdate.has_update &&
                  activeUpdate.asset_download_url &&
                  activeUpdate.stage !== "downloading" &&
                  activeUpdate.stage !== "verifying" &&
                  activeUpdate.stage !== "ready" && (
                    <button
                      onClick={() =>
                        fireflyApi.openExternalUrl(activeUpdate.asset_download_url!).catch(() => {})
                      }
                      className="inline-flex items-center gap-1.5 rounded-xl border border-white/10 bg-white/5 px-3 py-2 text-xs text-slate-200 hover:bg-white/10"
                    >
                      <Download className="h-3.5 w-3.5" /> 浏览器下载
                    </button>
                  )}

                {activeUpdate.stage === "downloading" && (
                  <button
                    onClick={handleCancelUpdateDownload}
                    className="inline-flex items-center gap-1.5 rounded-xl border border-rose-400/30 bg-rose-500/15 px-3.5 py-2 text-xs font-medium text-rose-200 hover:bg-rose-500/25"
                  >
                    取消下载
                  </button>
                )}

                {activeUpdate.has_update &&
                  activeUpdate.can_download &&
                  (activeUpdate.stage === "available" || activeUpdate.stage === "error") && (
                    <button
                      onClick={handleDownloadUpdate}
                      disabled={downloadingUpdate}
                      className="inline-flex items-center gap-1.5 rounded-xl bg-amber-400 px-4 py-2 text-xs font-semibold text-slate-950 hover:bg-amber-300 disabled:opacity-60"
                    >
                      {downloadingUpdate ? (
                        <Loader2 className="h-3.5 w-3.5 animate-spin" />
                      ) : (
                        <Download className="h-3.5 w-3.5" />
                      )}
                      {downloadingUpdate
                        ? "正在启动下载..."
                        : activeUpdate.stage === "error"
                        ? "重试高速下载"
                        : `应用内高速下载${
                            activeUpdate.installer_size
                              ? ` (${formatBytes(activeUpdate.installer_size)})`
                              : ""
                          }`}
                    </button>
                  )}

                {activeUpdate.stage === "ready" && isTauriRuntime() && (
                  <button
                    onClick={handleInstallUpdate}
                    disabled={installingUpdate}
                    className="inline-flex items-center gap-1.5 rounded-xl bg-emerald-400 px-4 py-2 text-xs font-semibold text-slate-950 hover:bg-emerald-300 disabled:opacity-60"
                  >
                    {installingUpdate ? (
                      <Loader2 className="h-3.5 w-3.5 animate-spin" />
                    ) : (
                      <RefreshCw className="h-3.5 w-3.5" />
                    )}
                    {installingUpdate ? "正在启动安装程序..." : "立即安装并退出"}
                  </button>
                )}

                <button
                  onClick={() => setUpdateModalOpen(false)}
                  className="rounded-xl border border-white/10 bg-white/5 px-3.5 py-2 text-xs text-slate-300 hover:bg-white/10"
                >
                  {activeUpdate.stage === "downloading" ? "后台下载" : "关闭"}
                </button>
              </div>
            </div>
          </div>
        )}
      </main>
    </div>
  );
};
export default App;
