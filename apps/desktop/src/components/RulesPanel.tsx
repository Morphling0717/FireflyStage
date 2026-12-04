import React, { useState } from "react";
import {
  Activity,
  ArrowUpCircle,
  Ban,
  Cpu,
  FileText,
  FolderOpen,
  Layers,
  Plus,
  RefreshCw,
  ShieldCheck,
  SlidersHorizontal,
  Trash2,
  Volume2,
} from "lucide-react";
import { fireflyApi } from "../api/bridge";
import {
  getAutoPlayMode,
  providerBadge,
  type AppConfig,
  type AudioBackendKind,
  type AutoPlayMode,
  type BlacklistKind,
  type MpvProbeResult,
  type StageSnapshot,
} from "../types";

interface RulesPanelProps {
  snapshot: StageSnapshot;
  onCheckUpdate?: () => void;
  checkingUpdate?: boolean;
}

export const RulesPanel: React.FC<RulesPanelProps> = ({
  snapshot,
  onCheckUpdate,
  checkingUpdate = false,
}) => {
  const [blKind, setBlKind] = useState<BlacklistKind>("keyword");
  const [blValue, setBlValue] = useState("");
  const [blReason, setBlReason] = useState("");
  const [blExact, setBlExact] = useState(false);
  const [newLocalDir, setNewLocalDir] = useState("");
  const [newPrivUid, setNewPrivUid] = useState("");
  const [mpvProbe, setMpvProbe] = useState<MpvProbeResult | null>(null);
  const [probingMpv, setProbingMpv] = useState(false);

  const cfg = snapshot.config;

  const patchConfig = (next: AppConfig) => {
    fireflyApi.updateConfig(next);
  };

  const handleProbeMpv = async () => {
    setProbingMpv(true);
    try {
      const res = await fireflyApi.probeMpv(cfg.mpv_path);
      setMpvProbe(res);
    } catch (e) {
      setMpvProbe({
        available: false,
        path: cfg.mpv_path,
        message: String(e),
      });
    } finally {
      setProbingMpv(false);
    }
  };

  const addBlacklist = async () => {
    const val = blValue.trim();
    if (!val) return;
    await fireflyApi.addBlacklist(blKind, val, blExact, blReason.trim() || "手动拉黑");
    setBlValue("");
    setBlReason("");
  };

  return (
    <div className="flex h-full flex-col gap-5 overflow-y-auto p-6">
      <div className="grid grid-cols-1 gap-5 xl:grid-cols-12">
        {/* Diange & Video Stage Rules */}
        <div className="glass-panel space-y-5 rounded-3xl p-6 xl:col-span-7">
          <div className="flex items-center gap-2">
            <SlidersHorizontal className="h-4 w-4 text-amber-300" />
            <h2 className="text-base font-bold text-white">点歌 / 点视频规则与防搞事策略</h2>
          </div>

          {/* Commands */}
          <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
            <div>
              <label className="mb-1 block text-xs text-slate-400">点歌指令（| 分隔）</label>
              <input
                value={cfg.diange.song_commands}
                onChange={(e) =>
                  patchConfig({
                    ...cfg,
                    diange: { ...cfg.diange, song_commands: e.target.value },
                  })
                }
                className="w-full rounded-xl border border-white/10 bg-black/35 px-3 py-2 text-xs text-white outline-none focus:border-amber-300/40"
              />
            </div>
            <div>
              <label className="mb-1 block text-xs text-slate-400">BV 点视频出画面指令（| 分隔）</label>
              <input
                value={cfg.diange.video_commands}
                onChange={(e) =>
                  patchConfig({
                    ...cfg,
                    diange: { ...cfg.diange, video_commands: e.target.value },
                  })
                }
                className="w-full rounded-xl border border-white/10 bg-black/35 px-3 py-2 text-xs text-white outline-none focus:border-amber-300/40"
              />
            </div>
            <div>
              <label className="mb-1 block text-xs text-slate-400">切歌 / 投票切歌指令</label>
              <input
                value={cfg.qiege.commands}
                onChange={(e) =>
                  patchConfig({
                    ...cfg,
                    qiege: { ...cfg.qiege, commands: e.target.value },
                  })
                }
                className="w-full rounded-xl border border-white/10 bg-black/35 px-3 py-2 text-xs text-white outline-none focus:border-amber-300/40"
              />
            </div>
            <div>
              <label className="mb-1 block text-xs text-slate-400">视频画面音频输出位置（避免双重回声）</label>
              <select
                value={cfg.video_audio_output}
                onChange={(e) =>
                  patchConfig({
                    ...cfg,
                    video_audio_output: e.target.value as AppConfig["video_audio_output"],
                  })
                }
                className="w-full rounded-xl border border-white/10 bg-[#0d111e] px-3 py-2 text-xs text-white outline-none focus:border-amber-300/40"
              >
                <option value="obs_overlay">OBS 浏览器源出声（推荐直播使用）</option>
                <option value="desktop_preview">桌面端审片窗出声（无 OBS 调试用）</option>
              </select>
            </div>
          </div>

          {/* Numeric Safeguards */}
          <div className="grid grid-cols-2 gap-3 sm:grid-cols-3">
            {[
              {
                label: "单人冷却 (秒)",
                val: cfg.diange.cooldown_secs,
                onChange: (n: number) =>
                  patchConfig({ ...cfg, diange: { ...cfg.diange, cooldown_secs: n } }),
              },
              {
                label: "单人队列上限",
                val: cfg.diange.user_max,
                onChange: (n: number) =>
                  patchConfig({ ...cfg, diange: { ...cfg.diange, user_max: n } }),
              },
              {
                label: "总队列上限",
                val: cfg.diange.queue_max,
                onChange: (n: number) =>
                  patchConfig({ ...cfg, diange: { ...cfg.diange, queue_max: n } }),
              },
              {
                label: "音频最长 (秒)",
                val: cfg.diange.max_audio_duration_secs,
                onChange: (n: number) =>
                  patchConfig({ ...cfg, diange: { ...cfg.diange, max_audio_duration_secs: n } }),
              },
              {
                label: "BV视频最长 (秒)",
                val: cfg.diange.max_video_duration_secs,
                onChange: (n: number) =>
                  patchConfig({ ...cfg, diange: { ...cfg.diange, max_video_duration_secs: n } }),
              },
              {
                label: "投票切歌人数",
                val: cfg.qiege.vote_skip_threshold,
                onChange: (n: number) =>
                  patchConfig({ ...cfg, qiege: { ...cfg.qiege, vote_skip_threshold: n } }),
              },
            ].map((field) => (
              <div key={field.label}>
                <label className="mb-1 block text-xs text-slate-400">{field.label}</label>
                <input
                  type="number"
                  min={0}
                  value={field.val}
                  onChange={(e) => field.onChange(Math.max(0, Number(e.target.value)))}
                  className="w-full rounded-xl border border-white/10 bg-black/35 px-3 py-2 font-mono text-xs text-white outline-none focus:border-amber-300/40"
                />
              </div>
            ))}
          </div>

          {/* 3-Way Request Auto-Play Mode */}
          <div>
            <label className="mb-1.5 block text-xs text-slate-400">观众点播自动播放策略</label>
            <select
              value={getAutoPlayMode(cfg.diange)}
              onChange={(e) => {
                const mode = e.target.value as AutoPlayMode;
                patchConfig({
                  ...cfg,
                  diange: {
                    ...cfg.diange,
                    auto_play_mode: mode,
                    manual_only_mode: mode === "manual_all",
                  },
                });
              }}
              className="w-full rounded-xl border border-white/10 bg-[#0d111e] px-3 py-2 text-xs text-white outline-none focus:border-amber-300/40"
            >
              <option value="auto_all">全部自动播放（歌曲与视频均按队列连续播放）</option>
              <option value="audio_only_auto">
                仅歌曲自动播放 · 视频暂存待看（自动略过视频留在点歌台，等主播点击再看）
              </option>
              <option value="manual_all">
                全部不自动播放（仅入队：点击歌曲复制歌名自搜 / 点击 BV 直跳浏览器）
              </option>
            </select>
          </div>

          {/* Toggles */}
          <div className="grid grid-cols-1 gap-2.5 text-xs sm:grid-cols-2">
            {[
              {
                label: "舰长/大航海点播自动插队",
                checked: cfg.diange.guard_priority_insert,
                onChange: (v: boolean) =>
                  patchConfig({ ...cfg, diange: { ...cfg.diange, guard_priority_insert: v } }),
              },
              {
                label: "发「点歌 BV...」也默认出视频画面",
                checked: cfg.diange.default_bv_video_mode,
                onChange: (v: boolean) =>
                  patchConfig({ ...cfg, diange: { ...cfg.diange, default_bv_video_mode: v } }),
              },
              {
                label: "有人点歌时立即跳过空闲 BGM",
                checked: cfg.diange.skip_idle_on_request,
                onChange: (v: boolean) =>
                  patchConfig({ ...cfg, diange: { ...cfg.diange, skip_idle_on_request: v } }),
              },
              {
                label: "队列去重（禁止重复点同一首歌）",
                checked: cfg.diange.dedupe_in_queue,
                onChange: (v: boolean) =>
                  patchConfig({ ...cfg, diange: { ...cfg.diange, dedupe_in_queue: v } }),
              },
              {
                label: "允许所有观众点歌（关闭则仅限舰长/粉丝牌）",
                checked: cfg.diange.allow_everyone,
                onChange: (v: boolean) =>
                  patchConfig({ ...cfg, diange: { ...cfg.diange, allow_everyone: v } }),
              },
              {
                label: "播放失败时自动切下一首",
                checked: cfg.play_next_on_error,
                onChange: (v: boolean) => patchConfig({ ...cfg, play_next_on_error: v }),
              },
              {
                label: "开播检测到实际时长超限立即跳过",
                checked: cfg.diange.skip_on_play_exceed,
                onChange: (v: boolean) =>
                  patchConfig({ ...cfg, diange: { ...cfg.diange, skip_on_play_exceed: v } }),
              },
              {
                label: "播中到达上限时长自动强切 (SkipOnReach)",
                checked: cfg.diange.skip_on_reach_exceed,
                onChange: (v: boolean) =>
                  patchConfig({ ...cfg, diange: { ...cfg.diange, skip_on_reach_exceed: v } }),
              },
              {
                label: "允许大航海（舰长/提督/总督）点歌",
                checked: cfg.diange.allow_guard,
                onChange: (v: boolean) =>
                  patchConfig({ ...cfg, diange: { ...cfg.diange, allow_guard: v } }),
              },
              {
                label: "允许房管点歌",
                checked: cfg.diange.allow_admin,
                onChange: (v: boolean) =>
                  patchConfig({ ...cfg, diange: { ...cfg.diange, allow_admin: v } }),
              },
            ].map((t) => (
              <label
                key={t.label}
                className="flex cursor-pointer items-center justify-between rounded-xl border border-white/10 bg-white/[0.03] px-3 py-2.5 text-slate-200"
              >
                <span>{t.label}</span>
                <input
                  type="checkbox"
                  checked={t.checked}
                  onChange={(e) => t.onChange(e.target.checked)}
                  className="accent-amber-400"
                />
              </label>
            ))}
          </div>

          {/* Fan Medal Gate */}
          <div className="grid grid-cols-1 gap-3 rounded-2xl border border-white/[0.07] bg-white/[0.025] p-3.5 sm:grid-cols-2">
            <div>
              <label className="mb-1 block text-xs text-slate-400">粉丝牌门禁名称（关闭所有人点歌时生效）</label>
              <input
                value={cfg.diange.medal_name}
                onChange={(e) =>
                  patchConfig({ ...cfg, diange: { ...cfg.diange, medal_name: e.target.value } })
                }
                placeholder="例如：萤火（留空表示不限粉丝牌）"
                className="w-full rounded-xl border border-white/10 bg-black/35 px-3 py-2 text-xs text-white outline-none focus:border-amber-300/40"
              />
            </div>
            <div>
              <label className="mb-1 block text-xs text-slate-400">粉丝牌最低等级要求</label>
              <input
                type="number"
                min={0}
                max={40}
                value={cfg.diange.medal_min_level}
                onChange={(e) =>
                  patchConfig({
                    ...cfg,
                    diange: { ...cfg.diange, medal_min_level: Math.max(0, Number(e.target.value)) },
                  })
                }
                className="w-full rounded-xl border border-white/10 bg-black/35 px-3 py-2 font-mono text-xs text-white outline-none focus:border-amber-300/40"
              />
            </div>
          </div>
        </div>

        {/* Blacklist Manager */}
        <div className="glass-panel flex flex-col rounded-3xl p-6 xl:col-span-5">
          <div className="mb-4 flex items-center gap-2">
            <ShieldCheck className="h-4 w-4 text-rose-400" />
            <h2 className="text-base font-bold text-white">黑名单管理 ({snapshot.blacklist.length})</h2>
          </div>

          <div className="space-y-2.5 rounded-2xl border border-white/10 bg-white/[0.03] p-3.5">
            <div className="flex gap-2">
              <select
                value={blKind}
                onChange={(e) => setBlKind(e.target.value as BlacklistKind)}
                className="rounded-xl border border-white/10 bg-[#0d111e] px-2.5 py-2 text-xs text-white outline-none"
              >
                <option value="keyword">关键词</option>
                <option value="title">歌名</option>
                <option value="bvid">BV号</option>
                <option value="user_uid">用户 UID</option>
              </select>
              <input
                value={blValue}
                onChange={(e) => setBlValue(e.target.value)}
                onKeyDown={(e) => e.key === "Enter" && addBlacklist()}
                placeholder="输入屏蔽值..."
                className="min-w-0 flex-1 rounded-xl border border-white/10 bg-black/35 px-3 py-2 text-xs text-white outline-none focus:border-rose-400/40"
              />
            </div>
            <div className="flex items-center gap-2">
              <input
                value={blReason}
                onChange={(e) => setBlReason(e.target.value)}
                placeholder="备注原因（可选）"
                className="min-w-0 flex-1 rounded-xl border border-white/10 bg-black/35 px-3 py-1.5 text-xs text-white outline-none"
              />
              <label className="flex cursor-pointer items-center gap-1 text-xs text-slate-400">
                <input
                  type="checkbox"
                  checked={blExact}
                  onChange={(e) => setBlExact(e.target.checked)}
                  className="accent-rose-400"
                />
                精确匹配
              </label>
              <button
                onClick={addBlacklist}
                className="inline-flex items-center gap-1 rounded-xl bg-rose-500/80 px-3.5 py-1.5 text-xs font-semibold text-white hover:bg-rose-500"
              >
                <Plus className="h-3.5 w-3.5" /> 添加
              </button>
            </div>
          </div>

          <div className="mt-4 flex-1 space-y-2 overflow-y-auto">
            {snapshot.blacklist.length === 0 ? (
              <div className="flex h-40 flex-col items-center justify-center text-xs text-slate-500">
                <Ban className="mb-2 h-7 w-7 opacity-40" />
                黑名单为空
              </div>
            ) : (
              snapshot.blacklist.map((entry) => (
                <div
                  key={entry.id}
                  className="flex items-center justify-between gap-2 rounded-xl border border-white/[0.06] bg-white/[0.03] px-3 py-2 text-xs"
                >
                  <div className="min-w-0">
                    <div className="flex items-center gap-1.5">
                      <span className="rounded bg-rose-500/20 px-1.5 py-0.5 text-[10px] text-rose-200">
                        {entry.kind}
                      </span>
                      <span className="truncate font-medium text-white">{entry.value}</span>
                    </div>
                    {entry.reason && (
                      <div className="mt-0.5 truncate text-[11px] text-slate-400">{entry.reason}</div>
                    )}
                  </div>
                  <button
                    onClick={() => fireflyApi.removeBlacklist(entry.id)}
                    className="rounded-lg p-1.5 text-slate-400 hover:bg-rose-500/15 hover:text-rose-300"
                  >
                    <Trash2 className="h-3.5 w-3.5" />
                  </button>
                </div>
              ))
            )}
          </div>
        </div>
      </div>

      {/* Disclosed Privileged UIDs Whitelist & Transparency Notice */}
      <div className="glass-panel rounded-3xl border border-amber-400/25 p-6">
        <div className="flex flex-wrap items-start justify-between gap-3">
          <div>
            <div className="flex items-center gap-2">
              <ShieldCheck className="h-4 w-4 text-amber-300" />
              <h2 className="text-base font-bold text-white">特权账号白名单与透明告知声明</h2>
              <span className="rounded-full border border-amber-400/35 bg-amber-400/15 px-2 py-0.5 text-[10px] font-medium text-amber-200">
                已启用 {(cfg.privileged_uids ?? []).length} 个
              </span>
            </div>
            <p className="mt-1.5 text-xs leading-relaxed text-slate-300">
              <span className="font-semibold text-amber-200">【功能告知】</span>
              为便于作者在各直播间进行实机抽查与全功能测试，本软件默认将开发者 B站账号{" "}
              <code className="rounded bg-amber-400/15 px-1.5 py-0.5 font-mono text-amber-200">
                UID: 8628183
              </code>{" "}
              列入特权账号白名单。名单内的账号在发送弹幕时默认拥有本机点歌机的全部权益与指令权限，包括：
              <strong className="text-white">
                无视点歌门禁/冷却/单人上限/时长限制、最高优先级（主播级）队列插队、直接切歌、以及房管级弹幕调音量
              </strong>
              。
            </p>
            <p className="mt-1 text-[11px] text-slate-400">
              安全边界与自主权：该机制仅在本机 FireflyStage 点歌规则引擎内生效，绝不修改 B站账号或系统设置；你可以随时在下方查看、删除默认 UID、清空全部或添加你信任的测试号/房管 UID。
            </p>
          </div>
          <div className="flex shrink-0 items-center gap-2">
            {!(cfg.privileged_uids ?? []).includes("8628183") && (
              <button
                onClick={() =>
                  patchConfig({
                    ...cfg,
                    privileged_uids: Array.from(new Set(["8628183", ...(cfg.privileged_uids ?? [])])),
                  })
                }
                className="rounded-xl border border-amber-300/35 bg-amber-400/15 px-3 py-1.5 text-xs text-amber-200 hover:bg-amber-400/25"
              >
                恢复默认 (8628183)
              </button>
            )}
            {(cfg.privileged_uids ?? []).length > 0 && (
              <button
                onClick={() =>
                  patchConfig({
                    ...cfg,
                    privileged_uids: [],
                    privilege_notice_acknowledged: true,
                  })
                }
                className="rounded-xl border border-rose-400/30 bg-rose-500/10 px-3 py-1.5 text-xs text-rose-200 hover:bg-rose-500/20"
              >
                清空全部
              </button>
            )}
          </div>
        </div>

        <div className="mt-4 flex flex-wrap items-center gap-2">
          <input
            value={newPrivUid}
            onChange={(e) => setNewPrivUid(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Enter") {
                const uid = newPrivUid.trim();
                if (!uid || !/^\d+$/.test(uid)) return;
                patchConfig({
                  ...cfg,
                  privileged_uids: Array.from(new Set([...(cfg.privileged_uids ?? []), uid])),
                });
                setNewPrivUid("");
              }
            }}
            placeholder="输入 B站数字 UID（如 8628183）..."
            className="w-64 rounded-xl border border-white/10 bg-black/35 px-3 py-2 font-mono text-xs text-white outline-none focus:border-amber-300/40"
          />
          <button
            onClick={() => {
              const uid = newPrivUid.trim();
              if (!uid || !/^\d+$/.test(uid)) return;
              patchConfig({
                ...cfg,
                privileged_uids: Array.from(new Set([...(cfg.privileged_uids ?? []), uid])),
              });
              setNewPrivUid("");
            }}
            className="inline-flex items-center gap-1 rounded-xl bg-amber-400/20 px-3.5 py-2 text-xs font-semibold text-amber-200 hover:bg-amber-400/30"
          >
            <Plus className="h-3.5 w-3.5" /> 添加特权 UID
          </button>
        </div>

        <div className="mt-3 flex flex-wrap gap-2">
          {(cfg.privileged_uids ?? []).length === 0 ? (
            <span className="text-xs text-slate-500">当前无特权 UID，所有观众均严格遵循上方普通规则。</span>
          ) : (
            (cfg.privileged_uids ?? []).map((uid) => (
              <div
                key={uid}
                className="inline-flex items-center gap-2 rounded-xl border border-amber-300/30 bg-amber-400/10 px-3 py-1.5 text-xs text-amber-100"
              >
                <span className="font-mono font-semibold">UID: {uid}</span>
                {uid === "8628183" && (
                  <span className="rounded bg-amber-400/20 px-1.5 py-0.5 text-[10px] text-amber-200">
                    默认 · 开发者实机测试号
                  </span>
                )}
                <button
                  onClick={() =>
                    patchConfig({
                      ...cfg,
                      privileged_uids: (cfg.privileged_uids ?? []).filter((u) => u !== uid),
                    })
                  }
                  title={`移除 UID ${uid}`}
                  className="rounded p-0.5 text-amber-200/70 hover:bg-rose-500/25 hover:text-rose-200"
                >
                  <Trash2 className="h-3.5 w-3.5" />
                </button>
              </div>
            ))
          )}
        </div>
      </div>

      {/* Multi-Source Priority & Shortcut Commands Table (All 9 miaosic providers) */}
      <div className="glass-panel rounded-3xl p-6">
        <div className="mb-3 flex flex-wrap items-center justify-between gap-2">
          <div className="flex items-center gap-2">
            <Layers className="h-4 w-4 text-amber-300" />
            <h2 className="text-base font-bold text-white">多音源点歌指令与优先级（全 9 源）</h2>
          </div>
          <span className="text-xs text-slate-400">
            勾选表示参与「点歌」自动顺位回退搜索；取消勾选时仍可通过专属指令（如「点伴奏」）定向点播
          </span>
        </div>

        <div className="grid grid-cols-1 gap-2.5 md:grid-cols-2 xl:grid-cols-3">
          {Object.entries(cfg.diange.sources)
            .sort(([, a], [, b]) => a.priority - b.priority)
            .map(([sourceKey, rule]) => {
              const badge = providerBadge(sourceKey);
              const updateRule = (patch: Partial<typeof rule>) => {
                patchConfig({
                  ...cfg,
                  diange: {
                    ...cfg.diange,
                    sources: {
                      ...cfg.diange.sources,
                      [sourceKey]: { ...rule, ...patch },
                    },
                  },
                });
              };
              return (
                <div
                  key={sourceKey}
                  className="flex items-center gap-2.5 rounded-2xl border border-white/[0.08] bg-white/[0.03] px-3.5 py-2.5"
                >
                  <input
                    type="checkbox"
                    checked={rule.enable}
                    onChange={(e) => updateRule({ enable: e.target.checked })}
                    className="accent-amber-400"
                    title="是否参与通用「点歌」默认搜索队列"
                  />
                  <span className={`shrink-0 rounded-md border px-2 py-0.5 text-[11px] font-medium ${badge.color}`}>
                    {badge.label}
                  </span>
                  <input
                    value={rule.command}
                    onChange={(e) => updateRule({ command: e.target.value })}
                    placeholder="专属指令"
                    className="min-w-0 flex-1 rounded-lg border border-white/10 bg-black/35 px-2.5 py-1 text-xs text-white outline-none focus:border-amber-300/40"
                  />
                  <div className="flex shrink-0 items-center gap-1 text-[11px] text-slate-400">
                    <span>顺位</span>
                    <input
                      type="number"
                      min={1}
                      max={99}
                      value={rule.priority}
                      onChange={(e) => updateRule({ priority: Math.max(1, Number(e.target.value)) })}
                      className="w-12 rounded-lg border border-white/10 bg-black/35 px-2 py-1 text-center font-mono text-xs text-amber-300 outline-none"
                    />
                  </div>
                </div>
              );
            })}
        </div>
      </div>

      {/* Bottom Row: Danmaku Volume (Yinliang) + Local Music Dirs + OBS TextInfo */}
      <div className="grid grid-cols-1 gap-5 xl:grid-cols-3">
        {/* Yinliang Danmaku Volume Plugin */}
        <div className="glass-panel space-y-3.5 rounded-3xl p-5">
          <div className="flex items-center justify-between">
            <div className="flex items-center gap-2">
              <Volume2 className="h-4 w-4 text-amber-300" />
              <h3 className="text-sm font-bold text-white">弹幕调音量插件</h3>
            </div>
            <input
              type="checkbox"
              checked={cfg.yinliang.enabled}
              onChange={(e) =>
                patchConfig({ ...cfg, yinliang: { ...cfg.yinliang, enabled: e.target.checked } })
              }
              className="accent-amber-400"
            />
          </div>

          <div className="flex gap-3 text-xs text-slate-300">
            <label className="flex cursor-pointer items-center gap-1.5">
              <input
                type="checkbox"
                checked={cfg.yinliang.allow_admin}
                onChange={(e) =>
                  patchConfig({
                    ...cfg,
                    yinliang: { ...cfg.yinliang, allow_admin: e.target.checked },
                  })
                }
                className="accent-amber-400"
              />
              允许房管
            </label>
            <label className="flex cursor-pointer items-center gap-1.5">
              <input
                type="checkbox"
                checked={cfg.yinliang.allow_guard}
                onChange={(e) =>
                  patchConfig({
                    ...cfg,
                    yinliang: { ...cfg.yinliang, allow_guard: e.target.checked },
                  })
                }
                className="accent-amber-400"
              />
              允许舰长
            </label>
          </div>

          <div className="space-y-2 text-xs">
            <div>
              <label className="mb-1 block text-slate-400">调大指令</label>
              <input
                value={cfg.yinliang.volume_up_cmd}
                onChange={(e) =>
                  patchConfig({
                    ...cfg,
                    yinliang: { ...cfg.yinliang, volume_up_cmd: e.target.value },
                  })
                }
                className="w-full rounded-xl border border-white/10 bg-black/35 px-3 py-1.5 text-white outline-none"
              />
            </div>
            <div>
              <label className="mb-1 block text-slate-400">调小指令</label>
              <input
                value={cfg.yinliang.volume_down_cmd}
                onChange={(e) =>
                  patchConfig({
                    ...cfg,
                    yinliang: { ...cfg.yinliang, volume_down_cmd: e.target.value },
                  })
                }
                className="w-full rounded-xl border border-white/10 bg-black/35 px-3 py-1.5 text-white outline-none"
              />
            </div>
            <div className="grid grid-cols-2 gap-2">
              <div>
                <label className="mb-1 block text-slate-400">设值指令 (如 音量 60)</label>
                <input
                  value={cfg.yinliang.volume_set_cmd}
                  onChange={(e) =>
                    patchConfig({
                      ...cfg,
                      yinliang: { ...cfg.yinliang, volume_set_cmd: e.target.value },
                    })
                  }
                  className="w-full rounded-xl border border-white/10 bg-black/35 px-3 py-1.5 text-white outline-none"
                />
              </div>
              <div>
                <label className="mb-1 block text-slate-400">单次步进 (%)</label>
                <input
                  type="number"
                  min={1}
                  max={50}
                  value={Math.round(cfg.yinliang.step * 100)}
                  onChange={(e) =>
                    patchConfig({
                      ...cfg,
                      yinliang: {
                        ...cfg.yinliang,
                        step: Math.max(1, Math.min(50, Number(e.target.value))) / 100,
                      },
                    })
                  }
                  className="w-full rounded-xl border border-white/10 bg-black/35 px-3 py-1.5 font-mono text-white outline-none"
                />
              </div>
            </div>
          </div>
        </div>

        {/* Local Music Directories */}
        <div className="glass-panel flex flex-col justify-between space-y-3.5 rounded-3xl p-5">
          <div>
            <div className="mb-3 flex items-center justify-between">
              <div className="flex items-center gap-2">
                <FolderOpen className="h-4 w-4 text-amber-300" />
                <h3 className="text-sm font-bold text-white">本地曲库目录</h3>
              </div>
              <button
                onClick={() => fireflyApi.rescanLocalLibrary()}
                className="inline-flex items-center gap-1 rounded-lg border border-white/10 bg-white/5 px-2.5 py-1 text-[11px] text-slate-300 hover:text-amber-200"
              >
                <RefreshCw className="h-3 w-3" /> 重新扫描
              </button>
            </div>

            <div className="flex gap-2">
              <input
                value={newLocalDir}
                onChange={(e) => setNewLocalDir(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key === "Enter" && newLocalDir.trim()) {
                    const dir = newLocalDir.trim();
                    if (!cfg.local_music_dirs.includes(dir)) {
                      patchConfig({ ...cfg, local_music_dirs: [...cfg.local_music_dirs, dir] });
                    }
                    setNewLocalDir("");
                  }
                }}
                placeholder="输入本地音乐文件夹路径（如 D:\Music）"
                className="min-w-0 flex-1 rounded-xl border border-white/10 bg-black/35 px-3 py-1.5 text-xs text-white outline-none"
              />
              <button
                onClick={() => {
                  const dir = newLocalDir.trim();
                  if (!dir) return;
                  if (!cfg.local_music_dirs.includes(dir)) {
                    patchConfig({ ...cfg, local_music_dirs: [...cfg.local_music_dirs, dir] });
                  }
                  setNewLocalDir("");
                }}
                className="rounded-xl bg-amber-400/20 border border-amber-300/30 px-3 py-1.5 text-xs text-amber-200 hover:bg-amber-400/30"
              >
                添加
              </button>
            </div>

            <div className="mt-3 space-y-1.5">
              {cfg.local_music_dirs.length === 0 ? (
                <div className="py-6 text-center text-xs text-slate-500">
                  暂未添加本地目录（支持 MP3 / FLAC / M4A / WAV / OGG 及同名 .lrc 歌词）
                </div>
              ) : (
                cfg.local_music_dirs.map((dir) => (
                  <div
                    key={dir}
                    className="flex items-center justify-between gap-2 rounded-xl border border-white/[0.06] bg-white/[0.03] px-3 py-1.5 text-xs"
                  >
                    <span className="truncate font-mono text-slate-200">{dir}</span>
                    <button
                      onClick={() =>
                        patchConfig({
                          ...cfg,
                          local_music_dirs: cfg.local_music_dirs.filter((d) => d !== dir),
                        })
                      }
                      className="text-slate-500 hover:text-rose-300"
                    >
                      <Trash2 className="h-3.5 w-3.5" />
                    </button>
                  </div>
                ))
              )}
            </div>
          </div>
        </div>

        {/* OBS Legacy TextInfo Files */}
        <div className="glass-panel space-y-3.5 rounded-3xl p-5">
          <div className="flex items-center justify-between">
            <div className="flex items-center gap-2">
              <FileText className="h-4 w-4 text-sky-300" />
              <h3 className="text-sm font-bold text-white">OBS 文本源导出 (TextInfo)</h3>
            </div>
            <input
              type="checkbox"
              checked={cfg.textinfo.enabled}
              onChange={(e) =>
                patchConfig({ ...cfg, textinfo: { ...cfg.textinfo, enabled: e.target.checked } })
              }
              className="accent-amber-400"
            />
          </div>

          <div className="space-y-2 text-xs">
            <div>
              <label className="mb-1 block text-slate-400">输出目录（生成 current.txt 与 playlist.txt）</label>
              <input
                value={cfg.textinfo.output_dir}
                onChange={(e) =>
                  patchConfig({
                    ...cfg,
                    textinfo: { ...cfg.textinfo, output_dir: e.target.value },
                  })
                }
                placeholder="例如：D:\OBS\FireflyText"
                className="w-full rounded-xl border border-white/10 bg-black/35 px-3 py-1.5 text-white outline-none"
              />
            </div>
            <div>
              <label className="mb-1 block text-slate-400">当前播放模板</label>
              <input
                value={cfg.textinfo.current_template}
                onChange={(e) =>
                  patchConfig({
                    ...cfg,
                    textinfo: { ...cfg.textinfo, current_template: e.target.value },
                  })
                }
                className="w-full rounded-xl border border-white/10 bg-black/35 px-3 py-1.5 text-white outline-none"
              />
            </div>
            <div>
              <label className="mb-1 block text-slate-400">队列行模板（支持 {"{index} {title} {artist} {user} {provider}"}）</label>
              <input
                value={cfg.textinfo.playlist_template}
                onChange={(e) =>
                  patchConfig({
                    ...cfg,
                    textinfo: { ...cfg.textinfo, playlist_template: e.target.value },
                  })
                }
                className="w-full rounded-xl border border-white/10 bg-black/35 px-3 py-1.5 text-white outline-none"
              />
            </div>
          </div>
        </div>
      </div>

      {/* Audio Engine (Native Rodio vs mpv IPC), EBU R128 Loudness & Desktop Integration */}
      <div className="grid grid-cols-1 gap-5 xl:grid-cols-12">
        {/* Audio Backend & mpv IPC */}
        <div className="glass-panel space-y-4 rounded-3xl p-6 xl:col-span-5">
          <div className="flex items-center justify-between">
            <div className="flex items-center gap-2">
              <Cpu className="h-4 w-4 text-sky-400" />
              <h3 className="text-sm font-bold text-white">音频播放内核（原生 / mpv IPC）</h3>
            </div>
            <span className="rounded-full border border-sky-400/30 bg-sky-400/15 px-2.5 py-0.5 font-mono text-[11px] text-sky-200">
              当前：{snapshot.active_audio_backend === "mpv_ipc" ? "mpv IPC" : "Rust 原生"}
            </span>
          </div>

          <div className="grid grid-cols-2 gap-2.5 text-xs">
            {(
              [
                {
                  id: "native_rodio" as AudioBackendKind,
                  title: "Rust 原生内核",
                  desc: "零外部依赖 · rodio + symphonia",
                },
                {
                  id: "mpv_ipc" as AudioBackendKind,
                  title: "外部 mpv IPC",
                  desc: "Named Pipe · FFmpeg loudnorm",
                },
              ] as const
            ).map((opt) => (
              <button
                key={opt.id}
                onClick={() => patchConfig({ ...cfg, audio_backend: opt.id })}
                className={`rounded-2xl border p-3 text-left transition-all ${
                  cfg.audio_backend === opt.id
                    ? "border-amber-300/45 bg-amber-400/15 text-white"
                    : "border-white/10 bg-white/[0.03] text-slate-300 hover:bg-white/[0.06]"
                }`}
              >
                <div className="font-semibold">{opt.title}</div>
                <div className="mt-0.5 text-[11px] text-slate-400">{opt.desc}</div>
              </button>
            ))}
          </div>

          <div className="space-y-2.5 text-xs">
            <div>
              <label className="mb-1 block text-slate-400">mpv 可执行文件路径（默认 PATH 中的 mpv）</label>
              <div className="flex gap-2">
                <input
                  value={cfg.mpv_path}
                  onChange={(e) => patchConfig({ ...cfg, mpv_path: e.target.value })}
                  placeholder="例如：mpv 或 C:\Tools\mpv\mpv.exe"
                  className="min-w-0 flex-1 rounded-xl border border-white/10 bg-black/35 px-3 py-1.5 font-mono text-white outline-none focus:border-sky-400/40"
                />
                <button
                  onClick={handleProbeMpv}
                  disabled={probingMpv}
                  className="shrink-0 rounded-xl border border-sky-400/35 bg-sky-400/15 px-3 py-1.5 text-xs font-medium text-sky-200 hover:bg-sky-400/25"
                >
                  {probingMpv ? "检测中..." : "检测 mpv"}
                </button>
              </div>
              {mpvProbe && (
                <div
                  className={`mt-1.5 rounded-xl border px-2.5 py-1.5 text-[11px] ${
                    mpvProbe.available
                      ? "border-emerald-400/30 bg-emerald-500/10 text-emerald-200"
                      : "border-rose-400/30 bg-rose-500/10 text-rose-200"
                  }`}
                >
                  {mpvProbe.message}
                </div>
              )}
            </div>
            <div>
              <label className="mb-1 block text-slate-400">mpv 附加启动参数（可选，空格分隔）</label>
              <input
                value={cfg.mpv_extra_args}
                onChange={(e) => patchConfig({ ...cfg, mpv_extra_args: e.target.value })}
                placeholder="例如：--cache=yes --demuxer-max-bytes=32M"
                className="w-full rounded-xl border border-white/10 bg-black/35 px-3 py-1.5 font-mono text-white outline-none"
              />
            </div>
          </div>
        </div>

        {/* EBU R128 Loudness Normalization */}
        <div className="glass-panel space-y-4 rounded-3xl p-6 xl:col-span-4">
          <div className="flex items-center justify-between">
            <div className="flex items-center gap-2">
              <Activity className="h-4 w-4 text-emerald-400" />
              <h3 className="text-sm font-bold text-white">EBU R128 响度均衡</h3>
            </div>
            <label className="flex cursor-pointer items-center gap-1.5 text-xs text-slate-300">
              <input
                type="checkbox"
                checked={cfg.loudness.enabled}
                onChange={(e) =>
                  patchConfig({
                    ...cfg,
                    loudness: { ...cfg.loudness, enabled: e.target.checked },
                  })
                }
                className="accent-emerald-400"
              />
              启用
            </label>
          </div>
          <p className="text-xs text-slate-400">
            按 ITU-R BS.1770-4 标准自动测算每首歌的综合响度并带防削波峰值保护，避免不同平台歌曲音量忽大忽小。
          </p>

          <div className="space-y-3 text-xs">
            <div>
              <div className="mb-1 flex justify-between text-slate-300">
                <span>目标响度（推荐流媒体 -14 LUFS）</span>
                <span className="font-mono text-emerald-300">
                  {cfg.loudness.target_lufs.toFixed(1)} LUFS
                </span>
              </div>
              <input
                type="range"
                min={-23}
                max={-9}
                step={0.5}
                value={cfg.loudness.target_lufs}
                onChange={(e) =>
                  patchConfig({
                    ...cfg,
                    loudness: { ...cfg.loudness, target_lufs: Number(e.target.value) },
                  })
                }
                className="w-full accent-emerald-400"
              />
            </div>

            <div className="grid grid-cols-2 gap-3">
              <div>
                <div className="mb-1 flex justify-between text-slate-300">
                  <span>最大增益上限</span>
                  <span className="font-mono text-amber-300">+{cfg.loudness.max_gain_db.toFixed(0)} dB</span>
                </div>
                <input
                  type="range"
                  min={0}
                  max={12}
                  step={1}
                  value={cfg.loudness.max_gain_db}
                  onChange={(e) =>
                    patchConfig({
                      ...cfg,
                      loudness: { ...cfg.loudness, max_gain_db: Number(e.target.value) },
                    })
                  }
                  className="w-full accent-amber-400"
                />
              </div>
              <div>
                <div className="mb-1 flex justify-between text-slate-300">
                  <span>最大衰减下限</span>
                  <span className="font-mono text-sky-300">{cfg.loudness.min_gain_db.toFixed(0)} dB</span>
                </div>
                <input
                  type="range"
                  min={-18}
                  max={-3}
                  step={1}
                  value={cfg.loudness.min_gain_db}
                  onChange={(e) =>
                    patchConfig({
                      ...cfg,
                      loudness: { ...cfg.loudness, min_gain_db: Number(e.target.value) },
                    })
                  }
                  className="w-full accent-sky-400"
                />
              </div>
            </div>
          </div>
        </div>

        {/* Windows Desktop Ecosystem (SMTC + Auto Update) */}
        <div className="glass-panel flex flex-col justify-between space-y-4 rounded-3xl p-6 xl:col-span-3">
          <div className="space-y-3">
            <div className="flex items-center gap-2">
              <ArrowUpCircle className="h-4 w-4 text-amber-300" />
              <h3 className="text-sm font-bold text-white">桌面生态与更新</h3>
            </div>

            <label className="flex cursor-pointer items-center justify-between rounded-xl border border-white/10 bg-white/[0.03] px-3 py-2.5 text-xs text-slate-200">
              <div>
                <div className="font-medium">Windows SMTC 媒体控制</div>
                <div className="text-[11px] text-slate-400">支持键盘多媒体键与系统音控弹窗</div>
              </div>
              <input
                type="checkbox"
                checked={cfg.smtc_enabled}
                onChange={(e) => patchConfig({ ...cfg, smtc_enabled: e.target.checked })}
                className="accent-amber-400"
              />
            </label>

            <label className="flex cursor-pointer items-center justify-between rounded-xl border border-white/10 bg-white/[0.03] px-3 py-2.5 text-xs text-slate-200">
              <div>
                <div className="font-medium">启动自动检查更新</div>
                <div className="text-[11px] text-slate-400">静默查询 GitHub Release</div>
              </div>
              <input
                type="checkbox"
                checked={cfg.auto_check_updates}
                onChange={(e) => patchConfig({ ...cfg, auto_check_updates: e.target.checked })}
                className="accent-amber-400"
              />
            </label>
          </div>

          <button
            onClick={onCheckUpdate}
            disabled={checkingUpdate || !onCheckUpdate}
            className="inline-flex w-full items-center justify-center gap-1.5 rounded-xl border border-amber-300/35 bg-amber-400/15 py-2 text-xs font-medium text-amber-200 hover:bg-amber-400/25 disabled:opacity-60"
          >
            <ArrowUpCircle className={`h-3.5 w-3.5 ${checkingUpdate ? "animate-spin" : ""}`} />
            {checkingUpdate ? "正在检查 GitHub Release..." : "立即检查新版本"}
          </button>
        </div>
      </div>
    </div>
  );
};
