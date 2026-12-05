import React, { useEffect, useMemo, useRef, useState } from "react";
import ReactDOM from "react-dom/client";
import { ObsOverlayView, type ObsWidgetMode } from "./components/ObsOverlayView";
import { resolveVideoWidget, type EngineEvent, type StageSnapshot } from "./types";
import "./index.css";

function parseWidgetParam(): ObsWidgetMode {
  const params = new URLSearchParams(window.location.search);
  const w = (params.get("widget") || "").trim().toLowerCase();
  if (w === "board" || w === "video" || w === "lyrics" || w === "all") {
    return w;
  }
  return "auto";
}

const ObsOverlayApp: React.FC = () => {
  const [snapshot, setSnapshot] = useState<StageSnapshot | null>(null);
  const [videoSeekSignal, setVideoSeekSignal] = useState<{
    seq: number;
    trackId: string;
    secs: number;
  } | null>(null);
  const wsRef = useRef<WebSocket | null>(null);
  const resyncTimerRef = useRef<number | null>(null);
  const widgetMode = useMemo(() => parseWidgetParam(), []);

  const fetchFreshSnapshot = async () => {
    try {
      const res = await fetch("/api/snapshot", { cache: "no-store" });
      if (res.ok) {
        const snap = (await res.json()) as StageSnapshot;
        setSnapshot(snap);
      }
    } catch {
      // ignore transient HTTP errors
    }
  };

  useEffect(() => {
    let closed = false;
    let timer: number | null = null;

    const connect = () => {
      if (closed) return;
      const proto = window.location.protocol === "https:" ? "wss:" : "ws:";
      const host = window.location.host || "127.0.0.1:29580";
      const ws = new WebSocket(`${proto}//${host}/ws`);
      wsRef.current = ws;

      ws.onopen = () => {
        // Belt-and-suspenders fresh snapshot fetch in case OBS just woke from cache/sleep
        fetchFreshSnapshot();
      };

      ws.onmessage = (evt) => {
        try {
          const ev = JSON.parse(evt.data) as EngineEvent;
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
            case "config_updated":
              setSnapshot((prev) => (prev ? { ...prev, config: ev.data } : prev));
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
          }
        } catch {
          // ignore malformed payload
        }
      };

      ws.onclose = () => {
        if (!closed) {
          timer = window.setTimeout(connect, 2000);
        }
      };
    };

    connect();
    return () => {
      closed = true;
      if (timer) window.clearTimeout(timer);
      if (resyncTimerRef.current) window.clearTimeout(resyncTimerRef.current);
      wsRef.current?.close();
    };
  }, []);

  // Self-healing guard: if OBS sees an active video_stage track missing proxy_url (e.g. missed WS event
  // during a mode switch), immediately re-fetch /api/snapshot so the video source never stays stuck blank!
  useEffect(() => {
    const np = snapshot?.now_playing;
    if (
      np &&
      np.effective_mode === "video_stage" &&
      !np.proxy_url &&
      (snapshot.status === "playing" || np.position_secs > 0)
    ) {
      if (resyncTimerRef.current) window.clearTimeout(resyncTimerRef.current);
      resyncTimerRef.current = window.setTimeout(() => {
        fetchFreshSnapshot();
      }, 350);
    }
  }, [snapshot?.status, snapshot?.now_playing?.item.id, snapshot?.now_playing?.effective_mode, snapshot?.now_playing?.proxy_url, snapshot?.now_playing?.position_secs]);

  if (!snapshot) return null;

  const sendWs = (payload: Record<string, unknown>) => {
    if (wsRef.current && wsRef.current.readyState === WebSocket.OPEN) {
      wsRef.current.send(JSON.stringify(payload));
    }
  };

  const isVideoOnly = widgetMode === "video";
  const isLyricsOnly = widgetMode === "lyrics";
  const videoFillCanvas = resolveVideoWidget(snapshot.config.overlay).fill_canvas;

  return (
    <div
      className={
        isVideoOnly && videoFillCanvas
          ? "h-full w-full"
          : isLyricsOnly
          ? "w-full p-2"
          : "p-2"
      }
      style={{ background: "transparent", backgroundColor: "rgba(0, 0, 0, 0)" }}
    >
      <ObsOverlayView
        widget={widgetMode}
        status={snapshot.status}
        nowPlaying={snapshot.now_playing}
        queue={snapshot.queue}
        overlay={snapshot.config.overlay}
        diange={snapshot.config.diange}
        qiege={snapshot.config.qiege}
        volume={snapshot.config.volume}
        muted={snapshot.config.muted}
        videoPlaybackRate={snapshot.config.video_playback_rate ?? 1}
        videoSeekSignal={videoSeekSignal}
        isLiveObs={true}
        audioEnabled={snapshot.config.video_audio_output === "obs_overlay"}
        onVideoProgress={(trackId, pos, dur) =>
          sendWs({
            cmd: "video_progress",
            track_id: trackId,
            position_secs: pos,
            duration_secs: dur,
          })
        }
        onVideoEnded={(trackId) => sendWs({ cmd: "video_ended", track_id: trackId })}
      />
    </div>
  );
};

ReactDOM.createRoot(document.getElementById("overlay-root")!).render(
  <React.StrictMode>
    <ObsOverlayApp />
  </React.StrictMode>,
);
