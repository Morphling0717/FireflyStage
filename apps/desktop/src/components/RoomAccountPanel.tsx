import React, { useEffect, useState } from "react";
import { QRCodeSVG } from "qrcode.react";
import { CheckCircle2, KeyRound, LogOut, QrCode, Radio, RefreshCw, Unplug } from "lucide-react";
import { fireflyApi } from "../api/bridge";
import type { ProviderAuthStatus, QrLoginSession, StageSnapshot } from "../types";

interface RoomAccountPanelProps {
  snapshot: StageSnapshot;
}

export const RoomAccountPanel: React.FC<RoomAccountPanelProps> = ({ snapshot }) => {
  const [roomInput, setRoomInput] = useState(snapshot.room_id ? String(snapshot.room_id) : "");
  const [statuses, setStatuses] = useState<ProviderAuthStatus[]>([]);
  const [cookieInputs, setCookieInputs] = useState<Record<string, string>>({});
  const [qrSession, setQrSession] = useState<QrLoginSession | null>(null);
  const [qrStatusMsg, setQrStatusMsg] = useState<string>("");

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

  // Poll active QR session every 2.5s
  useEffect(() => {
    if (!qrSession) return;
    let active = true;
    const timer = window.setInterval(async () => {
      if (!active) return;
      try {
        const res = await fireflyApi.qrLoginPoll(qrSession);
        setQrStatusMsg(res.message);
        if (res.status === "success") {
          setQrSession(null);
          refreshAuth();
        } else if (res.status === "expired") {
          setQrStatusMsg("二维码已过期，请关闭重新获取");
        }
      } catch (e) {
        setQrStatusMsg(String(e));
      }
    }, 2500);
    return () => {
      active = false;
      window.clearInterval(timer);
    };
  }, [qrSession]);

  const startQr = async (provider: string) => {
    setQrStatusMsg("正在生成二维码...");
    try {
      const sess = await fireflyApi.qrLoginStart(provider);
      setQrSession(sess);
      setQrStatusMsg("请使用手机 App 扫码确认登录");
    } catch (e) {
      setQrStatusMsg(`获取二维码失败：${String(e)}`);
    }
  };

  const connectRoom = async () => {
    const rid = Number(roomInput.trim());
    if (!Number.isFinite(rid) || rid <= 0) return;
    await fireflyApi.connectRoom(rid);
  };

  return (
    <div className="flex h-full flex-col gap-5 overflow-y-auto p-6">
      {/* Live Room Connection Card */}
      <div className="glass-panel rounded-3xl p-6">
        <div className="flex flex-wrap items-center justify-between gap-3">
          <div>
            <div className="flex items-center gap-2">
              <Radio className="h-4 w-4 text-amber-300" />
              <h2 className="text-base font-bold text-white">B站直播间弹幕长连</h2>
            </div>
            <p className="mt-1 text-xs text-slate-400">
              原生 Rust WSS 协议 + Brotli/Zlib 解压 + 断线指数退避自动重连；登录下方 B站账号后自动带入身份态防风控
            </p>
          </div>
          <span
            className={`rounded-full border px-3 py-1 text-xs font-medium ${
              snapshot.room_state === "connected"
                ? "border-emerald-400/35 bg-emerald-500/15 text-emerald-200"
                : snapshot.room_state === "disconnected"
                ? "border-white/10 bg-white/5 text-slate-400"
                : "border-amber-400/35 bg-amber-500/15 text-amber-200"
            }`}
          >
            {snapshot.room_message || snapshot.room_state}
          </span>
        </div>

        <div className="mt-4 flex flex-wrap items-center gap-3">
          <input
            value={roomInput}
            onChange={(e) => setRoomInput(e.target.value)}
            onKeyDown={(e) => e.key === "Enter" && connectRoom()}
            placeholder="输入 B站直播间房间号（支持短号）"
            className="w-72 rounded-2xl border border-white/10 bg-black/35 px-4 py-2.5 text-sm text-white outline-none focus:border-amber-300/45"
          />
          {snapshot.room_state === "connected" || snapshot.room_state === "connecting" ? (
            <button
              onClick={() => fireflyApi.disconnectRoom()}
              className="inline-flex items-center gap-1.5 rounded-2xl border border-rose-400/35 bg-rose-500/15 px-5 py-2.5 text-sm font-medium text-rose-200 hover:bg-rose-500/25"
            >
              <Unplug className="h-4 w-4" /> 断开连接
            </button>
          ) : (
            <button
              onClick={connectRoom}
              className="inline-flex items-center gap-1.5 rounded-2xl bg-gradient-to-r from-amber-300 to-amber-500 px-5 py-2.5 text-sm font-semibold text-slate-950 hover:from-amber-200"
            >
              <Radio className="h-4 w-4" /> 连接直播间
            </button>
          )}

          <label className="ml-auto flex cursor-pointer items-center gap-2 text-xs text-slate-300">
            <input
              type="checkbox"
              checked={snapshot.config.auto_connect_room}
              onChange={(e) =>
                fireflyApi.updateConfig({
                  ...snapshot.config,
                  auto_connect_room: e.target.checked,
                })
              }
              className="accent-amber-400"
            />
            软件启动时自动重连上次房间
          </label>
        </div>
      </div>

      {/* Multi-Source Accounts */}
      <div className="glass-panel rounded-3xl p-6">
        <div className="mb-4 flex items-center justify-between">
          <div>
            <h2 className="text-base font-bold text-white">音源账号授权（解锁更高音质 / 1080P / 稳定拉流）</h2>
            <p className="mt-0.5 text-xs text-slate-400">
              所有登录凭证仅保存在本机 SQLite 数据库，绝不上传第三方服务器
            </p>
          </div>
          <button
            onClick={refreshAuth}
            className="inline-flex items-center gap-1.5 rounded-xl border border-white/10 bg-white/5 px-3 py-1.5 text-xs text-slate-300 hover:text-white"
          >
            <RefreshCw className="h-3.5 w-3.5" /> 刷新状态
          </button>
        </div>

        <div className="grid grid-cols-1 gap-4 lg:grid-cols-2">
          {statuses
            .filter((s) => s.supports_qr_login || s.supports_cookie)
            .map((st) => (
              <div
                key={st.provider}
                className="rounded-2xl border border-white/10 bg-white/[0.03] p-4"
              >
                <div className="flex items-center justify-between">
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
                  <div className="flex items-center gap-2">
                    {st.supports_qr_login && (
                      <button
                        onClick={() => startQr(st.provider)}
                        className="inline-flex items-center gap-1.5 rounded-xl border border-amber-300/30 bg-amber-400/15 px-3 py-1.5 text-xs font-medium text-amber-200 hover:bg-amber-400/25"
                      >
                        <QrCode className="h-3.5 w-3.5" /> 扫码登录
                      </button>
                    )}
                    {st.logged_in && (
                      <button
                        onClick={async () => {
                          await fireflyApi.logoutProvider(st.provider);
                          refreshAuth();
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
                  <div className="mt-3 flex gap-2">
                    <input
                      type="password"
                      value={cookieInputs[st.provider] ?? ""}
                      onChange={(e) =>
                        setCookieInputs((prev) => ({ ...prev, [st.provider]: e.target.value }))
                      }
                      placeholder={
                        st.provider === "qq"
                          ? "粘贴 QQ 音乐 Cookie（含 uin=...; qm_keyst=...）"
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
                        await fireflyApi.setProviderCookie(st.provider, c);
                        setCookieInputs((prev) => ({ ...prev, [st.provider]: "" }));
                        refreshAuth();
                      }}
                      className="inline-flex items-center gap-1 rounded-xl border border-white/10 bg-white/10 px-3 py-1.5 text-xs text-slate-200 hover:bg-white/15"
                    >
                      <KeyRound className="h-3.5 w-3.5" /> 保存 Cookie
                    </button>
                  </div>
                )}
              </div>
            ))}
        </div>
      </div>

      {/* QR Login Modal */}
      {qrSession && (
        <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/70 backdrop-blur-sm">
          <div className="glass-panel w-80 rounded-3xl p-6 text-center">
            <h3 className="text-base font-bold text-white">手机扫码登录</h3>
            <p className="mt-1 text-xs text-slate-400">
              {qrSession.provider === "netease"
                ? "请打开网易云音乐 App 扫一扫"
                : qrSession.provider === "kugou"
                ? "请打开酷狗音乐 App 扫一扫"
                : "请打开哔哩哔哩 App 扫一扫"}
            </p>
            <div className="mx-auto my-5 inline-flex rounded-2xl bg-white p-3.5 shadow-xl">
              <QRCodeSVG value={qrSession.url} size={184} />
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
  );
};
