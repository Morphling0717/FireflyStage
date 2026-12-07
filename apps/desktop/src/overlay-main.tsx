import React, { useEffect, useMemo, useRef, useState } from "react";
import ReactDOM from "react-dom/client";
import { ObsOverlayView, type ObsWidgetMode } from "./components/ObsOverlayView";
import { applyEngineEvent } from "./utils/engineEvents";
import {
  resolveLyricsWidget,
  resolveVideoWidget,
  stageOutputToNowPlaying,
  type EngineEvent,
  type ObsSourceParam,
  type PlayerStatus,
  type StageSnapshot,
} from "./types";
import "./index.css";

function parseWidgetParam(): ObsWidgetMode {
  const params = new URLSearchParams(window.location.search);
  const w = (params.get("widget") || "").trim().toLowerCase();
  if (w === "board" || w === "video" || w === "lyrics" || w === "spectrum" || w === "all") {
    return w;
  }
  return "auto";
}

function parseSourceParam(): ObsSourceParam {
  const params = new URLSearchParams(window.location.search);
  const s = (params.get("source") || "").trim().toLowerCase();
  if (s === "internal" || s === "wesing") {
    return s;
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
  const hasWsSnapshotRef = useRef(false);
  const widgetMode = useMemo(() => parseWidgetParam(), []);
  const sourceParam = useMemo(() => parseSourceParam(), []);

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
    let openFallbackTimer: number | null = null;

    const connect = () => {
      if (closed) return;
      hasWsSnapshotRef.current = false;
      const proto = window.location.protocol === "https:" ? "wss:" : "ws:";
      const host = window.location.host || "127.0.0.1:29580";
      const ws = new WebSocket(`${proto}//${host}/ws`);
      wsRef.current = ws;

      ws.onopen = () => {
        // Only fall back to HTTP snapshot if the WS initial snapshot does not arrive shortly,
        // avoiding a race where an older HTTP response overwrites newer WS events.
        if (openFallbackTimer) window.clearTimeout(openFallbackTimer);
        openFallbackTimer = window.setTimeout(() => {
          if (!closed && !hasWsSnapshotRef.current) {
            fetchFreshSnapshot();
          }
        }, 400);
      };

      ws.onmessage = (evt) => {
        try {
          const ev = JSON.parse(evt.data) as EngineEvent;
          if (ev.event === "snapshot") {
            hasWsSnapshotRef.current = true;
          } else if (ev.event === "video_seek") {
            setVideoSeekSignal((prev) => ({
              seq: (prev?.seq ?? 0) + 1,
              trackId: ev.data.track_id,
              secs: ev.data.position_secs,
            }));
          }
          setSnapshot((prev) => applyEngineEvent(prev, ev));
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
      if (openFallbackTimer) window.clearTimeout(openFallbackTimer);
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
    return () => {
      if (resyncTimerRef.current) {
        window.clearTimeout(resyncTimerRef.current);
        resyncTimerRef.current = null;
      }
    };
  }, [snapshot?.status, snapshot?.now_playing?.item.id, snapshot?.now_playing?.effective_mode, snapshot?.now_playing?.proxy_url, snapshot?.now_playing?.position_secs]);

  if (!snapshot) return null;

  const sendWs = (payload: Record<string, unknown>) => {
    if (wsRef.current && wsRef.current.readyState === WebSocket.OPEN) {
      wsRef.current.send(JSON.stringify(payload));
    }
  };

  const isVideoOnly = widgetMode === "video";
  const isLyricsOnly = widgetMode === "lyrics";
  const isSpectrumOnly = widgetMode === "spectrum";
  const videoFillCanvas = resolveVideoWidget(snapshot.config.overlay).fill_canvas;

  // Select routed stage output based on `?widget=` and `?source=auto|internal|wesing`:
  // - Video widget ALWAYS stays bound to internal BV VideoStage.
  // - `?source=internal` locks to internal FireflyStage.
  // - `?source=wesing` locks to dedicated WeSing view.
  // - `?source=auto` follows StageRouter (Prior WeSing > Normal Internal/GSMTC) for lyrics/spectrum,
  //   and optionally shows active external song on the board header when `show_external_on_board !== false`.
  let effectiveStatus: PlayerStatus = snapshot.status;
  let effectiveNowPlaying = snapshot.now_playing ?? null;
  // Video playback rate ONLY applies to BV `video_stage` tracks; normal audio always runs at 1.0x!
  let effectiveRate =
    snapshot.now_playing?.effective_mode === "video_stage"
      ? (snapshot.config.video_playback_rate ?? 1)
      : 1;

  if (!isVideoOnly) {
    if (sourceParam === "wesing") {
      if (snapshot.wesing_output) {
        effectiveStatus = snapshot.wesing_output.status;
        effectiveNowPlaying = stageOutputToNowPlaying(snapshot.wesing_output);
        effectiveRate = snapshot.wesing_output.playback_rate ?? 1;
      } else {
        effectiveStatus = "idle";
        effectiveNowPlaying = null;
      }
    } else if (sourceParam === "auto" && snapshot.stage_output) {
      const isExternalStage = snapshot.stage_output.source !== "internal";
      const allowExternalForThisWidget =
        isLyricsOnly ||
        isSpectrumOnly ||
        snapshot.config.capture?.show_external_on_board !== false;
      if (isExternalStage && allowExternalForThisWidget) {
        effectiveStatus = snapshot.stage_output.status;
        effectiveNowPlaying = stageOutputToNowPlaying(snapshot.stage_output);
        effectiveRate = snapshot.stage_output.playback_rate ?? 1;
      }
    }
  }

  const isCombinedFullscreenVideo =
    (widgetMode === "all" ||
      (widgetMode === "auto" && snapshot.config.overlay.separate_video_source === false)) &&
    snapshot.config.overlay.video_layout === "fullscreen" &&
    effectiveNowPlaying?.effective_mode === "video_stage";

  const lyricsAlign = resolveLyricsWidget(snapshot.config.overlay).align;
  const lyricsJustify =
    lyricsAlign === "left"
      ? "justify-start"
      : lyricsAlign === "right"
      ? "justify-end"
      : "justify-center";

  return (
    <div
      className={
        (isVideoOnly && videoFillCanvas) || isCombinedFullscreenVideo
          ? "h-full w-full"
          : isLyricsOnly
          ? `flex w-full ${lyricsJustify} p-2`
          : isSpectrumOnly
          ? "flex w-full justify-center p-2"
          : "p-2"
      }
      style={{ background: "transparent", backgroundColor: "rgba(0, 0, 0, 0)" }}
    >
      <ObsOverlayView
        widget={widgetMode}
        stageSource={sourceParam}
        status={effectiveStatus}
        nowPlaying={effectiveNowPlaying}
        queue={snapshot.queue}
        overlay={snapshot.config.overlay}
        diange={snapshot.config.diange}
        qiege={snapshot.config.qiege}
        volume={snapshot.config.volume}
        muted={snapshot.config.muted}
        pauseFadeEnabled={snapshot.config.pause_fade_enabled !== false}
        pauseFadeMs={snapshot.config.pause_fade_ms ?? 450}
        videoPlaybackRate={effectiveRate}
        lyricOffsetMs={snapshot.config.lyric_offset_ms ?? 0}
        serverPort={snapshot.config.server_port}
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
