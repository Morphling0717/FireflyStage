import type { EngineEvent, PlayerStatus, StageSnapshot } from "../types";

/**
 * Shared pure state reducer for `EngineEvent` across `App.tsx`, `overlay-main.tsx`,
 * `desktop-lyrics-main.tsx`, and `EffectStageApp.tsx` so all surfaces stay 100% consistent
 * on playback rate, pause/loading status reconciliation, lyrics, seeks, and routed stage views.
 */
export function applyEngineEvent(
  prev: StageSnapshot | null,
  ev: EngineEvent,
): StageSnapshot | null {
  switch (ev.event) {
    case "snapshot":
      return ev.data;
    case "status_changed": {
      if (!prev) return prev;
      const nextStage =
        prev.stage_output && prev.stage_output.source === "internal"
          ? {
              ...prev.stage_output,
              status: ev.data,
              position_at_ms: Date.now(),
            }
          : prev.stage_output;
      return { ...prev, status: ev.data, stage_output: nextStage };
    }
    case "now_playing_changed": {
      if (!prev) return prev;
      const np = ev.data;
      const nextStage =
        prev.stage_output && prev.stage_output.source === "internal"
          ? np
            ? {
                ...prev.stage_output,
                track_key: np.item.id,
                title: np.item.media.title,
                artist: np.item.media.artist,
                album: np.item.media.album,
                cover_url: np.item.media.cover.url,
                requester_name: np.item.requester.name,
                duration_secs: np.duration_secs,
                position_secs: np.position_secs,
                position_at_ms: np.position_at_ms,
                playback_rate:
                  np.effective_mode === "video_stage"
                    ? prev.config.video_playback_rate ?? 1.0
                    : 1.0,
                lyrics: np.lyrics,
                lyric_now: np.lyric_now,
                lyric_trans: np.lyric_trans,
                lyric_roma: np.lyric_roma,
              }
            : null
          : prev.stage_output;
      return { ...prev, now_playing: np, stage_output: nextStage };
    }
    case "progress_tick": {
      if (!prev || !prev.now_playing) return prev;
      // Preserve `loading` status when backend sends `is_paused: true` during initial load
      const nextStatus: PlayerStatus =
        ev.data.is_paused === true
          ? prev.status === "loading"
            ? "loading"
            : "paused"
          : ev.data.is_paused === false && prev.status === "paused"
          ? "playing"
          : prev.status;
      const nextPosAt = ev.data.server_ts_ms ?? prev.now_playing.position_at_ms;
      const nextStage =
        prev.stage_output && prev.stage_output.source === "internal"
          ? {
              ...prev.stage_output,
              status: nextStatus,
              position_secs: ev.data.position_secs,
              position_at_ms: nextPosAt,
              duration_secs: ev.data.duration_secs,
              playback_rate:
                ev.data.playback_rate ??
                (prev.now_playing.effective_mode === "video_stage"
                  ? prev.config.video_playback_rate ?? 1.0
                  : 1.0),
              lyric_now: ev.data.lyric_now,
              lyric_trans: ev.data.lyric_trans,
              lyric_roma: ev.data.lyric_roma,
            }
          : prev.stage_output;
      return {
        ...prev,
        status: nextStatus,
        stage_output: nextStage,
        now_playing: {
          ...prev.now_playing,
          position_secs: ev.data.position_secs,
          position_at_ms: nextPosAt,
          duration_secs: ev.data.duration_secs,
          lyric_now: ev.data.lyric_now,
          lyric_trans: ev.data.lyric_trans,
          lyric_roma: ev.data.lyric_roma,
        },
      };
    }
    case "queue_updated":
      return prev ? { ...prev, queue: ev.data } : prev;
    case "danmaku_received":
      if (!prev) return prev;
      return {
        ...prev,
        recent_danmaku: [...prev.recent_danmaku, ev.data].slice(-100),
      };
    case "room_status_changed":
      return prev
        ? {
            ...prev,
            room_id: ev.data.room_id,
            room_state: ev.data.state,
            room_message: ev.data.message,
          }
        : prev;
    case "rooms_updated":
      return prev ? { ...prev, rooms: ev.data } : prev;
    case "config_updated":
      return prev ? { ...prev, config: ev.data } : prev;
    case "update_checked":
      return prev ? { ...prev, last_update_check: ev.data } : prev;
    case "video_seek": {
      if (!prev || !prev.now_playing || prev.now_playing.item.id !== ev.data.track_id) {
        return prev;
      }
      const nowMs = Date.now();
      const nextStage =
        prev.stage_output && prev.stage_output.source === "internal"
          ? {
              ...prev.stage_output,
              position_secs: ev.data.position_secs,
              position_at_ms: nowMs,
            }
          : prev.stage_output;
      return {
        ...prev,
        stage_output: nextStage,
        now_playing: {
          ...prev.now_playing,
          position_secs: ev.data.position_secs,
          position_at_ms: nowMs,
          initial_seek_secs: ev.data.position_secs,
        },
      };
    }
    case "video_playback_rate_changed": {
      if (!prev) return prev;
      const isVideoStage = prev.now_playing?.effective_mode === "video_stage";
      const nextStage =
        prev.stage_output && prev.stage_output.source === "internal" && isVideoStage
          ? { ...prev.stage_output, playback_rate: ev.data }
          : prev.stage_output;
      return {
        ...prev,
        stage_output: nextStage,
        config: { ...prev.config, video_playback_rate: ev.data },
      };
    }
    case "stage_output_changed":
      return prev
        ? {
            ...prev,
            stage_output: ev.data.auto_view ?? null,
            wesing_output: ev.data.wesing_view ?? null,
            capture: ev.data.capture,
          }
        : prev;
    case "stage_progress_tick": {
      if (!prev) return prev;
      const patchView = (v: StageSnapshot["stage_output"]) => {
        if (!v || v.source_id !== ev.data.source_id) return v;
        const nextStatus: PlayerStatus =
          ev.data.is_paused === true
            ? v.status === "loading"
              ? "loading"
              : "paused"
            : ev.data.is_paused === false
            ? v.status === "loading"
              ? "loading"
              : "playing"
            : v.status;
        return {
          ...v,
          position_secs: ev.data.position_secs,
          position_at_ms: ev.data.server_ts_ms ?? v.position_at_ms,
          duration_secs: ev.data.duration_secs,
          playback_rate: ev.data.playback_rate ?? v.playback_rate,
          lyric_now: ev.data.lyric_now,
          lyric_trans: ev.data.lyric_trans,
          lyric_roma: ev.data.lyric_roma,
          status: nextStatus,
        };
      };
      return {
        ...prev,
        stage_output: patchView(prev.stage_output),
        wesing_output: patchView(prev.wesing_output),
      };
    }
    default:
      return prev;
  }
}
