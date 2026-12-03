import React, { useEffect, useRef, useState } from "react";
import ReactDOM from "react-dom/client";
import { ObsOverlayView } from "./components/ObsOverlayView";
import type { EngineEvent, StageSnapshot } from "./types";
import "./index.css";

const ObsOverlayApp: React.FC = () => {
  const [snapshot, setSnapshot] = useState<StageSnapshot | null>(null);
  const wsRef = useRef<WebSocket | null>(null);

  useEffect(() => {
    let closed = false;
    let timer: number | null = null;

    const connect = () => {
      if (closed) return;
      const proto = window.location.protocol === "https:" ? "wss:" : "ws:";
      const host = window.location.host || "127.0.0.1:29580";
      const ws = new WebSocket(`${proto}//${host}/ws`);
      wsRef.current = ws;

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
      wsRef.current?.close();
    };
  }, []);

  if (!snapshot) return null;

  const sendWs = (payload: Record<string, unknown>) => {
    if (wsRef.current && wsRef.current.readyState === WebSocket.OPEN) {
      wsRef.current.send(JSON.stringify(payload));
    }
  };

  return (
    <div className="p-3">
      <ObsOverlayView
        status={snapshot.status}
        nowPlaying={snapshot.now_playing}
        queue={snapshot.queue}
        overlay={snapshot.config.overlay}
        volume={snapshot.config.volume}
        muted={snapshot.config.muted}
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
