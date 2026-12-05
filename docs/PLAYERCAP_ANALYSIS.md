# Metabox-Nexus-PlayerCap vs 萤幕（FireflyStage）深度源码对比与纯 Rust 迁移规划

> 本文档基于对两个仓库完整源码的逐模块审计生成，供 **萤幕 FireflyStage** 后续纯 Rust 架构演进（特效字幕、多播放器监控与进程级频谱）作为技术设计与落地的权威参考：
> - **Metabox-Nexus-PlayerCap**（[`VTB-LINK/Metabox-Nexus-PlayerCap`](https://github.com/VTB-LINK/Metabox-Nexus-PlayerCap)，MIT License，Go，Windows 专用多播放器采集与推送引擎）
> - **FireflyStage / 萤幕**（[`Morphling0717/FireflyStage`](https://github.com/Morphling0717/FireflyStage)，MIT License，纯 Rust + Tauri v2 + React，B站直播自动点歌 & BV 点视频工作台）

---

## 一、全局定位与核心差异总览

两个项目虽然都服务于直播/VTB 场景的 OBS 音乐呈现，但处于音乐直播链路中**完全互补的上下游位置**：

```mermaid
flowchart LR
    subgraph PlayerCap["PlayerCap（外部播放器采集层）"]
        P1["全民K歌 / QQ / AppleMusic<br/>进程只读内存扫描"]
        P2["网易云 / 酷狗 / 汽水 / Spotify / 酷我<br/>CDP 调试 + 窗口/内核"]
        P3["WASAPI 进程级 Loopback<br/>独立 Helper + FFT 频谱"]
        P4["网易云 WebGL 特效歌词<br/>纯层 Canvas 镜像"]
        R["多源优先级路由器<br/>(Prior / Normal / Holding)"]
        P1 & P2 --> R
        P3 & P4 --> WS1["WS / SSE / 二进制流"]
        R --> WS1
    end

    subgraph Firefly["萤幕 FireflyStage（自主点歌与舞台工作台）"]
        F1["B站直播间多房弹幕<br/>Direct WSS + OpenBLive v2"]
        F2["9 大音源搜索/拉流/登录<br/>firefly-miaosic"]
        F3["点歌/切歌/黑名单/权限规则<br/>firefly-core plugins"]
        F4["纯 Rust 音频内核 + EBU R128<br/>rodio / symphonia / mpv"]
        F5["BV 视频双模式 + 后台审片<br/>Range 防盗链代理"]
        F6["所见即所得 OBS 视觉工坊<br/>6 套皮肤 + 局域网遥控"]
        F1 --> F3 --> F2 --> F4 & F5 --> F6
    end
```

### 全维度能力对照表

| 维度 | Metabox-Nexus-PlayerCap | 萤幕 FireflyStage（v0.1.2 现状） | 谁领先 / 互补价值 |
| :--- | :--- | :--- | :--- |
| **核心形态** | 纯后端采集服务（无内置播放、无主控 GUI，OBS 页跳线上） | 一体化桌面端（Tauri v2 主控台 + 托盘 + 内置 OBS 静态托管 + 局域网遥控） | **互补**：萤幕交互与闭环远胜 |
| **自主点歌 & 弹幕联动** | 🚫 无（需主播手动在外部播放器切歌） | ✅ 9 音源泛搜/指定源/伴奏、B站多房弹幕、OpenBLive v2、投票切歌、黑名单、BV 视频审片 | **萤幕绝对优势** |
| **外部桌面播放器监控** | ✅ **8 大播放器同时监控**（全民K歌/网易云/QQ/酷狗/汽水/AppleMusic/Spotify/酷我）+ 优先级抢占路由 | 🚫 无（[smtc.rs](../apps/desktop/src-tauri/src/smtc.rs) 仅对外发布 SMTC，不监听外部播放器） | **PlayerCap 绝对优势**（唱见刚需！） |
| **歌词维度** | ✅ 逐字卡拉OK (`text_detailed`) + 译文 (`sub_text`) + 行/逐字音译 (`roma_text_detailed`) + 日语振假名 (`furigana`) | ⚠️ 仅逐行 LRC + 译文（**重大发现：QQ QRC 逐字已解密但被洗掉了，音译抓回来了但被内核忽略了**） | **PlayerCap 领先，萤幕可极低成本补齐** |
| **特效字幕 / 特效歌词** | ✅ 网易云原生 WebGL 特效歌词纯层镜像（30fps JPEG + 屏外保活）+ 线上逐字特效编辑器生态 | ⚠️ 6 套卡片皮肤 + 静态 3 行纯文本歌词（无逐字扫光、无滚动景深、无外部特效镜像） | **PlayerCap 领先** |
| **实时音频波形/频谱** | ✅ **进程级 WASAPI Loopback** + 512 点 FFT + RMS + L/R 峰值 + EMA-AGC 视觉归一化 | ⚠️ 仅 3 根纯 CSS 假动画条（`animate-eq-1/2/3`），无真实 PCM FFT 频谱 | **PlayerCap 领先** |
| **播放响度控制** | 仅波形视觉归一化（不改真实音量） | ✅ 真·纯 Rust **ITU-R BS.1770-4 / EBU R128** 播放响度均衡 + 声卡热切换 | **萤幕领先** |
| **分发形态与运行权限** | 纯 Go 单 exe，需管理员权限（读内存/酷狗补丁走 UAC），仅 Windows | ~6.75 MiB NSIS 安装包，零外部依赖（目标用户均为直播主播，对 OBS/PlayerCap 级别的 UAC 提权无心理门槛） | **萤幕桌面端集成度胜出，且完全可放开手脚用管理员级系统能力** |

> [!NOTE]
> **目标用户画像与架构原则（已锚定）**：
> 1. **核心用户即主播群体**：目标用户普遍长期使用 OBS（常开管理员游戏捕获）、虚拟声卡与 PlayerCap，**弹 UAC / 管理员权限完全不是阻力**。所有架构取舍均围绕 **真实直播效果、功能完整度、长期逆向维护成本与软件稳定性** 展开。
> 2. **100% 纯 Rust 核心自研**：不依赖 Go Sidecar，所有采集、DSP、路由、协议逻辑均以原生 Rust Workspace Crate 实现，仅前端界面与 OBS 叠加层使用 React/TypeScript。

---

## 二、重点一：「特效字幕 / 特效歌词」深度拆解

直播场景中的“特效字幕”实际包含**两层完全不同但彼此互补的技术路线**：

### 宝藏 1A：PlayerCap 的「网易云原生 WebGL 特效歌词纯层镜像」

PlayerCap 的核心杀手锏之一是**直接零损捕获网易云音乐 v3 官方内置的 WebGL 特效歌词画面（动态流光、粒子、动效歌词）并镜像给 OBS**。核心代码位于 [effect.go](https://github.com/VTB-LINK/Metabox-Nexus-PlayerCap/blob/main/player/cloudmusic/effect/effect.go)、[park.go](https://github.com/VTB-LINK/Metabox-Nexus-PlayerCap/blob/main/player/cloudmusic/park/park.go) 和 [server/effect.go](https://github.com/VTB-LINK/Metabox-Nexus-PlayerCap/blob/main/server/effect.go)。

其工程实现踩平了大量 Chromium/Windows 暗坑：

1. **纯层只读捕获（绝不改源 Canvas，绝不漏工具栏）**
   - 网易云启动时注入 `--remote-debugging-port=9222` 及 4 个防后台节流/防遮挡参数（见 [process.go](https://github.com/VTB-LINK/Metabox-Nexus-PlayerCap/blob/main/player/cloudmusic/watchdog/process.go#L30-L36)）。
   - **早期 `document-start` Hook (`glShimJS`)**：在页面刚起、尚未建立 WebGL 上下文前，经 `Page.addScriptToEvaluateOnNewDocument` 劫持 `HTMLCanvasElement.prototype.getContext`，对所有 `webgl*` 上下文强制注入 `preserveDrawingBuffer: true`（[effect.go](https://github.com/VTB-LINK/Metabox-Nexus-PlayerCap/blob/main/player/cloudmusic/effect/effect.go#L116-L123)）。这样无需 `Page.reload`（重载会卡死网易云），随时 `drawImage` 都能 100% 命中当前帧。
   - **只读 Backing Store**：通过 `requestAnimationFrame`（30fps 节流）把 `#lyric-effect-canvas-id` 用 `drawImage` 复制到 **3 块内部画布池**（超大窗口仅对快照画布降采样至宽 1920，绝不碰源 Canvas 尺寸防崩溃）。因为抓的是 WebGL Backing Store，**天然不包含网易云顶栏/底栏/进度条 DOM 层**。
   - **解决 Chromium 91 `toBlob` 主线程饥饿**：网易云内嵌 Chromium 91 忙时 `toBlob` 回调会被拖延 200~400ms。PlayerCap 实现了**120ms 断流检测**：一旦在途 `toBlob` 超过 120ms 未返回，立刻用独立 `syncCan` 画布同步 `toDataURL('image/jpeg', q)` 以 10fps 兜底顶上，并用帧序号 `seq > sentSeq` 丢弃迟到的旧 `toBlob` 帧（[effect.go](https://github.com/VTB-LINK/Metabox-Nexus-PlayerCap/blob/main/player/cloudmusic/effect/effect.go#L185-L235)）。
   - **CDP 4096 字节防断连压缩**：网易云 3.1.38 的 CDP 单条消息超 ~4KB 会直接断连，所以注入脚本发送前经过 `compactJS()` 剔除注释和缩进（[effect.go](https://github.com/VTB-LINK/Metabox-Nexus-PlayerCap/blob/main/player/cloudmusic/effect/effect.go#L97-L110)）。

2. **防穿帮门控与“屏外泊车保活”**
   - **20ms 详情页滑动侦测 (`showingExprJS`)**：网易云退出歌曲详情页时 `style` 不变，真正动的是 `getComputedStyle(#vinyl-page-container).transform` 的 `ty`。一旦 `|ty| > 3px` 立即门控停发帧，OBS 冻结在最后一张干净特效帧，**绝不闪出网易云主页**（[effect.go](https://github.com/VTB-LINK/Metabox-Nexus-PlayerCap/blob/main/player/cloudmusic/effect/effect.go#L244-L256)）。
   - **屏外泊车 (`park.go`)**：Win10 下最小化网易云会导致 Chromium 停帧，PlayerCap 把窗口移到虚拟桌面包围盒外 `x >= 30000`（多屏安全），同时把原窗口坐标落盘到 `mbx-cloudmusic-park.json`（主程序崩溃重启后自动救回窗口），切回前台自动飞回。
   - **重要避坑情报**：[park.go](https://github.com/VTB-LINK/Metabox-Nexus-PlayerCap/blob/main/player/cloudmusic/park/park.go#L291-L300) 实测验证 **Windows 11（尤其 24H2）的 DWM 会强制暂停屏外不可见 Chromium 窗口合成**，因此 Win11 下必须自动禁用 `park` 改走 `fadeout`。

3. **安全与零背压广播**
   - 注入脚本通过 `ws://127.0.0.1:<port>/cloudmusicv3/effect-ingest?t=<CSPRNG-token>` 回传帧，Upgrade 前常量时间校验 token 防本机其它软件伪造帧。
   - 对 OBS 端（`/cloudmusicv3/effect-ws`）采用 **Drop-Oldest 丢最旧帧** 策略，慢客户端绝不拖垮采集端。

> [!TIP]
> **对萤幕的双轨战略**：既然主播普遍用过 PlayerCap 且非常买账网易云官方动效，**“网易云原生 WebGL 纯层镜像（宝藏 1A）”与“萤幕自有全平台 60fps 透明逐字特效字幕（宝藏 1B）”应该双轨并行、全部拿下**——网易云切特效页时自动出原汁原味的官方 WebGL 特效镜像，切换到全民K歌、点歌队列、QQ/酷狗/汽水/BV 时无缝切回萤幕自带的高颜值透明逐字卡拉OK特效字幕。

---

### 宝藏 1B：全维逐字卡拉OK特效字幕引擎（萤幕离它只差临门一脚）

审计 `FireflyStage` 现有代码后发现，萤幕其实已经把最难的一半底座写好了，只是在最后一步把逐字和音译数据截断了：

| 萤幕现状文件 | 已经做到的能力 | 当前被“浪费/截断”的环节 | 改造工作量 |
| :--- | :--- | :--- | :---: |
| [qq_qrc.rs](../crates/firefly-miaosic/src/providers/qq_qrc.rs#L466-L502) | ✅ 已纯 Rust 实现 QQ QRC 3DES-ECB + Zlib 完整解密，且 `qq.rs` 已请求 `qrc=1, trans=1, roma=1` | ❌ `normalize_qrc_to_lrc()` 把 `[start,dur]` 和每个字的 `(word_start,word_dur)` 全正则剥离降级成普通 LRC；也没解析 QRC 里自带的 `[kana:]` 日语振假名 | **极小**（直接保留即可） |
| [netease.rs](../crates/firefly-miaosic/src/providers/netease.rs#L427-L456) | ✅ WEAPI 加密与扫码登录完善 | ❌ 只调 `/weapi/song/lyric`，未调 `/weapi/song/lyric/v1`（加 `yv=-1, ytv=-1, yrv=-1, rv=-1` 即可直接拿到网易云 YRC 逐字 + `romalrc`） | **极小** |
| [kugou.rs](../crates/firefly-miaosic/src/providers/kugou.rs#L502-L553) | ✅ 搜词+下载完整，且 workspace 已引入 `flate2` | ❌ 显式传了 `fmt=lrc` 而不是 `fmt=krc`（KRC 解密只需 16 字节固定 XOR + Zlib，即可拿逐字 + 内嵌 `[language:]` 翻译 + 逐字音译） | **小** |
| [lyric.rs](../crates/firefly-miaosic/src/lyric.rs#L5-L26) & [lib.rs](../crates/firefly-core/src/lib.rs#L2220-L2234) | ✅ 有 `Lyrics` / `LyricContext` | ❌ `LyricLine` 无 `words` / `furigana` / `end_time`；`compute_active_lyrics()` 彻底忽略了 `lang == "roma"`；`ProgressTick` 只有 4Hz（250ms）且无单调时间锚点 | **中** |
| [ObsOverlayView.tsx](../apps/desktop/src/components/ObsOverlayView.tsx#L490-L509) | ✅ 6 套高颜值皮肤 + 实时 Studio 预览 | ❌ 歌词区仅为静态 3 行 `<div>`，且所有组件绑死在单一 `/overlay.html`，无法拆成独立的透明特效字幕源 | **中** |

**PlayerCap 值得直接吸收的歌词数据模型与算法精髓**（见 [player.go](https://github.com/VTB-LINK/Metabox-Nexus-PlayerCap/blob/main/player/player.go#L14-L90)）：
1. **五维统一歌词行结构**：`text`（原文）+ `sub_text`（译文）+ `roma_text`（行音译）+ `text_detailed`（逐字时间戳/时长）+ `roma_text_detailed`（独立逐字/逐音节音译时间轴）+ `furigana`（`[{ text, ruby? }]` 日语振假名分段）。
2. **`LyricDisplayStart` 提前上屏公式**（[player.go](https://github.com/VTB-LINK/Metabox-Nexus-PlayerCap/blob/main/player/player.go#L435-L454)）：当 YRC 长引子行首字时间早于 LRC 行标时（如 `A-A-All` 首字 10.92s、行标 14.58s），按 `min(lineTime, detailed.Timestamp) + offset` 上屏，解决长引子卡词问题。
3. **QQ 原生 `[kana:]` 振假名解析器**（[furigana.go](https://github.com/VTB-LINK/Metabox-Nexus-PlayerCap/blob/main/player/qqmusic/furigana.go)）：无需引入任何几十 MB 的日语分词库！直接解析 QQ QRC 解密后的 `[kana:]` 标签，通过**全曲目标字符（汉字、`々`、全角数字）游标守恒校验**，精准生成 `<ruby>` 分段，任一处错位安全降级不乱标。
4. **独立特效字幕渲染层（给萤幕升级）**：给 `NowPlaying` / `ProgressTick` 增加 `server_ts_ms` 锚点，前端用 `requestAnimationFrame` 做 **60fps 无抖动时间插值**，拆分 `/overlay.html?widget=lyrics|card|spectrum|video|effect|full` 独立模块化源，内置 **卡拉OK渐进扫光（`background-clip: text`）、逐字上浮发光（Spring Glow）、Apple Music 景深滚动模糊、霓虹描边/荧光粒子、三行注音（振假名 `<ruby>` + 原文 + 逐字音译 + 译文）** 等真·特效字幕。

---

## 三、重点二：多播放器监控（特别是全民K歌）深度拆解

### 1. 全民K歌（`WeSing.exe`）零硬编码地址捕获全链路

PlayerCap 对全民K歌的逆向工程水平非常高，完全**不依赖固定内存地址（跨重启/跨小版本稳定）**，且纯只读、不写内存、不注入 DLL。核心代码分布在 [wesing.go](https://github.com/VTB-LINK/Metabox-Nexus-PlayerCap/blob/main/player/wesing/wesing.go)、[memory.go](https://github.com/VTB-LINK/Metabox-Nexus-PlayerCap/blob/main/player/wesing/proc/memory.go)、[finder.go](https://github.com/VTB-LINK/Metabox-Nexus-PlayerCap/blob/main/player/wesing/lyric/finder.go)、[reader.go](https://github.com/VTB-LINK/Metabox-Nexus-PlayerCap/blob/main/player/wesing/lyric/reader.go)、[roma.go](https://github.com/VTB-LINK/Metabox-Nexus-PlayerCap/blob/main/player/wesing/lyric/roma.go)、[pcm.go](https://github.com/VTB-LINK/Metabox-Nexus-PlayerCap/blob/main/player/wesing/lyric/pcm.go)、[timer.go](https://github.com/VTB-LINK/Metabox-Nexus-PlayerCap/blob/main/player/wesing/lyric/timer.go)、[songinfo.go](https://github.com/VTB-LINK/Metabox-Nexus-PlayerCap/blob/main/player/wesing/lyric/songinfo.go)。

完整数据链如下：

```mermaid
flowchart TD
    A["1. 进程与窗口状态机<br/>WeSing.exe (32位)"] -->|"EnumWindows"| B["识别窗口:<br/>'全民K歌 - <歌名>' + 'CLyricRenderWnd'<br/>IsIconic + GetGUIThreadInfo(GUI_INMOVESIZE)"]
    B -->|"仅 PhasePlaying 触发抢占"| C["2. 歌词 + 音译提取<br/>KSongsLyric.dll"]
    C -->|"PE 导出表 -> CreateLyricHost<br/>-> 首条 CALL (0xE8)<br/>-> mov [edi], vtable (C7 07)<br/>-> 堆扫实例"| D["LyricHost 实例<br/>+0x0C 轨0 主歌词 (.qrc)<br/>+0xEC 轨2 音译 (_Roma.qrc)"]
    D -->|"vector<LyricEntry*> (+0x48/+0x4C)<br/>CharElement: +0x00 文本, +0x04 起始秒, +0x08 时长秒"| E["逐字歌词 + 逐字音译<br/>(不依赖界面音译开关)"]

    B --> F["3. 双层毫秒级播放时钟"]
    F -->|"首选 (最小化/拖窗照常走!)"| G["KSongsAVCapture.dll<br/>RTTI 找 CAudioDecodeForPCM 虚表<br/>堆扫 *_accompany.pcm 唯一实例<br/>+0x0C 总字节 / +0x10 已解字节 ÷ 176400"]
    F -->|"兜底 (PCM 采样率异常/停滞时)"| H["AOB 扫排版结构<br/>单行 30/45 | 双行 28/42<br/>pickAdvancing + altWatch + 最小化外推"]
    G -->|"路径直接带 14 位 songMID"| I["4. 元数据与高清封面<br/>堆扫 UTF-16 JSON songname/mid<br/>+ m_strAlbumID 拼 800×800 封面"]
```

#### 全民K歌模块中最惊艳的 5 个工程细节：
1. **伴奏 PCM 解码器作为主时钟（[pcm.go](https://github.com/VTB-LINK/Metabox-Nexus-PlayerCap/blob/main/player/wesing/lyric/pcm.go)）**：
   - 全民K歌最小化或被拖动时，UI 渲染线程的歌词时间会冻结，导致普通内存读法全线暂停。
   - PlayerCap 通过 MSVC RTTI（`.?AVCAudioDecodeForPCM@@\0`）动态定位 `KSongsAVCapture.dll` 的伴奏解码器虚表，读取已解码字节数除以 `176400`（44.1kHz × 16bit × 2ch），每 50ms 推进 8820 字节！**最小化照常精准推进、直接拿到精确总时长、从文件路径 `...\<mid>\<mid>_accompany.pcm` 直接获得准确 `songMID`**。
   - 内置**双 5 秒速率自检**（检验 `Δpos / Δwall ∈ [0.95, 1.05]`），万一遇到非 44.1kHz 伴奏自动单曲降级回退到 UI 排版结构时钟。
2. **双轨音译路径防串歌校验（[roma.go](https://github.com/VTB-LINK/Metabox-Nexus-PlayerCap/blob/main/player/wesing/lyric/roma.go#L144-L188)）**：
   - 切歌到无音译曲目时，全民K歌内存的轨 2 仍残留上一首的音译数据。通过比对轨 2 的 ATL `CString` 路径是否严格等于主轨路径把 `.qrc` 换成 `_Roma.qrc`，彻底消灭上一首音译串到下一首的问题。
3. **拖窗防误判暂停（[memory.go](https://github.com/VTB-LINK/Metabox-Nexus-PlayerCap/blob/main/player/wesing/proc/memory.go#L254-L265)）**：
   - 用 `GetGUIThreadInfo` 检查 `GUI_INMOVESIZE`，主播拖动全民K歌窗口导致 UI 时间短暂卡顿的 1 秒内不会误发暂停事件。
4. **Loading 阶段不抢占主路由（[wesing.go](https://github.com/VTB-LINK/Metabox-Nexus-PlayerCap/blob/main/player/wesing/wesing.go#L297-L306)）**：
   - 全民K歌下载伴奏加载可能长达十几秒，期间没声没词，因此只在 `CLyricRenderWnd` 真正出现（`PhasePlaying`）时才抢占 OBS 输出，做到“一开唱立刻无缝切入”。
5. **Rust 移植友好度极高**：
   - 整套逻辑只用到极少的 Win32 只读 API（`CreateToolhelp32Snapshot`, `OpenProcess(PROCESS_VM_READ | PROCESS_QUERY_INFORMATION)`, `VirtualQueryEx`, `ReadProcessMemory`, `EnumWindows`, `GetGUIThreadInfo`），用 Rust 的 `windows` crate 可以非常干净地移植到萤幕；对已开启管理员权限的主播环境开箱即用，且纯只读不写内存、杀软兼容性好。

---

### 2. 其余 7 大播放器监控方案全景对照与纯 Rust 移植策略

排除了 UAC 顾虑后，决定 8 大播放器纯 Rust 落地策略的核心变量是：**「上游客户端更新后的逆向维护成本」vs「捕获精度」**。

| 播放器 | PlayerCap 捕获方式 | 核心黑科技 / 真实痛点 | 上游更新维护成本 | **萤幕纯 Rust 落地策略** |
| :--- | :--- | :--- | :---: | :--- |
| **全民K歌** `wesing` | 纯只读进程内存 | PE 导出表 + RTTI PCM 时钟 + 双轨逐字/音译，跨重启/跨小版本稳定 | 🟡 低 | **🔥 必做 Rust 原生内置**（唱见第一刚需，GSMTC 完全拿不到） |
| **网易云音乐 v3** `cloudmusicv3` | CDP (9222) + Watchdog 自动重启补参 | 遍历 `#root` React Fiber 拿 Redux store + 强制 `fetchLyric` + **WebGL 特效歌词纯层镜像** | 🟡 低中 | **🔥 必做 Rust 原生内置**（与官方特效镜像强绑定，版本兼容极稳） |
| **汽水音乐** `sodamusic` | CDP + Watchdog | 明文 KRC 逐字 + 借酷狗做 LCS 字级音译补全 | 🟡 低中 | **🟢 推荐 Rust 原生内置**（CDP 路线不依赖硬编码偏移，性价比高） |
| **Spotify** `spotify` | CDP DOM + 官方 `spotify_cli.exe` + 旁观网络 Bearer | 发现进度条动画提前 1 秒（播放态减 1s 修正）；自动补防后台节流参数 | 🟡 低中 | **🟢 推荐 Rust 原生内置**（不依赖版本偏移表，比 GSMTC 精准且有词） |
| **Apple Music** `applemusic` | 纯只读进程内存（无 CDP） | 扫 `[时长][位置][位置]` 结构 + 堆扫 TTML；**关键发现：真正出声进程是 `AMPLibraryAgent.exe`，不是 `AppleMusic.exe`** | 🟠 中 | **🟢 可选原生内置**（无版本偏移表；也可用 GSMTC + `AMPLibraryAgent.exe` 频谱轻量化替代） |
| **QQ 音乐** `qqmusic` | 多版本 DLL 偏移表 + 只读内存 + TEA 解密 `.dat` | **真痛点是上游每出新版都要重抠 `QQMusic.dll` 偏移**（PlayerCap 已维护 `22.16`~`22.82` 共 13 个版本）；支持本地文件关联与 `[kana:]` 振假名 | 🔴 极高 | **🔥 纯 Rust 自研 + 云端热更 `signatures.json`**（内置偏移表 + 在线热更防重编译，遇未收录新版自动无感回落 GSMTC + `qq.rs` QRC 查词） |
| **酷狗音乐** `kugou` | 磁盘二进制修补 `libcef.dll`（9 处字节指纹）+ CDP (12233) + AES-128-CBC 解密 `KGMusicV3.db` | **真痛点**：① CEF 升级 9 处偏移即失效；② 改写已签名第三方 DLL 偶发会被 Defender 误报隔离 | 🔴 极高 | **🔥 纯 Rust 自研（零新加密依赖，复用现有 `aes`/`cbc`/`md-5`/`flate2`）**：9 点指纹表外置进热更 `signatures.json` + 显式开关保护，未知版本自动回落只读 `KGMusicV3.db` / GSMTC |
| **酷我音乐** `kuwo` | CDP (9224) + 播放内核内存时钟 | 强绑定 `9.6.0.0` 构建，重启会中断当前播放 | 🔴 高 | **🟢 纯 Rust 分层支持**：优先 GSMTC + 萤幕内置 `kuwo.rs` 查词，已验证构建按需走 CDP + 内存时钟 |

> [!IMPORTANT]
> **100% 纯 Rust 自研架构蓝图（核对 [Cargo.toml](../Cargo.toml) 后的依赖复盘）**：
> 萤幕现有 Workspace 已经自带了移植 PlayerCap 所需的几乎全部底层轮子：
> - **`tokio-tungstenite 0.26`** → 直接驱动全部 CDP 客户端（网易云 / 汽水 / 酷狗 / Spotify / 酷我），零新增 WS 依赖；
> - **`aes 0.8` + `cbc 0.1` + `md-5 0.10` + `flate2 1.0` + `base64 0.22`** → 直接实现酷狗 KRC 解密、`KGMusicV3.db` 逐页 AES-128-CBC 解密与 QQ QRC/TEA 解密，零新增加密依赖；
> - **`axum 0.8 (ws)`** → 直接托管 `/ws/spectrum`、`/ws/effect` 与带 `ingestToken` 的 `/ws/effect-ingest`。
> - **核心新增依赖仅 1 个**：`[target.'cfg(windows)'.dependencies] windows`（覆盖 `ReadProcessMemory`、`EnumWindows`、`GetGUIThreadInfo`、Job Object、WASAPI `ActivateAudioInterfaceAsync`、Restart Manager 与 WinRT GSMTC）。
>
> **纯 Rust 新增双 Crate 划分建议**：
> ```text
> crates/
> ├── firefly-miaosic/    # 升级：5维逐字歌词(QRC/YRC/KRC/振假名/音译) + 跨源补词 & LCS 字级音译对齐
> ├── firefly-capture/    # 【新增】纯 Rust 多播放器采集引擎 (Windows)
> │   ├── winmem.rs       # Toolhelp32 / OpenProcess(VM_READ) / VirtualQueryEx / AOB / PE 导出表 / MSVC RTTI
> │   ├── cdp.rs          # 基于 tokio-tungstenite 的公共 CDP 会话客户端 + 4KB 脚本压缩器
> │   ├── launch.rs       # cmd /c start 脱离父进程树启动 + 句柄保活防 PID 复用 + WindowsApps 商店版门禁
> │   ├── signatures.rs   # 本地内置 + 在线热更 signatures.json（QQ 偏移表 / 酷狗 9 点指纹表）
> │   ├── router.rs       # 对称式多源优先级路由器（Prior / Normal / Holding / FNV 防重放）
> │   └── players/        # wesing / cloudmusic(+effect,+park) / sodamusic / spotify / applemusic / qq / kugou / kuwo / gsmtc
> ├── firefly-audiocap/   # 【新增】纯 Rust 实时音频频谱引擎
> │   ├── dsp.rs          # Hann 窗 + 零依赖基-2 FFT (512点) + RMS + L/R 峰值 + EMA-AGC 视觉归一化
> │   ├── tap.rs          # 萤幕内置 SymphoniaSource 零开销 PCM Tap（跨平台）
> │   ├── wasapi.rs       # Win10 2004+ 进程级 VAD\Process_Loopback 采集（不串麦/游戏音）
> │   └── helper.rs       # 独立自拉起 --audio-helper 子进程 + Win32 Job Object (KILL_ON_JOB_CLOSE) 故障隔离
> ├── firefly-core/       # 集成舞台路由器、song_gen 代次守卫、server_ts_ms 锚点与 livePosition 外推
> └── firefly-server/     # 新增 Drop-Oldest 二进制端点 /ws/spectrum、/ws/effect、/ws/effect-ingest 及 /proxy/image
> ```

---

## 四、重点三：容易被忽略的 9 大“隐藏宝藏”

除了特效字幕和全民K歌，PlayerCap 源码里还藏着大量**直播生产级防翻车设计**，每一条都是真机踩坑换来的宝藏：

### 💎 宝藏 1：进程级 WASAPI Loopback + EMA-AGC 视觉频谱归一化（`audiocap/`）
- **源码参考**：[wasapi_windows.go](https://github.com/VTB-LINK/Metabox-Nexus-PlayerCap/blob/main/audiocap/wasapi/wasapi_windows.go)、[dsp.go](https://github.com/VTB-LINK/Metabox-Nexus-PlayerCap/blob/main/audiocap/dsp/dsp.go)、[helper.go](https://github.com/VTB-LINK/Metabox-Nexus-PlayerCap/blob/main/audiocap/helper/helper.go#L547-L657)、[jobobject_windows.go](https://github.com/VTB-LINK/Metabox-Nexus-PlayerCap/blob/main/audiocap/manager/jobobject_windows.go)。
- **核心亮点**：
  1. 用 Win10 2004+ `ActivateAudioInterfaceAsync("VAD\Process_Loopback")` + `PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE`，**只抓单一播放器进程树的音频**，彻底不串主播人声、游戏音、连麦语音。
  2. **EMA-AGC 视觉响度归一化**：独立于真实音量，对 RMS + 512 点 FFT 频谱做 `-14 dBFS` 视觉自动增益（时间常数 `1.3s`，`-70 dBFS` 静音门限不抬底噪，前 1.3s 内若电平突增 10dB 自动重置起步防过冲，最大增益封顶 `+30 dB`），让民谣和电音在 OBS 里的频谱舞动幅度始终赏心悦目。
  3. **进程隔离 + Windows Job Object (`KILL_ON_JOB_CLOSE`)**：把高风险的 WASAPI COM 放进子进程，并用内核级 Job Object 绑定生命周期（主程序崩溃内核自动秒杀子进程，零孤儿），且零订阅者时不启动子进程、零 CPU 占用。
- **萤幕双轨复用**：萤幕内置 `rodio`/`SymphoniaSource` 播放时，直接包一层零开销 `TapSource` 拿 PCM 跑 FFT（跨平台、不挑 Win 版本）；外部播放器（全民K歌/网易云等）启用进程级 WASAPI Loopback。

### 💎 宝藏 2：对称式多源优先级路由器（`server/router.go`）
- **源码参考**：[router.go](https://github.com/VTB-LINK/Metabox-Nexus-PlayerCap/blob/main/server/router.go)。
- **核心亮点**：
  - 支持 **优先组 (`prior`)** vs **普通组 (`normal`)**、暂停 **`holding` 宽限倒计时**（如默认 15 秒内暂停仍霸屏，超时或真停播才释放）、释放时强清普通组旧暂停态防“幽灵复活”、基于 `activeAt` 的确定性“最后播放者优先”、切源后基于 **FNV 内容哈希去重**防 OBS 双重闪烁、以及 `per-player-idle-hide` 无活跃自动清屏。
- **萤幕绝配场景**：演化为**多舞台信号源路由**：`全民K歌（优先） > 萤幕内置点歌/BV舞台 > 外部常规播放器（网易云/QQ/Spotify）`。唱见在点歌间歇打开全民K歌一开唱，OBS 自动无缝切到K歌逐字歌词+频谱；唱完关窗自动切回点歌队列。

### 💎 宝藏 3：跨平台字级 LCS 音译借用 + 粤语一字一音合成
- **源码参考**：[sodamusic/roma.go](https://github.com/VTB-LINK/Metabox-Nexus-PlayerCap/blob/main/player/sodamusic/roma.go) & [cloudmusic/lyric/romadetailed.go](https://github.com/VTB-LINK/Metabox-Nexus-PlayerCap/blob/main/player/cloudmusic/lyric/romadetailed.go)。
- **核心亮点**：
  - 哪怕两个音乐平台的歌词断行完全不同（M:N 断行），通过 **O(N×M) LCS 字序对齐**（附带精准的日语小写假名折叠表 `ぁ→あ`/`っ→つ` 且严禁折叠浊音防误配）+ **公共边界分组（`groupRomaUnits`）**，就能把酷狗 KRC 的字级音译**精准贴到任何主歌词的逐字时间轴上**。
  - 网易云只有行级音译时，对纯汉字粤语歌自动校验“单字单元数 == 罗马音节数”，无损合成逐字音译时间轴。
  - **在萤幕里的价值**：让 **B站 BV 翻唱、本地曲库、咪咕、酷我、网易云** 全部自动补齐逐字卡拉OK与逐字音译。

### 💎 宝藏 4：酷狗 KRC 明文解析的“防错位铁律”
- **源码参考**：[krc.go](https://github.com/VTB-LINK/Metabox-Nexus-PlayerCap/blob/main/player/krc/krc.go#L107-L167)。
- **核心细节**：KRC 的 `[language:base64json]` 里 `type=1` 是翻译、`type=0` 是逐字音译数组，两者都是按原始 `[start,dur]` 行序号 `rawIdx` 严格对齐的——**`rawIdx++` 必须在跳过空行/0词行之前执行**，否则整首歌后面所有翻译和音译都会错位一行；另需限制 `maxLanguageTagBytes` 防止恶意大标签 OOM。

### 💎 宝藏 5：零背压 Drop-Oldest 二进制 WS + 服务端时钟外推（`livePosition`）
- **源码参考**：[server/audio.go](https://github.com/VTB-LINK/Metabox-Nexus-PlayerCap/blob/main/server/audio.go#L108-L137)、[server/server.go](https://github.com/VTB-LINK/Metabox-Nexus-PlayerCap/blob/main/server/server.go#L120-L136)、[player.go](https://github.com/VTB-LINK/Metabox-Nexus-PlayerCap/blob/main/player/player.go#L306-L336)。
- **核心亮点**：
  - 高频帧（30fps 特效图 / 25~60fps 频谱）绝不与业务控制事件共用通道，且发送端使用非阻塞 drop-oldest（满则丢旧塞新），慢 OBS 源绝不拖垮后端。
  - 每 5 秒发一次内部 `position_sample` 校准，服务端保存 `PositionAt` 单调时间并在新 OBS 连接/HTTP 查询时实时外推 `livePosition`，同时标记 `PositionFromPause` 防暂停态误外推。

### 💎 宝藏 6：封面 800×800 规范化 + CMYK/扫描炸弹防护 + SSRF 防护
- **源码参考**：[covernormalize.go](https://github.com/VTB-LINK/Metabox-Nexus-PlayerCap/blob/main/player/covernormalize.go)、[cover.go](https://github.com/VTB-LINK/Metabox-Nexus-PlayerCap/blob/main/player/cover.go)。
- **核心亮点**：萤幕目前 OBS 里直接用外链 `<img referrerpolicy="no-referrer">`，一旦做**封面取主色调动态流光背景 / WebGL 材质**，Canvas 会触发 CORS 污染错误。给 `firefly-server` 加上带 SSRF 防护的 `/proxy/image`（或缓存 800×800 居中裁切图）即可零跨域解锁封面流光特效。

### 💎 宝藏 7：脱离父进程树启动（`launch_windows.go`）与商店版门禁
- **源码参考**：[launch_windows.go](https://github.com/VTB-LINK/Metabox-Nexus-PlayerCap/blob/main/player/launch/launch_windows.go)。
- **核心亮点**：若萤幕需要帮用户重启网易云以开启 9222 端口，直接 `Command::spawn()` 会让网易云挂在萤幕进程树下，OBS Autostarter 退出时会把网易云一起强杀。经 `cmd.exe /c start` 中转并持有中转句柄防 PID 复用，可彻底脱离父进程树；同时用路径门禁拦截 `WindowsApps` 商店版并直给官网安装包直链。

### 💎 宝藏 8：一组防直播翻车的防御性设计模式
- **`songGen` 异步代次守卫**（[player.go](https://github.com/VTB-LINK/Metabox-Nexus-PlayerCap/blob/main/player/player.go#L338-L377)）：切歌或停播时自增 `songGen`，所有慢速异步回写（封面下载、跨源搜词、音译补取）回写前比对代次，彻底杜绝“上一首歌的封面/歌词 5 秒后盖住当前歌”的并发 Bug。
- **`PureMusicHint` 形状门控**（[player.go](https://github.com/VTB-LINK/Metabox-Nexus-PlayerCap/blob/main/player/player.go#L480-L500)）：只在整首歌仅 1 行或 2 行（第 0 行=歌名）时才判定为“纯音乐，请欣赏”并标记无歌词，避免误杀正经歌词。
- **接受式 NaN 检查**（`v >= 0.0 && v <= max` 而非 `!(v < 0.0 || v > max)`）：防止浮点 `NaN` 漏入 JSON 序列化导致 WebSocket 写协程断开。
- **内置纯 HTML 频谱诊断页**（[audio-inspector.html](https://github.com/VTB-LINK/Metabox-Nexus-PlayerCap/blob/main/tools/audioinspector/audio-inspector.html)）与各播放器独立 Probe 工具链，极大降低 Windows 真机排障成本。

### 💎 宝藏 9：对外暴露兼容 `PlayerCap` 的标准协议（生态反向通吃）
- PlayerCap 4.0 已把歌词与特效预览器独立为线上可视化编辑器（`playercap.cfg.vtb.tools`），同时公开了完整的 [openapi.yaml](https://github.com/VTB-LINK/Metabox-Nexus-PlayerCap/blob/main/doc/openapi.yaml)。
- 纯 Rust 自研完成后，`firefly-server` 只需加一层几十行的序列化适配端点（可选暴露 `/playercap/ws`、`/playercap/audio-ws`、`/cloudmusicv3/effect-ws`），主播以前在 OBS 里买过/调过的所有第三方 PlayerCap 歌词皮肤就能**零迁移成本无缝接入萤幕**。

---

## 五、为萤幕（FireflyStage）定制的纯 Rust 分阶段落地方案

基于 **Rust Workspace + Tauri v2 + React 19** 架构与 **“核心用户即主播（完全接受 UAC / 熟悉 PlayerCap 生态）+ 100% 纯 Rust 核心自研”** 定位，分 3 个阶段将 PlayerCap 的全部精华融入萤幕：

### Phase 1：全维逐字特效字幕 + 真实音频频谱（1 周内见效的视觉质变）
1. **解封并统一 5 维逐字歌词模型（`crates/firefly-miaosic`）**
   - 扩展 `lyric.rs`：`LyricWord { start, duration, text }`、`FuriganaSegment { text, ruby }`、`LyricLine` 向下兼容新增 `end_time`、`words`、`trans`、`roma`、`roma_words`、`furigana`。
   - **QQ 音乐（`qq_qrc.rs`）**：保留已解密 QRC 的行时长 + 逐字时间轴，并移植 [furigana.go](https://github.com/VTB-LINK/Metabox-Nexus-PlayerCap/blob/main/player/qqmusic/furigana.go) 的 `[kana:]` 日语振假名解析器。
   - **网易云（`netease.rs`）**：升级至 `/weapi/song/lyric/v1`（拉 YRC 逐字 + `tlyric` + `romalrc`）+ 移植粤语一字一音逐字音译合成。
   - **酷狗（`kugou.rs`）**：请求 `fmt=krc` + 纯 Rust 16 字节 XOR + `flate2` Zlib 解密 + 移植 [krc.go](https://github.com/VTB-LINK/Metabox-Nexus-PlayerCap/blob/main/player/krc/krc.go) 解析逐字/翻译/逐字音译。
   - **本地曲库（`local.rs`）+ 跨源补词器（`lyric_matcher.rs`）**：用已引入的 `lofty` 读内嵌歌词；对 B站 BV / 本地无词歌曲自动按 `(歌名, 歌手, 时长±5s)` 跨源拉取逐字歌词，并移植酷狗 **LCS 字级音译借用算法**。
2. **60fps 独立模块化 OBS 特效字幕工坊（`firefly-core` + `apps/desktop`）**
   - `NowPlaying` / `ProgressTick` 增加 `server_ts_ms` 单调锚点、`lyric_roma`、`lyric_offset_ms`、`song_gen` 防串歌代次，以及服务端 `livePosition` 外推。
   - `/overlay.html` 拆分为独立模块化源：`?widget=full|lyrics|card|bar|spectrum|effect|video`，主播可自由组合透明特效字幕条、黑胶卡片、频谱条与网易云特效镜像层。
   - 新增 `LyricStage.tsx`：基于 `rAF` 60fps 插值实现 **卡拉OK渐进扫光、逐字弹跳发光、Apple Music 景深模糊滚动、霓虹渐变描边、日语 `<ruby>` 振假名 + 逐字音译 + 译文**，并在 `OverlayStudio` 提供字体/描边/投影/特效模式/歌词提前量微调。
   - 顺手解锁 **Tauri v2 桌面悬浮透明穿透歌词窗**（`set_ignore_cursor_events`），直接复用同一个 `LyricStage` 组件。
3. **内置播放零开销真实音频频谱 + 封面 CORS 代理**
   - 在 `crates/firefly-core/src/decoder.rs` 包装轻量 `TapSource` → 独立 FFT 线程（Hann 窗 + 基-2 FFT + **移植 PlayerCap EMA-AGC 视觉归一化**）→ `firefly-server` 新增独立 `GET /ws/spectrum`（Drop-Oldest 零背压二进制帧）。
   - 把 `ObsOverlayView.tsx` 里的 3 根假 CSS 跳动条升级为真正的**音频响应频谱柱 / 环绕律动光环 / 封面节拍呼吸**，并增加 `/proxy/image` 封面代理（带 SSRF 防护），解锁封面动态提取主色调流光背景。

### Phase 2：全民K歌 + 网易云原生 WebGL 特效镜像 + 进程级 WASAPI 频谱 + 多源舞台路由（核心杀手锏）
1. **新建 Workspace Crate：`crates/firefly-capture` & `crates/firefly-audiocap`（Windows 原生采集引擎，支持管理员提权运行）**
   - **全民K歌监控器（Rust 原生移植）**：完整移植 `EnumWindows`（主窗 + `CLyricRenderWnd` + 最小化 + 拖窗检测）→ `KSongsLyric.dll` PE 导出表寻址 `LyricHost` → 逐字歌词 & `_Roma.qrc` 逐字音译 → `KSongsAVCapture.dll` RTTI 寻址 `CAudioDecodeForPCM` 伴奏时钟（含双 5s 速率自检 + AOB 排版结构兜底）→ 内存 `songMID` & 800×800 封面。
   - **网易云音乐 v3 CDP + 原生 WebGL 特效歌词纯层镜像**：完整移植 `glShimJS`（`preserveDrawingBuffer: true`）+ `captureInjectJS`（3 画布池 + 120ms 断流降级同步 `toDataURL` + `compactJS` ≤4KB）+ 20ms `showingExprJS` 防漏主页门控 + 双击隐藏 Chrome + `launch` 脱离父进程树启动 + Win10 可选 `park` / Win11 自动 `fadeout` + `firefly-server` 独立 `/ws/effect`（含 CSPRNG `ingestToken` 校验）。
   - **进程级 WASAPI Loopback 捕获子进程**：使用 `ActivateAudioInterfaceAsync("VAD\Process_Loopback")` + `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` + EMA-AGC 归一化，让全民K歌、网易云等外部播放器在 OBS 里也拥有完全不串麦的独立实时频谱。
2. **对称式多源舞台优先级路由器（移植 `server/router.go` 精髓）**
   - 在 `FireflyEngine` 中统一编排内置播放与外部采集源：
     - **默认优先组 (`Prior`)**：`全民K歌`（一开唱立即无缝抢占 OBS，暂停 `holding` 倒计时如 15s 后释放）
     - **普通组 (`Normal`)**：`萤幕内置点歌 / BV 舞台` 与 `外部播放器（网易云 / 汽水 / Spotify / QQ / 酷狗等）` 按最近播放优先无缝切换，同时支持固定单源 OBS 端点（如 `/overlay.html?source=wesing`）。

### Phase 3：纯 Rust 全 8 大播放器补齐 + 云端特征热更新（彻底超越 PlayerCap）
1. **跨版本低维护播放器原生补齐（`crates/firefly-capture/src/players/`）**
   - 移植 **汽水音乐（CDP + 借酷狗 LCS 字级音译）**、**Spotify（CDP DOM + `spotify_cli` + 旁观 Bearer + `-1s` 动画提前量修正）**、**Apple Music（纯只读内存 `[时长][位置][位置]` + TTML + `AMPLibraryAgent.exe` 频谱）**，并内置 **WinRT GSMTC** 作为任意浏览器/未知播放器的通用兜底。
2. **高版本依赖 3 家纯 Rust 落地 + 云端热更 `signatures.json`**
   - **QQ 音乐**：Rust 移植只读进程内存读取 + TEA `.dat` 本地歌词关联解密 + `[kana:]` 振假名；**13+ 版本 DLL 偏移表外置为可在线热更新的 `signatures.json`**，遇未收录新版自动无感回落 GSMTC + `firefly-miaosic` QRC 查词。
   - **酷狗音乐**：复用现有 `aes`/`cbc`/`md-5`/`flate2` 实现 `KGMusicV3.db` 逐页加密 SQLite 读取 + KRC 解密，并把 `libcef.dll` 9 点指纹表外置进 `signatures.json`（显式开关，严格 9 点联合指纹校验，未知版本自动回落只读 DB / GSMTC）。
   - **酷我音乐**：GSMTC + 萤幕内置 `kuwo.rs` 查词打底，已验证构建支持 CDP + 播放内核时钟。
3. **对外兼容 PlayerCap 协议（可选开关）**
   - 在 `firefly-server` 增加兼容层，让主播已有的第三方 PlayerCap OBS 歌词皮肤可直接指向萤幕使用。

---

## 六、纯 Rust 自研的真实工程注意点

1. **开源协议（MIT）**：两个项目均采用 **MIT License**，借鉴逆向偏移/算法或 Rust 移植其逻辑完全合规，在萤幕的 `README.md` / `LICENSE` / 关于页清晰署名致谢 `VTB-LINK/Metabox-Nexus-PlayerCap` 即可。
2. **管理员权限下的 2 个实战细节（虽不忌讳 UAC，但要注意系统边界）**：
   - **进程树脱离与 UIPI 拖拽**：萤幕以管理员身份重启网易云/Spotify/酷狗时，务必移植 [launch_windows.go](https://github.com/VTB-LINK/Metabox-Nexus-PlayerCap/blob/main/player/launch/launch_windows.go) 的 `cmd /c start` 脱离父进程树 + 句柄保活防 PID 复用（防 OBS Autostarter 退出时误杀播放器）；同时注意高权限拉起的播放器会受 UIPI 限制导致资源管理器无法拖入本地歌曲，建议通过 Explorer Token 降权拉起常规播放器。
   - **酷狗 `libcef.dll` 改盘补丁与杀软隔离**：虽然主播习惯点 UAC，但主程序直接写第三方已签名 DLL 仍可能触发 Defender 云查杀误报。建议将“酷狗 DLL 补丁”做成显式开启功能、严格保留 9 处原版字节指纹联合校验，绝不盲打补丁。
3. **跨平台构建保护**：`crates/firefly-capture` 与 `crates/firefly-audiocap` 中的 Win32 / COM / WinRT 代码全部收敛在 `#[cfg(target_os = "windows")]` 模块内，确保 macOS / Linux 下 `cargo test` 与开发构建继续零报错。
4. **Win11 24H2 平台差异**：实现网易云特效镜像时，务必保留 Win11 build ≥ 22000 检测并默认走 `fadeout`（Win11 24H2 DWM 会停掉屏外 `park` 窗口的渲染合成）。
