import React, { useEffect, useRef, useState } from "react";
import { Download, ExternalLink, ShieldAlert, Sparkles, X } from "lucide-react";
import { fireflyApi } from "./api/bridge";
import { OverlayStudio } from "./components/OverlayStudio";
import { PlaylistsPanel } from "./components/PlaylistsPanel";
import { RoomAccountPanel } from "./components/RoomAccountPanel";
import { RulesPanel } from "./components/RulesPanel";
import { SearchRequestPanel } from "./components/SearchRequestPanel";
import { Sidebar, type NavTab } from "./components/Sidebar";
import { StageDashboard } from "./components/StageDashboard";
import { getAutoPlayMode, type EngineEvent, type StageSnapshot, type ToastNotice, type UpdateCheckResult } from "./types";

export const App: React.FC = () => {
  const [tab, setTab] = useState<NavTab>("stage");
  const [snapshot, setSnapshot] = useState<StageSnapshot | null>(null);
  const [toasts, setToasts] = useState<ToastNotice[]>([]);
  const [updateModal, setUpdateModal] = useState<UpdateCheckResult | null>(null);
  const [checkingUpdate, setCheckingUpdate] = useState(false);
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
      switch (ev.event) {
        case "snapshot":
          setSnapshot(ev.data);
          break;
        case "status_changed":
          setSnapshot((prev) => (prev ? { ...prev, status: ev.data } : prev));
          break;
        case "now_playing_changed":
          setSnapshot((prev) => (prev ? { ...prev, now_playing: ev.data } : prev));
          break;
        case "progress_tick":
          setSnapshot((prev) => {
            if (!prev || !prev.now_playing) return prev;
            return {
              ...prev,
              now_playing: {
                ...prev.now_playing,
                position_secs: ev.data.position_secs,
                position_at_ms: ev.data.server_ts_ms ?? prev.now_playing.position_at_ms,
                duration_secs: ev.data.duration_secs,
                lyric_now: ev.data.lyric_now,
                lyric_trans: ev.data.lyric_trans,
                lyric_roma: ev.data.lyric_roma,
              },
            };
          });
          break;
        case "queue_updated":
          setSnapshot((prev) => (prev ? { ...prev, queue: ev.data } : prev));
          break;
        case "danmaku_received":
          setSnapshot((prev) => {
            if (!prev) return prev;
            const next = [...prev.recent_danmaku, ev.data].slice(-100);
            return { ...prev, recent_danmaku: next };
          });
          break;
        case "room_status_changed":
          setSnapshot((prev) =>
            prev
              ? {
                  ...prev,
                  room_id: ev.data.room_id,
                  room_state: ev.data.state,
                  room_message: ev.data.message,
                }
              : prev,
          );
          break;
        case "rooms_updated":
          setSnapshot((prev) => (prev ? { ...prev, rooms: ev.data } : prev));
          break;
        case "config_updated":
          setSnapshot((prev) => (prev ? { ...prev, config: ev.data } : prev));
          break;
        case "update_checked":
          setSnapshot((prev) => (prev ? { ...prev, last_update_check: ev.data } : prev));
          break;
        case "video_seek":
          setVideoSeekSignal((prev) => ({
            seq: (prev?.seq ?? 0) + 1,
            trackId: ev.data.track_id,
            secs: ev.data.position_secs,
          }));
          setSnapshot((prev) =>
            prev && prev.now_playing && prev.now_playing.item.id === ev.data.track_id
              ? {
                  ...prev,
                  now_playing: {
                    ...prev.now_playing,
                    position_secs: ev.data.position_secs,
                  },
                }
              : prev,
          );
          break;
        case "video_playback_rate_changed":
          setSnapshot((prev) =>
            prev
              ? {
                  ...prev,
                  config: { ...prev.config, video_playback_rate: ev.data },
                }
              : prev,
          );
          break;
        case "toast":
          setToasts((prev) => [...prev.slice(-3), ev.data]);
          window.setTimeout(() => {
            setToasts((prev) => prev.filter((t) => t.id !== ev.data.id));
          }, 4200);
          break;
      }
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
        if (snap.now_playing) {
          fireflyApi.togglePause();
        } else if (getAutoPlayMode(snap.config.diange) !== "manual_all") {
          fireflyApi.playNext();
        }
      } else if (e.altKey && e.code === "ArrowRight") {
        e.preventDefault();
        fireflyApi.playNext();
      } else if (e.altKey && e.code === "ArrowUp") {
        e.preventDefault();
        fireflyApi.setVolume(Math.min(1, snap.config.volume + 0.05));
      } else if (e.altKey && e.code === "ArrowDown") {
        e.preventDefault();
        fireflyApi.setVolume(Math.max(0, snap.config.volume - 0.05));
      } else if (e.code === "KeyM" && !e.ctrlKey && !e.metaKey && !e.altKey) {
        e.preventDefault();
        fireflyApi.setMuted(!snap.config.muted);
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, []);

  const handleCheckUpdate = async () => {
    setCheckingUpdate(true);
    try {
      const res = await fireflyApi.checkForUpdates();
      setUpdateModal(res);
    } finally {
      setCheckingUpdate(false);
    }
  };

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
                    fireflyApi.updateConfig({
                      ...snapshot.config,
                      privilege_notice_acknowledged: true,
                    })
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

        {/* GitHub Release Update Modal */}
        {updateModal && (
          <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/70 p-4 backdrop-blur-sm">
            <div className="glass-panel animate-toast-in w-full max-w-md rounded-3xl p-6">
              <div className="flex items-start justify-between gap-3">
                <div className="flex items-center gap-2.5">
                  <div className="flex h-9 w-9 items-center justify-center rounded-2xl border border-amber-300/30 bg-amber-400/15 text-amber-300">
                    <Sparkles className="h-4 w-4" />
                  </div>
                  <div>
                    <h3 className="text-sm font-bold text-white">
                      {updateModal.has_update ? "发现 FireflyStage 新版本" : "版本更新检查"}
                    </h3>
                    <p className="text-xs text-slate-400">{updateModal.status_message}</p>
                  </div>
                </div>
                <button
                  onClick={() => setUpdateModal(null)}
                  className="rounded-lg p-1 text-slate-400 hover:bg-white/10 hover:text-white"
                >
                  <X className="h-4 w-4" />
                </button>
              </div>

              {updateModal.release_notes && (
                <div className="mt-4 max-h-52 overflow-y-auto rounded-2xl border border-white/10 bg-black/35 p-3 text-xs whitespace-pre-wrap text-slate-300">
                  {updateModal.release_notes}
                </div>
              )}

              <div className="mt-5 flex items-center justify-end gap-2">
                {updateModal.html_url && (
                  <button
                    onClick={() => fireflyApi.openExternalUrl(updateModal.html_url!).catch(() => {})}
                    className="inline-flex items-center gap-1.5 rounded-xl border border-white/10 bg-white/5 px-3.5 py-2 text-xs text-slate-200 hover:bg-white/10"
                  >
                    <ExternalLink className="h-3.5 w-3.5" /> Release 页面
                  </button>
                )}
                {updateModal.has_update && updateModal.asset_download_url && (
                  <button
                    onClick={() =>
                      fireflyApi.openExternalUrl(updateModal.asset_download_url!).catch(() => {})
                    }
                    className="inline-flex items-center gap-1.5 rounded-xl bg-amber-400 px-4 py-2 text-xs font-semibold text-slate-950 hover:bg-amber-300"
                  >
                    <Download className="h-3.5 w-3.5" /> 下载 Windows 安装包
                  </button>
                )}
                <button
                  onClick={() => setUpdateModal(null)}
                  className="rounded-xl border border-white/10 bg-white/5 px-3.5 py-2 text-xs text-slate-300 hover:bg-white/10"
                >
                  关闭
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
