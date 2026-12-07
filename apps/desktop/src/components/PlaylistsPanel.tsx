import React, { useEffect, useMemo, useRef, useState } from "react";
import {
  CalendarSync,
  Check,
  Copy,
  Edit3,
  FolderInput,
  Link2,
  ListMusic,
  Loader2,
  Music2,
  Play,
  Plus,
  Radio,
  RefreshCw,
  Repeat,
  Repeat1,
  Search,
  Shuffle,
  Sparkles,
  Trash2,
  X,
} from "lucide-react";
import { fireflyApi } from "../api/bridge";
import { CoverImage } from "./CoverImage";
import {
  formatTime,
  providerBadge,
  type PlayOrderMode,
  type ProviderAuthStatus,
  type SavedPlaylist,
  type StageSnapshot,
} from "../types";

interface PlaylistsPanelProps {
  snapshot: StageSnapshot;
  onOpenRoomAuth?: () => void;
}

export const PlaylistsPanel: React.FC<PlaylistsPanelProps> = ({
  snapshot,
  onOpenRoomAuth,
}) => {
  const playlists = snapshot.saved_playlists ?? [];
  const [selectedId, setSelectedId] = useState<string>(
    snapshot.active_playlist_id || playlists[0]?.id || "default",
  );
  const [authStatuses, setAuthStatuses] = useState<ProviderAuthStatus[]>([]);
  const [importUri, setImportUri] = useState("");
  const [importTarget, setImportTarget] = useState<string>("__new__");
  const [importing, setImporting] = useState(false);
  const [syncingDaily, setSyncingDaily] = useState(false);
  const [refreshingId, setRefreshingId] = useState<string | null>(null);
  const [newPlaylistName, setNewPlaylistName] = useState("");
  const [creating, setCreating] = useState(false);
  const [renamingId, setRenamingId] = useState<string | null>(null);
  const [renameDraft, setRenameDraft] = useState("");
  const [trackFilter, setTrackFilter] = useState("");
  const [statusBanner, setStatusBanner] = useState<{
    tone: "ok" | "err" | "info";
    text: string;
  } | null>(null);
  const [copiedUri, setCopiedUri] = useState(false);
  const pendingSelectIdRef = useRef<string | null>(null);

  // Keep selectedId & importTarget pointing to valid playlists if playlists change,
  // while preserving a newly created/imported/synced playlist until the next snapshot arrives!
  useEffect(() => {
    if (playlists.length === 0) return;
    if (pendingSelectIdRef.current) {
      if (playlists.some((p) => p.id === pendingSelectIdRef.current)) {
        setSelectedId(pendingSelectIdRef.current);
        pendingSelectIdRef.current = null;
        return;
      }
      // Wait for upcoming snapshot containing the newly created playlist instead of reverting immediately
      return;
    }
    if (!playlists.some((p) => p.id === selectedId)) {
      const fallback =
        playlists.find((p) => p.id === snapshot.active_playlist_id)?.id ??
        playlists[0].id;
      setSelectedId(fallback);
    }
  }, [playlists, selectedId, snapshot.active_playlist_id]);

  useEffect(() => {
    if (importTarget !== "__new__" && !playlists.some((p) => p.id === importTarget)) {
      setImportTarget("__new__");
    }
  }, [playlists, importTarget]);

  // Fetch provider auth status so we can show NetEase Daily Recommend login guidance
  useEffect(() => {
    fireflyApi
      .getAuthStatuses()
      .then((list) => setAuthStatuses(list))
      .catch(() => {});
  }, []);

  const neteaseAuth = authStatuses.find((a) => a.provider === "netease");
  const neteaseLoggedIn = Boolean(neteaseAuth?.logged_in);

  // Sort playlists for display: keep NetEase Daily Recommend prominent near top while preserving order
  const orderedPlaylists = useMemo(() => {
    const list = [...playlists];
    list.sort((a, b) => {
      if (a.id === snapshot.active_playlist_id && b.id !== snapshot.active_playlist_id) return -1;
      if (b.id === snapshot.active_playlist_id && a.id !== snapshot.active_playlist_id) return 1;
      if (a.auto_daily_sync && !b.auto_daily_sync) return -1;
      if (b.auto_daily_sync && !a.auto_daily_sync) return 1;
      return 0;
    });
    return list;
  }, [playlists, snapshot.active_playlist_id]);

  const selectedPlaylist: SavedPlaylist | undefined =
    playlists.find((p) => p.id === selectedId) ?? playlists[0];

  const filteredTracks = useMemo(() => {
    const items = selectedPlaylist?.items ?? [];
    const q = trackFilter.trim().toLowerCase();
    if (!q) return items;
    return items.filter(
      (item) =>
        item.media.title.toLowerCase().includes(q) ||
        item.media.artist.toLowerCase().includes(q) ||
        item.media.album.toLowerCase().includes(q),
    );
  }, [selectedPlaylist, trackFilter]);

  const showBanner = (tone: "ok" | "err" | "info", text: string) => {
    setStatusBanner({ tone, text });
  };

  const selectPlaylistPending = (id: string) => {
    pendingSelectIdRef.current = playlists.some((p) => p.id === id) ? null : id;
    setSelectedId(id);
  };

  const handleImport = async () => {
    const uri = importUri.trim();
    if (!uri) return;
    setImporting(true);
    setStatusBanner(null);
    try {
      const target = importTarget === "__new__" ? null : importTarget;
      const beforeIds = new Set(playlists.map((p) => p.id));
      const count = await fireflyApi.importPlaylistTo(target, uri);
      setImportUri("");
      showBanner("ok", `已成功导入并保存 ${count} 首曲目，下次启动无需重新输入链接！`);
      // Refresh snapshot to immediately select newly created playlist if any
      const fresh = await fireflyApi.getSnapshot();
      const created = fresh.saved_playlists.find((p) => !beforeIds.has(p.id));
      if (created) {
        selectPlaylistPending(created.id);
      } else if (uri.includes("discover/recommend/taste")) {
        selectPlaylistPending("netease_daily_recommend");
      } else if (target) {
        selectPlaylistPending(target);
      }
    } catch (e) {
      showBanner("err", `导入歌单失败：${String(e)}`);
    } finally {
      setImporting(false);
    }
  };

  const handleSyncNetEaseDaily = async () => {
    setSyncingDaily(true);
    setStatusBanner(null);
    try {
      const count = await fireflyApi.syncNetEaseDaily();
      selectPlaylistPending("netease_daily_recommend");
      showBanner(
        "ok",
        `已同步今日「网易云每日推荐」（共 ${count} 首），之后每天都会自动更新！`,
      );
    } catch (e) {
      showBanner("err", `同步网易云每日推荐失败：${String(e)}`);
    } finally {
      setSyncingDaily(false);
    }
  };

  const handleRefreshPlaylist = async (pl: SavedPlaylist) => {
    setRefreshingId(pl.id);
    setStatusBanner(null);
    try {
      const count = await fireflyApi.refreshPlaylist(pl.id);
      showBanner("ok", `歌单「${pl.name}」已从源重新同步，共 ${count} 首曲目`);
    } catch (e) {
      showBanner("err", `刷新歌单失败：${String(e)}`);
    } finally {
      setRefreshingId(null);
    }
  };

  const handleCreatePlaylist = async () => {
    const name = newPlaylistName.trim();
    if (!name) return;
    setCreating(true);
    try {
      const pl = await fireflyApi.createPlaylist(name);
      setNewPlaylistName("");
      selectPlaylistPending(pl.id);
      showBanner("ok", `已创建新歌单「${pl.name}」`);
    } catch (e) {
      showBanner("err", `创建失败：${String(e)}`);
    } finally {
      setCreating(false);
    }
  };

  const handleCommitRename = async (plId: string) => {
    const trimmed = renameDraft.trim();
    setRenamingId(null);
    if (!trimmed) return;
    try {
      await fireflyApi.renamePlaylist(plId, trimmed);
      showBanner("ok", `歌单已重命名为「${trimmed}」`);
    } catch (e) {
      showBanner("err", `重命名失败：${String(e)}`);
    }
  };

  const handleDeletePlaylist = async (pl: SavedPlaylist) => {
    if (playlists.length <= 1) return;
    try {
      await fireflyApi.deletePlaylist(pl.id);
      showBanner("info", `已删除歌单「${pl.name}」`);
    } catch (e) {
      showBanner("err", `删除失败：${String(e)}`);
    }
  };

  const handlePlayPlaylistFromStart = async (pl: SavedPlaylist) => {
    try {
      await fireflyApi.setActivePlaylist(pl.id);
      if (pl.items.length > 0) {
        const idx =
          snapshot.config.play_order_mode === "shuffle"
            ? Math.floor(Math.random() * pl.items.length)
            : 0;
        await fireflyApi.playPlaylistItem(pl.id, pl.items[idx].id);
        showBanner("ok", `已切换并开播歌单「${pl.name}」`);
      } else {
        showBanner("info", `已将「${pl.name}」设为当前轮播歌单（当前暂无曲目）`);
      }
    } catch (e) {
      showBanner("err", `切换播放失败：${String(e)}`);
    }
  };

  const setPlayOrder = (mode: PlayOrderMode) => {
    fireflyApi.setPlayOrderMode(mode);
  };

  const toggleUseIdlePlaylist = (enabled: boolean) => {
    fireflyApi.updateConfig({
      ...snapshot.config,
      use_idle_playlist: enabled,
    });
  };

  const copySourceUri = async (uri: string) => {
    let ok = false;
    try {
      if (navigator.clipboard && navigator.clipboard.writeText) {
        await navigator.clipboard.writeText(uri);
        ok = true;
      }
    } catch {
      // Fallback for non-HTTPS LAN webviews
    }
    if (!ok) {
      try {
        const ta = document.createElement("textarea");
        ta.value = uri;
        ta.style.position = "fixed";
        ta.style.opacity = "0";
        ta.style.left = "-9999px";
        document.body.appendChild(ta);
        ta.focus();
        ta.select();
        ok = document.execCommand("copy");
        document.body.removeChild(ta);
      } catch {
        ok = false;
      }
    }
    if (ok) {
      setCopiedUri(true);
      window.setTimeout(() => setCopiedUri(false), 1800);
    }
  };

  return (
    <div className="h-full overflow-y-auto p-4 sm:p-6">
      <div className="flex flex-col gap-5">
      {/* Top Header: Import & NetEase Daily Recommend & Playback Policy */}
      <div className="glass-panel rounded-3xl p-5">
        <div className="flex flex-wrap items-start justify-between gap-4">
          <div>
            <div className="flex items-center gap-2">
              <ListMusic className="h-5 w-5 text-amber-300" />
              <h2 className="text-lg font-bold text-white">歌单中心</h2>
              <span className="rounded-full border border-amber-300/30 bg-amber-400/12 px-2.5 py-0.5 text-[11px] font-medium text-amber-200">
                已永久保存 {playlists.length} 个歌单
              </span>
            </div>
            <p className="mt-1 text-xs text-slate-400">
              所有导入的歌单与来源链接都会自动永久保存到本地数据库；随时切换不同歌单轮播、一键刷新同步，无需反复粘贴网址。
            </p>
          </div>

          {/* Idle Auto-Play & Play Order Controls */}
          <div className="flex flex-wrap items-center gap-2">
            <label className="inline-flex cursor-pointer items-center gap-2 rounded-xl border border-white/10 bg-black/30 px-3 py-1.5 text-xs text-slate-200">
              <input
                type="checkbox"
                checked={snapshot.config.use_idle_playlist}
                onChange={(e) => toggleUseIdlePlaylist(e.target.checked)}
                className="accent-amber-400"
              />
              无人点歌时自动轮播歌单
            </label>
            <div className="inline-flex items-center rounded-xl border border-white/10 bg-black/30 p-0.5 text-[11px]">
              {(
                [
                  { id: "sequential" as PlayOrderMode, label: "顺序", icon: Repeat },
                  { id: "shuffle" as PlayOrderMode, label: "随机", icon: Shuffle },
                  { id: "repeat_one" as PlayOrderMode, label: "单曲", icon: Repeat1 },
                ] as const
              ).map((opt) => {
                const Icon = opt.icon;
                const active = snapshot.config.play_order_mode === opt.id;
                return (
                  <button
                    key={opt.id}
                    onClick={() => setPlayOrder(opt.id)}
                    className={`inline-flex items-center gap-1 rounded-lg px-2.5 py-1 transition-colors ${
                      active
                        ? "bg-amber-400/20 font-medium text-amber-200"
                        : "text-slate-400 hover:text-slate-200"
                    }`}
                  >
                    <Icon className="h-3 w-3" /> {opt.label}
                  </button>
                );
              })}
            </div>
          </div>
        </div>

        {/* Import Bar + NetEase Daily Recommend Quick Card */}
        <div className="mt-4 grid grid-cols-1 gap-3 xl:grid-cols-12">
          {/* URL Importer */}
          <div className="rounded-2xl border border-white/[0.07] bg-black/25 p-3.5 xl:col-span-8">
            <div className="mb-2 flex items-center gap-1.5 text-xs font-medium text-slate-200">
              <FolderInput className="h-3.5 w-3.5 text-amber-300" />
              导入并永久保存歌单（网易云 / 日推 / QQ音乐 / 酷狗 / 酷我 / 咪咕 / B站收藏夹或合集 / 本地目录）
            </div>
            <div className="flex flex-wrap gap-2">
              <select
                value={importTarget}
                onChange={(e) => setImportTarget(e.target.value)}
                className="rounded-xl border border-white/10 bg-[#0d111e] px-3 py-2 text-xs text-slate-200 outline-none focus:border-amber-300/40"
              >
                <option value="__new__">自动新建独立歌单（推荐）</option>
                {playlists.map((pl) => (
                  <option key={pl.id} value={pl.id}>
                    合并导入到：{pl.name} ({pl.items.length})
                  </option>
                ))}
              </select>
              <input
                value={importUri}
                onChange={(e) => setImportUri(e.target.value)}
                onKeyDown={(e) => e.key === "Enter" && handleImport()}
                placeholder="粘贴歌单链接或分享文案（支持网易云/日推、QQ音乐网页与短链、酷狗、酷我、咪咕、B站收藏夹/合集）..."
                className="min-w-[220px] flex-1 rounded-xl border border-white/10 bg-black/40 px-3.5 py-2 text-xs text-white outline-none focus:border-amber-300/45"
              />
              <button
                onClick={handleImport}
                disabled={importing || !importUri.trim()}
                className="inline-flex items-center gap-1.5 rounded-xl bg-amber-400 px-4 py-2 text-xs font-semibold text-slate-950 hover:bg-amber-300 disabled:opacity-50"
              >
                {importing ? (
                  <Loader2 className="h-3.5 w-3.5 animate-spin" />
                ) : (
                  <Plus className="h-3.5 w-3.5" />
                )}
                导入并保存
              </button>
            </div>
          </div>

          {/* NetEase Daily Recommend Auto-Sync Box */}
          <div className="flex flex-col justify-between rounded-2xl border border-rose-400/25 bg-gradient-to-br from-rose-500/12 via-amber-500/[0.06] to-transparent p-3.5 xl:col-span-4">
            <div className="flex items-start justify-between gap-2">
              <div>
                <div className="flex items-center gap-1.5 text-xs font-semibold text-rose-200">
                  <CalendarSync className="h-3.5 w-3.5 text-rose-300" />
                  网易云每日推荐（自动日更）
                </div>
                <p className="mt-0.5 text-[11px] leading-relaxed text-slate-300/90">
                  {neteaseLoggedIn
                    ? `已登录：${neteaseAuth?.nickname || "网易云账号"} · 每天自动拉取最新日推歌单`
                    : "登录网易云音乐后将自动加入并每天更新「网易云每日推荐」"}
                </p>
              </div>
            </div>
            <div className="mt-2.5 flex items-center gap-2">
              {neteaseLoggedIn ? (
                <button
                  onClick={handleSyncNetEaseDaily}
                  disabled={syncingDaily}
                  className="inline-flex flex-1 items-center justify-center gap-1.5 rounded-xl border border-rose-400/40 bg-rose-500/20 px-3 py-1.5 text-xs font-medium text-rose-100 hover:bg-rose-500/30 disabled:opacity-50"
                >
                  {syncingDaily ? (
                    <Loader2 className="h-3.5 w-3.5 animate-spin" />
                  ) : (
                    <RefreshCw className="h-3.5 w-3.5" />
                  )}
                  立即拉取今日日推
                </button>
              ) : (
                <button
                  onClick={onOpenRoomAuth}
                  className="inline-flex flex-1 items-center justify-center gap-1.5 rounded-xl border border-rose-400/35 bg-rose-500/15 px-3 py-1.5 text-xs font-medium text-rose-200 hover:bg-rose-500/25"
                >
                  <Radio className="h-3.5 w-3.5" /> 前往登录网易云音乐
                </button>
              )}
            </div>
          </div>
        </div>

        {statusBanner && (
          <div
            className={`mt-3 flex items-center justify-between gap-2 rounded-2xl border px-3.5 py-2 text-xs ${
              statusBanner.tone === "err"
                ? "border-rose-400/40 bg-rose-500/15 text-rose-200"
                : statusBanner.tone === "ok"
                ? "border-emerald-400/35 bg-emerald-500/12 text-emerald-200"
                : "border-sky-400/35 bg-sky-500/12 text-sky-200"
            }`}
          >
            <span>{statusBanner.text}</span>
            <button
              onClick={() => setStatusBanner(null)}
              className="rounded p-0.5 opacity-70 hover:opacity-100"
            >
              <X className="h-3.5 w-3.5" />
            </button>
          </div>
        )}
      </div>

      {/* Main Split: Left Saved Playlists List + Right Track Explorer */}
      <div className="grid grid-cols-1 gap-5 xl:grid-cols-12">
        {/* Left: Saved Playlists Sidebar */}
        <div className="glass-panel flex h-[480px] min-w-0 flex-col overflow-hidden rounded-3xl p-4 xl:col-span-4 xl:h-[540px]">
          <div className="mb-3 flex items-center justify-between px-1">
            <span className="text-sm font-semibold text-white">
              我的歌单列表 ({playlists.length})
            </span>
            <span className="text-[11px] text-slate-400">点击切换查看与播放</span>
          </div>

          <div className="min-h-0 flex-1 space-y-2 overflow-y-auto pr-1">
            {orderedPlaylists.map((pl) => {
              const isSelected = pl.id === selectedPlaylist?.id;
              const isActive = pl.id === snapshot.active_playlist_id;
              const isDaily = Boolean(pl.auto_daily_sync || pl.id === "netease_daily_recommend");
              const isRefreshing = refreshingId === pl.id;

              return (
                <div
                  key={pl.id}
                  onClick={() => {
                    pendingSelectIdRef.current = null;
                    setSelectedId(pl.id);
                  }}
                  className={`group cursor-pointer rounded-2xl border p-3 transition-all ${
                    isSelected
                      ? "border-amber-300/45 bg-gradient-to-r from-amber-400/16 via-amber-300/8 to-transparent shadow-[inset_0_1px_0_rgba(255,255,255,0.08)]"
                      : "border-white/[0.06] bg-white/[0.025] hover:border-white/15 hover:bg-white/[0.05]"
                  }`}
                >
                  <div className="flex items-start justify-between gap-2">
                    <div className="min-w-0 flex-1">
                      <div className="flex flex-wrap items-center gap-1.5">
                        <span className="truncate text-sm font-semibold text-white">
                          {pl.name}
                        </span>
                        {isActive && (
                          <span className="inline-flex items-center gap-1 rounded-full border border-emerald-400/35 bg-emerald-500/20 px-2 py-0.5 text-[10px] font-medium text-emerald-200">
                            <Sparkles className="h-2.5 w-2.5" /> 当前轮播
                          </span>
                        )}
                        {isDaily && (
                          <span className="rounded-full border border-rose-400/35 bg-rose-500/20 px-2 py-0.5 text-[10px] font-medium text-rose-200">
                            每日更新
                          </span>
                        )}
                      </div>

                      <div className="mt-1 flex flex-wrap items-center gap-2 text-[11px] text-slate-400">
                        <span className="font-mono text-amber-200/90">
                          {pl.items.length} 首
                        </span>
                        {pl.last_synced_date && (
                          <>
                            <span>·</span>
                            <span>已同步 {pl.last_synced_date}</span>
                          </>
                        )}
                        {pl.source_uri && !isDaily && (
                          <>
                            <span>·</span>
                            <span className="inline-flex items-center gap-0.5 text-sky-300/80">
                              <Link2 className="h-2.5 w-2.5" /> 已保存源链接
                            </span>
                          </>
                        )}
                      </div>
                    </div>

                    {/* Quick row actions */}
                    <div
                      className="flex shrink-0 items-center gap-1"
                      onClick={(e) => e.stopPropagation()}
                    >
                      {(pl.source_uri || isDaily) && (
                        <button
                          onClick={() => handleRefreshPlaylist(pl)}
                          disabled={isRefreshing}
                          title="从源重新同步最新歌曲"
                          className="rounded-lg p-1.5 text-slate-400 hover:bg-white/10 hover:text-amber-300 disabled:opacity-50"
                        >
                          <RefreshCw
                            className={`h-3.5 w-3.5 ${isRefreshing ? "animate-spin" : ""}`}
                          />
                        </button>
                      )}
                      {!isActive && (
                        <button
                          onClick={() => fireflyApi.setActivePlaylist(pl.id)}
                          title="设为当前空闲轮播歌单"
                          className="rounded-lg border border-white/10 bg-white/5 px-2 py-1 text-[11px] text-slate-300 hover:border-amber-300/40 hover:text-amber-200"
                        >
                          选用
                        </button>
                      )}
                    </div>
                  </div>
                </div>
              );
            })}
          </div>

          {/* Create Empty Playlist Footer */}
          <div className="mt-3 flex items-center gap-2 border-t border-white/[0.07] pt-3">
            <input
              value={newPlaylistName}
              onChange={(e) => setNewPlaylistName(e.target.value)}
              onKeyDown={(e) => e.key === "Enter" && handleCreatePlaylist()}
              placeholder="新建自定义歌单名..."
              className="min-w-0 flex-1 rounded-xl border border-white/10 bg-black/35 px-3 py-1.5 text-xs text-white outline-none focus:border-amber-300/45"
            />
            <button
              onClick={handleCreatePlaylist}
              disabled={creating || !newPlaylistName.trim()}
              className="inline-flex shrink-0 items-center gap-1 rounded-xl border border-amber-300/35 bg-amber-400/15 px-3 py-1.5 text-xs font-medium text-amber-200 hover:bg-amber-400/25 disabled:opacity-50"
            >
              <Plus className="h-3.5 w-3.5" /> 新建
            </button>
          </div>
        </div>

        {/* Right: Selected Playlist Detail & Track List */}
        <div className="glass-panel flex h-[520px] min-w-0 flex-col overflow-hidden rounded-3xl p-5 xl:col-span-8 xl:h-[540px]">
          {selectedPlaylist ? (
            <>
              {/* Playlist Header */}
              <div className="mb-3 flex flex-wrap items-start justify-between gap-3 border-b border-white/[0.07] pb-3.5">
                <div className="min-w-0 flex-1">
                  {renamingId === selectedPlaylist.id ? (
                    <div className="flex items-center gap-2">
                      <input
                        autoFocus
                        value={renameDraft}
                        onChange={(e) => setRenameDraft(e.target.value)}
                        onKeyDown={(e) => {
                          if (e.key === "Enter") handleCommitRename(selectedPlaylist.id);
                          if (e.key === "Escape") setRenamingId(null);
                        }}
                        className="rounded-xl border border-amber-300/45 bg-black/40 px-3 py-1 text-sm font-bold text-white outline-none"
                      />
                      <button
                        onClick={() => handleCommitRename(selectedPlaylist.id)}
                        className="rounded-lg bg-amber-400 px-2.5 py-1 text-xs font-semibold text-slate-950"
                      >
                        保存
                      </button>
                      <button
                        onClick={() => setRenamingId(null)}
                        className="rounded-lg border border-white/10 px-2 py-1 text-xs text-slate-400"
                      >
                        取消
                      </button>
                    </div>
                  ) : (
                    <div className="flex flex-wrap items-center gap-2">
                      <h3 className="truncate text-lg font-bold text-white">
                        {selectedPlaylist.name}
                      </h3>
                      <button
                        onClick={() => {
                          setRenamingId(selectedPlaylist.id);
                          setRenameDraft(selectedPlaylist.name);
                        }}
                        title="重命名歌单"
                        className="rounded-lg p-1 text-slate-500 hover:bg-white/10 hover:text-slate-200"
                      >
                        <Edit3 className="h-3.5 w-3.5" />
                      </button>
                      {selectedPlaylist.id === snapshot.active_playlist_id && (
                        <span className="rounded-full border border-emerald-400/35 bg-emerald-500/20 px-2.5 py-0.5 text-[11px] font-medium text-emerald-200">
                          当前空闲轮播歌单
                        </span>
                      )}
                      {selectedPlaylist.auto_daily_sync && (
                        <span className="rounded-full border border-rose-400/35 bg-rose-500/20 px-2.5 py-0.5 text-[11px] font-medium text-rose-200">
                          网易云每日自动同步
                        </span>
                      )}
                    </div>
                  )}

                  <div className="mt-1.5 flex flex-wrap items-center gap-2 text-xs text-slate-400">
                    <span>共 {selectedPlaylist.items.length} 首曲目</span>
                    {selectedPlaylist.last_synced_date && (
                      <>
                        <span>·</span>
                        <span>最近同步：{selectedPlaylist.last_synced_date}</span>
                      </>
                    )}
                    {selectedPlaylist.source_uri && (
                      <button
                        onClick={() => copySourceUri(selectedPlaylist.source_uri!)}
                        title={selectedPlaylist.source_uri}
                        className="inline-flex max-w-[280px] items-center gap-1 rounded-lg border border-white/10 bg-black/30 px-2 py-0.5 text-[11px] text-sky-300/90 hover:border-sky-400/40"
                      >
                        {copiedUri ? (
                          <Check className="h-3 w-3 shrink-0 text-emerald-300" />
                        ) : (
                          <Copy className="h-3 w-3 shrink-0" />
                        )}
                        <span className="truncate">{selectedPlaylist.source_uri}</span>
                      </button>
                    )}
                  </div>
                </div>

                {/* Action buttons */}
                <div className="flex flex-wrap items-center gap-2">
                  <button
                    onClick={() => handlePlayPlaylistFromStart(selectedPlaylist)}
                    className="inline-flex items-center gap-1.5 rounded-xl bg-gradient-to-r from-amber-300 to-amber-500 px-3.5 py-2 text-xs font-semibold text-slate-950 shadow-[0_4px_16px_rgba(245,185,95,0.28)] hover:brightness-105"
                  >
                    <Play className="h-3.5 w-3.5 fill-current" /> 切换并开播
                  </button>
                  {selectedPlaylist.id !== snapshot.active_playlist_id && (
                    <button
                      onClick={() => fireflyApi.setActivePlaylist(selectedPlaylist.id)}
                      className="inline-flex items-center gap-1 rounded-xl border border-emerald-400/35 bg-emerald-500/15 px-3 py-2 text-xs font-medium text-emerald-200 hover:bg-emerald-500/25"
                    >
                      <Check className="h-3.5 w-3.5" /> 设为轮播
                    </button>
                  )}
                  {(selectedPlaylist.source_uri || selectedPlaylist.auto_daily_sync) && (
                    <button
                      onClick={() => handleRefreshPlaylist(selectedPlaylist)}
                      disabled={refreshingId === selectedPlaylist.id}
                      className="inline-flex items-center gap-1 rounded-xl border border-white/10 bg-white/5 px-3 py-2 text-xs text-slate-200 hover:border-amber-300/40 hover:text-amber-200 disabled:opacity-50"
                    >
                      <RefreshCw
                        className={`h-3.5 w-3.5 ${
                          refreshingId === selectedPlaylist.id ? "animate-spin" : ""
                        }`}
                      />
                      刷新同步
                    </button>
                  )}
                  {playlists.length > 1 && (
                    <button
                      onClick={() => handleDeletePlaylist(selectedPlaylist)}
                      className="inline-flex items-center gap-1 rounded-xl border border-rose-400/25 bg-rose-500/10 px-2.5 py-2 text-xs text-rose-300 hover:bg-rose-500/20"
                      title="删除该歌单"
                    >
                      <Trash2 className="h-3.5 w-3.5" />
                    </button>
                  )}
                </div>
              </div>

              {/* Filter Input */}
              <div className="relative mb-3">
                <Search className="pointer-events-none absolute left-3 top-1/2 h-3.5 w-3.5 -translate-y-1/2 text-slate-500" />
                <input
                  value={trackFilter}
                  onChange={(e) => setTrackFilter(e.target.value)}
                  placeholder="筛选歌单内歌曲（歌名 / 歌手 / 专辑）..."
                  className="w-full rounded-xl border border-white/10 bg-black/30 py-2 pl-9 pr-3 text-xs text-white outline-none focus:border-amber-300/40"
                />
              </div>

              {/* Track List */}
              <div className="min-h-0 flex-1 space-y-1.5 overflow-y-auto pr-1">
                {filteredTracks.length === 0 ? (
                  <div className="flex h-full min-h-[200px] flex-col items-center justify-center text-center text-xs text-slate-500">
                    <Music2 className="mb-2 h-8 w-8 opacity-40" />
                    {selectedPlaylist.items.length === 0 ? (
                      <>
                        该歌单暂时为空
                        <br />
                        可以在上方粘贴歌单链接导入，或在「搜歌点播」点击曲目「收藏」加入
                      </>
                    ) : (
                      "没有匹配筛选条件的曲目"
                    )}
                  </div>
                ) : (
                  filteredTracks.map((item, idx) => {
                    const badge = providerBadge(item.media.meta.provider);
                    return (
                      <div
                        key={`${selectedPlaylist.id}-${item.id}-${idx}`}
                        className="group flex items-center gap-3 rounded-xl border border-white/[0.05] bg-white/[0.02] px-3 py-2 transition-colors hover:border-amber-300/25 hover:bg-white/[0.05]"
                      >
                        <span className="w-6 shrink-0 text-center font-mono text-[11px] tabular-nums text-slate-500">
                          {idx + 1}
                        </span>
                        <div className="h-9 w-9 shrink-0 overflow-hidden rounded-lg border border-white/10 bg-slate-900">
                          <CoverImage
                            src={item.media.cover.url}
                            alt={item.media.title}
                            className="h-full w-full object-cover"
                            serverPort={snapshot.config.server_port}
                            fallback={
                              <div className="flex h-full w-full items-center justify-center text-slate-600">
                                <Music2 className="h-4 w-4" />
                              </div>
                            }
                          />
                        </div>
                        <div className="min-w-0 flex-1">
                          <div className="flex items-center gap-1.5">
                            <span className="truncate text-sm font-medium text-slate-100">
                              {item.media.title}
                            </span>
                            <span
                              className={`shrink-0 rounded border px-1.5 py-0.5 text-[10px] ${badge.color}`}
                            >
                              {badge.label}
                            </span>
                          </div>
                          <div className="mt-0.5 flex items-center gap-2 text-xs text-slate-400">
                            <span className="truncate">{item.media.artist || "未知歌手"}</span>
                            {item.media.album && (
                              <>
                                <span>·</span>
                                <span className="truncate text-slate-500">{item.media.album}</span>
                              </>
                            )}
                            {item.media.duration_secs ? (
                              <>
                                <span>·</span>
                                <span className="font-mono text-[11px] tabular-nums text-slate-500">
                                  {formatTime(item.media.duration_secs)}
                                </span>
                              </>
                            ) : null}
                          </div>
                        </div>

                        <div className="flex shrink-0 items-center gap-1">
                          <button
                            onClick={() =>
                              fireflyApi.playPlaylistItem(selectedPlaylist.id, item.id)
                            }
                            title="立即播放此曲"
                            className="inline-flex items-center gap-1 rounded-lg border border-amber-300/35 bg-amber-400/15 px-2.5 py-1 text-[11px] font-medium text-amber-200 hover:bg-amber-400/25"
                          >
                            <Play className="h-3 w-3" /> 播放
                          </button>
                          <button
                            onClick={() =>
                              fireflyApi.enqueueMedia(item.media, item.playback_mode, false)
                            }
                            title="加入待播队列"
                            className="rounded-lg border border-white/10 bg-white/5 p-1.5 text-slate-300 hover:border-amber-300/35 hover:text-amber-200"
                          >
                            <Plus className="h-3.5 w-3.5" />
                          </button>
                          <button
                            onClick={() =>
                              fireflyApi.removePlaylistItem(selectedPlaylist.id, item.id)
                            }
                            title="从本歌单移出"
                            className="rounded-lg p-1.5 text-slate-500 hover:bg-rose-500/15 hover:text-rose-300"
                          >
                            <Trash2 className="h-3.5 w-3.5" />
                          </button>
                        </div>
                      </div>
                    );
                  })
                )}
              </div>
            </>
          ) : (
            <div className="flex h-full items-center justify-center text-sm text-slate-500">
              请在左侧选择一个歌单
            </div>
          )}
        </div>
      </div>
      </div>
    </div>
  );
};
