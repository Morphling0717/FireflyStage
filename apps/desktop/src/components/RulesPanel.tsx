import React, { useEffect, useRef, useState } from "react";
import {
  Activity,
  ArrowUpCircle,
  Ban,
  Cpu,
  Download,
  FileText,
  FolderOpen,
  Layers,
  Plus,
  RefreshCw,
  ShieldCheck,
  SlidersHorizontal,
  Trash2,
  Upload,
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
  type FireflyBackupBundle,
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
  const [blError, setBlError] = useState<string | null>(null);
  const [newLocalDir, setNewLocalDir] = useState("");
  const [mpvPathDraft, setMpvPathDraft] = useState(snapshot.config.mpv_path);
  const [mpvArgsDraft, setMpvArgsDraft] = useState(snapshot.config.mpv_extra_args);
  const [priorityDrafts, setPriorityDrafts] = useState<Record<string, string>>({});
  const [mpvProbe, setMpvProbe] = useState<MpvProbeResult | null>(null);
  const [probingMpv, setProbingMpv] = useState(false);
  const [backupNotice, setBackupNotice] = useState<{ ok: boolean; msg: string } | null>(null);
  const [backupBusy, setBackupBusy] = useState(false);
  const restoreInputRef = useRef<HTMLInputElement | null>(null);

  useEffect(() => {
    setMpvPathDraft(snapshot.config.mpv_path);
  }, [snapshot.config.mpv_path]);

  useEffect(() => {
    setMpvArgsDraft(snapshot.config.mpv_extra_args);
  }, [snapshot.config.mpv_extra_args]);

  const parseSafeNonNegInt = (raw: string): number | null => {
    const n = Number(raw);
    if (!Number.isFinite(n)) return null;
    return Math.max(0, Math.round(n));
  };

  const handleExportBackup = async () => {
    setBackupBusy(true);
    setBackupNotice(null);
    try {
      const bundle = await fireflyApi.exportBackup();
      const json = JSON.stringify(bundle, null, 2);
      const blob = new Blob([json], { type: "application/json;charset=utf-8" });
      const url = URL.createObjectURL(blob);
      const a = document.createElement("a");
      const dateTag = new Date().toISOString().slice(0, 10);
      a.href = url;
      a.download = `FireflyStage-backup-${dateTag}.json`;
      document.body.appendChild(a);
      a.click();
      document.body.removeChild(a);
      window.setTimeout(() => URL.revokeObjectURL(url), 1000);
      setBackupNotice({
        ok: true,
        msg: `已导出备份（${bundle.saved_playlists.length} 个歌单，${bundle.blacklist.length} 条黑名单，不含账号 Cookie）`,
      });
    } catch (e) {
      setBackupNotice({ ok: false, msg: `导出失败：${String(e)}` });
    } finally {
      setBackupBusy(false);
    }
  };

  const handleRestoreFile = async (e: React.ChangeEvent<HTMLInputElement>) => {
    const file = e.target.files?.[0];
    e.target.value = "";
    if (!file) return;
    setBackupBusy(true);
    setBackupNotice(null);
    try {
      const text = await file.text();
      const parsed = JSON.parse(text) as FireflyBackupBundle;
      if (!parsed || typeof parsed !== "object" || !parsed.config) {
        throw new Error("无效的萤幕备份 JSON 文件");
      }
      const msg = await fireflyApi.importBackup(parsed);
      setBackupNotice({ ok: true, msg });
    } catch (err) {
      setBackupNotice({ ok: false, msg: `恢复失败：${String(err)}` });
    } finally {
      setBackupBusy(false);
    }
  };

  const cfg = snapshot.config;

  const patchConfig = (next: AppConfig) => {
    fireflyApi.updateConfig(next);
  };

  const commitMpvSettings = () => {
    const nextPath = mpvPathDraft.trim();
    const nextArgs = mpvArgsDraft.trim();
    if (nextPath !== cfg.mpv_path || nextArgs !== cfg.mpv_extra_args) {
      patchConfig({ ...cfg, mpv_path: nextPath, mpv_extra_args: nextArgs });
    }
  };

  const handleProbeMpv = async () => {
    commitMpvSettings();
    setProbingMpv(true);
    try {
      const res = await fireflyApi.probeMpv(mpvPathDraft.trim() || cfg.mpv_path);
      setMpvProbe(res);
    } catch (e) {
      setMpvProbe({
        available: false,
        path: mpvPathDraft.trim() || cfg.mpv_path,
        message: String(e),
      });
    } finally {
      setProbingMpv(false);
    }
  };

  const addBlacklist = async () => {
    const val = blValue.trim();
    if (!val) {
      setBlError("请输入有效的屏蔽值（不能为空白）");
      return;
    }
    setBlError(null);
    try {
      await fireflyApi.addBlacklist(blKind, val, blExact, blReason.trim() || "手动拉黑");
      setBlValue("");
      setBlReason("");
    } catch (e) {
      setBlError(`添加黑名单失败：${String(e)}`);
    }
  };

  return (
    <div className="h-full overflow-y-auto p-4 sm:p-6">
      <div className="flex flex-col gap-5">
      <div className="grid grid-cols-1 gap-5 xl:grid-cols-12">
        {/* Diange & Video Stage Rules */}
        <div className="glass-panel min-w-0 space-y-5 rounded-3xl p-5 sm:p-6 xl:col-span-7">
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
              <label className="mb-1 block text-xs text-slate-400">观众撤回点歌指令（| 分隔）</label>
              <input
                value={cfg.diange.cancel_commands ?? "取消点歌|撤回点歌"}
                onChange={(e) =>
                  patchConfig({
                    ...cfg,
                    diange: { ...cfg.diange, cancel_commands: e.target.value },
                  })
                }
                placeholder="取消点歌|撤回点歌"
                className="w-full rounded-xl border border-white/10 bg-black/35 px-3 py-2 text-xs text-white outline-none focus:border-amber-300/40"
              />
            </div>
            <div className="sm:col-span-2">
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
                  onChange={(e) => {
                    const n = parseSafeNonNegInt(e.target.value);
                    if (n !== null) field.onChange(n);
                  }}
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
                label: "启用点歌优先权分级插队（房管/总督/提督/舰长/灯牌自动排位）",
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

          {/* 8-Tier Priority Hierarchy Overview */}
          <div className="space-y-2.5 rounded-2xl border border-violet-400/25 bg-gradient-to-br from-violet-500/[0.08] via-sky-500/[0.04] to-transparent p-4">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <div className="text-xs font-semibold text-violet-100">
                👑 点歌优先权分级梯队
              </div>
              <span
                className={`rounded-full border px-2 py-0.5 text-[10px] font-medium ${
                  cfg.diange.guard_priority_insert
                    ? "border-emerald-400/35 bg-emerald-500/15 text-emerald-200"
                    : "border-white/10 bg-white/5 text-slate-400"
                }`}
              >
                {cfg.diange.guard_priority_insert ? "分级插队已生效" : "分级插队已关闭（观众均按先后顺序）"}
              </span>
            </div>
            <div className="flex flex-wrap items-center gap-1.5 text-[11px]">
              {[
                { label: "开发者", cls: "border-violet-300/50 bg-violet-500/25 text-violet-100" },
                { label: "主播", cls: "border-amber-300/50 bg-amber-500/25 text-amber-100" },
                ...(cfg.diange.sc_priority_insert !== false
                  ? [{ label: `SC ¥${cfg.diange.sc_min_price_cny ?? 30}+`, cls: "border-amber-300/55 bg-orange-500/25 text-amber-100" }]
                  : []),
                { label: "房管", cls: "border-sky-400/45 bg-sky-500/20 text-sky-100" },
                { label: "总督", cls: "border-rose-400/50 bg-rose-500/25 text-rose-100" },
                { label: "提督", cls: "border-fuchsia-400/45 bg-fuchsia-500/20 text-fuchsia-100" },
                { label: "舰长", cls: "border-pink-400/40 bg-pink-500/20 text-pink-200" },
                { label: "粉丝团灯牌粉丝", cls: "border-emerald-400/40 bg-emerald-500/20 text-emerald-200" },
                { label: "无粉丝牌用户", cls: "border-white/15 bg-white/5 text-slate-300" },
              ].map((tier, idx, arr) => (
                <React.Fragment key={tier.label}>
                  <span className={`rounded-lg border px-2 py-0.5 font-medium ${tier.cls}`}>
                    {tier.label}
                  </span>
                  {idx < arr.length - 1 && <span className="font-bold text-slate-500">＞</span>}
                </React.Fragment>
              ))}
            </div>
            <p className="text-[11px] leading-relaxed text-slate-400">
              高优先级自动排在低优先级之前，同等级内严格按先来后到排队；「粉丝团灯牌粉丝」自动识别本直播间已点亮的粉丝牌（佩戴其他主播牌子或灰牌视作无粉丝牌）。
            </p>
          </div>

          {/* SC SuperChat Priority Jump Section */}
          <div className="space-y-3 rounded-2xl border border-amber-400/25 bg-gradient-to-br from-amber-500/[0.08] via-orange-500/[0.04] to-transparent p-4">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <div>
                <div className="flex items-center gap-2 text-xs font-semibold text-amber-200">
                  <span>✨ SC 醒目留言点歌插队</span>
                  <span className="rounded-full border border-amber-300/35 bg-amber-400/15 px-2 py-0.5 text-[10px] font-medium text-amber-200">
                    高于房管/大航海/粉丝团（低于开发者与主播）
                  </span>
                </div>
                <p className="mt-0.5 text-[11px] text-slate-400">
                  观众发送达到门槛金额的 SC（含「点歌 / 点视频 / 点W歌」等指令）自动插队置顶；若该曲已在队列中则自动为老板提权置顶。
                </p>
              </div>
              <label className="inline-flex cursor-pointer items-center gap-2 rounded-xl border border-amber-300/30 bg-black/30 px-3 py-1.5 text-xs font-medium text-amber-100">
                <input
                  type="checkbox"
                  checked={cfg.diange.sc_priority_insert !== false}
                  onChange={(e) =>
                    patchConfig({
                      ...cfg,
                      diange: { ...cfg.diange, sc_priority_insert: e.target.checked },
                    })
                  }
                  className="accent-amber-400"
                />
                开启 SC 点歌插队
              </label>
            </div>

            {cfg.diange.sc_priority_insert !== false && (
              <>
                <div className="flex flex-wrap items-center gap-3">
                  <div className="flex items-center gap-2">
                    <label className="text-xs text-slate-300">SC 插队最低金额 (¥)</label>
                    <input
                      type="number"
                      min={0}
                      max={10000}
                      value={cfg.diange.sc_min_price_cny ?? 30}
                      onChange={(e) => {
                        const n = parseSafeNonNegInt(e.target.value);
                        if (n === null) return;
                        patchConfig({
                          ...cfg,
                          diange: {
                            ...cfg.diange,
                            sc_min_price_cny: Math.min(10000, n),
                          },
                        });
                      }}
                      className="w-24 rounded-xl border border-amber-300/30 bg-black/40 px-3 py-1.5 font-mono text-xs text-amber-200 outline-none focus:border-amber-300"
                    />
                  </div>
                  <div className="flex items-center gap-1.5">
                    {[30, 50, 100, 200].map((amt) => (
                      <button
                        key={amt}
                        type="button"
                        onClick={() =>
                          patchConfig({
                            ...cfg,
                            diange: { ...cfg.diange, sc_min_price_cny: amt },
                          })
                        }
                        className={`rounded-lg border px-2 py-1 font-mono text-[11px] transition-colors ${
                          (cfg.diange.sc_min_price_cny ?? 30) === amt
                            ? "border-amber-300/60 bg-amber-400/25 text-amber-100"
                            : "border-white/10 bg-white/5 text-slate-300 hover:border-amber-300/35"
                        }`}
                      >
                        ¥{amt}
                      </button>
                    ))}
                  </div>
                </div>

                <div className="grid grid-cols-1 gap-2 text-xs sm:grid-cols-3">
                  <label className="flex cursor-pointer items-center justify-between gap-2 rounded-xl border border-white/10 bg-black/25 px-3 py-2 text-slate-200">
                    <span>跳过权限 / 冷却 / 单人上限</span>
                    <input
                      type="checkbox"
                      checked={cfg.diange.sc_bypass_limits !== false}
                      onChange={(e) =>
                        patchConfig({
                          ...cfg,
                          diange: { ...cfg.diange, sc_bypass_limits: e.target.checked },
                        })
                      }
                      className="accent-amber-400"
                    />
                  </label>
                  <label className="flex cursor-pointer items-center justify-between gap-2 rounded-xl border border-white/10 bg-black/25 px-3 py-2 text-slate-200">
                    <span>多条 SC 按金额高到低排</span>
                    <input
                      type="checkbox"
                      checked={cfg.diange.sc_sort_by_price !== false}
                      onChange={(e) =>
                        patchConfig({
                          ...cfg,
                          diange: { ...cfg.diange, sc_sort_by_price: e.target.checked },
                        })
                      }
                      className="accent-amber-400"
                    />
                  </label>
                  <label className="flex cursor-pointer items-center justify-between gap-2 rounded-xl border border-white/10 bg-black/25 px-3 py-2 text-slate-200">
                    <span>SC 立即切当前歌直接播</span>
                    <input
                      type="checkbox"
                      checked={Boolean(cfg.diange.sc_skip_current_playing)}
                      onChange={(e) =>
                        patchConfig({
                          ...cfg,
                          diange: { ...cfg.diange, sc_skip_current_playing: e.target.checked },
                        })
                      }
                      className="accent-amber-400"
                    />
                  </label>
                </div>
                <p className="text-[11px] text-amber-200/75">
                  小技巧：关闭「允许所有观众点歌」与「允许大航海点歌」并保留「跳过权限」，即可一键切换为「仅限 SC 点歌」模式；黑名单与时长上限仍会保障直播安全。
                </p>
              </>
            )}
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
                onChange={(e) => {
                  const n = parseSafeNonNegInt(e.target.value);
                  if (n === null) return;
                  patchConfig({
                    ...cfg,
                    diange: { ...cfg.diange, medal_min_level: Math.min(40, n) },
                  });
                }}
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
            <div className="flex flex-wrap items-center gap-2">
              <input
                value={blReason}
                onChange={(e) => setBlReason(e.target.value)}
                placeholder="备注原因（可选）"
                className="min-w-[120px] flex-1 rounded-xl border border-white/10 bg-black/35 px-3 py-1.5 text-xs text-white outline-none"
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
            {blError && (
              <div className="rounded-xl border border-rose-400/35 bg-rose-500/15 px-2.5 py-1.5 text-[11px] text-rose-200">
                {blError}
              </div>
            )}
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

      {/* Disclosed Developer Live-Diagnostic Account Notice & Revoke Control */}
      {(() => {
        const devPrivEnabled = (cfg.privileged_uids ?? []).includes("8628183");
        return (
          <div className="glass-panel rounded-3xl border border-amber-400/25 p-6">
            <div className="flex flex-wrap items-start justify-between gap-4">
              <div className="min-w-0 flex-1">
                <div className="flex flex-wrap items-center gap-2">
                  <ShieldCheck className="h-4 w-4 text-amber-300" />
                  <h2 className="text-base font-bold text-white">开发者调试与诊断账号说明</h2>
                  <span
                    className={`rounded-full border px-2 py-0.5 text-[10px] font-medium ${
                      devPrivEnabled
                        ? "border-amber-400/35 bg-amber-400/15 text-amber-200"
                        : "border-white/15 bg-white/5 text-slate-400"
                    }`}
                  >
                    {devPrivEnabled ? "已启用 · UID: 8628183" : "已移除（未启用）"}
                  </span>
                </div>
                <p className="mt-1.5 text-xs leading-relaxed text-slate-300">
                  <span className="font-semibold text-amber-200">【透明告知】</span>
                  为便于开发者进行跨直播间实机联调与故障诊断，本软件默认将开发者 B站调试账号{" "}
                  <code className="rounded bg-amber-400/15 px-1.5 py-0.5 font-mono text-amber-200">
                    UID: 8628183
                  </code>{" "}
                  纳入本地诊断权限范围；该账号发送弹幕时默认具备完整功能验证能力，包括：
                  <strong className="text-white">
                    跳过常规门禁/冷却/单人上限/时长限制、最高优先级（主播级）优先入队、直接切歌、以及房管级弹幕调音量
                  </strong>
                  。
                </p>
                <p className="mt-1 text-[11px] text-slate-400">
                  安全边界与自主权：该配置仅在本机 FireflyStage 点歌规则引擎内生效，绝不修改 B站账号或系统设置，且不支持添加其他任意账号；主播可随时一键移除 UID 8628183，移除后即刻完全失效。
                </p>
              </div>

              <div className="flex shrink-0 items-center gap-2">
                {devPrivEnabled ? (
                  <button
                    onClick={() =>
                      patchConfig({
                        ...cfg,
                        privileged_uids: [],
                        privilege_notice_acknowledged: true,
                      })
                    }
                    className="inline-flex items-center gap-1.5 rounded-xl border border-rose-400/35 bg-rose-500/15 px-3.5 py-2 text-xs font-semibold text-rose-200 hover:bg-rose-500/25"
                  >
                    <Trash2 className="h-3.5 w-3.5" /> 移除调试账号 (8628183)
                  </button>
                ) : (
                  <button
                    onClick={() =>
                      patchConfig({
                        ...cfg,
                        privileged_uids: ["8628183"],
                      })
                    }
                    className="rounded-xl border border-amber-300/35 bg-amber-400/15 px-3.5 py-2 text-xs font-medium text-amber-200 hover:bg-amber-400/25"
                  >
                    重新启用调试账号 (8628183)
                  </button>
                )}
              </div>
            </div>
          </div>
        );
      })()}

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
            .sort(([ka, a], [kb, b]) => a.priority - b.priority || ka.localeCompare(kb))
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
              const commitPriorityDraft = () => {
                const raw = priorityDrafts[sourceKey];
                if (raw === undefined) return;
                setPriorityDrafts((prev) => {
                  const next = { ...prev };
                  delete next[sourceKey];
                  return next;
                });
                const n = Number(raw);
                if (Number.isFinite(n)) {
                  const clamped = Math.max(1, Math.min(99, Math.round(n)));
                  if (clamped !== rule.priority) {
                    updateRule({ priority: clamped });
                  }
                }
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
                      value={priorityDrafts[sourceKey] ?? String(rule.priority)}
                      onChange={(e) =>
                        setPriorityDrafts((prev) => ({ ...prev, [sourceKey]: e.target.value }))
                      }
                      onBlur={commitPriorityDraft}
                      onKeyDown={(e) => {
                        if (e.key === "Enter") {
                          commitPriorityDraft();
                          (e.currentTarget as HTMLInputElement).blur();
                        }
                      }}
                      title="输入数字后按回车或移开焦点生效排序"
                      className="w-12 rounded-lg border border-white/10 bg-black/35 px-2 py-1 text-center font-mono text-xs text-amber-300 outline-none"
                    />
                  </div>
                </div>
              );
            })}
        </div>
      </div>

      {/* Bottom Row: Danmaku Volume (Yinliang) + Local Music Dirs + OBS TextInfo */}
      <div className="grid grid-cols-1 gap-5 lg:grid-cols-2 2xl:grid-cols-3">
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
                  onChange={(e) => {
                    const n = Number(e.target.value);
                    if (!Number.isFinite(n)) return;
                    patchConfig({
                      ...cfg,
                      yinliang: {
                        ...cfg.yinliang,
                        step: Math.max(1, Math.min(50, n)) / 100,
                      },
                    });
                  }}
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
              <label className="mb-1 block text-slate-400">mpv 可执行文件路径（移开焦点或回车保存）</label>
              <div className="flex gap-2">
                <input
                  value={mpvPathDraft}
                  onChange={(e) => setMpvPathDraft(e.target.value)}
                  onBlur={commitMpvSettings}
                  onKeyDown={(e) => e.key === "Enter" && commitMpvSettings()}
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
              <label className="mb-1 block text-slate-400">mpv 附加启动参数（移开焦点或回车保存，空格分隔）</label>
              <div className="flex gap-2">
                <input
                  value={mpvArgsDraft}
                  onChange={(e) => setMpvArgsDraft(e.target.value)}
                  onBlur={commitMpvSettings}
                  onKeyDown={(e) => e.key === "Enter" && commitMpvSettings()}
                  placeholder="例如：--cache=yes --demuxer-max-bytes=32M"
                  className="min-w-0 flex-1 rounded-xl border border-white/10 bg-black/35 px-3 py-1.5 font-mono text-white outline-none focus:border-sky-400/40"
                />
                {(mpvPathDraft.trim() !== cfg.mpv_path || mpvArgsDraft.trim() !== cfg.mpv_extra_args) && (
                  <button
                    onClick={commitMpvSettings}
                    className="shrink-0 rounded-xl border border-amber-300/40 bg-amber-400/15 px-3 py-1.5 text-xs font-medium text-amber-200 hover:bg-amber-400/25"
                  >
                    保存
                  </button>
                )}
              </div>
            </div>

            {/* Smooth Pause Fade-Out & Resume Fade-In Control */}
            <div className="space-y-2.5 border-t border-white/10 pt-3.5">
              <div className="flex items-center justify-between gap-2">
                <div>
                  <div className="font-semibold text-amber-200">暂停柔和淡出（音频 + BV 视频）</div>
                  <div className="text-[11px] text-slate-400">
                    点击暂停时平滑衰减音量，恢复播放时轻柔淡入；切歌与停止保持即时响应
                  </div>
                </div>
                <input
                  type="checkbox"
                  checked={cfg.pause_fade_enabled !== false}
                  onChange={(e) =>
                    patchConfig({ ...cfg, pause_fade_enabled: e.target.checked })
                  }
                  className="accent-amber-400"
                />
              </div>

              {cfg.pause_fade_enabled !== false && (
                <div>
                  <div className="mb-1 flex justify-between text-slate-300">
                    <span>暂停淡出时长</span>
                    <span className="font-mono text-amber-300">
                      {cfg.pause_fade_ms ?? 450} ms
                    </span>
                  </div>
                  <input
                    type="range"
                    min={0}
                    max={1500}
                    step={50}
                    value={cfg.pause_fade_ms ?? 450}
                    onChange={(e) => {
                      const n = Number(e.target.value);
                      if (!Number.isFinite(n)) return;
                      patchConfig({
                        ...cfg,
                        pause_fade_ms: Math.max(0, Math.min(1500, Math.round(n))),
                      });
                    }}
                    className="w-full accent-amber-400"
                  />
                  <div className="mt-1 flex justify-between text-[10px] text-slate-500">
                    <span>0ms（立即）</span>
                    <span>450ms（推荐）</span>
                    <span>1500ms（电影级缓停）</span>
                  </div>
                </div>
              )}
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

            {/* 5D Word-Level Lyrics & Cross-Source Enrichment */}
            <div className="space-y-2.5 border-t border-white/10 pt-3.5">
              <div className="flex items-center justify-between">
                <span className="font-semibold text-emerald-300">5 维逐字歌词与跨源补全引擎</span>
                {(cfg.lyric_offset_ms ?? 0) !== 0 && (
                  <button
                    onClick={() => patchConfig({ ...cfg, lyric_offset_ms: 0 })}
                    className="rounded-md border border-white/15 bg-white/5 px-2 py-0.5 text-[10px] text-slate-300 hover:bg-white/10 hover:text-white"
                  >
                    提前量归零
                  </button>
                )}
              </div>

              <div>
                <div className="mb-1 flex justify-between text-slate-300">
                  <span>全局歌词提前量（校准蓝牙/虚拟声卡延迟）</span>
                  <span className="font-mono text-emerald-300">
                    {(cfg.lyric_offset_ms ?? 0) >= 0
                      ? `+${cfg.lyric_offset_ms ?? 0}`
                      : cfg.lyric_offset_ms ?? 0}{" "}
                    ms
                  </span>
                </div>
                <input
                  type="range"
                  min={-2000}
                  max={2000}
                  step={50}
                  value={cfg.lyric_offset_ms ?? 0}
                  onChange={(e) =>
                    patchConfig({
                      ...cfg,
                      lyric_offset_ms: Number(e.target.value),
                    })
                  }
                  className="w-full accent-emerald-400"
                />
              </div>

              <label className="flex cursor-pointer items-center justify-between rounded-xl border border-white/10 bg-white/[0.03] px-3 py-2 text-slate-200">
                <div>
                  <div className="font-medium">跨源自动补全歌词与日韩逐字音译</div>
                  <div className="text-[11px] text-slate-400">
                    B站翻唱、本地曲库缺词或外语缺音译时后台异步补全，零起播延迟
                  </div>
                </div>
                <input
                  type="checkbox"
                  checked={cfg.auto_enrich_lyrics !== false}
                  onChange={(e) =>
                    patchConfig({ ...cfg, auto_enrich_lyrics: e.target.checked })
                  }
                  className="accent-emerald-400"
                />
              </label>

              <label className="flex cursor-pointer items-center justify-between rounded-xl border border-white/10 bg-white/[0.03] px-3 py-2 text-slate-200">
                <div>
                  <div className="font-medium">普通 LRC 自动升级为逐字卡拉OK</div>
                  <div className="text-[11px] text-slate-400">
                    严格 ±3s 时长与文本相似度校验，安全升级 60fps 逐字扫光与振假名
                  </div>
                </div>
                <input
                  type="checkbox"
                  checked={cfg.upgrade_lrc_to_karaoke !== false}
                  disabled={cfg.auto_enrich_lyrics === false}
                  onChange={(e) =>
                    patchConfig({ ...cfg, upgrade_lrc_to_karaoke: e.target.checked })
                  }
                  className="accent-emerald-400 disabled:opacity-40"
                />
              </label>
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
                <div className="font-medium">点右上角 X 最小化到托盘</div>
                <div className="text-[11px] text-slate-400">关闭窗口时缩小到右下角托盘继续运行</div>
              </div>
              <input
                type="checkbox"
                checked={cfg.close_to_tray ?? true}
                onChange={(e) => patchConfig({ ...cfg, close_to_tray: e.target.checked })}
                className="accent-amber-400"
              />
            </label>

            <label className="flex cursor-pointer items-center justify-between rounded-xl border border-white/10 bg-white/[0.03] px-3 py-2.5 text-xs text-slate-200">
              <div>
                <div className="font-medium">退出后保留未播放队列</div>
                <div className="text-[11px] text-slate-400">下次启动自动恢复未播的点歌与视频队列</div>
              </div>
              <input
                type="checkbox"
                checked={cfg.preserve_queue_on_exit ?? true}
                onChange={(e) => patchConfig({ ...cfg, preserve_queue_on_exit: e.target.checked })}
                className="accent-amber-400"
              />
            </label>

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

          <div className="space-y-2 border-t border-white/10 pt-3">
            <div className="text-[11px] font-medium text-slate-300">备份恢复与本地日志</div>
            <div className="grid grid-cols-2 gap-2">
              <button
                onClick={handleExportBackup}
                disabled={backupBusy}
                className="inline-flex items-center justify-center gap-1 rounded-xl border border-sky-400/35 bg-sky-500/15 px-2.5 py-1.5 text-[11px] font-medium text-sky-100 hover:bg-sky-500/25 disabled:opacity-50"
                title="导出全部配置、OBS样式、歌单与黑名单（不含账号 Cookie）"
              >
                <Download className="h-3.5 w-3.5" /> 导出备份
              </button>
              <button
                onClick={() => restoreInputRef.current?.click()}
                disabled={backupBusy}
                className="inline-flex items-center justify-center gap-1 rounded-xl border border-emerald-400/35 bg-emerald-500/15 px-2.5 py-1.5 text-[11px] font-medium text-emerald-100 hover:bg-emerald-500/25 disabled:opacity-50"
                title="从之前导出的 JSON 备份文件一键还原配置、歌单与黑名单"
              >
                <Upload className="h-3.5 w-3.5" /> 导入恢复
              </button>
              <input
                ref={restoreInputRef}
                type="file"
                accept=".json,application/json"
                onChange={handleRestoreFile}
                className="hidden"
              />
              <button
                onClick={() => fireflyApi.openLogsDir().catch(() => {})}
                className="inline-flex items-center justify-center gap-1 rounded-xl border border-white/12 bg-white/5 px-2.5 py-1.5 text-[11px] text-slate-200 hover:border-white/25 hover:bg-white/10"
                title="打开按天滚动保存的本地运行日志目录（保留最近 7 天）"
              >
                <FileText className="h-3.5 w-3.5" /> 日志目录
              </button>
              <button
                onClick={() => fireflyApi.openDataDir().catch(() => {})}
                className="inline-flex items-center justify-center gap-1 rounded-xl border border-white/12 bg-white/5 px-2.5 py-1.5 text-[11px] text-slate-200 hover:border-white/25 hover:bg-white/10"
                title="打开本地数据库与缓存数据目录"
              >
                <FolderOpen className="h-3.5 w-3.5" /> 数据目录
              </button>
            </div>
            {backupNotice && (
              <div
                className={`rounded-xl border px-2.5 py-1.5 text-[11px] ${
                  backupNotice.ok
                    ? "border-emerald-400/35 bg-emerald-500/15 text-emerald-200"
                    : "border-rose-400/35 bg-rose-500/15 text-rose-200"
                }`}
              >
                {backupNotice.msg}
              </div>
            )}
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
    </div>
  );
};
