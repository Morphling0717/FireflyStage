import React, { useEffect, useState } from "react";
import { fireflyApi } from "./api/bridge";
import { OverlayStudio } from "./components/OverlayStudio";
import { RoomAccountPanel } from "./components/RoomAccountPanel";
import { RulesPanel } from "./components/RulesPanel";
import { SearchRequestPanel } from "./components/SearchRequestPanel";
import { Sidebar, type NavTab } from "./components/Sidebar";
import { StageDashboard } from "./components/StageDashboard";
import type { EngineEvent, StageSnapshot, ToastNotice } from "./types";

export const App: React.FC = () => {
  const [tab, setTab] = useState<NavTab>("stage");
  const [snapshot, setSnapshot] = useState<StageSnapshot | null>(null);
  const [toasts, setToasts] = useState<ToastNotice[]>([]);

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
                duration_secs: ev.data.duration_secs,
                lyric_now: ev.data.lyric_now,
                lyric_trans: ev.data.lyric_trans,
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
        case "config_updated":
          setSnapshot((prev) => (prev ? { ...prev, config: ev.data } : prev));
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
        queueCount={snapshot.queue.length}
        serverPort={snapshot.config.server_port}
      />

      <main className="relative min-w-0 flex-1 overflow-hidden">
        {tab === "stage" && <StageDashboard snapshot={snapshot} />}
        {tab === "search" && <SearchRequestPanel snapshot={snapshot} />}
        {tab === "overlay" && <OverlayStudio snapshot={snapshot} />}
        {tab === "room" && <RoomAccountPanel snapshot={snapshot} />}
        {tab === "rules" && <RulesPanel snapshot={snapshot} />}

        {/* Floating Toast Stack */}
        {toasts.length > 0 && (
          <div className="pointer-events-none fixed bottom-5 right-5 z-50 flex w-80 flex-col gap-2">
            {toasts.map((t) => {
              const tone =
                t.level === "error"
                  ? "border-rose-400/40 bg-rose-950/85 text-rose-100"
                  : t.level === "warning"
                  ? "border-amber-400/40 bg-amber-950/85 text-amber-100"
                  : t.level === "success"
                  ? "border-emerald-400/40 bg-emerald-950/85 text-emerald-100"
                  : "border-sky-400/35 bg-slate-900/90 text-slate-100";
              return (
                <div
                  key={t.id}
                  className={`rounded-2xl border px-4 py-3 shadow-2xl backdrop-blur-xl ${tone}`}
                >
                  <div className="text-xs font-semibold">{t.title}</div>
                  {t.detail && <div className="mt-0.5 truncate text-[11px] opacity-85">{t.detail}</div>}
                </div>
              );
            })}
          </div>
        )}
      </main>
    </div>
  );
};
export default App;
