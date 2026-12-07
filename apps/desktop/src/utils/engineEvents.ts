import type { EngineEvent, PlayerStatus, StageSnapshot } from "../types";

/**
 * Shared pure state reducer for `EngineEvent` across `App.tsx`, `overlay-main.tsx`,
 * and `desktop-lyrics-main.tsx` so all three surfaces stay 100% consistent on playback
 * rate, pause/loading status reconciliation, lyrics, and routed stage views.
 */
export function applyEngineEvent(
  prev: StageSnapshot | null,
  ev: EngineEvent,
): StageSnapshot | null {
  switch (ev.event) {
    case "snapshot":
      return ev.data;
    case "status_changed":
      return prev ? { ...prev, status: ev.data } : prev;
    case "now_playing_changed":
      return prev ? { ...prev, now_playing: ev.data } : prev;
    case "progress_tick": {
      if (!prev || !prev.now_playing) return prev;
      const nextStatus: PlayerStatus =
        ev.data.is_paused === true
          ? "paused"
          : ev.data.is_paused === false && prev.status === "paused"
          ? "playing"
          : prev.status;
      return {
        ...prev,
        status: nextStatus,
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
    case "video_seek":
      if (!prev || !prev.now_playing || prev.now_playing.item.id !== ev.data.track_id) {
        return prev;
      }
      return {
        ...prev,
        now_playing: {
          ...prev.now_playing,
          position_secs: ev.data.position_secs,
          initial_seek_secs: ev.data.position_secs,
        },
      };
    case "video_playback_rate_changed":
      return prev
        ? {
            ...prev,
            config: { ...prev.config, video_playback_rate: ev.data },
          }
        : prev;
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
            ? "paused"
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
