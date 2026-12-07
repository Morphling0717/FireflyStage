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
  Mic,
  Plus,
  RefreshCw,
  ShieldCheck,
  SlidersHorizontal,
  Trash2,
  Upload,
  Volume2,
} from "lucide-react";
import { fireflyApi } from "../api/bridge";
import { PlayerCapCompatCard } from "./PlayerCapCompatCard";
import {
  getAutoPlayMode,
  providerBadge,
  resolveCaptureConfig,
  type AppConfig,
  type AudioBackendKind,
  type AutoPlayMode,
  type BlacklistKind,
  type CaptureRouterConfig,
  type FireflyBackupBundle,
  type MpvProbeResult,
  type StageSnapshot,
} from "../types";

interface RulesPanelProps {
  snapshot: StageSnapshot;
  onCheckUpdate?: () => void;
  checkingUpdate?: boolean;
}

/** Local-draft text input that commits on blur/Enter without interrupting Chinese IME composition. */
const DraftTextInput: React.FC<{
  value: string;
  onCommit: (next: string) => void;
  placeholder?: string;
  className?: string;
}> = ({ value, onCommit, placeholder, className }) => {
  const [draft, setDraft] = useState(value);
  const focusedRef = useRef(false);
  const composingRef = useRef(false);
  const flushedOnEnterRef = useRef(false);
  const draftRef = useRef(draft);
  draftRef.current = draft;

  useEffect(() => {
    if (!focusedRef.current) {
      setDraft(value);
    }
  }, [value]);

  const flush = () => {
    const cur = draftRef.current;
    if (cur !== value) {
      onCommit(cur);
    }
  };

  return (
    <input
      value={draft}
      onFocus={() => {
        focusedRef.current = true;
        flushedOnEnterRef.current = false;
      }}
      onCompositionStart={() => {
        composingRef.current = true;
      }}
      onCompositionEnd={(e) => {
        composingRef.current = false;
        setDraft(e.currentTarget.value);
      }}
      onChange={(e) => setDraft(e.target.value)}
      onBlur={() => {
        focusedRef.current = false;
        if (flushedOnEnterRef.current) {
          flushedOnEnterRef.current = false;
          return;
        }
        flush();
      }}
      onKeyDown={(e) => {
        if (e.key === "Enter" && !composingRef.current) {
          flushedOnEnterRef.current = true;
          flush();
          e.currentTarget.blur();
        }
      }}
      placeholder={placeholder}
      className={className}
    />
  );
};

/** Local-draft integer input that allows clearing/backspacing freely and clamps on blur/Enter. */
const DraftIntInput: React.FC<{
  value: number;
  min?: number;
  max?: number;
  onCommit: (next: number) => void;
  className?: string;
}> = ({ value, min = 0, max, onCommit, className }) => {
  const [draft, setDraft] = useState(String(value));
  const focusedRef = useRef(false);
  const flushedOnEnterRef = useRef(false);
  const draftRef = useRef(draft);
  draftRef.current = draft;

  useEffect(() => {
    if (!focusedRef.current) {
      setDraft(String(value));
    }
  }, [value]);

  const flush = () => {
    const raw = draftRef.current.trim();
    const parsed = Number(raw);
    if (!raw || !Number.isFinite(parsed)) {
      setDraft(String(value));
      return;
    }
    let clamped = Math.max(min, Math.round(parsed));
    if (max !== undefined) clamped = Math.min(max, clamped);
    setDraft(String(clamped));
    if (clamped !== value) {
      onCommit(clamped);
    }
  };

  return (
    <input
      type="number"
      min={min}
      max={max}
      value={draft}
      onFocus={() => {
        focusedRef.current = true;
        flushedOnEnterRef.current = false;
      }}
      onChange={(e) => setDraft(e.target.value)}
      onBlur={() => {
        focusedRef.current = false;
        if (flushedOnEnterRef.current) {
          flushedOnEnterRef.current = false;
          return;
        }
        flush();
      }}
      onKeyDown={(e) => {
        if (e.key === "Enter") {
          flushedOnEnterRef.current = true;
          flush();
          e.currentTarget.blur();
        }
      }}
      className={className}
    />
  );
};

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
  const [newIgnoredApp, setNewIgnoredApp] = useState("");
  const [sliderDrafts, setSliderDrafts] = useState<Record<string, number>>({});
  const sliderTimersRef = useRef<Record<string, number>>({});
  const sliderPendingRef = useRef<Record<string, () => void>>({});
  const [mpvPathDraft, setMpvPathDraft] = useState(snapshot.config.mpv_path);
  const [mpvArgsDraft, setMpvArgsDraft] = useState(snapshot.config.mpv_extra_args);
  const [priorityDrafts, setPriorityDrafts] = useState<Record<string, string>>({});
  const priorityDraftsRef = useRef<Record<string, string>>({});
  priorityDraftsRef.current = priorityDrafts;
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
      window.setTimeout(() => URL.revokeObjectURL(url), 60000);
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
  const capCfg = resolveCaptureConfig(cfg);
  const cfgRef = useRef(cfg);
  cfgRef.current = cfg;

  useEffect(() => {
    return () => {
      Object.entries(sliderTimersRef.current).forEach(([k, id]) => {
        window.clearTimeout(id);
        delete sliderTimersRef.current[k];
        const fn = sliderPendingRef.current[k];
        delete sliderPendingRef.current[k];
        if (fn) fn();
      });
    };
  }, []);

  const patchConfig = (next: AppConfig) => {
    cfgRef.current = next;
    fireflyApi.updateConfig(next).catch(() => {});
  };

  const updateCfg = (mutate: (latest: AppConfig) => AppConfig) => {
    patchConfig(mutate(cfgRef.current));
  };

  const patchCapture = (patch: Partial<CaptureRouterConfig>) => {
    updateCfg((latest) => ({
      ...latest,
      capture: {
        ...resolveCaptureConfig(latest),
        ...patch,
      },
    }));
  };

  const scheduleSlider = (
    key: string,
    val: number,
    commit: (latest: AppConfig, v: number) => void,
  ) => {
    setSliderDrafts((prev) => ({ ...prev, [key]: val }));
    if (sliderTimersRef.current[key]) {
      window.clearTimeout(sliderTimersRef.current[key]);
    }
    const runCommit = () => {
      delete sliderTimersRef.current[key];
      delete sliderPendingRef.current[key];
      commit(cfgRef.current, val);
    };
    sliderPendingRef.current[key] = runCommit;
    sliderTimersRef.current[key] = window.setTimeout(() => {
      runCommit();
      setSliderDrafts((prev) => {
        if (!(key in prev)) return prev;
        const next = { ...prev };
        delete next[key];
        return next;
      });
    }, 120);
  };

  const commitMpvSettings = () => {
    const latest = cfgRef.current;
    const nextPath = mpvPathDraft.trim();
    const nextArgs = mpvArgsDraft.trim();
    if (nextPath !== latest.mpv_path || nextArgs !== latest.mpv_extra_args) {
      patchConfig({ ...latest, mpv_path: nextPath, mpv_extra_args: nextArgs });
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
              <DraftTextInput
                value={cfg.diange.song_commands}
                onCommit={(next) => {
                  const latest = cfgRef.current;
                  patchConfig({
                    ...latest,
                    diange: { ...latest.diange, song_commands: next },
                  });
                }}
                className="w-full rounded-xl border border-white/10 bg-black/35 px-3 py-2 text-xs text-white outline-none focus:border-amber-300/40"
              />
            </div>
            <div>
              <label className="mb-1 block text-xs text-slate-400">BV 点视频出画面指令（| 分隔）</label>
              <DraftTextInput
                value={cfg.diange.video_commands}
                onCommit={(next) => {
                  const latest = cfgRef.current;
                  patchConfig({
                    ...latest,
                    diange: { ...latest.diange, video_commands: next },
                  });
                }}
                className="w-full rounded-xl border border-white/10 bg-black/35 px-3 py-2 text-xs text-white outline-none focus:border-amber-300/40"
              />
            </div>
            <div>
              <label className="mb-1 block text-xs text-slate-400">切歌 / 投票切歌指令</label>
              <DraftTextInput
                value={cfg.qiege.commands}
                onCommit={(next) => {
                  const latest = cfgRef.current;
                  patchConfig({
                    ...latest,
                    qiege: { ...latest.qiege, commands: next },
                  });
                }}
                className="w-full rounded-xl border border-white/10 bg-black/35 px-3 py-2 text-xs text-white outline-none focus:border-amber-300/40"
              />
            </div>
            <div>
              <label className="mb-1 block text-xs text-slate-400">观众撤回点歌指令（| 分隔）</label>
              <DraftTextInput
                value={cfg.diange.cancel_commands ?? "取消点歌|撤回点歌"}
                onCommit={(next) => {
                  const latest = cfgRef.current;
                  patchConfig({
                    ...latest,
                    diange: { ...latest.diange, cancel_commands: next },
                  });
                }}
                placeholder="取消点歌|撤回点歌"
                className="w-full rounded-xl border border-white/10 bg-black/35 px-3 py-2 text-xs text-white outline-none focus:border-amber-300/40"
              />
            </div>
            <div className="sm:col-span-2">
              <label className="mb-1 block text-xs text-slate-400">视频画面音频输出位置（避免双重回声）</label>
              <select
                value={cfg.video_audio_output}
                onChange={(e) =>
                  updateCfg((latest) => ({
                    ...latest,
                    video_audio_output: e.target.value as AppConfig["video_audio_output"],
                  }))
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
                  updateCfg((latest) => ({ ...latest, diange: { ...latest.diange, cooldown_secs: n } })),
              },
              {
                label: "单人队列上限",
                val: cfg.diange.user_max,
                onChange: (n: number) =>
                  updateCfg((latest) => ({ ...latest, diange: { ...latest.diange, user_max: n } })),
              },
              {
                label: "总队列上限",
                val: cfg.diange.queue_max,
                onChange: (n: number) =>
                  updateCfg((latest) => ({ ...latest, diange: { ...latest.diange, queue_max: n } })),
              },
              {
                label: "音频最长 (秒)",
                val: cfg.diange.max_audio_duration_secs,
                onChange: (n: number) =>
                  updateCfg((latest) => ({
                    ...latest,
                    diange: { ...latest.diange, max_audio_duration_secs: n },
                  })),
              },
              {
                label: "BV视频最长 (秒)",
                val: cfg.diange.max_video_duration_secs,
                onChange: (n: number) =>
                  updateCfg((latest) => ({
                    ...latest,
                    diange: { ...latest.diange, max_video_duration_secs: n },
                  })),
              },
              {
                label: "投票切歌人数",
                val: cfg.qiege.vote_skip_threshold,
                onChange: (n: number) =>
                  updateCfg((latest) => ({
                    ...latest,
                    qiege: { ...latest.qiege, vote_skip_threshold: n },
                  })),
              },
            ].map((field) => (
              <div key={field.label}>
                <label className="mb-1 block text-xs text-slate-400">{field.label}</label>
                <DraftIntInput
                  min={0}
                  value={field.val}
                  onCommit={field.onChange}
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
                updateCfg((latest) => ({
                  ...latest,
                  diange: {
                    ...latest.diange,
                    auto_play_mode: mode,
                    manual_only_mode: mode === "manual_all",
                  },
                }));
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
                  updateCfg((latest) => ({
                    ...latest,
                    diange: { ...latest.diange, guard_priority_insert: v },
                  })),
              },
              {
                label: "发「点歌 BV...」也默认出视频画面",
                checked: cfg.diange.default_bv_video_mode,
                onChange: (v: boolean) =>
                  updateCfg((latest) => ({
                    ...latest,
                    diange: { ...latest.diange, default_bv_video_mode: v },
                  })),
              },
              {
                label: "有人点歌时立即跳过空闲 BGM",
                checked: cfg.diange.skip_idle_on_request,
                onChange: (v: boolean) =>
                  updateCfg((latest) => ({
                    ...latest,
                    diange: { ...latest.diange, skip_idle_on_request: v },
                  })),
              },
              {
                label: "队列去重（禁止重复点同一首歌）",
                checked: cfg.diange.dedupe_in_queue,
                onChange: (v: boolean) =>
                  updateCfg((latest) => ({
                    ...latest,
                    diange: { ...latest.diange, dedupe_in_queue: v },
                  })),
              },
              {
                label: "允许所有观众点歌（关闭则仅限舰长/粉丝牌）",
                checked: cfg.diange.allow_everyone,
                onChange: (v: boolean) =>
                  updateCfg((latest) => ({
                    ...latest,
                    diange: { ...latest.diange, allow_everyone: v },
                  })),
              },
              {
                label: "播放失败时自动切下一首",
                checked: cfg.play_next_on_error,
                onChange: (v: boolean) => updateCfg((latest) => ({ ...latest, play_next_on_error: v })),
              },
              {
                label: "开播检测到实际时长超限立即跳过",
                checked: cfg.diange.skip_on_play_exceed,
                onChange: (v: boolean) =>
                  updateCfg((latest) => ({
                    ...latest,
                    diange: { ...latest.diange, skip_on_play_exceed: v },
                  })),
              },
              {
                label: "播中到达上限时长自动强切 (SkipOnReach)",
                checked: cfg.diange.skip_on_reach_exceed,
                onChange: (v: boolean) =>
                  updateCfg((latest) => ({
                    ...latest,
                    diange: { ...latest.diange, skip_on_reach_exceed: v },
                  })),
              },
              {
                label: "允许大航海（舰长/提督/总督）点歌",
                checked: cfg.diange.allow_guard,
                onChange: (v: boolean) =>
                  updateCfg((latest) => ({
                    ...latest,
                    diange: { ...latest.diange, allow_guard: v },
                  })),
              },
              {
                label: "允许房管点歌",
                checked: cfg.diange.allow_admin,
                onChange: (v: boolean) =>
                  updateCfg((latest) => ({
                    ...latest,
                    diange: { ...latest.diange, allow_admin: v },
                  })),
              },
            ].map((t) => (
              <label
                key={t.label}
                className="flex cursor-pointer items-center justify-between gap-2 rounded-xl border border-white/10 bg-white/[0.03] px-3 py-2.5 text-slate-200"
              >
                <span>{t.label}</span>
                <input
                  type="checkbox"
                  checked={t.checked}
                  onChange={(e) => t.onChange(e.target.checked)}
                  className="shrink-0 accent-amber-400"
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
                    updateCfg((latest) => ({
                      ...latest,
                      diange: { ...latest.diange, sc_priority_insert: e.target.checked },
                    }))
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
                    <DraftIntInput
                      min={0}
                      max={10000}
                      value={cfg.diange.sc_min_price_cny ?? 30}
                      onCommit={(n) => {
                        const latest = cfgRef.current;
                        patchConfig({
                          ...latest,
                          diange: {
                            ...latest.diange,
                            sc_min_price_cny: n,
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
                          updateCfg((latest) => ({
                            ...latest,
                            diange: { ...latest.diange, sc_min_price_cny: amt },
                          }))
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
                        updateCfg((latest) => ({
                          ...latest,
                          diange: { ...latest.diange, sc_bypass_limits: e.target.checked },
                        }))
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
                        updateCfg((latest) => ({
                          ...latest,
                          diange: { ...latest.diange, sc_sort_by_price: e.target.checked },
                        }))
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
                        updateCfg((latest) => ({
                          ...latest,
                          diange: { ...latest.diange, sc_skip_current_playing: e.target.checked },
                        }))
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
              <DraftTextInput
                value={cfg.diange.medal_name}
                onCommit={(next) => {
                  const latest = cfgRef.current;
                  patchConfig({ ...latest, diange: { ...latest.diange, medal_name: next } });
                }}
                placeholder="例如：萤火（留空表示不限粉丝牌）"
                className="w-full rounded-xl border border-white/10 bg-black/35 px-3 py-2 text-xs text-white outline-none focus:border-amber-300/40"
              />
            </div>
            <div>
              <label className="mb-1 block text-xs text-slate-400">粉丝牌最低等级要求</label>
              <DraftIntInput
                min={0}
                max={40}
                value={cfg.diange.medal_min_level}
                onCommit={(n) => {
                  const latest = cfgRef.current;
                  patchConfig({
                    ...latest,
                    diange: { ...latest.diange, medal_min_level: n },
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
                    onClick={() => fireflyApi.removeBlacklist(entry.id).catch(() => {})}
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
                      updateCfg((latest) => ({
                        ...latest,
                        privileged_uids: [],
                        privilege_notice_acknowledged: true,
                      }))
                    }
                    className="inline-flex items-center gap-1.5 rounded-xl border border-rose-400/35 bg-rose-500/15 px-3.5 py-2 text-xs font-semibold text-rose-200 hover:bg-rose-500/25"
                  >
                    <Trash2 className="h-3.5 w-3.5" /> 移除调试账号 (8628183)
                  </button>
                ) : (
                  <button
                    onClick={() =>
                      updateCfg((latest) => ({
                        ...latest,
                        privileged_uids: ["8628183"],
                      }))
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
                updateCfg((latest) => {
                  const latestRule = latest.diange.sources[sourceKey] ?? rule;
                  return {
                    ...latest,
                    diange: {
                      ...latest.diange,
                      sources: {
                        ...latest.diange.sources,
                        [sourceKey]: { ...latestRule, ...patch },
                      },
                    },
                  };
                });
              };
              const commitPriorityDraft = () => {
                const raw = priorityDraftsRef.current[sourceKey];
                if (raw === undefined) return;
                delete priorityDraftsRef.current[sourceKey];
                setPriorityDrafts((prev) => {
                  if (!(sourceKey in prev)) return prev;
                  const next = { ...prev };
                  delete next[sourceKey];
                  return next;
                });
                const n = Number(raw);
                if (Number.isFinite(n)) {
                  const clamped = Math.max(1, Math.min(99, Math.round(n)));
                  const latestRule = cfgRef.current.diange.sources[sourceKey] ?? rule;
                  if (clamped !== latestRule.priority) {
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
                  <DraftTextInput
                    value={rule.command}
                    onCommit={(next) => updateRule({ command: next })}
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
                updateCfg((latest) => ({
                  ...latest,
                  yinliang: { ...latest.yinliang, enabled: e.target.checked },
                }))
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
                  updateCfg((latest) => ({
                    ...latest,
                    yinliang: { ...latest.yinliang, allow_admin: e.target.checked },
                  }))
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
                  updateCfg((latest) => ({
                    ...latest,
                    yinliang: { ...latest.yinliang, allow_guard: e.target.checked },
                  }))
                }
                className="accent-amber-400"
              />
              允许舰长
            </label>
          </div>

          <div className="space-y-2 text-xs">
            <div>
              <label className="mb-1 block text-slate-400">调大指令</label>
              <DraftTextInput
                value={cfg.yinliang.volume_up_cmd}
                onCommit={(next) => {
                  const latest = cfgRef.current;
                  patchConfig({
                    ...latest,
                    yinliang: { ...latest.yinliang, volume_up_cmd: next },
                  });
                }}
                className="w-full rounded-xl border border-white/10 bg-black/35 px-3 py-1.5 text-white outline-none"
              />
            </div>
            <div>
              <label className="mb-1 block text-slate-400">调小指令</label>
              <DraftTextInput
                value={cfg.yinliang.volume_down_cmd}
                onCommit={(next) => {
                  const latest = cfgRef.current;
                  patchConfig({
                    ...latest,
                    yinliang: { ...latest.yinliang, volume_down_cmd: next },
                  });
                }}
                className="w-full rounded-xl border border-white/10 bg-black/35 px-3 py-1.5 text-white outline-none"
              />
            </div>
            <div className="grid grid-cols-2 gap-2">
              <div>
                <label className="mb-1 block text-slate-400">设值指令 (如 音量 60)</label>
                <DraftTextInput
                  value={cfg.yinliang.volume_set_cmd}
                  onCommit={(next) => {
                    const latest = cfgRef.current;
                    patchConfig({
                      ...latest,
                      yinliang: { ...latest.yinliang, volume_set_cmd: next },
                    });
                  }}
                  className="w-full rounded-xl border border-white/10 bg-black/35 px-3 py-1.5 text-white outline-none"
                />
              </div>
              <div>
                <label className="mb-1 block text-slate-400">单次步进 (%)</label>
                <DraftIntInput
                  min={1}
                  max={50}
                  value={Math.round(cfg.yinliang.step * 100)}
                  onCommit={(n) => {
                    const latest = cfgRef.current;
                    patchConfig({
                      ...latest,
                      yinliang: {
                        ...latest.yinliang,
                        step: n / 100,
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
                onClick={() => fireflyApi.rescanLocalLibrary().catch(() => {})}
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
                    updateCfg((latest) =>
                      latest.local_music_dirs.includes(dir)
                        ? latest
                        : { ...latest, local_music_dirs: [...latest.local_music_dirs, dir] },
                    );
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
                  updateCfg((latest) =>
                    latest.local_music_dirs.includes(dir)
                      ? latest
                      : { ...latest, local_music_dirs: [...latest.local_music_dirs, dir] },
                  );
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
                        updateCfg((latest) => ({
                          ...latest,
                          local_music_dirs: latest.local_music_dirs.filter((d) => d !== dir),
                        }))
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
                updateCfg((latest) => ({
                  ...latest,
                  textinfo: { ...latest.textinfo, enabled: e.target.checked },
                }))
              }
              className="accent-amber-400"
            />
          </div>

          <div className="space-y-2 text-xs">
            <div>
              <label className="mb-1 block text-slate-400">输出目录（生成 current.txt 与 playlist.txt）</label>
              <DraftTextInput
                value={cfg.textinfo.output_dir}
                onCommit={(next) => {
                  const latest = cfgRef.current;
                  patchConfig({
                    ...latest,
                    textinfo: { ...latest.textinfo, output_dir: next },
                  });
                }}
                placeholder="例如：D:\OBS\FireflyText"
                className="w-full rounded-xl border border-white/10 bg-black/35 px-3 py-1.5 text-white outline-none"
              />
            </div>
            <div>
              <label className="mb-1 block text-slate-400">当前播放模板</label>
              <DraftTextInput
                value={cfg.textinfo.current_template}
                onCommit={(next) => {
                  const latest = cfgRef.current;
                  patchConfig({
                    ...latest,
                    textinfo: { ...latest.textinfo, current_template: next },
                  });
                }}
                className="w-full rounded-xl border border-white/10 bg-black/35 px-3 py-1.5 text-white outline-none"
              />
            </div>
            <div>
              <label className="mb-1 block text-slate-400">队列行模板（支持 {"{index} {title} {artist} {user} {provider}"}）</label>
              <DraftTextInput
                value={cfg.textinfo.playlist_template}
                onCommit={(next) => {
                  const latest = cfgRef.current;
                  patchConfig({
                    ...latest,
                    textinfo: { ...latest.textinfo, playlist_template: next },
                  });
                }}
                className="w-full rounded-xl border border-white/10 bg-black/35 px-3 py-1.5 text-white outline-none"
              />
            </div>
          </div>
        </div>
      </div>

      {/* Audio Engine (Native Rodio vs mpv IPC), EBU R128 Loudness & Desktop Integration */}
      <div className="grid grid-cols-1 gap-5 xl:grid-cols-2 2xl:grid-cols-12">
        {/* Audio Backend & mpv IPC */}
        <div className="glass-panel min-w-0 space-y-4 rounded-3xl p-6 2xl:col-span-5">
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
                onClick={() => updateCfg((latest) => ({ ...latest, audio_backend: opt.id }))}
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
                    updateCfg((latest) => ({ ...latest, pause_fade_enabled: e.target.checked }))
                  }
                  className="accent-amber-400"
                />
              </div>

              {cfg.pause_fade_enabled !== false && (
                <div>
                  <div className="mb-1 flex justify-between text-slate-300">
                    <span>暂停淡出时长</span>
                    <span className="font-mono text-amber-300">
                      {sliderDrafts.pause_fade_ms ?? cfg.pause_fade_ms ?? 450} ms
                    </span>
                  </div>
                  <input
                    type="range"
                    min={0}
                    max={1500}
                    step={50}
                    value={sliderDrafts.pause_fade_ms ?? cfg.pause_fade_ms ?? 450}
                    onChange={(e) => {
                      const n = Number(e.target.value);
                      if (!Number.isFinite(n)) return;
                      const clamped = Math.max(0, Math.min(1500, Math.round(n)));
                      scheduleSlider("pause_fade_ms", clamped, (latest, v) =>
                        patchConfig({ ...latest, pause_fade_ms: v }),
                      );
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
        <div className="glass-panel min-w-0 space-y-4 rounded-3xl p-6 2xl:col-span-4">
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
                  updateCfg((latest) => ({
                    ...latest,
                    loudness: { ...latest.loudness, enabled: e.target.checked },
                  }))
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
                  {(sliderDrafts.target_lufs ?? cfg.loudness.target_lufs).toFixed(1)} LUFS
                </span>
              </div>
              <input
                type="range"
                min={-23}
                max={-9}
                step={0.5}
                value={sliderDrafts.target_lufs ?? cfg.loudness.target_lufs}
                onChange={(e) =>
                  scheduleSlider("target_lufs", Number(e.target.value), (latest, v) =>
                    patchConfig({
                      ...latest,
                      loudness: { ...latest.loudness, target_lufs: v },
                    }),
                  )
                }
                className="w-full accent-emerald-400"
              />
            </div>

            <div className="grid grid-cols-2 gap-3">
              <div>
                <div className="mb-1 flex justify-between text-slate-300">
                  <span>最大增益上限</span>
                  <span className="font-mono text-amber-300">
                    +{(sliderDrafts.max_gain_db ?? cfg.loudness.max_gain_db).toFixed(0)} dB
                  </span>
                </div>
                <input
                  type="range"
                  min={0}
                  max={12}
                  step={1}
                  value={sliderDrafts.max_gain_db ?? cfg.loudness.max_gain_db}
                  onChange={(e) =>
                    scheduleSlider("max_gain_db", Number(e.target.value), (latest, v) =>
                      patchConfig({
                        ...latest,
                        loudness: { ...latest.loudness, max_gain_db: v },
                      }),
                    )
                  }
                  className="w-full accent-amber-400"
                />
              </div>
              <div>
                <div className="mb-1 flex justify-between text-slate-300">
                  <span>最大衰减下限</span>
                  <span className="font-mono text-sky-300">
                    {(sliderDrafts.min_gain_db ?? cfg.loudness.min_gain_db).toFixed(0)} dB
                  </span>
                </div>
                <input
                  type="range"
                  min={-18}
                  max={-3}
                  step={1}
                  value={sliderDrafts.min_gain_db ?? cfg.loudness.min_gain_db}
                  onChange={(e) =>
                    scheduleSlider("min_gain_db", Number(e.target.value), (latest, v) =>
                      patchConfig({
                        ...latest,
                        loudness: { ...latest.loudness, min_gain_db: v },
                      }),
                    )
                  }
                  className="w-full accent-sky-400"
                />
              </div>
            </div>

            {/* 5D Word-Level Lyrics & Cross-Source Enrichment */}
            <div className="space-y-2.5 border-t border-white/10 pt-3.5">
              <div className="flex items-center justify-between">
                <span className="font-semibold text-emerald-300">5 维逐字歌词与跨源补全引擎</span>
                {(sliderDrafts.lyric_offset_ms ?? cfg.lyric_offset_ms ?? 0) !== 0 && (
                  <button
                    onClick={() => {
                      if (sliderTimersRef.current["lyric_offset_ms"]) {
                        window.clearTimeout(sliderTimersRef.current["lyric_offset_ms"]);
                        delete sliderTimersRef.current["lyric_offset_ms"];
                      }
                      delete sliderPendingRef.current["lyric_offset_ms"];
                      setSliderDrafts((prev) => {
                        if (!("lyric_offset_ms" in prev)) return prev;
                        const next = { ...prev };
                        delete next["lyric_offset_ms"];
                        return next;
                      });
                      fireflyApi.setLyricOffsetMs(0).catch(() => {});
                    }}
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
                    {(sliderDrafts.lyric_offset_ms ?? cfg.lyric_offset_ms ?? 0) >= 0
                      ? `+${sliderDrafts.lyric_offset_ms ?? cfg.lyric_offset_ms ?? 0}`
                      : sliderDrafts.lyric_offset_ms ?? cfg.lyric_offset_ms ?? 0}{" "}
                    ms
                  </span>
                </div>
                <input
                  type="range"
                  min={-2000}
                  max={2000}
                  step={50}
                  value={sliderDrafts.lyric_offset_ms ?? cfg.lyric_offset_ms ?? 0}
                  onChange={(e) =>
                    scheduleSlider("lyric_offset_ms", Number(e.target.value), (_latest, v) => {
                      fireflyApi.setLyricOffsetMs(v).catch(() => {});
                    })
                  }
                  className="w-full accent-emerald-400"
                />
              </div>

              <label className="flex cursor-pointer items-center justify-between gap-2 rounded-xl border border-white/10 bg-white/[0.03] px-3 py-2 text-slate-200">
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
                    updateCfg((latest) => ({ ...latest, auto_enrich_lyrics: e.target.checked }))
                  }
                  className="shrink-0 accent-emerald-400"
                />
              </label>

              <label className="flex cursor-pointer items-center justify-between gap-2 rounded-xl border border-white/10 bg-white/[0.03] px-3 py-2 text-slate-200">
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
                    updateCfg((latest) => ({
                      ...latest,
                      upgrade_lrc_to_karaoke: e.target.checked,
                    }))
                  }
                  className="shrink-0 accent-emerald-400 disabled:opacity-40"
                />
              </label>
            </div>
          </div>
        </div>

        {/* Windows Desktop Ecosystem (SMTC + Auto Update) */}
        <div className="glass-panel flex min-w-0 flex-col justify-between space-y-4 rounded-3xl p-6 xl:col-span-2 2xl:col-span-3">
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
                onChange={(e) =>
                  updateCfg((latest) => ({ ...latest, close_to_tray: e.target.checked }))
                }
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
                onChange={(e) =>
                  updateCfg((latest) => ({ ...latest, preserve_queue_on_exit: e.target.checked }))
                }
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
                onChange={(e) =>
                  updateCfg((latest) => ({ ...latest, smtc_enabled: e.target.checked }))
                }
                className="accent-amber-400"
              />
            </label>

            <label className="flex cursor-pointer items-center justify-between rounded-xl border border-white/10 bg-white/[0.03] px-3 py-2.5 text-xs text-slate-200">
              <div>
                <div className="font-medium">启动自动检查更新</div>
                <div className="text-[11px] text-slate-400">优先中国高速镜像（Ed25519 验签），不可达自动回退 GitHub</div>
              </div>
              <input
                type="checkbox"
                checked={cfg.auto_check_updates}
                onChange={(e) =>
                  updateCfg((latest) => ({ ...latest, auto_check_updates: e.target.checked }))
                }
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
            {checkingUpdate ? "正在检查新版本..." : "立即检查新版本"}
          </button>
        </div>
      </div>

      {/* v0.4.0 Singer Stage Fusion & External Player Capture Card */}
      <div className="glass-panel min-w-0 space-y-4 rounded-3xl p-5 sm:p-6">
        <div className="flex flex-wrap items-center justify-between gap-3">
          <div className="flex items-center gap-2">
            <Mic className="h-4 w-4 text-amber-300" />
            <h2 className="text-base font-bold text-white">唱见舞台融合与外源采集（全民K歌 / GSMTC / 进程频谱隔离）</h2>
          </div>
          <label className="flex cursor-pointer items-center gap-2 rounded-full border border-amber-300/35 bg-amber-400/10 px-3 py-1 text-xs font-medium text-amber-100">
            <input
              type="checkbox"
              checked={capCfg.enabled}
              onChange={(e) => patchCapture({ enabled: e.target.checked })}
              className="accent-amber-400"
            />
            启用多源舞台融合
          </label>
        </div>

        <p className="text-xs leading-relaxed text-slate-400">
          纯只读采集全民K歌双轨逐字歌词与毫秒级 PCM 时钟，以及 QQ音乐 / 网易云 / 酷狗 / Apple Music / Spotify 等外部播放器，并按「全民K歌优先 &gt; 点歌台与外部播放器」自动路由至 OBS 歌词、频谱与桌面提词窗。
        </p>

        <div className={`grid grid-cols-1 gap-3 md:grid-cols-2 xl:grid-cols-3 ${!capCfg.enabled ? "opacity-50" : ""}`}>
          <label className="flex cursor-pointer items-center justify-between gap-3 rounded-xl border border-white/10 bg-white/[0.03] px-3.5 py-2.5 text-xs text-slate-200">
            <div>
              <div className="font-medium text-white">全民K歌 PC 原生只读采集</div>
              <div className="text-[11px] text-slate-400">零注入采集双轨逐字+音译与 PCM 进度，最小化不卡词</div>
            </div>
            <input
              type="checkbox"
              checked={capCfg.wesing_enabled}
              disabled={!capCfg.enabled}
              onChange={(e) => patchCapture({ wesing_enabled: e.target.checked })}
              className="accent-amber-400"
            />
          </label>

          <label className="flex cursor-pointer items-center justify-between gap-3 rounded-xl border border-white/10 bg-white/[0.03] px-3.5 py-2.5 text-xs text-slate-200">
            <div>
              <div className="font-medium text-white">WinRT GSMTC 通用外部播放器</div>
              <div className="text-[11px] text-slate-400">自动识别 QQ/网易云/酷狗/Apple Music/Spotify 并防自身回环</div>
            </div>
            <input
              type="checkbox"
              checked={capCfg.gsmtc_enabled}
              disabled={!capCfg.enabled}
              onChange={(e) => patchCapture({ gsmtc_enabled: e.target.checked })}
              className="accent-cyan-400"
            />
          </label>

          <label className="flex cursor-pointer items-center justify-between gap-3 rounded-xl border border-white/10 bg-white/[0.03] px-3.5 py-2.5 text-xs text-slate-200">
            <div>
              <div className="font-medium text-white">外部播放器自动跨源补逐字歌词</div>
              <div className="text-[11px] text-slate-400">自动为 GSMTC 歌曲匹配 QQ/网易云/酷狗逐字词、振假名与音译</div>
            </div>
            <input
              type="checkbox"
              checked={capCfg.gsmtc_auto_enrich_lyrics}
              disabled={!capCfg.enabled || !capCfg.gsmtc_enabled}
              onChange={(e) => patchCapture({ gsmtc_auto_enrich_lyrics: e.target.checked })}
              className="accent-emerald-400"
            />
          </label>

          <label className="flex cursor-pointer items-center justify-between gap-3 rounded-xl border border-white/10 bg-white/[0.03] px-3.5 py-2.5 text-xs text-slate-200">
            <div>
              <div className="font-medium text-white">GSMTC 默认忽略浏览器标签页</div>
              <div className="text-[11px] text-slate-400">防止直播时 Edge / Chrome / Firefox 看网页视频误抢占 OBS</div>
            </div>
            <input
              type="checkbox"
              checked={capCfg.gsmtc_ignore_browsers}
              disabled={!capCfg.enabled || !capCfg.gsmtc_enabled}
              onChange={(e) => patchCapture({ gsmtc_ignore_browsers: e.target.checked })}
              className="accent-sky-400"
            />
          </label>

          <label className="flex cursor-pointer items-center justify-between gap-3 rounded-xl border border-white/10 bg-white/[0.03] px-3.5 py-2.5 text-xs text-slate-200">
            <div>
              <div className="font-medium text-white">进程树独占 WASAPI 频谱隔离</div>
              <div className="text-[11px] text-slate-400">仅抓播放器进程树声音，彻底屏蔽麦克风人声与游戏杂音</div>
            </div>
            <input
              type="checkbox"
              checked={capCfg.process_loopback_spectrum}
              disabled={!capCfg.enabled}
              onChange={(e) => patchCapture({ process_loopback_spectrum: e.target.checked })}
              className="accent-fuchsia-400"
            />
          </label>

          <label className="flex cursor-pointer items-center justify-between gap-3 rounded-xl border border-white/10 bg-white/[0.03] px-3.5 py-2.5 text-xs text-slate-200">
            <div>
              <div className="font-medium text-white">OBS 点歌板同步展示外部演唱曲目</div>
              <div className="text-[11px] text-slate-400">全民K歌/外部开播时点歌板主卡片同步显示演唱曲目（队列保留）</div>
            </div>
            <input
              type="checkbox"
              checked={capCfg.show_external_on_board}
              disabled={!capCfg.enabled}
              onChange={(e) => patchCapture({ show_external_on_board: e.target.checked })}
              className="accent-amber-400"
            />
          </label>
        </div>

        {/* Singer Auto-Ducking & Holding Countdown (WeSing Prior) */}
        <div className={`grid grid-cols-1 gap-3 border-t border-white/10 pt-3 md:grid-cols-3 ${!capCfg.enabled ? "opacity-50" : ""}`}>
          <label className="flex cursor-pointer items-center justify-between gap-3 rounded-xl border border-amber-300/25 bg-amber-400/[0.06] px-3.5 py-2.5 text-xs text-slate-200">
            <div>
              <div className="font-semibold text-amber-100">全民K歌唱见自动避让（推荐）</div>
              <div className="text-[11px] text-slate-400">全民K歌开唱瞬间平滑淡出暂停萤幕点歌 BGM，不丢进度</div>
            </div>
            <input
              type="checkbox"
              checked={capCfg.auto_pause_internal_on_prior}
              disabled={!capCfg.enabled}
              onChange={(e) => patchCapture({ auto_pause_internal_on_prior: e.target.checked })}
              className="shrink-0 accent-amber-400"
            />
          </label>

          <label className="flex cursor-pointer items-center justify-between gap-3 rounded-xl border border-white/10 bg-white/[0.03] px-3.5 py-2.5 text-xs text-slate-200">
            <div>
              <div className="font-medium text-white">全民K歌停唱宽限后自动续播 BGM</div>
              <div className="text-[11px] text-slate-400">停唱过完宽限期后淡入续播刚避让暂停的 BGM（手动暂停不会误恢复）</div>
            </div>
            <input
              type="checkbox"
              checked={capCfg.auto_resume_internal_after_holding}
              disabled={!capCfg.enabled || !capCfg.auto_pause_internal_on_prior}
              onChange={(e) =>
                patchCapture({ auto_resume_internal_after_holding: e.target.checked })
              }
              className="shrink-0 accent-emerald-400"
            />
          </label>

          <div className="rounded-xl border border-white/10 bg-white/[0.03] px-3.5 py-2.5 text-xs">
            <div className="flex items-center justify-between text-slate-200">
              <span className="font-medium">全民K歌暂停宽限防闪切</span>
              <span className="font-mono font-semibold text-amber-200">
                {sliderDrafts.prior_holding_secs ?? capCfg.prior_holding_secs}s
              </span>
            </div>
            <input
              type="range"
              min={0}
              max={60}
              step={1}
              value={sliderDrafts.prior_holding_secs ?? capCfg.prior_holding_secs}
              disabled={!capCfg.enabled}
              onChange={(e) =>
                scheduleSlider("prior_holding_secs", Number(e.target.value), (_latest, v) =>
                  patchCapture({ prior_holding_secs: v }),
                )
              }
              className="mt-1.5 w-full accent-amber-400"
            />
            <div className="mt-0.5 text-[10px] text-slate-400">
              喝水/切歌暂停期间冻结 OBS 歌词不回跳，超时释放且防旧外源幽灵复活
            </div>
          </div>
        </div>

        {/* External GSMTC Players Auto-Ducking & Auto-Resume */}
        <div className={`grid grid-cols-1 gap-3 border-t border-white/10 pt-3 md:grid-cols-3 ${!capCfg.enabled || !capCfg.gsmtc_enabled ? "opacity-50" : ""}`}>
          <label className="flex cursor-pointer items-center justify-between gap-3 rounded-xl border border-cyan-400/25 bg-cyan-500/[0.06] px-3.5 py-2.5 text-xs text-slate-200">
            <div>
              <div className="font-semibold text-cyan-100">外部播放器开播自动避让 BGM</div>
              <div className="text-[11px] text-slate-400">Apple Music / QQ / 网易云 / 酷狗 / 汽水 / Spotify 开播时自动淡出暂停萤幕 BGM</div>
            </div>
            <input
              type="checkbox"
              checked={capCfg.auto_pause_internal_on_gsmtc}
              disabled={!capCfg.enabled || !capCfg.gsmtc_enabled}
              onChange={(e) => patchCapture({ auto_pause_internal_on_gsmtc: e.target.checked })}
              className="shrink-0 accent-cyan-400"
            />
          </label>

          <label className="flex cursor-pointer items-center justify-between gap-3 rounded-xl border border-white/10 bg-white/[0.03] px-3.5 py-2.5 text-xs text-slate-200">
            <div>
              <div className="font-medium text-white">外部播放器停播后自动续播 BGM</div>
              <div className="text-[11px] text-slate-400">外源暂停、播完或关闭后，经下方防抖宽限平滑淡入续播萤幕 BGM</div>
            </div>
            <input
              type="checkbox"
              checked={capCfg.auto_resume_internal_after_gsmtc}
              disabled={!capCfg.enabled || !capCfg.gsmtc_enabled || !capCfg.auto_pause_internal_on_gsmtc}
              onChange={(e) =>
                patchCapture({ auto_resume_internal_after_gsmtc: e.target.checked })
              }
              className="shrink-0 accent-emerald-400"
            />
          </label>

          <div className="rounded-xl border border-white/10 bg-white/[0.03] px-3.5 py-2.5 text-xs">
            <div className="flex items-center justify-between text-slate-200">
              <span className="font-medium">外源停播切歌防抖宽限</span>
              <span className="font-mono font-semibold text-cyan-200">
                {sliderDrafts.gsmtc_resume_grace_secs ?? capCfg.gsmtc_resume_grace_secs}s
              </span>
            </div>
            <input
              type="range"
              min={0}
              max={30}
              step={1}
              value={sliderDrafts.gsmtc_resume_grace_secs ?? capCfg.gsmtc_resume_grace_secs}
              disabled={!capCfg.enabled || !capCfg.gsmtc_enabled}
              onChange={(e) =>
                scheduleSlider("gsmtc_resume_grace_secs", Number(e.target.value), (_latest, v) =>
                  patchCapture({ gsmtc_resume_grace_secs: v }),
                )
              }
              className="mt-1.5 w-full accent-cyan-400"
            />
            <div className="mt-0.5 text-[10px] text-slate-400">
              防止外部播放器切换下一首歌的 1~2 秒空档误触发 BGM 闪播（推荐 3s）
            </div>
          </div>
        </div>

        {/* GSMTC Ignored Apps Editor */}
        <div className={`space-y-2.5 border-t border-white/10 pt-3 text-xs ${!capCfg.enabled || !capCfg.gsmtc_enabled ? "opacity-50" : ""}`}>
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div>
              <div className="font-medium text-white">GSMTC 自定义忽略应用（防止非音乐软件抢占舞台或触发避让）</div>
              <div className="text-[11px] text-slate-400">
                填写进程名或应用标识关键词（不区分大小写，如 PotPlayer64.exe、vlc.exe、Discord.exe）
              </div>
            </div>
            <div className="flex items-center gap-2">
              <input
                value={newIgnoredApp}
                disabled={!capCfg.enabled || !capCfg.gsmtc_enabled}
                onChange={(e) => setNewIgnoredApp(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key === "Enter") {
                    const entry = newIgnoredApp.trim();
                    if (
                      entry &&
                      !(capCfg.gsmtc_ignored_apps ?? []).some(
                        (a) => a.toLowerCase() === entry.toLowerCase(),
                      )
                    ) {
                      patchCapture({
                        gsmtc_ignored_apps: [...(capCfg.gsmtc_ignored_apps ?? []), entry],
                      });
                    }
                    setNewIgnoredApp("");
                  }
                }}
                placeholder="例如：PotPlayer64.exe"
                className="w-48 rounded-xl border border-white/10 bg-black/35 px-3 py-1.5 font-mono text-xs text-white outline-none focus:border-cyan-400/45"
              />
              <button
                type="button"
                disabled={!capCfg.enabled || !capCfg.gsmtc_enabled || !newIgnoredApp.trim()}
                onClick={() => {
                  const entry = newIgnoredApp.trim();
                  if (!entry) return;
                  if (
                    !(capCfg.gsmtc_ignored_apps ?? []).some(
                      (a) => a.toLowerCase() === entry.toLowerCase(),
                    )
                  ) {
                    patchCapture({
                      gsmtc_ignored_apps: [...(capCfg.gsmtc_ignored_apps ?? []), entry],
                    });
                  }
                  setNewIgnoredApp("");
                }}
                className="inline-flex items-center gap-1 rounded-xl border border-cyan-400/35 bg-cyan-500/15 px-3 py-1.5 text-xs font-medium text-cyan-200 hover:bg-cyan-500/25 disabled:opacity-40"
              >
                <Plus className="h-3.5 w-3.5" /> 添加忽略
              </button>
            </div>
          </div>

          {(capCfg.gsmtc_ignored_apps ?? []).length > 0 && (
            <div className="flex flex-wrap gap-1.5">
              {(capCfg.gsmtc_ignored_apps ?? []).map((app) => (
                <span
                  key={app}
                  className="inline-flex items-center gap-1.5 rounded-full border border-white/15 bg-white/[0.05] px-2.5 py-0.5 font-mono text-[11px] text-slate-200"
                >
                  {app}
                  <button
                    type="button"
                    onClick={() =>
                      patchCapture({
                        gsmtc_ignored_apps: (capCfg.gsmtc_ignored_apps ?? []).filter(
                          (a) => a !== app,
                        ),
                      })
                    }
                    className="text-slate-400 hover:text-rose-300"
                    title="移除该忽略项"
                  >
                    <Trash2 className="h-3 w-3" />
                  </button>
                </span>
              ))}
            </div>
          )}
        </div>
      </div>

      {/* Standalone PlayerCap v4 Compatible Server */}
      <PlayerCapCompatCard config={cfg} onUpdateConfig={(next) => patchConfig(next)} />
      </div>
    </div>
  );
};
