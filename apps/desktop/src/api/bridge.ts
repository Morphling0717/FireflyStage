import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type {
  AppConfig,
  AudioDeviceInfo,
  AutoPlayMode,
  BlacklistEntry,
  BlacklistKind,
  DesktopLyricsStatus,
  EffectModInfo,
  EngineEvent,
  FireflyBackupBundle,
  MediaInfo,
  MpvProbeResult,
  ObsInjectResult,
  ObsProbeStatus,
  ObsSourceParam,
  PlaybackMode,
  PlayerCapRuntimeStatus,
  PlayOrderMode,
  ProviderAuthStatus,
  QrLoginPollResult,
  QrLoginSession,
  QueueItem,
  SavedPlaylist,
  SavedRoomProfile,
  StageSnapshot,
  UpdateCheckResult,
} from "../types";

export function isTauriRuntime(): boolean {
  return typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
}

function httpBase(): string {
  if (typeof window === "undefined") return "http://127.0.0.1:29580";
  if (window.location.protocol === "http:" || window.location.protocol === "https:") {
    return window.location.origin;
  }
  return "http://127.0.0.1:29580";
}

async function apiJson<T>(path: string, init?: RequestInit): Promise<T> {
  const res = await fetch(`${httpBase()}${path}`, {
    headers: { "Content-Type": "application/json" },
    ...init,
  });
  if (!res.ok) {
    const text = await res.text();
    throw new Error(text || `HTTP ${res.status}`);
  }
  if (res.status === 204) return undefined as T;
  return (await res.json()) as T;
}

export const fireflyApi = {
  async getSnapshot(): Promise<StageSnapshot> {
    if (isTauriRuntime()) return invoke<StageSnapshot>("get_snapshot");
    return apiJson<StageSnapshot>("/api/snapshot");
  },

  async searchMedia(provider: string, keyword: string, page = 1, size = 15): Promise<MediaInfo[]> {
    if (isTauriRuntime()) {
      return invoke<MediaInfo[]>("search_media", { provider, keyword, page, size });
    }
    const qs = new URLSearchParams({ provider, q: keyword, page: String(page), size: String(size) });
    const data = await apiJson<{ items: MediaInfo[] }>(`/api/search?${qs.toString()}`);
    return data.items;
  },

  async enqueueMedia(media: MediaInfo, mode: PlaybackMode, playNow: boolean): Promise<QueueItem> {
    if (isTauriRuntime()) {
      return invoke<QueueItem>("enqueue_media", { media, mode, playNow });
    }
    return apiJson<QueueItem>("/api/queue/enqueue", {
      method: "POST",
      body: JSON.stringify({ media, mode, play_now: playNow }),
    });
  },

  async playNext(): Promise<void> {
    if (isTauriRuntime()) return invoke("play_next");
    await apiJson("/api/player/next", { method: "POST" });
  },

  async togglePause(): Promise<void> {
    if (isTauriRuntime()) return invoke("toggle_pause");
    await apiJson("/api/player/toggle_pause", { method: "POST" });
  },

  async stopPlayback(): Promise<void> {
    if (isTauriRuntime()) return invoke("stop_playback");
    await apiJson("/api/player/stop", { method: "POST" });
  },

  async seekPlayback(secs: number): Promise<void> {
    if (isTauriRuntime()) return invoke("seek_playback", { secs });
    await apiJson("/api/player/seek", {
      method: "POST",
      body: JSON.stringify({ secs }),
    });
  },

  async setVideoPlaybackRate(rate: number): Promise<void> {
    if (isTauriRuntime()) return invoke("set_video_playback_rate", { rate });
    await apiJson("/api/player/video_rate", {
      method: "POST",
      body: JSON.stringify({ rate }),
    });
  },

  async setVideoQuality(quality: string): Promise<void> {
    if (isTauriRuntime()) return invoke("set_video_quality", { quality });
    await apiJson("/api/player/video_quality", {
      method: "POST",
      body: JSON.stringify({ quality }),
    });
  },

  async listSystemFonts(): Promise<string[]> {
    if (isTauriRuntime()) return invoke<string[]>("list_system_fonts");
    return apiJson<string[]>("/api/system/fonts");
  },

  async probeObs(
    host?: string,
    port?: number,
    password?: string,
  ): Promise<ObsProbeStatus> {
    if (isTauriRuntime()) {
      return invoke<ObsProbeStatus>("probe_obs", {
        host: host ?? null,
        port: port ?? null,
        password: password ?? null,
      });
    }
    return apiJson<ObsProbeStatus>("/api/obs/probe", {
      method: "POST",
      body: JSON.stringify({
        host: host ?? null,
        port: port ?? null,
        password: password ?? null,
      }),
    });
  },

  async injectObsSources(
    sceneName: string | null,
    widgets: string[],
    host?: string,
    port?: number,
    password?: string,
    source?: ObsSourceParam | null,
  ): Promise<ObsInjectResult> {
    if (isTauriRuntime()) {
      return invoke<ObsInjectResult>("inject_obs_sources", {
        sceneName,
        widgets,
        host: host ?? null,
        port: port ?? null,
        password: password ?? null,
        source: source ?? null,
      });
    }
    return apiJson<ObsInjectResult>("/api/obs/inject", {
      method: "POST",
      body: JSON.stringify({
        scene_name: sceneName,
        widgets,
        host: host ?? null,
        port: port ?? null,
        password: password ?? null,
        source: source ?? null,
      }),
    });
  },

  async refreshObsSources(
    host?: string,
    port?: number,
    password?: string,
  ): Promise<string[]> {
    if (isTauriRuntime()) {
      return invoke<string[]>("refresh_obs_sources", {
        host: host ?? null,
        port: port ?? null,
        password: password ?? null,
      });
    }
    const data = await apiJson<{ refreshed: string[] }>("/api/obs/refresh", {
      method: "POST",
      body: JSON.stringify({
        host: host ?? null,
        port: port ?? null,
        password: password ?? null,
      }),
    });
    return data.refreshed;
  },

  async setVolume(volume: number): Promise<void> {
    if (isTauriRuntime()) return invoke("set_volume", { volume });
    await apiJson("/api/player/volume", {
      method: "POST",
      body: JSON.stringify({ volume }),
    });
  },

  async setMuted(muted: boolean): Promise<void> {
    if (isTauriRuntime()) return invoke("set_muted", { muted });
    await apiJson("/api/player/volume", {
      method: "POST",
      body: JSON.stringify({ muted }),
    });
  },

  async setGlobalVideoEnabled(enabled: boolean): Promise<void> {
    if (isTauriRuntime()) return invoke("set_global_video_enabled", { enabled });
    await apiJson("/api/player/video_toggle", {
      method: "POST",
      body: JSON.stringify({ enabled }),
    });
  },

  async setManualOnlyMode(enabled: boolean): Promise<void> {
    if (isTauriRuntime()) return invoke("set_manual_only_mode", { enabled });
    await apiJson("/api/player/manual_mode", {
      method: "POST",
      body: JSON.stringify({ enabled }),
    });
  },

  async setAutoPlayMode(mode: AutoPlayMode): Promise<void> {
    if (isTauriRuntime()) return invoke("set_auto_play_mode", { mode });
    await apiJson("/api/player/auto_play_mode", {
      method: "POST",
      body: JSON.stringify({ mode }),
    });
  },

  async playQueueItem(itemId: string): Promise<void> {
    if (isTauriRuntime()) return invoke("play_queue_item", { itemId });
    await apiJson("/api/queue/play_item", {
      method: "POST",
      body: JSON.stringify({ id: itemId }),
    });
  },

  async openExternalUrl(url: string): Promise<void> {
    if (isTauriRuntime()) {
      return invoke("open_external_url", { url });
    }
    window.open(url, "_blank", "noopener,noreferrer");
  },

  async toggleItemMode(itemId: string): Promise<void> {
    if (isTauriRuntime()) return invoke("toggle_item_mode", { itemId });
    await apiJson("/api/queue/toggle_mode", {
      method: "POST",
      body: JSON.stringify({ id: itemId }),
    });
  },

  async removeQueueItem(itemId: string): Promise<void> {
    if (isTauriRuntime()) return invoke("remove_queue_item", { itemId });
    await apiJson("/api/queue/remove", {
      method: "POST",
      body: JSON.stringify({ id: itemId }),
    });
  },

  async promoteQueueItem(itemId: string): Promise<void> {
    if (isTauriRuntime()) return invoke("promote_queue_item", { itemId });
    await apiJson("/api/queue/promote", {
      method: "POST",
      body: JSON.stringify({ id: itemId }),
    });
  },

  async reorderQueue(from: number, to: number): Promise<void> {
    if (isTauriRuntime()) return invoke("reorder_queue", { from, to });
    await apiJson("/api/queue/reorder", {
      method: "POST",
      body: JSON.stringify({ from, to }),
    });
  },

  async clearQueue(): Promise<void> {
    if (isTauriRuntime()) return invoke("clear_queue");
    await apiJson("/api/queue/clear", { method: "POST" });
  },

  async importIdlePlaylist(uri: string): Promise<number> {
    if (isTauriRuntime()) return invoke<number>("import_idle_playlist", { uri });
    const data = await apiJson<{ count: number }>("/api/idle/import", {
      method: "POST",
      body: JSON.stringify({ uri }),
    });
    return data.count;
  },

  async removeIdleItem(itemId: string): Promise<void> {
    if (isTauriRuntime()) return invoke("remove_idle_item", { itemId });
    await apiJson("/api/idle/remove", {
      method: "POST",
      body: JSON.stringify({ id: itemId }),
    });
  },

  async clearIdlePlaylist(): Promise<void> {
    if (isTauriRuntime()) return invoke("clear_idle_playlist");
    await apiJson("/api/idle/clear", { method: "POST" });
  },

  async addBlacklist(
    kind: BlacklistKind,
    value: string,
    exact: boolean,
    reason: string,
  ): Promise<BlacklistEntry> {
    if (isTauriRuntime()) return invoke<BlacklistEntry>("add_blacklist", { kind, value, exact, reason });
    return apiJson<BlacklistEntry>("/api/blacklist/add", {
      method: "POST",
      body: JSON.stringify({ kind, value, exact, reason }),
    });
  },

  async removeBlacklist(id: string): Promise<void> {
    if (isTauriRuntime()) return invoke("remove_blacklist", { id });
    await apiJson("/api/blacklist/remove", {
      method: "POST",
      body: JSON.stringify({ id }),
    });
  },

  async updateConfig(config: AppConfig): Promise<void> {
    if (isTauriRuntime()) return invoke("update_config", { config });
    await apiJson("/api/config", {
      method: "POST",
      body: JSON.stringify(config),
    });
  },

  async setLyricOffsetMs(offsetMs: number): Promise<void> {
    if (isTauriRuntime()) return invoke("set_lyric_offset_ms", { offsetMs });
    await apiJson("/api/config/lyric_offset", {
      method: "POST",
      body: JSON.stringify({ offset_ms: offsetMs }),
    });
  },

  async connectRoom(roomId: number, cookie?: string): Promise<void> {
    if (isTauriRuntime()) return invoke("connect_room", { roomId, cookie: cookie ?? null });
    await apiJson("/api/room/connect", {
      method: "POST",
      body: JSON.stringify({ room_id: roomId, cookie: cookie ?? null }),
    });
  },

  async disconnectRoom(): Promise<void> {
    if (isTauriRuntime()) return invoke("disconnect_room");
    await apiJson("/api/room/disconnect", { method: "POST" });
  },

  async connectRoomProfile(profile: SavedRoomProfile): Promise<void> {
    if (isTauriRuntime()) return invoke("connect_room_profile", { profile });
    await apiJson("/api/rooms/connect", {
      method: "POST",
      body: JSON.stringify(profile),
    });
  },

  async disconnectRoomSlot(slotId: string): Promise<void> {
    if (isTauriRuntime()) return invoke("disconnect_room_slot", { slotId });
    await apiJson("/api/rooms/disconnect", {
      method: "POST",
      body: JSON.stringify({ id: slotId }),
    });
  },

  async removeRoomProfile(slotId: string): Promise<void> {
    if (isTauriRuntime()) return invoke("remove_room_profile", { slotId });
    await apiJson("/api/rooms/remove", {
      method: "POST",
      body: JSON.stringify({ id: slotId }),
    });
  },

  async injectMockDanmaku(
    username: string,
    isAdmin: boolean,
    guardLevel: number,
    text: string,
    scPriceCny?: number | null,
    extra?: {
      uid?: string | null;
      isAnchor?: boolean;
      medalName?: string | null;
      medalLevel?: number | null;
      medalLighted?: boolean;
    },
  ): Promise<void> {
    if (isTauriRuntime()) {
      return invoke("inject_mock_danmaku", {
        username,
        uid: extra?.uid ?? null,
        isAnchor: extra?.isAnchor ?? false,
        isAdmin,
        guardLevel,
        medalName: extra?.medalName ?? null,
        medalLevel: extra?.medalLevel ?? null,
        medalLighted: extra?.medalLighted ?? null,
        text,
        scPriceCny: scPriceCny ?? null,
      });
    }
    await apiJson("/api/room/mock_danmaku", {
      method: "POST",
      body: JSON.stringify({
        username,
        uid: extra?.uid ?? null,
        is_anchor: extra?.isAnchor ?? false,
        is_admin: isAdmin,
        guard_level: guardLevel,
        medal_name: extra?.medalName ?? null,
        medal_level: extra?.medalLevel ?? null,
        medal_lighted: extra?.medalLighted ?? null,
        text,
        sc_price_cny: scPriceCny ?? null,
      }),
    });
  },

  async getAuthStatuses(): Promise<ProviderAuthStatus[]> {
    if (isTauriRuntime()) return invoke<ProviderAuthStatus[]>("get_auth_statuses");
    return apiJson<ProviderAuthStatus[]>("/api/auth/statuses");
  },

  async qrLoginStart(provider: string, channel?: string): Promise<QrLoginSession> {
    if (isTauriRuntime()) {
      return invoke<QrLoginSession>("qr_login_start", { provider, channel: channel ?? null });
    }
    return apiJson<QrLoginSession>("/api/auth/qr_start", {
      method: "POST",
      body: JSON.stringify({ provider, channel: channel ?? null }),
    });
  },

  async qrLoginPoll(session: QrLoginSession): Promise<QrLoginPollResult> {
    if (isTauriRuntime()) return invoke<QrLoginPollResult>("qr_login_poll", { session });
    return apiJson<QrLoginPollResult>("/api/auth/qr_poll", {
      method: "POST",
      body: JSON.stringify(session),
    });
  },

  async setProviderCookie(provider: string, cookie: string): Promise<ProviderAuthStatus> {
    if (isTauriRuntime()) {
      return invoke<ProviderAuthStatus>("set_provider_cookie", { provider, cookie });
    }
    return apiJson<ProviderAuthStatus>("/api/auth/cookie", {
      method: "POST",
      body: JSON.stringify({ provider, cookie }),
    });
  },

  async logoutProvider(provider: string): Promise<void> {
    if (isTauriRuntime()) return invoke("logout_provider", { provider });
    await apiJson("/api/auth/logout", {
      method: "POST",
      body: JSON.stringify({ provider }),
    });
  },

  async reportVideoProgress(trackId: string, positionSecs: number, durationSecs: number): Promise<void> {
    if (isTauriRuntime()) {
      return invoke("report_video_progress", { trackId, positionSecs, durationSecs });
    }
    await apiJson("/api/player/video_progress", {
      method: "POST",
      body: JSON.stringify({
        track_id: trackId,
        position_secs: positionSecs,
        duration_secs: durationSecs,
      }),
    }).catch(() => {});
  },

  async reportVideoEnded(trackId: string): Promise<void> {
    if (isTauriRuntime()) return invoke("report_video_ended", { trackId });
    await apiJson("/api/player/video_ended", {
      method: "POST",
      body: JSON.stringify({ track_id: trackId }),
    }).catch(() => {});
  },

  async listAudioDevices(): Promise<AudioDeviceInfo[]> {
    if (isTauriRuntime()) return invoke<AudioDeviceInfo[]>("list_audio_devices");
    return apiJson<AudioDeviceInfo[]>("/api/audio/devices");
  },

  async setAudioOutputDevice(deviceName: string | null): Promise<void> {
    if (isTauriRuntime()) return invoke("set_audio_output_device", { deviceName });
    await apiJson("/api/audio/device", {
      method: "POST",
      body: JSON.stringify({ device_name: deviceName }),
    });
  },

  async rescanLocalLibrary(): Promise<number> {
    if (isTauriRuntime()) return invoke<number>("rescan_local_library");
    const data = await apiJson<{ dirs: number }>("/api/local/rescan", { method: "POST" });
    return data.dirs;
  },

  async setPlayOrderMode(mode: PlayOrderMode): Promise<void> {
    if (isTauriRuntime()) return invoke("set_play_order_mode", { mode });
    await apiJson("/api/player/order_mode", {
      method: "POST",
      body: JSON.stringify({ mode }),
    });
  },

  async createPlaylist(name: string): Promise<SavedPlaylist> {
    if (isTauriRuntime()) return invoke<SavedPlaylist>("create_playlist", { name });
    return apiJson<SavedPlaylist>("/api/playlists/create", {
      method: "POST",
      body: JSON.stringify({ name }),
    });
  },

  async renamePlaylist(playlistId: string, name: string): Promise<void> {
    if (isTauriRuntime()) return invoke("rename_playlist", { playlistId, name });
    await apiJson("/api/playlists/rename", {
      method: "POST",
      body: JSON.stringify({ id: playlistId, name }),
    });
  },

  async deletePlaylist(playlistId: string): Promise<void> {
    if (isTauriRuntime()) return invoke("delete_playlist", { playlistId });
    await apiJson("/api/playlists/delete", {
      method: "POST",
      body: JSON.stringify({ id: playlistId }),
    });
  },

  async setActivePlaylist(playlistId: string): Promise<void> {
    if (isTauriRuntime()) return invoke("set_active_playlist", { playlistId });
    await apiJson("/api/playlists/activate", {
      method: "POST",
      body: JSON.stringify({ id: playlistId }),
    });
  },

  async importPlaylistTo(playlistId: string | null, uri: string): Promise<number> {
    if (isTauriRuntime()) return invoke<number>("import_playlist_to", { playlistId, uri });
    const data = await apiJson<{ count: number }>("/api/playlists/import", {
      method: "POST",
      body: JSON.stringify({ playlist_id: playlistId, uri }),
    });
    return data.count;
  },

  async addMediaToPlaylist(playlistId: string | null, media: MediaInfo): Promise<void> {
    if (isTauriRuntime()) return invoke("add_media_to_playlist", { playlistId, media });
    await apiJson("/api/playlists/add_media", {
      method: "POST",
      body: JSON.stringify({ playlist_id: playlistId, media }),
    });
  },

  async refreshPlaylist(playlistId: string): Promise<number> {
    if (isTauriRuntime()) return invoke<number>("refresh_playlist", { playlistId });
    const data = await apiJson<{ count: number }>("/api/playlists/refresh", {
      method: "POST",
      body: JSON.stringify({ id: playlistId }),
    });
    return data.count;
  },

  async playPlaylistItem(playlistId: string, itemId: string): Promise<void> {
    if (isTauriRuntime()) return invoke("play_playlist_item", { playlistId, itemId });
    await apiJson("/api/playlists/play_item", {
      method: "POST",
      body: JSON.stringify({ playlist_id: playlistId, item_id: itemId }),
    });
  },

  async removePlaylistItem(playlistId: string, itemId: string): Promise<void> {
    if (isTauriRuntime()) return invoke("remove_playlist_item", { playlistId, itemId });
    await apiJson("/api/playlists/remove_item", {
      method: "POST",
      body: JSON.stringify({ playlist_id: playlistId, item_id: itemId }),
    });
  },

  async syncNetEaseDaily(): Promise<number> {
    if (isTauriRuntime()) return invoke<number>("sync_netease_daily");
    const data = await apiJson<{ count: number }>("/api/playlists/sync_netease_daily", {
      method: "POST",
    });
    return data.count;
  },

  async probeMpv(path?: string): Promise<MpvProbeResult> {
    if (isTauriRuntime()) return invoke<MpvProbeResult>("probe_mpv", { path: path ?? null });
    return apiJson<MpvProbeResult>("/api/audio/probe_mpv", {
      method: "POST",
      body: JSON.stringify({ path: path ?? null }),
    });
  },

  async checkForUpdates(): Promise<UpdateCheckResult> {
    if (isTauriRuntime()) return invoke<UpdateCheckResult>("check_for_updates");
    return apiJson<UpdateCheckResult>("/api/system/check_update");
  },

  async downloadUpdate(): Promise<UpdateCheckResult> {
    if (isTauriRuntime()) return invoke<UpdateCheckResult>("download_update");
    return apiJson<UpdateCheckResult>("/api/system/download_update", {
      method: "POST",
    });
  },

  async cancelUpdateDownload(): Promise<boolean> {
    if (isTauriRuntime()) return invoke<boolean>("cancel_update_download");
    const data = await apiJson<{ cancelled: boolean }>("/api/system/cancel_update_download", {
      method: "POST",
    });
    return Boolean(data.cancelled);
  },

  async installDownloadedUpdate(): Promise<void> {
    if (!isTauriRuntime()) {
      throw new Error("应用内安装仅支持桌面客户端，请使用浏览器下载安装包");
    }
    await invoke<void>("install_downloaded_update");
  },

  async exportBackup(): Promise<FireflyBackupBundle> {
    if (isTauriRuntime()) return invoke<FireflyBackupBundle>("export_backup");
    return apiJson<FireflyBackupBundle>("/api/system/backup");
  },

  async importBackup(bundle: FireflyBackupBundle): Promise<string> {
    if (isTauriRuntime()) return invoke<string>("import_backup", { bundle });
    const data = await apiJson<{ message: string }>("/api/system/restore", {
      method: "POST",
      body: JSON.stringify(bundle),
    });
    return data.message;
  },

  async openLogsDir(): Promise<void> {
    if (isTauriRuntime()) return invoke("open_logs_dir");
    await apiJson("/api/system/open_logs_dir", { method: "POST" });
  },

  async openDataDir(): Promise<void> {
    if (isTauriRuntime()) return invoke("open_data_dir");
    await apiJson("/api/system/open_data_dir", { method: "POST" });
  },

  async toggleDesktopLyrics(): Promise<DesktopLyricsStatus> {
    if (isTauriRuntime()) return invoke<DesktopLyricsStatus>("toggle_desktop_lyrics");
    return { visible: false, click_through: false };
  },

  async setDesktopLyricsClickThrough(ignore: boolean): Promise<DesktopLyricsStatus> {
    if (isTauriRuntime()) {
      return invoke<DesktopLyricsStatus>("set_desktop_lyrics_click_through", { ignore });
    }
    return { visible: false, click_through: false };
  },

  async getDesktopLyricsState(): Promise<DesktopLyricsStatus> {
    if (isTauriRuntime()) return invoke<DesktopLyricsStatus>("get_desktop_lyrics_state");
    return { visible: false, click_through: false };
  },

  subscribeDesktopLyricsState(onChange: (st: DesktopLyricsStatus) => void): () => void {
    if (!isTauriRuntime()) return () => {};
    let disposed = false;
    let unlisten: (() => void) | null = null;
    listen<DesktopLyricsStatus>("firefly://desktop-lyrics-state", (e) => {
      if (!disposed) onChange(e.payload);
    })
      .then((fn) => {
        if (disposed) {
          fn();
        } else {
          unlisten = fn;
        }
      })
      .catch(() => {});
    return () => {
      disposed = true;
      if (unlisten) unlisten();
    };
  },

  async restartAsAdmin(): Promise<void> {
    if (isTauriRuntime()) {
      return invoke("restart_as_admin");
    }
    throw new Error("管理员权限重启仅在桌面客户端中可用");
  },

  async getPlayerCapStatus(): Promise<PlayerCapRuntimeStatus> {
    if (isTauriRuntime()) {
      return invoke<PlayerCapRuntimeStatus>("get_playercap_status");
    }
    return apiJson<PlayerCapRuntimeStatus>("/api/playercap/status");
  },

  async listEffectMods(): Promise<EffectModInfo[]> {
    if (isTauriRuntime()) {
      return invoke<EffectModInfo[]>("list_effect_mods");
    }
    return apiJson<EffectModInfo[]>("/api/effects/mods");
  },

  async importEffectModZip(file: File): Promise<EffectModInfo> {
    const buffer = await file.arrayBuffer();
    if (isTauriRuntime()) {
      const bytes = new Uint8Array(buffer);
      let binary = "";
      const chunk = 0x8000;
      for (let i = 0; i < bytes.length; i += chunk) {
        binary += String.fromCharCode(...bytes.subarray(i, i + chunk));
      }
      const zipBase64 = btoa(binary);
      return invoke<EffectModInfo>("import_effect_mod_zip", { zipBase64 });
    }
    const res = await fetch(`${httpBase()}/api/effects/mods/import`, {
      method: "POST",
      headers: { "Content-Type": "application/zip" },
      body: buffer,
    });
    if (!res.ok) {
      let msg = `HTTP ${res.status}`;
      const raw = await res.text().catch(() => "");
      if (raw) {
        try {
          const parsed = JSON.parse(raw) as { error?: string };
          msg = parsed?.error || raw;
        } catch {
          msg = raw;
        }
      }
      throw new Error(msg);
    }
    return (await res.json()) as EffectModInfo;
  },

  async toggleEffectMod(id: string, enabled: boolean): Promise<EffectModInfo> {
    if (isTauriRuntime()) {
      return invoke<EffectModInfo>("toggle_effect_mod", { id, enabled });
    }
    return apiJson<EffectModInfo>("/api/effects/mods/toggle", {
      method: "POST",
      body: JSON.stringify({ id, enabled }),
    });
  },

  async deleteEffectMod(id: string): Promise<void> {
    if (isTauriRuntime()) {
      return invoke("delete_effect_mod", { id });
    }
    await apiJson("/api/effects/mods/delete", {
      method: "POST",
      body: JSON.stringify({ id }),
    });
  },

  subscribeEvents(onEvent: (ev: EngineEvent) => void): () => void {
    if (isTauriRuntime()) {
      let disposed = false;
      let unlisten: (() => void) | null = null;
      listen<EngineEvent>("firefly://event", (e) => {
        if (!disposed) onEvent(e.payload);
      })
        .then((fn) => {
          if (disposed) {
            fn();
          } else {
            unlisten = fn;
          }
        })
        .catch(() => {});
      return () => {
        disposed = true;
        if (unlisten) unlisten();
      };
    }

    // WebSocket subscription with auto-reconnect (used by OBS Overlay & browser mode)
    let closed = false;
    let ws: WebSocket | null = null;
    let retryTimer: number | null = null;

    const connect = () => {
      if (closed) return;
      const proto = window.location.protocol === "https:" ? "wss:" : "ws:";
      const host = window.location.host || "127.0.0.1:29580";
      try {
        ws = new WebSocket(`${proto}//${host}/ws`);
      } catch {
        retryTimer = window.setTimeout(connect, 2000);
        return;
      }
      ws.onmessage = (evt) => {
        try {
          const parsed = JSON.parse(evt.data) as EngineEvent;
          onEvent(parsed);
        } catch {
          // ignore malformed event
        }
      };
      ws.onclose = () => {
        if (!closed) {
          retryTimer = window.setTimeout(connect, 2000);
        }
      };
      ws.onerror = () => {
        try {
          ws?.close();
        } catch {
          // ignore
        }
      };
    };
    connect();

    return () => {
      closed = true;
      if (retryTimer) window.clearTimeout(retryTimer);
      if (ws) ws.close();
    };
  },
};
