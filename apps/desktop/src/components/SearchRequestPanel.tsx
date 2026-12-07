import React, { useEffect, useRef, useState } from "react";
import { BookmarkPlus, Film, FolderInput, Loader2, Music2, Play, Plus, Search } from "lucide-react";
import { fireflyApi } from "../api/bridge";
import { CoverImage } from "./CoverImage";
import { formatTime, providerBadge, type MediaInfo, type StageSnapshot } from "../types";

const SOURCES = [
  { id: "all", label: "全平台并发聚合" },
  { id: "netease", label: "网易云音乐" },
  { id: "qq", label: "QQ音乐" },
  { id: "kuwo", label: "酷我音乐" },
  { id: "kugou", label: "酷狗音乐" },
  { id: "kugou-instr", label: "酷狗伴奏" },
  { id: "migu", label: "咪咕音乐" },
  { id: "bilibili-video", label: "B站 BV / 视频" },
  { id: "bilibili", label: "B站音频 (au)" },
  { id: "local", label: "本地曲库" },
];

interface SearchRequestPanelProps {
  snapshot: StageSnapshot;
  onOpenPlaylists?: () => void;
}

export const SearchRequestPanel: React.FC<SearchRequestPanelProps> = ({
  snapshot,
  onOpenPlaylists,
}) => {
  const [provider, setProvider] = useState("all");
  const [keyword, setKeyword] = useState("");
  const [loading, setLoading] = useState(false);
  const [results, setResults] = useState<MediaInfo[]>([]);
  const [error, setError] = useState<string | null>(null);

  const [playlistUri, setPlaylistUri] = useState("");
  const [targetPlaylistId, setTargetPlaylistId] = useState<string>("__new__");
  const [importing, setImporting] = useState(false);
  const [importMsg, setImportMsg] = useState<string | null>(null);
  const searchSeqRef = useRef(0);

  useEffect(() => {
    if (
      targetPlaylistId !== "__new__" &&
      !snapshot.saved_playlists.some((p) => p.id === targetPlaylistId)
    ) {
      setTargetPlaylistId("__new__");
    }
  }, [snapshot.saved_playlists, targetPlaylistId]);

  const doSearch = async () => {
    const q = keyword.trim();
    if (!q) return;
    const seq = ++searchSeqRef.current;
    setLoading(true);
    setError(null);
    try {
      const items = await fireflyApi.searchMedia(provider, q, 1, 20);
      if (seq !== searchSeqRef.current) return;
      setResults(items);
    } catch (e) {
      if (seq !== searchSeqRef.current) return;
      setError(String(e));
    } finally {
      if (seq === searchSeqRef.current) {
        setLoading(false);
      }
    }
  };

  const doImportIdle = async () => {
    const uri = playlistUri.trim();
    if (!uri) return;
    setImporting(true);
    setImportMsg(null);
    try {
      const target = targetPlaylistId === "__new__" ? null : targetPlaylistId;
      const count = await fireflyApi.importPlaylistTo(target, uri);
      setImportMsg(`已导入 ${count} 首曲目`);
      setPlaylistUri("");
    } catch (e) {
      setImportMsg(`导入失败：${String(e)}`);
    } finally {
      setImporting(false);
    }
  };

  return (
    <div className="h-full overflow-y-auto p-4 sm:p-6">
      <div className="flex flex-col gap-5">
      {/* Search Header Card */}
      <div className="glass-panel rounded-3xl p-6">
        <h2 className="text-lg font-bold text-white">全网搜歌 & BV 视频直达</h2>
        <p className="mt-1 text-xs text-slate-400">
          支持输入歌名、歌手，或直接粘贴 <code className="text-amber-300">BV号 / av号 / b23.tv 短链 / 网易云或 QQ 歌曲链接</code>
        </p>

        {/* Source Pills */}
        <div className="mt-4 flex flex-wrap gap-2">
          {SOURCES.map((s) => (
            <button
              key={s.id}
              onClick={() => setProvider(s.id)}
              className={`rounded-full border px-3.5 py-1.5 text-xs font-medium transition-all ${
                provider === s.id
                  ? "border-amber-300/40 bg-amber-400/20 text-amber-200"
                  : "border-white/10 bg-white/[0.04] text-slate-400 hover:text-slate-200"
              }`}
            >
              {s.label}
            </button>
          ))}
        </div>

        {/* Search Input */}
        <div className="mt-4 flex gap-3">
          <div className="relative flex-1">
            <Search className="pointer-events-none absolute left-3.5 top-1/2 h-4 w-4 -translate-y-1/2 text-slate-500" />
            <input
              value={keyword}
              onChange={(e) => setKeyword(e.target.value)}
              onKeyDown={(e) => e.key === "Enter" && doSearch()}
              placeholder="输入歌名、歌手、BV1xxxxxxxxx 或歌曲链接..."
              className="w-full rounded-2xl border border-white/10 bg-black/35 py-3 pl-10 pr-4 text-sm text-white outline-none transition-colors focus:border-amber-300/45"
            />
          </div>
          <button
            onClick={doSearch}
            disabled={loading}
            className="inline-flex items-center gap-2 rounded-2xl bg-gradient-to-r from-amber-300 to-amber-500 px-6 text-sm font-semibold text-slate-950 shadow-[0_6px_22px_rgba(245,185,95,0.28)] transition-transform hover:scale-[1.02] disabled:opacity-60"
          >
            {loading ? <Loader2 className="h-4 w-4 animate-spin" /> : <Search className="h-4 w-4" />}
            搜索
          </button>
        </div>

        {error && (
          <div className="mt-3 rounded-xl border border-rose-400/30 bg-rose-500/15 px-3 py-2 text-xs text-rose-200">
            {error}
          </div>
        )}
      </div>

      {/* Playlist Importer Card */}
      <div className="glass-panel rounded-3xl p-5">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div>
            <div className="flex items-center gap-2 text-sm font-semibold text-white">
              <FolderInput className="h-4 w-4 text-amber-300" />
              导入空闲 BGM 歌单（无人点歌时自动轮播）
            </div>
            <p className="mt-0.5 text-xs text-slate-400">
              支持网易云 / QQ音乐 / 酷狗 / 酷我 / 咪咕歌单链接、B站合集/收藏夹链接或本地音频文件夹路径
            </p>
          </div>
          <div className="flex items-center gap-2">
            {importMsg && <span className="text-xs text-amber-300">{importMsg}</span>}
            {onOpenPlaylists && (
              <button
                onClick={onOpenPlaylists}
                className="rounded-xl border border-amber-300/30 bg-amber-400/12 px-3 py-1.5 text-xs font-medium text-amber-200 hover:bg-amber-400/20"
              >
                前往歌单中心（管理已保存歌单 / 日推）
              </button>
            )}
          </div>
        </div>
        <div className="mt-3 flex flex-wrap gap-2.5">
          <select
            value={targetPlaylistId}
            onChange={(e) => setTargetPlaylistId(e.target.value)}
            className="rounded-xl border border-white/10 bg-[#0d111e] px-3 py-2 text-xs text-slate-200 outline-none focus:border-amber-300/40"
          >
            <option value="__new__">自动新建同名歌单</option>
            {snapshot.saved_playlists.map((pl) => (
              <option key={pl.id} value={pl.id}>
                导入到：{pl.name} ({pl.items.length})
              </option>
            ))}
          </select>
          <input
            value={playlistUri}
            onChange={(e) => setPlaylistUri(e.target.value)}
            onKeyDown={(e) => e.key === "Enter" && doImportIdle()}
            placeholder="粘贴歌单 / B站收藏夹 / 合集链接或本地目录路径..."
            className="min-w-[180px] flex-1 rounded-xl border border-white/10 bg-black/35 px-3.5 py-2 text-xs text-white outline-none focus:border-amber-300/40"
          />
          <button
            onClick={doImportIdle}
            disabled={importing}
            className="inline-flex items-center gap-1.5 rounded-xl border border-amber-300/30 bg-amber-400/15 px-4 py-2 text-xs font-medium text-amber-200 hover:bg-amber-400/25 disabled:opacity-50"
          >
            {importing ? <Loader2 className="h-3.5 w-3.5 animate-spin" /> : <Plus className="h-3.5 w-3.5" />}
            导入歌单
          </button>
        </div>
      </div>

      {/* Results List */}
      <div className="glass-panel rounded-3xl p-5">
        <div className="mb-3 flex items-center justify-between">
          <span className="text-sm font-semibold text-white">搜索结果 ({results.length})</span>
        </div>

        {results.length === 0 ? (
          <div className="flex h-48 flex-col items-center justify-center text-sm text-slate-500">
            <Music2 className="mb-2 h-8 w-8 opacity-40" />
            输入关键词或直接粘贴 BV 号开始点播
          </div>
        ) : (
          <div className="grid grid-cols-1 gap-2.5 xl:grid-cols-2">
            {results.map((item) => {
              const badge = providerBadge(item.meta.provider);
              const isVideo = item.media_kind === "video";
              return (
                <div
                  key={`${item.meta.provider}-${item.meta.identifier}`}
                  className="flex items-center gap-3 rounded-2xl border border-white/[0.06] bg-white/[0.03] p-3 transition-all hover:border-amber-300/25 hover:bg-white/[0.055]"
                >
                  <div className="h-14 w-14 shrink-0 overflow-hidden rounded-xl border border-white/10 bg-slate-900">
                    <CoverImage
                      src={item.cover.url}
                      alt={item.title}
                      className="h-full w-full object-cover"
                      serverPort={snapshot.config.server_port}
                      fallback={
                        <div className="flex h-full w-full items-center justify-center text-slate-600">
                          <Music2 className="h-6 w-6" />
                        </div>
                      }
                    />
                  </div>
                  <div className="min-w-0 flex-1">
                    <div className="flex items-center gap-1.5">
                      <span className={`shrink-0 rounded border px-1.5 py-0.5 text-[10px] ${badge.color}`}>
                        {badge.label}
                      </span>
                      <span className="truncate text-sm font-semibold text-white">{item.title}</span>
                    </div>
                    <div className="mt-1 flex items-center gap-2 text-xs text-slate-400">
                      <span className="truncate">{item.artist || "未知"}</span>
                      {item.duration_secs ? (
                        <span className="font-mono text-[11px] tabular-nums text-slate-500">
                          {formatTime(item.duration_secs)}
                        </span>
                      ) : null}
                    </div>
                    <div className="mt-2 flex flex-wrap gap-1.5">
                      <button
                        onClick={() =>
                          fireflyApi.enqueueMedia(
                            item,
                            isVideo && snapshot.config.global_video_enabled ? "video_stage" : "audio_only",
                            false,
                          )
                        }
                        className="inline-flex items-center gap-1 rounded-lg border border-white/10 bg-white/5 px-2.5 py-1 text-[11px] text-slate-200 hover:border-amber-300/35 hover:text-amber-200"
                      >
                        <Plus className="h-3 w-3" /> {isVideo ? "加入视频队列" : "加入队列"}
                      </button>
                      {isVideo ? (
                        <>
                          <button
                            onClick={() => fireflyApi.enqueueMedia(item, "video_stage", true)}
                            className="inline-flex items-center gap-1 rounded-lg border border-sky-400/40 bg-sky-500/20 px-2.5 py-1 text-[11px] font-medium text-sky-200 hover:bg-sky-500/30"
                          >
                            <Film className="h-3 w-3" /> 播放视频(出画面)
                          </button>
                          <button
                            onClick={() => fireflyApi.enqueueMedia(item, "audio_only", true)}
                            className="inline-flex items-center gap-1 rounded-lg border border-amber-300/30 bg-amber-400/15 px-2.5 py-1 text-[11px] font-medium text-amber-200 hover:bg-amber-400/25"
                          >
                            <Play className="h-3 w-3" /> 仅播音频
                          </button>
                        </>
                      ) : (
                        <button
                          onClick={() => fireflyApi.enqueueMedia(item, "audio_only", true)}
                          className="inline-flex items-center gap-1 rounded-lg border border-amber-300/30 bg-amber-400/20 px-2.5 py-1 text-[11px] font-medium text-amber-200 hover:bg-amber-400/30"
                        >
                          <Play className="h-3 w-3" /> 立即播放
                        </button>
                      )}
                      <button
                        onClick={() => fireflyApi.addMediaToPlaylist(snapshot.active_playlist_id, item)}
                        className="inline-flex items-center gap-1 rounded-lg border border-white/10 bg-white/5 px-2.5 py-1 text-[11px] text-slate-300 hover:border-emerald-400/35 hover:text-emerald-200"
                        title="收藏到当前空闲歌单"
                      >
                        <BookmarkPlus className="h-3 w-3" /> 收藏
                      </button>
                    </div>
                  </div>
                </div>
              );
            })}
          </div>
        )}
      </div>
      </div>
    </div>
  );
};
