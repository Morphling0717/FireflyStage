# 萤幕 FireflyStage 下一代大版本架构设计与开发规划（v0.3.0 → v0.5.0）

> **文档状态**：正式架构设计基线（基于 **`v0.2.0` 稳定里程碑版** 代码实况重写）  
> **参考上游**：[`docs/PLAYERCAP_ANALYSIS.md`](./PLAYERCAP_ANALYSIS.md)（历史竞品源码审计，MIT 致谢 [`VTB-LINK/Metabox-Nexus-PlayerCap`](https://github.com/VTB-LINK/Metabox-Nexus-PlayerCap)）  
> **核心定位**：不是把萤幕改造成“另一个被动采集器”，而是把 **自主点歌与 BV 舞台 × 60fps 逐字卡拉OK特效字幕 × 真音频频谱 × 全民K歌/外部播放器智能融合** 打造成直播间一站式终极音乐舞台。

---

## 一、v0.2.0 真实代码基线与战略纠偏

此前的 [`PLAYERCAP_ANALYSIS.md`](./PLAYERCAP_ANALYSIS.md) 写于 `v0.1.2`。经历 `v0.1.3` ~ `v0.2.0` 的 7 个大里程碑后，萤幕已经夯实了大量底座能力——新规划必须从 **v0.2.0 真实代码出发**，避免重复造轮子，同时避开原方案中 4 个高维护成本的战略陷阱。

### 1.1 v0.2.0 已经就绪、可直接复用的关键底座

| 现有模块 | v0.2.0 已落地能力 | 下一代版本如何直接复用 |
| :--- | :--- | :--- |
| `crates/firefly-core/src/obs.rs` | Win32 进程探测 + OBS WebSocket v5 自动添加/更新三源（`board`/`video`/`lyrics`）+ 远程刷新缓存 + 自动开启「监听并输出」 | 新增的 `?widget=spectrum`（频谱源）和 `?widget=effect`（网易云特效镜像源）直接接入一键加源与刷新体系 |
| `crates/firefly-core/src/fonts.rs` | 零依赖 Win32 GDI 枚举本机 1800+ 已安装字体 | 60fps 特效字幕工坊与桌面提词窗直接复用字体选择器 |
| `crates/firefly-miaosic/src/providers/kugou.rs` | 已实现纯 Rust `decode_krc_bytes`（16 字节 XOR + Zlib）及 `[language:]` `type=1` 译文解析 | 仅需放开保留行时长、`<start,dur,0>` 逐字时间轴与 `type=0` 逐字音译 |
| `crates/firefly-miaosic/src/providers/qq_qrc.rs` & `qq.rs` | 已请求 `crypt=1` QRC + `trans` + `roma` 并完成 3DES-ECB + Zlib 解密 | 仅需在 `qq_qrc.rs` 保留 `(word_start, word_dur)` 并追加 `[kana:]` 振假名解析器 |
| `crates/firefly-miaosic/src/lyric.rs` | 已具备时间戳锚定 `align_active_lyrics`、防首句提前卡死、`[offset:]`、制作人行识别与清洗 | 向下兼容扩展 5 维歌词结构，沿用经过 19 首实曲验证的对齐防卡滞逻辑 |
| `crates/firefly-core/src/lib.rs` | 已具备 `play_generation` 异步代次守卫、防刷屏并发占位、3 次错误熔断、64 槽 FIFO 媒体代理、按天滚动日志、单实例托盘唤起与 JSON 备份恢复 | 演进为跨内外部音源的统一 `song_gen` 与舞台状态路由 |
| Workspace `Cargo.toml` | 已内置 `tokio-tungstenite 0.26`、`axum 0.8 (ws)`、`aes 0.8`、`cbc 0.1`、`md-5 0.10`、`flate2 1.0`、`base64 0.22`、`lofty 0.22`、`symphonia 0.5` | **除 Windows 平台底层 `windows` crate 外几乎零新增第三方依赖** |

### 1.2 必须坚持的 4 条架构原则（避坑指南）

1. **100% 纯 Rust 核心自研，严格跨平台编译保护**
   - 不引入 Go Sidecar 或外部运行时；所有 DSP、进程内存读取、CDP、WASAPI、多源路由均以原生 Rust Workspace Crate 实现。
   - 所有 Windows 专属 API（Win32 / COM / WinRT）严格隔离在 `#[cfg(target_os = "windows")]` 下，确保 GitHub Actions `ubuntu-latest` 的 `cargo test` 永远 100% 通过。
2. **外部播放器采取「2 王牌深度原生 + 1 通用降维通杀」，坚决不卷“8 播放器逆向军备竞赛”**
   - **王牌 1 · 全民K歌（`WeSing.exe`）**：唱见绝对刚需、GSMTC 抓不到、纯只读 PE 导出表 + RTTI 伴奏 PCM 时钟跨小版本极稳 → **深度原生**。
   - **王牌 2 · 网易云音乐 v3**：走 CDP（无脆弱 DLL 偏移）+ 独有的 **WebGL 官方特效歌词纯层镜像** → **深度原生**。
   - **降维通杀 · WinRT GSMTC + 萤幕内置全平台逐字查词器**：QQ 音乐（13 版 DLL 偏移表）、酷狗（改写已签名 `libcef.dll` 存在 Defender 报毒风险）、酷我（强绑 9.6.0.0）、汽水、Spotify、Apple Music 及浏览器网页，统一通过 **WinRT GSMTC** 零维护捕获 `(进程名/PID, 歌名, 歌手, 播放态, 进度)`，自动调用萤幕自带的 `firefly-miaosic` 全平台逐字词库补齐 **QRC/YRC/KRC 逐字歌词 + 日语振假名 + 逐字音译 + 高清封面**，再叠加上进程级 WASAPI Loopback 频谱！维护成本趋近于零。
3. **「舞台融合（Stage Fusion）」而非两个功能硬拼盘**
   - 独创 **「唱见自动避让」**：平时萤幕播观众点歌；主播打开全民K歌开唱瞬间，舞台路由器自动暂停萤幕点歌 BGM，OBS 无缝切至全民K歌逐字卡拉OK + 不串麦频谱；唱完关窗宽限倒计时结束后自动接回点歌队列。
   - BV 翻唱、本地伴奏、酷狗伴奏同样走跨源补词 + 60fps 逐字特效字幕 + 主播端悬浮透明穿透提词窗。
4. **默认普通权限启动，按需提权（保护 UIPI 拖拽体验）**
   - 内置点歌、60fps 特效字幕、内置 FFT 频谱、桌面穿透提词窗、GSMTC、普通权限播放器 WASAPI 进程回环与网易云 CDP **均无需管理员权限**。
   - 主程序默认普通用户权限启动（从桌面/资源管理器拖本地歌曲进窗口不被 Windows UIPI 拦截）；仅当全民K歌等只读内存采集遇到 `ERROR_ACCESS_DENIED` 时，提示主播一键按需提权。

---

## 二、总体目标架构与 Workspace 蓝图

```mermaid
flowchart TB
    subgraph Inputs["多维信号输入层"]
        I1["B站多房弹幕 / SC / OpenBLive<br/>firefly-liveroom"]
        I2["9 音源点歌 & BV 舞台<br/>firefly-miaosic (5维逐字词库 + 跨源补词)"]
        I3["外部播放器原生采集 (Windows)<br/>firefly-capture: WeSing / CloudMusic CDP / GSMTC"]
    end

    subgraph AudioDSP["双轨实时音频频谱层 (firefly-audiocap)"]
        A1["内置播放零开销 PCM Tap<br/>SymphoniaSource -> TapSource"]
        A2["外部进程级 WASAPI Loopback<br/>--audio-helper 子进程 + Win32 Job Object"]
        A3["共享 DSP 引擎<br/>Hann 窗 + 512 点 FFT + RMS/Peak + EMA-AGC"]
        A1 & A2 --> A3
    end

    subgraph Core["统一舞台编排内核 (firefly-core)"]
        C1["点歌队列 / 8级优先权 / SC / 规则引擎"]
        C2["对称式多源舞台路由器 (StageRouter)<br/>Prior(WeSing) > Normal(内置舞台 / 外部播放器)<br/>Holding 宽限 + 唱见自动避让 + FNV 防闪烁"]
        C3["统一播放时钟锚点<br/>server_ts_ms + live_position + lyric_offset_ms + song_gen"]
        I1 --> C1 --> C2
        I2 --> C1
        I3 --> C2
        C2 --> C3
    end

    subgraph Transport["双通道零背压传输层 (firefly-server)"]
        T1["业务控制通道<br/>/ws + /api/* (Snapshot / Progress / Config)"]
        T2["高频媒体通道 (Drop-Oldest 独立隔离)<br/>/ws/spectrum (频谱) + /ws/effect (网易云镜像)"]
        T3["媒体与安全代理<br/>/proxy/media (防盗链Range) + /proxy/image (SSRF防护CORS封面)"]
        T4["可选生态兼容层<br/>/playercap/ws + /playercap/audio-ws"]
    end

    subgraph Outputs["展示与控制终端 (apps/desktop)"]
        O1["主控台 + OBS 视觉工坊 (OBS WS v5 一键加源)"]
        O2["桌面悬浮透明穿透提词窗 (Tauri 独立窗)"]
        O3["OBS 独立模块化源 /overlay.html?widget=<br/>board | lyrics | spectrum | video | effect"]
    end

    C3 --> T1 & T4
    A3 --> T2 & T4
    I3 -->|"CSPRNG ingestToken"| T2
    T1 & T2 & T3 --> O1 & O2 & O3
```

### Workspace Crate 目录规划

```text
crates/
├── firefly-miaosic/        # [v0.3.0 升级] 5维逐字歌词模型 + QRC/YRC/KRC/振假名/音译 + 跨源补词 + LCS 字级音译借用 + lofty 内嵌歌词
├── firefly-audiocap/       # [v0.3.0 新建 / v0.4.0 扩展]
│   └── src/
│       ├── lib.rs          # 统一频谱帧 SpectrumFrame & 订阅者引用计数管理
│       ├── dsp.rs          # 零依赖 Hann 窗 + 512 点基-2 FFT + 对数频段映射 + RMS/Peak + EMA-AGC (-14dBFS)
│       ├── tap.rs          # 跨平台 rodio/SymphoniaSource 零开销 PCM Tap
│       ├── wasapi.rs       # [v0.4.0 cfg(windows)] VAD\Process_Loopback 进程树独占采集
│       └── helper.rs       # [v0.4.0 cfg(windows)] --audio-helper 自拉起子进程 + Job Object (KILL_ON_JOB_CLOSE)
├── firefly-capture/        # [v0.4.0 新建 / v0.5.0 扩展] 纯 Rust 外部播放器采集层
│   └── src/
│       ├── lib.rs          # ExternalPlayerSource trait / CapturedTrackState / 跨平台 stub
│       ├── router.rs       # 对称式多源优先级路由器（Prior / Normal / Holding / FNV / 唱见自动避让）
│       ├── winmem.rs       # [cfg(windows)] Toolhelp32 / OpenProcess(VM_READ) / VirtualQueryEx / AOB / PE 导出表 / MSVC RTTI
│       ├── cdp.rs          # [v0.5.0] 基于 tokio-tungstenite 的公共 CDP 客户端 + 4KB 脚本压缩器
│       ├── launch.rs       # [v0.5.0 cfg(windows)] cmd /c start 脱离父进程树 + Explorer Token 降权 + WindowsApps 拦截
│       └── players/
│           ├── wesing.rs   # [v0.4.0] 全民K歌纯只读内存 + RTTI 伴奏 PCM 时钟 + _Roma.qrc 防串歌
│           ├── gsmtc.rs    # [v0.4.0] WinRT GSMTC 通用外部播放器监听 + 进程名/PID 归属 + 自动查词补全
│           └── cloudmusic.rs # [v0.5.0] 网易云 v3 CDP + glShimJS/captureInjectJS WebGL 纯层镜像 + Win10 park / Win11 fadeout
├── firefly-core/           # 集成 StageRouter、song_gen、server_ts_ms 锚点、lyric_offset_ms、桌面提词窗状态与谱源调度
└── firefly-server/         # 新增 Drop-Oldest /ws/spectrum、/ws/effect、/ws/effect-ingest、/proxy/image 与可选 /playercap/*
```

---

## 三、里程碑一：`v0.3.0` — 视觉与歌词质变（零风险、全平台、立竿见影）

> **核心目标**：在不触碰任何 Windows 逆向/提权的前提下，先把萤幕自身的**歌词维度、OBS 视觉颜值、真实音频频谱与主播提词体验**直接拉到直播工具第一梯队。

### 3.1 5 维逐字歌词底座升级（`crates/firefly-miaosic`）

#### A. 向下兼容的数据模型（`crates/firefly-miaosic/src/lyric.rs`）

所有新字段均标注 `#[serde(default, skip_serializing_if = "Option::is_none")]` 或 `Vec::is_empty`，保证旧版前端/缓存 100% 兼容：

```rust
/// 单个逐字/逐音节卡拉OK时间片
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct LyricWord {
    /// 起始时间（秒，相对歌曲开头）
    pub start: f64,
    /// 持续时长（秒）
    pub duration: f64,
    /// 该字或音节文本
    pub text: String,
}

/// 日语振假名 <ruby> 分段
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct FuriganaSegment {
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ruby: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct LyricLine {
    /// 行起始时间（秒）
    pub time: f64,
    /// 行结束时间（秒，来自 QRC/YRC/KRC 行时长或下一行起始推断）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_time: Option<f64>,
    pub text: String,
    /// 逐字卡拉OK时间轴（有值时启用 60fps 逐字扫光/发光，空时平滑退化为逐行）
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub words: Vec<LyricWord>,
    /// 行内绑定的逐字音译时间轴（可与原文分字独立对齐）
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub roma_words: Vec<LyricWord>,
    /// 日语振假名分段（QQ [kana:] 原生解析生成）
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub furigana: Vec<FuriganaSegment>,
}
```

同步在 `lyric.rs` 中补充三项核心算法：
1. **`lyric_display_start(line) -> f64`**：解决 YRC 长引子行首字早于行标的问题，取 `line.words.first().map(|w| w.start.min(line.time)).unwrap_or(line.time)`。
2. **`is_pure_music_lyrics(tracks) -> bool`（形状门控）**：仅当有效歌词仅 1 行（含“纯音乐/请欣赏/Instrumental”）或 2 行（第 0 行为歌名、第 1 行为纯音乐提示）时判定为纯音乐并清空无意义歌词，避免误杀正常曲目。
3. **`align_active_lyrics_rich(tracks, pos_secs)`**：在现有时间戳锚定算法基础上，同步返回 `(Option<LyricContext>, Option<LyricLine /*trans*/>, Option<LyricLine /*roma*/>)`，让 `lang == "roma"` 正式接入核心渲染管线。

#### B. 全平台逐字词源解封清单

| 平台文件 | 改造点 | 具体实现要点 |
| :--- | :--- | :--- |
| **`qq_qrc.rs` + `qq.rs`** | 解封 QRC 逐字 + `[kana:]` 振假名 | 新增 `parse_qrc_rich(raw) -> Vec<LyricLine>` 保留 `[start,dur]` 与 `word(start_ms,dur_ms)`；实现 **`[kana:]` 振假名解析器**（全曲汉字/`々`/全角数字游标守恒校验，任意错位安全降级不乱标）；保留 `roma` 轨道（若 `roma` 也是 QRC 格式同步解析 `roma_words`）。 |
| **`netease.rs`** | 升级 `/weapi/song/lyric/v1` | 请求参数增补 `yv: -1, ytv: -1, yrv: -1, rv: -1`；新增 YRC 解析器（解析 `[line_start,line_dur](word_start,word_dur,0)词` + `ytlrc`/`tlyric` + `yromalrc`/`romalrc`）；对纯汉字粤语行实现「单字数 == 罗马音节数」自动合成逐字 `roma_words`。 |
| **`kugou.rs`** | 扩展 `parse_krc_lyrics` | 保留行时长 `end_time` 与 `<offset_ms,dur_ms,0>字` 转绝对时间 `LyricWord`；解析 `[language:]` JSON 中 `type == 0` 逐字音译数组绑定至 `roma_words`；**严格执行防错位铁律：`timed_idx += 1` 必须在跳过空行/0词行之前执行**，并限制 `[language:]` Base64 解码上限（如 512KB）防 OOM。 |
| **`local.rs`** | `lofty` 内嵌歌词 + 多后缀侧车 | 依次查找同名 `.krc` / `.qrc` / `.yrc` / `.lrc` 侧车文件；若无侧车，用已引入的 `lofty` 读取 ID3 `USLT`/`SYLT`、Vorbis `LYRICS`、MP4 `©lyr` 内嵌歌词。 |
| **新增 `lyric_matcher.rs`** | 跨源智能补词 + LCS 字级音译借用 | ① 针对 **B站 BV 翻唱、本地曲库、酷我、咪咕、或缺失逐字/音译的曲目**，按归一化 `(清洗后歌名, 歌手, 时长±5s)` 并发查询 QQ(QRC+振假名) → 网易云(YRC) → 酷狗(KRC+逐字音译)；<br/>② 若主词已有逐字但缺音译，移植 **O(N×M) LCS 字序对齐**（附日语小假名折叠表 `ぁ→あ`/`っ→つ`，绝不折叠浊音）+ 公共边界分组，把酷狗 KRC 逐字音译精准贴到主歌词逐字时间轴上！ |

### 3.2 高精度 60fps 时钟同步协议（`firefly-core` + `firefly-server`）

当前 `ProgressTick` 为 4Hz（250ms），逐字卡拉OK直接用会一顿一顿。升级方案：
- `NowPlaying` 与 `EngineEvent::ProgressTick` 新增：
  - `server_ts_ms: i64`（服务端发布该进度时的 Epoch 毫秒）
  - `is_paused: bool`
  - `playback_rate: f32`（音频为 `1.0`，视频同步当前倍速 `0.5..2.0`）
  - `lyric_roma: Option<LyricLine>`
- `AppConfig` 新增 `lyric_offset_ms: i32`（范围 `-2000 .. +2000`，支持主播按蓝牙/虚拟声卡延迟热调歌词提前量，默认 `0`）。
- **防 `NaN` 序列化**：所有进入 `ProgressTick` 的浮点值使用接受式判断 `if v >= 0.0 && v <= max` 过滤，防止 `NaN`/`Infinity` 破坏 JSON 广播。
- **前端 60fps 无抖动插值**：
  ```ts
  // 当 playing 时，rAF 每帧用本地 performance.now() 相对上次 ProgressTick 到达时刻外推：
  const livePos = isPaused
    ? anchorPos
    : Math.min(duration, anchorPos + ((performance.now() - anchorPerfMs) / 1000) * playbackRate);
  const lyricTime = Math.max(0, livePos + lyricOffsetMs / 1000);
  ```
- **服务端 `live_position()` 外推**：新 OBS 浏览器源连入或刷新时，服务端基于最近一次 `PositionSample` 单调时刻实时外推出精确位置（暂停态严禁外推），打开即同步、零跳变。

### 3.3 60fps 独立特效字幕渲染器 & 桌面悬浮穿透提词窗（`apps/desktop`）

1. **升级 `LyricsWidgetConfig`（`config.rs` & `types.ts`）**：
   - 新增 `effect_style`: `"karaoke_sweep"`（卡拉OK渐进扫光，默认）| `"spring_glow"`（逐字弹跳发光）| `"apple_depth"`（Apple Music 多行景深模糊滚动）| `"neon_stroke"`（霓虹渐变描边）| `"clean_broadcast"`（高对比清晰直播字幕）
   - 新增 `show_roma: bool`（默认 `true`）、`show_furigana: bool`（默认 `true`）、`stroke_width: u8`（文字描边 0..6px）、`shadow_strength: f32`、`active_glow: bool`
   - 全部参数在 `OverlayStudio` 的「独立歌词源」专属面板实时所见即所得调试，并支持一键同步进 OBS。
2. **新建 `apps/desktop/src/components/LyricStage.tsx`**：
   - 同一组件同时驱动 **OBS 独立歌词源（`?widget=lyrics`）** 与 **Tauri 桌面悬浮穿透提词窗**。
   - **卡拉OK渐进扫光实现**：每个字按 `progress = clamp((lyricTime - w.start) / w.duration, 0, 1)` 渲染精确的线性渐变蒙版 `linear-gradient(90deg, accent ${p}%, base ${p}%)` + `background-clip: text`；`spring_glow` 额外叠加轻微 `translateY(-2px)` 与 `text-shadow` 发光曲线；日语 `<ruby>` 振假名优雅置顶标注；无逐字数据时平滑退化为柔和行高亮切换。
3. **Tauri v2 桌面悬浮透明穿透提词窗（`desktop-lyrics`）**：
   - 新增轻量化独立 HTML 入口 `desktop-lyrics.html`（只订阅当前歌词 + 进度，内存开销极低）。
   - `src-tauri` 新增 Tauri 命令：`toggle_desktop_lyrics_window`、`set_desktop_lyrics_click_through(bool)`、`reset_desktop_lyrics_position`。
   - 窗口配置：`transparent: true`, `decorations: false`, `always_on_top: true`, `skip_taskbar: true`；支持悬停显示极简工具条（锁定穿透 / 提前量 ±100ms / 字号 / 关闭），点击「锁定穿透」后调用 `window.set_ignore_cursor_events(true)`，并可在主控台顶栏或系统托盘右键一键解锁/开关！

### 3.4 内置真实音频频谱引擎（`crates/firefly-audiocap`）与封面流光代理

1. **新建 `crates/firefly-audiocap`（Phase 1：跨平台内置零开销频谱）**：
   - **`dsp.rs`**：零外部 FFT 依赖，自研 512 点实数基-2 Cooley-Tukey FFT + Hann 窗函数，将 256 个频率 bin 按对数听觉尺度聚合为 **32 根平滑频谱柱（`[u8; 32]` 0..255）** + 立体声 `rms` + `peak_l` / `peak_r`；
   - **移植 EMA-AGC 视觉归一化（关键参数）**：
     - 目标视觉响度：`-14.0 dBFS`；
     - 静音门限：`-70.0 dBFS`（低于门限时衰减归零，绝不抬升底噪）；
     - EMA 平滑时间常数：`1.3s`，前 `1.3s` 内若突发电平突增 `> 10 dB` 自动重置快速收敛防过冲；
     - 最大自动增益封顶：`+30.0 dB`；
     - 输出带峰值下落平滑（Attack 快、Decay 慢），让安静民谣和炸裂电音在 OBS 里视觉动感都极佳。
   - **`tap.rs`**：在 `crates/firefly-core/src/decoder.rs` 的 `SymphoniaSource` 外包装极轻量的 `TapSource`，仅在 `subscriber_count > 0`（有 OBS 频谱源或主控台订阅）时将解码后的 `f32` PCM 写入无锁环形缓冲给独立 DSP 线程（~30fps 产出 `SpectrumFrame`），**零订阅者时零 FFT 计算、零 CPU 占用**。
2. **独立高频通道与安全图片代理（`crates/firefly-server`）**：
   - **`GET /ws/spectrum`**：独立 WebSocket 端点，发送端采用 **Drop-Oldest（容量为 2 的有界通道，满时丢弃旧帧写入最新帧）**，慢 OBS 客户端绝不阻塞音频解码或业务 WS。帧格式采用轻量 JSON 或 40 字节紧凑二进制帧（`[magic, ver, flags, rms, peakL, peakR, 32 bands...]`）。
   - **`GET /proxy/image?url=...`**：带严格 **SSRF 防护**（仅放行 `http/https`、校验域名解析后拒绝回环 `127.0.0.0/8` / 私有网段 `10.0.0.0/8` / `172.16.0.0/12` / `192.168.0.0/16` / `169.254.0.0/16` / IPv6 `::1`/`fc00::/7`）、内存 LRU 缓存（最大 32 张）与单图 10MB 体积上限，附带 `Access-Control-Allow-Origin: *`，让前端 Canvas 零跨域提取封面主色调，驱动点歌板与频谱的动态流光氛围灯！
3. **OBS 独立频谱源（`?widget=spectrum`）**：
   - 新增 `SpectrumWidgetConfig`（柱状律动 `bars` / 镜像对称 `mirror` / 圆形环绕 `ring` / 曲线波浪 `wave`，支持跟随封面主色或自定义渐变色、灵敏度、宽高与透明度）。
   - 接入 `obs.rs` 一键加源体系（源名称：`萤幕 · 音频频谱`），同时把点歌板卡片里原本 3 根纯 CSS 假跳动条替换为真实频谱响应！

### 3.5 `v0.3.0` 验收标准（已全部达成并发布）
- [x] QQ / 网易云 / 酷狗实曲返回真实 `words` 逐字数组；QQ 日语歌解析出正确 `<ruby>` 振假名且零错位；酷狗 KRC 逐字音译与译文零错行；BV 翻唱与本地歌曲成功跨源匹配逐字歌词。
- [x] OBS `?widget=lyrics` 在 60fps 下无抖动扫光，支持动态调节 `lyric_offset_ms` 即时生效；桌面悬浮提词窗穿透开关与缩窗自适应正常。
- [x] OBS `?widget=spectrum` 播放音频时实时响应，暂停后平滑回落至零；关闭所有频谱源后后端 DSP 线程进入零 CPU 休眠；`/proxy/image` 拦截 `http://127.0.0.1` 等内网 SSRF 探测返回 `403`。
- [x] Linux CI `cargo test` 全绿；Windows 打包体积增长控制在 `+1.5 MiB` 以内（实测 NSIS `7.31 MiB` / MSI `9.79 MiB`）。

---

## 四、里程碑二：`v0.4.0` — 唱见舞台融合（全民K歌 + GSMTC + 进程级 WASAPI 频谱 + 多源路由）

> **核心目标**：让唱见主播彻底告别 PlayerCap + 点歌机双开割裂体验，实现 **全民K歌 / 任意外部播放器 ↔ 萤幕点歌舞台** 无缝切换与智能联动。

### 4.1 新建 `crates/firefly-capture`（纯 Rust Windows 采集内核）

新增依赖：`[target.'cfg(windows)'.dependencies] windows = { version = "0.58", features = [...] }`（覆盖 Win32 Process/Memory/Window/JobObject/COM/WASAPI 与 WinRT `Media_Control`）。

#### A. 通用抽象与只读内存底座（`winmem.rs`）
- 封装安全只读句柄 `ProcessMemory`（仅申请 `PROCESS_VM_READ | PROCESS_QUERY_INFORMATION`，**绝不写入目标进程内存、绝不注入 DLL**）：
  - `find_processes_by_name(exe)`（`CreateToolhelp32Snapshot`）
  - `find_module_base(pid, dll_name)`（32/64 位模块枚举）
  - `read_bytes` / `read_u32` / `read_f32` / `read_utf16_cstring`（ATL `CString` 安全读，带长度硬上限防越界）
  - `parse_pe_export_rva(module_bytes, export_name)`（解析 32 位 PE 导出表，定位 `CreateLyricHost`）
  - `find_msvc_rtti_vtable(module_bytes, type_descriptor_name)`（扫描 `.?AVCAudioDecodeForPCM@@\0` 定位虚表地址）
  - `scan_committed_private_heap(predicate)`（`VirtualQueryEx` 仅扫 `MEM_COMMIT & MEM_PRIVATE & PAGE_READWRITE`，单次扫描控制耗时 < 15ms）
- 若 `OpenProcess` 返回 `ERROR_ACCESS_DENIED (5)`，向上汇报 `CapturePermissionState::NeedsElevation`，UI 明确提示「检测到目标播放器运行在更高权限，点击以管理员权限重启萤幕以采集」。

#### B. 全民K歌（`WeSing.exe`）零硬编码原生采集器（`players/wesing.rs`）
完整复现经实战验证的零固定偏移采集链：
1. **三态窗口状态机**：
   - `EnumWindows` 匹配 `WeSing.exe` 主窗口（标题格式 `全民K歌 - <歌名>`）及 `CLyricRenderWnd`；
   - **仅当 `CLyricRenderWnd` 可见/存在（`PhasePlaying`）时上报活跃态**，伴奏加载期（`PhaseLoading`）绝不提前抢占 OBS；
   - `GetGUIThreadInfo` 检测 `GUI_INMOVESIZE`，拖动窗口 1 秒内冻结暂停判定防误闪烁。
2. **双轨逐字歌词与防串歌音译（`KSongsLyric.dll`）**：
   - 经 PE 导出表找 `CreateLyricHost` → 定位首条 `CALL (0xE8)` → 解析构造中 `mov [edi], vtable (C7 07)` → 堆扫 `LyricHost` 实例；
   - 读 `+0x0C` 轨 0 主歌词（`.qrc`）与 `+0xEC` 轨 2 音译（`_Roma.qrc`）的 `vector<LyricEntry*>` 与 `CharElement`（文本 / 起始秒 / 时长秒）；
   - **防串歌铁律**：严格比对轨 2 的 ATL `CString` 路径是否等于主轨路径把 `.qrc` 替换为 `_Roma.qrc`，不相等则丢弃轨 2（彻底杜绝无音译新歌串出上一首的音译）。
3. **双层毫秒级播放时钟**：
   - **主时钟（`KSongsAVCapture.dll`）**：MSVC RTTI 定位 `CAudioDecodeForPCM` 虚表 → 堆扫含 `*_accompany.pcm` 的唯一实例 → 读取 `total_bytes (+0x0C)` 与 `decoded_bytes (+0x10)`，换算 `pos = decoded / 176400.0`（44.1kHz × 16bit × 2ch）——**全民K歌最小化或拖窗时照常毫秒级精准推进**，同时直接从路径 `...\<mid>\<mid>_accompany.pcm` 提取准确 14 位 `songMID` 拼接 800×800 高清封面！
   - **双 5 秒速率自检 + 兜底**：连续检验 `Δpos / Δwall ∈ [0.95, 1.05]`，遇到罕见非 44.1kHz 伴奏时单曲自动降级回退到 AOB 排版结构时钟 + 最小化线性外推。

#### C. WinRT GSMTC 通用外部播放器采集器（`players/gsmtc.rs`）
- 使用 WinRT `GlobalSystemMediaTransportControlsSessionManager::RequestAsync()` 监听系统全部媒体会话；
- **防回环过滤**：自动忽略 `SourceAppUserModelId` 匹配自身（`firefly-stage-desktop` / `FireflyStage`）的会话；
- 自动映射已知播放器友好名与真实出声进程名（例如 **Apple Music 映射至真正出声的 `AMPLibraryAgent.exe`** 而非 `AppleMusic.exe`；QQ 音乐 / 酷狗 / 酷我 / 汽水 / Spotify / Edge / Chrome 各自匹配对应进程树 PID）；
- 读取 `Title`、`Artist`、`PlaybackStatus`、`TimelineProperties`（`Position` / `EndTime` / `LastUpdatedTime`），结合内嵌缩略图或自动调用 `firefly-miaosic::lyric_matcher` 拉取 **逐字卡拉OK + 振假名 + 逐字音译 + 高清封面**（异步回写受 `song_gen` 保护）！

### 4.2 进程级 WASAPI Loopback 独立子进程（`crates/firefly-audiocap` Phase 2）

1. **零额外可执行文件自拉起**：
   - 在 `apps/desktop/src-tauri/src/main.rs` 入口最前检查命令行参数 `--audio-helper --pid <PID>`，若命中则跳过 Tauri GUI 与单实例锁，直接进入极轻量的 WASAPI 音频采集循环！
2. **Win10 2004+ 进程树独占捕获（`wasapi.rs`）**：
   - 调用 `ActivateAudioInterfaceAsync("VAD\\Process_Loopback", ...)` 配合 `AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS { TargetProcessId, ProcessLoopbackMode: INCLUDE_TARGET_PROCESS_TREE }`；
   - **只捕获目标播放器（如 `WeSing.exe` / `cloudmusic.exe` / `AMPLibraryAgent.exe`）的音频，彻底隔离主播麦克风人声、游戏音效与连麦语音**。
3. **内核级零孤儿隔离（`helper.rs`）**：
   - 父进程创建 Win32 `CreateJobObjectW` + `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` 绑定子进程句柄：即便主程序崩溃或被任务管理器强杀，Windows 内核也会在毫秒内同步终止采集子进程；
   - 通过子进程 `stdout` 输出定长 PCM / 频谱二进制帧给主进程 `firefly-audiocap` 广播至 `/ws/spectrum`；
   - **按需生命周期**：零前端订阅者或当前无活跃外部播放器时，不启动或自动回收子进程，**空闲 CPU 占用严格为 0%**。

### 4.3 对称式多源舞台路由器与独创「唱见自动避让」（`StageRouter`）

在 `FireflyEngine` 上方新增统一的舞台输出层 `StageSourceView`（驱动 OBS `?widget=lyrics` / `?widget=spectrum` / 桌面提词窗）：

| 路由分组 | 默认成员 | 抢占与释放规则 |
| :--- | :--- | :--- |
| **优先组 (`Prior`)** | `全民K歌 (WeSing)`（可配置增减） | 一进入 `Playing` 立即无条件抢占舞台输出；暂停时进入 **`Holding` 宽限倒计时**（默认 15s，防唱见切歌/喝水期间屏幕乱跳），超时或彻底停播后释放，并**清空普通组残留的旧暂停态防止“幽灵复活”**。 |
| **普通组 (`Normal`)** | `萤幕内置点歌/BV舞台` + `外部播放器 (GSMTC / 网易云)` | 组内按最近活跃时间戳 `active_at`（最后播放者优先）无缝切源；同内容切源通过 **FNV-1a 哈希去重**，杜绝 OBS 闪屏。 |

**萤幕独创「唱见自动避让」开关（`AppConfig::stage_router`）**：
- `auto_pause_internal_on_prior: bool`（默认 `true`）：检测到全民K歌开唱瞬间，自动暂停正在播放的萤幕点歌 BGM（不丢进度、不切掉当前歌）；
- `auto_resume_internal_after_holding: bool`（默认 `false`，可选开启）：全民K歌彻底关唱并过完宽限期后，自动恢复刚才暂停的点歌 BGM 或播放下一首！
- OBS URL 同步支持 `?source=auto`（默认路由）| `?source=internal`（锁死仅展示点歌台）| `?source=wesing`（锁死仅展示全民K歌）。

### 4.4 `v0.4.0` 验收标准
- [ ] 全民K歌开唱瞬间自动接管 OBS 逐字歌词 + 逐字音译 + 进程级频谱（对着麦克风说话频谱完全不动），最小化/拖动全民K歌窗口歌词进度照常毫秒级丝滑推进；切到无音译新歌零串词。
- [ ] 开启「唱见自动避让」后，全民K歌开唱自动暂停萤幕 BGM，关唱后不幽灵复活旧暂停外部播放器。
- [ ] 打开 QQ 音乐 / 酷狗 / Spotify / 浏览器放歌，WinRT GSMTC 零配置自动识别并由萤幕跨源补出逐字卡拉OK歌词 + 独立进程频谱。
- [ ] 强杀主进程（`taskkill /F`）验证 `--audio-helper` 子进程被 Job Object 瞬杀，任务管理器零残留。

---

## 五、里程碑三：`v0.5.0` — 独立特效字幕舞台（Folia 18 套文字 PV）× PlayerCap v4 纯 Rust 兼容层 × 浏览器端第三方模组生态【已完成落地】

> **架构演进说明**：经过实机评估，相较于脆弱的「网易云 Chromium 91 CDP Canvas 镜像」，自建 **AGPL-3.0 独立透明文字 PV 特效舞台（`/effect.html`）+ 18 套内置引擎 + 纯 Rust PlayerCap v4 兼容服务（8765）+ 浏览器沙盒 Folium ZIP 模组导入** 具备 100% 跨音源通用（点歌台 / 全民K歌 / 全外部播放器全部享用）、纯透明底直叠 OBS、零第三方进程注入与双生态通吃的压倒性优势，已于 `v0.5.0` 全量完成并实机验收。

### 5.1 独立特效字幕舞台（`/effect.html` · 物理隔离于轻量歌词源）
- [x] **许可证合规**：Workspace 全面升级为 **AGPL-3.0-only**，补齐 `LICENSE`、`NOTICE.md`、`nebbiaRaindrop.LICENSE.txt`（MIT）。
- [x] **音频真频谱与节拍引擎（`firefly-audiocap`）**：新增 5 感知频段（`bass/low_mid/mid/vocal/treble`）、Spectral Flux 节拍/重拍/人声起始检测与 512 线性频段 `LinearAudioFrame`。
- [x] **18 套全量特效引擎 + 6 套动态背景**：DOM 极速（6 套）+ Canvas 2D（4 套）+ PixiJS 8（4 套：`sonnet`/`tempera`/`lumiere`/`hanabi`）+ Raw WebGL（`nebbia`）+ Three.js 3D（3 套：`metaphor`/`machi`/`diorama`）；`scripts/verify-effect-bundle-isolation.mjs` 自动守卫确保主控台、点歌板与轻量歌词源零包体积污染。
- [x] **OBS WebSocket v5 第 5 独立源**：一键加源与缓存刷新原生支持 `萤幕 · 特效字幕源`（`/effect.html`）。

### 5.2 纯 Rust 独立 PlayerCap v4 兼容服务（`127.0.0.1:8765`，零 Node 依赖）
- [x] `crates/firefly-server/src/playercap.rs`：独立监听、支持热启停与端口热切换，兼容 HTTP（`/health-check` / `/service-status` / `/status` / `/song_info` / `/all_lyrics` / `/lyric`）、`/ws`、`/sse`、分播放器路由 `/{player}/*` 及字节级精确 `WATV` v1 二进制 `/audio-ws`（48B 头 + 512 × `f32` 频段 + UTF-8 播放器名）。
- [x] 在「OBS 视觉工坊」与「规则与引擎」均提供实时状态面板（运行态 / 端口冲突提示 / 客户端计数 / 映射源 / 一键复制端点）。

### 5.3 本地浏览器沙盒第三方特效模组系统（兼容 Folium 1.x / 2.x ZIP）
- [x] `crates/firefly-core/src/effect_mods.rs` + `/api/effects/mods/*` + `/effects/{mod_id}/{*path}`：纯 Rust 安全解压（防 Zip Slip、禁符号链接、流式防炸弹、后缀白名单、硬拦截含 Node `main` 字段模组）。
- [x] `apps/desktop/src/folia-effect/mods/foliumModHost.tsx`：浏览器端完整 `FoliumStageContext` 宿主与动态参数面板，已使用上游真实 `visualizer52hz.zip`（16 文件，含 `vendor/pixi.min.mjs`）与定制 PixiJS 8 `blue-morpho` 模组端到端透明渲染验收通过。
- [x] **v0.5.0 正式版地毯式稳定性封版**：完成全画幅多比例特效适配（16:9 / 16:10 / 21:9 / 32:9 / 4:3 / 1:1 / 9:16 及一键匹配屏幕/OBS 画布）、B 站 BV 全模式免歌词与倍速隔离、内外播放器音画同步（含 GSMTC 暂停恢复零跳变）与桌面悬浮提词窗独立解耦，通过全量单测与实机 Computer-Use 验收。

### 5.4 明确放进「按需插件池」的远期项（不阻塞主线）
以下高维护成本模块在有真实高频用户反馈后再按需接入，绝不在主线里过早背债：
- 网易云音乐 v3 / 汽水音乐 / Spotify CDP 深度适配器（GSMTC + 萤幕内置查词 + 自研 18 套文字 PV 已覆盖绝大多数直播场景）；
- QQ 音乐 / 酷狗音乐离线内存偏移与 `signatures.json` 云端热更新系统；
- 多直播平台弹幕源（抖音 / 快手 / 虎牙 / YouTube）。

---

## 六、开发执行顺序与工程质量红线

### 6.1 推荐开发冲刺顺序（每步独立可测、可提交、可回滚）

```text
v0.3.0 (建议率先启动，预计 3 个干净 PR/提交阶段):
  ├── Sprint 3A: firefly-miaosic 5维逐字歌词底座 (QRC+振假名 / 网易云YRC / 酷狗KRC逐字音译 / lofty内嵌 / 跨源补词+LCS)
  ├── Sprint 3B: firefly-core 60fps 时钟锚点 + LyricStage.tsx 5套特效字幕 + Tauri 桌面悬浮穿透提词窗
  └── Sprint 3C: firefly-audiocap (内置 PCM Tap + 512点FFT + EMA-AGC) + /ws/spectrum + /proxy/image 封面流光 + OBS 一键加频谱源

v0.4.0 (唱见大升级):
  ├── Sprint 4A: firefly-capture 基础框架 + 全民K歌 WeSing 纯只读内存/RTTI PCM 时钟/双轨音译采集
  ├── Sprint 4B: WinRT GSMTC 通用外部播放器采集 + 自动跨源补逐字词
  └── Sprint 4C: firefly-audiocap 进程级 WASAPI Loopback (--audio-helper + Job Object) + StageRouter 唱见自动避让

v0.5.0 (网易云特效与生态):
  ├── Sprint 5A: 网易云 v3 CDP + WebGL 特效歌词纯层镜像 + /ws/effect + OBS ?widget=effect 智能双轨
  └── Sprint 5B: 可选 PlayerCap 协议兼容端点 + 全链路实机压测与 v0.5.0 封版
```

### 6.2 全程强制工程红线

1. **零破坏性升级**：所有新增 `AppConfig` / `OverlayConfig` / `LyricLine` / `NowPlaying` 字段必须 `#[serde(default)]`，`v0.2.0` 的 `firefly.db` 升级到 `v0.3.0` / `v0.4.0` / `v0.5.0` 零迁移报错、零丢失配置与歌单。
2. **性能与背压红线**：
   - 任何 30~60fps 高频数据（频谱、特效帧）**严禁复用业务 `/ws` 通道**，必须走独立 Drop-Oldest 通道；
   - 无前端订阅频谱/镜像时，后台 FFT 与 WASAPI 子进程必须保持 0% CPU 休眠。
3. **跨平台 CI 红线**：每个 Sprint 提交前必须保证 `cargo test --workspace --exclude firefly-stage-desktop`（Linux 兼容）、`cargo check -p firefly-stage-desktop`（Windows）与 `pnpm exec tsc --noEmit` 全部 0 错误 0 警告。
4. **安全与合规红线**：
   - `/proxy/image` 必须通过 SSRF 内网地址拦截单测；
   - `/ws/effect-ingest` 必须通过 CSPRNG token 常量时间校验；
   - 内存采集模块严格只读（`PROCESS_VM_READ | PROCESS_QUERY_INFORMATION`），绝不写第三方进程内存或磁盘 DLL；
   - 在 `README.md` 与软件关于页清晰署名致谢 `VTB-LINK/Metabox-Nexus-PlayerCap`（MIT License）。
