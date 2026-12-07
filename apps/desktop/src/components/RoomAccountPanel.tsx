import React, { useEffect, useState } from "react";
import { QRCodeSVG } from "qrcode.react";
import {
  CheckCircle2,
  KeyRound,
  LogOut,
  Plus,
  QrCode,
  Radio,
  RefreshCw,
  Shield,
  Trash2,
  Unplug,
} from "lucide-react";
import { fireflyApi } from "../api/bridge";
import type {
  ProviderAuthStatus,
  QrLoginSession,
  SavedRoomProfile,
  StageSnapshot,
} from "../types";

interface RoomAccountPanelProps {
  snapshot: StageSnapshot;
}

export const RoomAccountPanel: React.FC<RoomAccountPanelProps> = ({ snapshot }) => {
  const [roomMode, setRoomMode] = useState<"direct" | "openblive">("direct");
  const [roomLabel, setRoomLabel] = useState("");
  const [roomInput, setRoomInput] = useState(snapshot.room_id ? String(snapshot.room_id) : "");
  const [roomAutoConn, setRoomAutoConn] = useState(true);
  const [roomFormError, setRoomFormError] = useState<string | null>(null);

  // OpenBLive fields
  const [openCode, setOpenCode] = useState("");
  const [openAppId, setOpenAppId] = useState("");
  const [openAk, setOpenAk] = useState("");
  const [openSk, setOpenSk] = useState("");
  const [openEndpoint, setOpenEndpoint] = useState("");

  const [statuses, setStatuses] = useState<ProviderAuthStatus[]>([]);
  const [cookieInputs, setCookieInputs] = useState<Record<string, string>>({});
  const [authActionError, setAuthActionError] = useState<string | null>(null);
  const [qrSession, setQrSession] = useState<QrLoginSession | null>(null);
  const [qrStatusMsg, setQrStatusMsg] = useState<string>("");
  const [startingQr, setStartingQr] = useState(false);

  const refreshAuth = async () => {
    try {
      const list = await fireflyApi.getAuthStatuses();
      setStatuses(list);
    } catch {
      // ignore
    }
  };

  useEffect(() => {
    refreshAuth();
  }, []);

  // Poll active QR session every 2.5s (stops cleanly on success/expired/unmount and ignores stale responses)
  useEffect(() => {
    if (!qrSession) return;
    let active = true;
    let inFlight = false;
    const timer = window.setInterval(async () => {
      if (!active || inFlight) return;
      inFlight = true;
      try {
        const res = await fireflyApi.qrLoginPoll(qrSession);
        if (!active) return;
        setQrStatusMsg(res.message);
        if (res.status === "success") {
          active = false;
          window.clearInterval(timer);
          setQrSession(null);
          refreshAuth();
        } else if (res.status === "expired") {
          active = false;
          window.clearInterval(timer);
          setQrStatusMsg("二维码已过期，请关闭后重新获取");
        }
      } catch (e) {
        if (active) setQrStatusMsg(String(e));
      } finally {
        inFlight = false;
      }
    }, 2500);
    return () => {
      active = false;
      window.clearInterval(timer);
    };
  }, [qrSession]);

  const startQr = async (provider: string, channel?: string) => {
    if (startingQr) return;
    setStartingQr(true);
    setAuthActionError(null);
    setQrStatusMsg("正在生成二维码...");
    try {
      const sess = await fireflyApi.qrLoginStart(provider, channel);
      setQrSession(sess);
      setQrStatusMsg("请使用手机 App 扫码确认登录");
    } catch (e) {
      const msg = `获取二维码失败：${String(e)}`;
      setQrStatusMsg(msg);
      setAuthActionError(msg);
    } finally {
      setStartingQr(false);
    }
  };

  const parseRoomIdInput = (raw: string): number | null => {
    const trimmed = raw.trim();
    if (!trimmed) return null;
    if (/^\d+$/.test(trimmed)) {
      const n = Number(trimmed);
      return Number.isSafeInteger(n) && n > 0 ? n : null;
    }
    const urlMatch = trimmed.match(/live\.bilibili\.com\/(?:blanc\/|h5\/)?(\d+)/i);
    if (urlMatch) {
      const n = Number(urlMatch[1]);
      return Number.isSafeInteger(n) && n > 0 ? n : null;
    }
    return null;
  };

  const addAndConnectRoom = async () => {
    setRoomFormError(null);
    const id = `room_${Date.now().toString(36)}`;
    try {
      if (roomMode === "direct") {
        const rid = parseRoomIdInput(roomInput);
        if (!rid) {
          setRoomFormError("请输入有效的 B站纯数字房间号，或直接粘贴 live.bilibili.com/房间号 链接");
          return;
        }
        const profile: SavedRoomProfile = {
          id,
          label: roomLabel.trim() || `直播间 ${rid}`,
          auto_connect: roomAutoConn,
          target: {
            kind: "bilibili_direct",
            room_id: rid,
            cookie_override: null,
          },
        };
        await fireflyApi.connectRoomProfile(profile);
        setRoomLabel("");
        setRoomInput("");
      } else {
        const code = openCode.trim();
        const rawAppId = openAppId.trim();
        const appId = /^\d+$/.test(rawAppId) ? Number(rawAppId) : NaN;
        if (!code || !Number.isSafeInteger(appId) || appId <= 0) {
          setRoomFormError("请填写有效的主播身份码（code）和纯数字项目 App ID（安全整数范围内）");
          return;
        }
        const profile: SavedRoomProfile = {
          id,
          label: roomLabel.trim() || `OpenBLive (${code.slice(0, 6)}…)`,
          auto_connect: roomAutoConn,
          target: {
            kind: "bilibili_open_live",
            auth_code: code,
            app_id: appId,
            access_key_id: openAk.trim(),
            access_key_secret: openSk.trim(),
            endpoint: openEndpoint.trim() || null,
          },
        };
        await fireflyApi.connectRoomProfile(profile);
        setRoomLabel("");
        setOpenCode("");
      }
    } catch (e) {
      setRoomFormError(`连接直播间失败：${String(e)}`);
    }
  };

  const reconnectProfile = async (slotId: string) => {
    const saved = snapshot.config.saved_rooms?.find((r) => r.id === slotId);
    if (saved) {
      try {
        setRoomFormError(null);
        await fireflyApi.connectRoomProfile(saved);
      } catch (e) {
        setRoomFormError(`重连失败：${String(e)}`);
      }
    }
  };

  const qrHintText = (sess: QrLoginSession) => {
    if (sess.provider === "qq") {
      return sess.channel === "wechat"
        ? "请打开手机微信「扫一扫」授权 QQ 音乐"
        : "请打开手机 QQ「扫一扫」授权 QQ 音乐";
    }
    if (sess.provider === "kuwo") {
      return sess.channel === "wechat"
        ? "请打开手机微信「扫一扫」授权酷我音乐"
        : "请打开手机 QQ「扫一扫」授权酷我音乐";
    }
    if (sess.provider === "netease") return "请打开网易云音乐 App 扫一扫";
    if (sess.provider === "kugou") return "请打开酷狗音乐 App 扫一扫";
    return "请打开哔哩哔哩 App 扫一扫";
  };

  const rooms = snapshot.rooms ?? [];
  const connectedCount = rooms.filter((r) => r.state === "connected").length;

  return (
    <div className="h-full overflow-y-auto p-4 sm:p-6">
      <div className="flex flex-col gap-5">
      {/* Multi-Room & OpenBLive Manager Card */}
      <div className="glass-panel rounded-3xl p-6">
        <div className="flex flex-wrap items-center justify-between gap-3">
          <div>
            <div className="flex items-center gap-2">
              <Radio className="h-4 w-4 text-amber-300" />
              <h2 className="text-base font-bold text-white">
                多直播间并发挂载 & B站开放平台（OpenBLive）
              </h2>
            </div>
            <p className="mt-1 text-xs text-slate-400">
              支持同时挂载多个房间号（联动/多机位）或使用官方主播身份码（OpenBLive v2 抗风控长连），全部房间弹幕统一汇入点歌台
            </p>
          </div>
          <span
            className={`rounded-full border px-3 py-1 text-xs font-medium ${
              connectedCount > 0
                ? "border-emerald-400/35 bg-emerald-500/15 text-emerald-200"
                : snapshot.room_state === "disconnected"
                ? "border-white/10 bg-white/5 text-slate-400"
                : "border-amber-400/35 bg-amber-500/15 text-amber-200"
            }`}
          >
            {connectedCount > 0
              ? `已连接 ${connectedCount} / ${rooms.length} 个直播间`
              : snapshot.room_message || "未连接直播间"}
          </span>
        </div>

        {/* Mode Switcher Tabs */}
        <div className="mt-4 flex flex-wrap items-center justify-between gap-3">
          <div className="inline-flex rounded-xl border border-white/10 bg-black/30 p-1 text-xs">
            <button
              onClick={() => setRoomMode("direct")}
              className={`rounded-lg px-3.5 py-1.5 font-medium transition-colors ${
                roomMode === "direct"
                  ? "bg-amber-400/20 text-amber-200"
                  : "text-slate-400 hover:text-slate-200"
              }`}
            >
              房间号直连（WSS）
            </button>
            <button
              onClick={() => setRoomMode("openblive")}
              className={`inline-flex items-center gap-1 rounded-lg px-3.5 py-1.5 font-medium transition-colors ${
                roomMode === "openblive"
                  ? "bg-sky-400/20 text-sky-200"
                  : "text-slate-400 hover:text-slate-200"
              }`}
            >
              <Shield className="h-3.5 w-3.5" /> OpenBLive 官方身份码
            </button>
          </div>

          <label className="flex cursor-pointer items-center gap-2 text-xs text-slate-300">
            <input
              type="checkbox"
              checked={roomAutoConn}
              onChange={(e) => setRoomAutoConn(e.target.checked)}
              className="accent-amber-400"
            />
            新挂载房间启动时自动重连
          </label>
        </div>

        {/* Add Room Form */}
        {roomMode === "direct" ? (
          <div className="mt-4 space-y-2">
            <div className="flex flex-wrap items-center gap-3">
              <input
                value={roomInput}
                onChange={(e) => {
                  setRoomInput(e.target.value);
                  if (roomFormError) setRoomFormError(null);
                }}
                onKeyDown={(e) => e.key === "Enter" && addAndConnectRoom()}
                placeholder="输入 B站直播间号或粘贴 live.bilibili.com 链接"
                className="w-full rounded-2xl border border-white/10 bg-black/35 px-4 py-2.5 text-sm text-white outline-none focus:border-amber-300/45 sm:w-72"
              />
              <input
                value={roomLabel}
                onChange={(e) => setRoomLabel(e.target.value)}
                onKeyDown={(e) => e.key === "Enter" && addAndConnectRoom()}
                placeholder="备注名称（可选，如 主直播间 / 联动房）"
                className="w-full rounded-2xl border border-white/10 bg-black/35 px-4 py-2.5 text-sm text-white outline-none focus:border-amber-300/45 sm:w-56"
              />
              <button
                onClick={addAndConnectRoom}
                className="inline-flex items-center gap-1.5 rounded-2xl bg-gradient-to-r from-amber-300 to-amber-500 px-5 py-2.5 text-sm font-semibold text-slate-950 hover:from-amber-200"
              >
                <Plus className="h-4 w-4" /> 添加并连接
              </button>
            </div>
            {roomFormError && (
              <div className="rounded-xl border border-rose-400/35 bg-rose-500/15 px-3 py-1.5 text-xs text-rose-200">
                {roomFormError}
              </div>
            )}
            {statuses.length > 0 && !statuses.find((s) => s.provider === "bilibili-video")?.logged_in && (
              <p className="text-[11px] text-amber-200/80">
                提示：当前尚未登录 B站账号，直连模式可完整接收全部弹幕，但 30 秒后 B站会对观众昵称/UID 脱敏；在下方扫码登录「B站视频 / BV号」即可自动升级为完整实名弹幕。
              </p>
            )}
          </div>
        ) : (
          <div className="mt-4 space-y-3 rounded-2xl border border-sky-400/20 bg-sky-950/15 p-4">
            <div className="grid grid-cols-1 gap-3 md:grid-cols-2">
              <div>
                <label className="mb-1 block text-xs text-slate-300">主播身份码 (Identity Code) *</label>
                <input
                  value={openCode}
                  onChange={(e) => setOpenCode(e.target.value)}
                  placeholder="在 B站直播中心「身份码」获取"
                  className="w-full rounded-xl border border-white/10 bg-black/40 px-3.5 py-2 text-xs text-white outline-none focus:border-sky-400/50"
                />
              </div>
              <div>
                <label className="mb-1 block text-xs text-slate-300">开放平台项目 App ID *</label>
                <input
                  value={openAppId}
                  onChange={(e) => setOpenAppId(e.target.value)}
                  placeholder="例如：1689123456789"
                  className="w-full rounded-xl border border-white/10 bg-black/40 px-3.5 py-2 font-mono text-xs text-white outline-none focus:border-sky-400/50"
                />
              </div>
              <div>
                <label className="mb-1 block text-xs text-slate-300">AccessKey ID（直连开放平台必填）</label>
                <input
                  value={openAk}
                  onChange={(e) => setOpenAk(e.target.value)}
                  placeholder="留空可用于无签名中转网关"
                  className="w-full rounded-xl border border-white/10 bg-black/40 px-3.5 py-2 font-mono text-xs text-white outline-none focus:border-sky-400/50"
                />
              </div>
              <div>
                <label className="mb-1 block text-xs text-slate-300">AccessKey Secret</label>
                <input
                  type="password"
                  value={openSk}
                  onChange={(e) => setOpenSk(e.target.value)}
                  placeholder="HMAC-SHA256 签名密钥（仅存本机）"
                  className="w-full rounded-xl border border-white/10 bg-black/40 px-3.5 py-2 font-mono text-xs text-white outline-none focus:border-sky-400/50"
                />
              </div>
            </div>
            <div className="flex flex-wrap items-center gap-3">
              <input
                value={openEndpoint}
                onChange={(e) => setOpenEndpoint(e.target.value)}
                placeholder="自定义 API 网关（可选，默认 https://live-open.biliapi.com）"
                className="min-w-[200px] flex-1 rounded-xl border border-white/10 bg-black/40 px-3.5 py-2 text-xs text-white outline-none focus:border-sky-400/50"
              />
              <input
                value={roomLabel}
                onChange={(e) => setRoomLabel(e.target.value)}
                placeholder="备注名（可选）"
                className="w-40 rounded-xl border border-white/10 bg-black/40 px-3.5 py-2 text-xs text-white outline-none"
              />
              <button
                onClick={addAndConnectRoom}
                className="inline-flex items-center gap-1.5 rounded-xl bg-gradient-to-r from-sky-300 to-cyan-400 px-5 py-2 text-xs font-semibold text-slate-950 hover:from-sky-200"
              >
                <Shield className="h-3.5 w-3.5" /> 启动 OpenBLive 官方长连
              </button>
            </div>
            {roomFormError && (
              <div className="rounded-xl border border-rose-400/35 bg-rose-500/15 px-3 py-1.5 text-xs text-rose-200">
                {roomFormError}
              </div>
            )}
          </div>
        )}

        {/* Active / Saved Mounted Rooms List */}
        {rooms.length > 0 && (
          <div className="mt-4 grid grid-cols-1 gap-2.5 lg:grid-cols-2">
            {rooms.map((rm) => {
              const isOpen = rm.kind === "bilibili_open_live";
              const isConn = rm.state === "connected";
              const isBusy = rm.state === "connecting" || rm.state === "reconnecting";
              return (
                <div
                  key={rm.id}
                  className="flex items-center justify-between gap-3 rounded-2xl border border-white/10 bg-white/[0.03] px-4 py-3"
                >
                  <div className="min-w-0">
                    <div className="flex items-center gap-2">
                      <span
                        className={`h-2 w-2 shrink-0 rounded-full ${
                          isConn
                            ? "bg-emerald-400 shadow-[0_0_8px_#34d399]"
                            : isBusy
                            ? "bg-amber-400 animate-pulse"
                            : "bg-slate-600"
                        }`}
                      />
                      <span className="truncate text-sm font-semibold text-white">{rm.label}</span>
                      <span
                        className={`shrink-0 rounded-md border px-1.5 py-0.5 text-[10px] font-medium ${
                          isOpen
                            ? "border-sky-400/35 bg-sky-500/15 text-sky-200"
                            : "border-amber-300/30 bg-amber-400/10 text-amber-200"
                        }`}
                      >
                        {isOpen ? "OpenBLive" : "直连 WSS"}
                      </span>
                      {rm.room_id ? (
                        <span className="font-mono text-[11px] text-slate-400">#{rm.room_id}</span>
                      ) : null}
                    </div>
                    <div className="mt-0.5 truncate text-[11px] text-slate-400">
                      {rm.message || rm.state}
                    </div>
                  </div>

                  <div className="flex shrink-0 items-center gap-1.5">
                    {isConn || isBusy ? (
                      <button
                        onClick={() => fireflyApi.disconnectRoomSlot(rm.id)}
                        className="inline-flex items-center gap-1 rounded-xl border border-rose-400/35 bg-rose-500/15 px-2.5 py-1.5 text-xs text-rose-200 hover:bg-rose-500/25"
                      >
                        <Unplug className="h-3.5 w-3.5" /> 断开
                      </button>
                    ) : (
                      <button
                        onClick={() => reconnectProfile(rm.id)}
                        className="inline-flex items-center gap-1 rounded-xl border border-emerald-400/35 bg-emerald-500/15 px-2.5 py-1.5 text-xs text-emerald-200 hover:bg-emerald-500/25"
                      >
                        <Radio className="h-3.5 w-3.5" /> 重连
                      </button>
                    )}
                    <button
                      onClick={() => fireflyApi.removeRoomProfile(rm.id)}
                      className="rounded-xl border border-white/10 bg-white/5 p-1.5 text-slate-400 hover:text-rose-300"
                      title="移除此直播间配置"
                    >
                      <Trash2 className="h-3.5 w-3.5" />
                    </button>
                  </div>
                </div>
              );
            })}
          </div>
        )}
      </div>

      {/* Multi-Source Accounts */}
      <div className="glass-panel rounded-3xl p-6">
        <div className="mb-4 flex items-center justify-between">
          <div>
            <h2 className="text-base font-bold text-white">音源账号授权（解锁无损音质 / 1080P / QRC 歌词）</h2>
            <p className="mt-0.5 text-xs text-slate-400">
              QQ 音乐现已支持原生 QQ / 微信双渠道扫码登录、动态 QIMEI 刷新与 QRC 加密歌词解密；所有凭证仅存本机 SQLite
            </p>
          </div>
          <button
            onClick={refreshAuth}
            className="inline-flex items-center gap-1.5 rounded-xl border border-white/10 bg-white/5 px-3 py-1.5 text-xs text-slate-300 hover:text-white"
          >
            <RefreshCw className="h-3.5 w-3.5" /> 刷新状态
          </button>
        </div>

        {authActionError && (
          <div className="mb-3 rounded-xl border border-rose-400/35 bg-rose-500/15 px-3 py-2 text-xs text-rose-200">
            {authActionError}
          </div>
        )}

        <div className="grid grid-cols-1 gap-4 xl:grid-cols-2">
          {statuses
            .filter((s) => s.supports_qr_login || s.supports_cookie)
            .map((st) => {
              const channels = st.qr_channels && st.qr_channels.length > 0 ? st.qr_channels : ["default"];
              return (
                <div
                  key={st.provider}
                  className="rounded-2xl border border-white/10 bg-white/[0.03] p-4"
                >
                  <div className="flex flex-wrap items-center justify-between gap-2">
                    <div>
                      <div className="text-sm font-semibold text-white">{st.display_name}</div>
                      <div className="mt-0.5 flex items-center gap-1.5 text-xs">
                        {st.logged_in ? (
                          <span className="inline-flex items-center gap-1 text-emerald-300">
                            <CheckCircle2 className="h-3.5 w-3.5" /> 已登录：{st.nickname || "已认证"}
                          </span>
                        ) : (
                          <span className="text-slate-400">未登录（游客模式）</span>
                        )}
                      </div>
                    </div>
                    <div className="flex flex-wrap items-center gap-1.5">
                      {st.supports_qr_login &&
                        channels.map((ch) => (
                          <button
                            key={ch}
                            disabled={startingQr}
                            onClick={() => startQr(st.provider, ch === "default" ? undefined : ch)}
                            className={`inline-flex items-center gap-1.5 rounded-xl border px-3 py-1.5 text-xs font-medium transition-colors disabled:opacity-50 ${
                              ch === "wechat"
                                ? "border-emerald-400/35 bg-emerald-500/15 text-emerald-200 hover:bg-emerald-500/25"
                                : ch === "qq"
                                ? "border-sky-400/35 bg-sky-500/15 text-sky-200 hover:bg-sky-500/25"
                                : "border-amber-300/30 bg-amber-400/15 text-amber-200 hover:bg-amber-400/25"
                            }`}
                          >
                            <QrCode className="h-3.5 w-3.5" />
                            {ch === "qq" ? "QQ 扫码" : ch === "wechat" ? "微信扫码" : "扫码登录"}
                          </button>
                        ))}
                      {st.logged_in && (
                        <button
                          onClick={async () => {
                            try {
                              setAuthActionError(null);
                              await fireflyApi.logoutProvider(st.provider);
                              refreshAuth();
                            } catch (e) {
                              setAuthActionError(`退出登录失败：${String(e)}`);
                            }
                          }}
                          className="rounded-xl border border-white/10 bg-white/5 p-1.5 text-slate-400 hover:text-rose-300"
                          title="退出登录"
                        >
                          <LogOut className="h-3.5 w-3.5" />
                        </button>
                      )}
                    </div>
                  </div>

                  {st.supports_cookie && (
                    <div className="mt-3 flex flex-wrap gap-2 sm:flex-nowrap">
                      <input
                        type="password"
                        value={cookieInputs[st.provider] ?? ""}
                        onChange={(e) =>
                          setCookieInputs((prev) => ({ ...prev, [st.provider]: e.target.value }))
                        }
                        placeholder={
                          st.provider === "qq"
                            ? "或粘贴 QQ 音乐 Cookie（含 uin=...; qm_keyst=...）"
                            : st.provider === "kuwo"
                            ? "或粘贴酷我音乐 Cookie（含 userid=...; websid=...）"
                            : st.provider === "netease"
                            ? "或直接粘贴网易云 Cookie（含 MUSIC_U=...）"
                            : st.provider === "kugou"
                            ? "或直接粘贴酷狗凭证（token=...; userid=...）"
                            : st.provider === "migu"
                            ? "粘贴咪咕音乐 Cookie（可选，提升音质）"
                            : "或直接粘贴 B站 Cookie（含 SESSDATA=...）"
                        }
                        className="min-w-0 flex-1 rounded-xl border border-white/10 bg-black/35 px-3 py-1.5 text-xs text-white outline-none focus:border-amber-300/40"
                      />
                      <button
                        onClick={async () => {
                          const c = (cookieInputs[st.provider] ?? "").trim();
                          if (!c) return;
                          try {
                            setAuthActionError(null);
                            await fireflyApi.setProviderCookie(st.provider, c);
                            setCookieInputs((prev) => ({ ...prev, [st.provider]: "" }));
                            refreshAuth();
                          } catch (e) {
                            setAuthActionError(`保存 Cookie 失败：${String(e)}`);
                          }
                        }}
                        className="inline-flex items-center gap-1 rounded-xl border border-white/10 bg-white/10 px-3 py-1.5 text-xs text-slate-200 hover:bg-white/15"
                      >
                        <KeyRound className="h-3.5 w-3.5" /> 保存 Cookie
                      </button>
                    </div>
                  )}
                </div>
              );
            })}
        </div>
      </div>

      {/* QR Login Modal (supports both direct PNG/JPEG QR image & QRCodeSVG!) */}
      {qrSession && (
        <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/70 backdrop-blur-sm">
          <div className="glass-panel animate-toast-in w-80 rounded-3xl p-6 text-center">
            <h3 className="text-base font-bold text-white">手机扫码登录</h3>
            <p className="mt-1 text-xs text-slate-400">{qrHintText(qrSession)}</p>
            <div className="mx-auto my-5 inline-flex rounded-2xl bg-white p-3.5 shadow-xl">
              {qrSession.image_data_url ? (
                <img
                  src={qrSession.image_data_url}
                  alt="登录二维码"
                  className="h-46 w-46 object-contain"
                />
              ) : (
                <QRCodeSVG value={qrSession.url} size={184} />
              )}
            </div>
            <div className="text-xs font-medium text-amber-300">{qrStatusMsg}</div>
            <button
              onClick={() => setQrSession(null)}
              className="mt-5 w-full rounded-xl border border-white/10 bg-white/5 py-2 text-xs text-slate-300 hover:bg-white/10"
            >
              关闭
            </button>
          </div>
        </div>
      )}
      </div>
    </div>
  );
};
