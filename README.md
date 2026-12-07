# 萤幕 · FireflyStage

> 基于 `AynaLivePlayer + miaosic` 架构理念，从零使用 **原生 Rust + Tauri v2** 重新打造的 B站直播自动点歌 & BV 点视频工作台。
> 面向 Windows 泛用户设计：**零外部依赖（无需安装 mpv / ffmpeg / Python / Node）**，双击即用，自带高颜值主控台、后台 BV 审片窗与所见即所得 OBS 透明叠加层。

---

## 核心亮点

- **100% 原生 Rust 核心 Workspace**
  - `crates/firefly-miaosic`：原生 Rust 多音源库（**100% 9/9 对齐 `miaosic` 全平台**），支持 **网易云音乐**（WEAPI + YRC 逐字/粤语音译 + 扫码登录）、**QQ 音乐**（`zzb` 签名 + QRC 逐字/日语 `<ruby>` 振假名 + 双渠道扫码）、**酷狗音乐**（Android/Web 签名 + KRC 逐字双语/音译 + 扫码登录）、**酷狗伴奏**（`点伴奏` 唱见神器）、**酷我音乐**（纯 64 位 KuwoDES + MP3/FLAC 直链）、**咪咕音乐**（多品质 + 歌单）、**B站视频/音频**（`BV`/`av`/`b23.tv`/分 P/合集/收藏夹 + WBI + 扫码 + **音视频双流**）、**B站音频区 (`au`)** 与 **本地曲库**（`lofty` 自动读标签与内嵌/侧车歌词），内置后台异步跨源补词与 LCS 字级音译借用。
  - `crates/firefly-audiocap`：零外部依赖原生 Rust **2048 点 FFT 实时音频频谱引擎**（Hann 窗 + 对数 32 频段 + EMA-AGC 视觉归一化 + Win10 2004+ 进程树独占 WASAPI Loopback `--audio-helper` 与 Win32 Job Object 零孤儿隔离 + 零订阅 0% CPU 休眠）。
  - `crates/firefly-capture`：纯 Rust Windows 只读外部播放器采集内核（全民K歌 PC 原生 PE32 导出表 + MSVC RTTI 双轨逐字歌词/音译与毫秒级 PCM 时钟采集；WinRT GSMTC 通用外部播放器识别、防回环过滤与真实发声进程 PID 映射）。
  - `crates/firefly-liveroom`：原生 Rust B站直播间弹幕长连客户端（多房直连 WSS + 官方 OpenBLive v2 + `Brotli/Zlib` 解压 + 断线重连 + 离线 9 身份模拟弹幕注入测试）。
  - `crates/firefly-core`：强类型异步事件总线、纯 Rust 音频解码内核（`rodio + symphonia` + 可选外部 `mpv` IPC，内置 EBU R128 响度均衡与**余弦暂停柔和淡出**）、对称式多源 `StageRouter` 与独创**「唱见自动避让」**、SQLite 队列与配置持久化、8 级点歌优先权 + SC 醒目留言插队、撤回点歌、OBS WS v5 一键加源与日志/备份恢复。
  - `crates/firefly-server`：Axum HTTP + WebSocket 服务、Drop-Oldest 独立 `/ws/spectrum` 高频通道、防盗链 Range 流媒体代理与带 SSRF 防护的 `/proxy/image` 封面代理。
- **「点歌仅音频 / 点视频出画面」双模式自由切换 + 独立透明穿透桌面提词窗**
  - 观众发送 `点歌 夜曲` / `点w歌 ...` / `点q歌 ...` / `点b歌 BV...` 走点歌音频 + 60fps 逐字卡拉 OK 歌词；
  - 观众发送 `点视频 BV1xxxxxxxxx` 直接在 OBS 浏览器源中无缝切出视频画面，支持拖动进度、0.5x~2.0x 倍速与 360P~1080P 画质热切换；
  - 主播可在舞台总控**一键全局开关 BV 视频画面**、开启**桌面悬浮透明穿透提词窗**，或在**后台静音审片窗**随时改播纯音频、紧急切歌或一键拉黑 BV。
- **OBS 视觉工坊（独立五源所见即所得 + 一键自动加源）**
  - 点歌板源（`?widget=board`，6 套皮肤 + 封面动态流光）、独立视频源（`?widget=video`）、轻量 60fps 歌词源（`?widget=lyrics`，5 套卡拉 OK 动效）、真音频频谱源（`?widget=spectrum`，4 套波形形态）与 **第 5 独立特效字幕源（`/effect.html`，18 套文字 PV 动效 + 6 套动态背景 + 全画幅多比例 presets / 一键匹配本机屏幕与 OBS 画布 + 第三方 Folium / PixiJS 8 沙盒模组导入）** 各自独立配置并物理隔离打包。
- **纯 Rust PlayerCap v4 兼容服务（`127.0.0.1:8765`）与解耦悬浮提词窗**
  - 按需开启纯 Rust PlayerCap v4 HTTP / WS / SSE 与 `WATV` v1 二进制 `/audio-ws`（512 点线性频段 + 5 感知频段与节拍检测），兼容外部挂件生态；桌面透明穿透提词窗独立于 OBS 歌词设置，始终支持预览下 1~2 句歌词与时间微调。

---

## 项目结构

```text
FireflyStage/
├── Cargo.toml                  # Rust Workspace 根配置
├── crates/
│   ├── firefly-audiocap/       # 零依赖 2048 点 FFT 频谱引擎 + 进程树 WASAPI Loopback (--audio-helper)
│   ├── firefly-capture/        # Windows 只读外源采集（全民K歌 PE/RTTI 逐字与 PCM 时钟 + WinRT GSMTC）
│   ├── firefly-miaosic/        # 多音源库（全 9 源 + 5 维逐字歌词/振假名/音译 + 跨源补词）
│   ├── firefly-liveroom/       # B站多直播间直连 WSS / OpenBLive v2 弹幕与 SC 客户端
│   ├── firefly-core/           # 核心引擎（事件总线 / 暂停淡出播放内核 / SQLite / 8 级优先权 / OBS WS）
│   └── firefly-server/         # Axum WS 服务 / Drop-Oldest 频谱通道 / 流媒体与图片安全代理
└── apps/
    └── desktop/                # Tauri v2 桌面端 + React/Tailwind 主控台 & OBS Overlay
```

---

## 本地开发与构建

### 1. 运行 Rust 单元测试
```bash
cargo test -p firefly-audiocap -p firefly-capture -p firefly-miaosic -p firefly-liveroom -p firefly-core -p firefly-server
```

### 2. 启动前端与 Tauri v2 桌面端
```bash
cd apps/desktop
pnpm install
pnpm build
# 如需开发热更新：
pnpm tauri dev
# 打包 Windows / macOS 安装包：
pnpm tauri build
```

### 3. 接入 OBS 浏览器源
启动软件后，在 OBS / B站直播姬中添加 **浏览器源（Browser Source）**：
- URL：`http://127.0.0.1:29580/overlay.html`
- 建议尺寸：`800 × 600`（如启用「铺满画面」点视频可设为 `1280 × 720`）
- 勾选「通过 OBS 控制音频」以便在 OBS 混音器中独立调节 BV 视频音量。

---

## 相关文档

- [开发日志（DEVLOG）](./docs/DEVLOG.md)：架构选型决策、阶段性里程碑、排坑记录与验证状态
- [交接与 Windows 实测手册（HANDOFF）](./docs/HANDOFF.md)：代码导航、9 音源速查表、Windows 调试/打包指南、真机实测 Checklist 与后续 Backlog

---

## 致谢与许可

- 本项目架构设计与多音源抽象深受开源项目 [AynaLivePlayer](https://github.com/AynaLivePlayer/AynaLivePlayer) 与 [miaosic](https://github.com/AynaLivePlayer/miaosic)（MIT License）启发，核心功能均以原生 Rust 完全重写并扩展。
- 外源采集、频谱视觉归一化与兼容协议设计致谢 [VTB-LINK/Metabox-Nexus-PlayerCap](https://github.com/VTB-LINK/Metabox-Nexus-PlayerCap)（MIT License）。
- 独立「特效字幕源（`/effect.html`）」文字 PV 歌词动画引擎移植并适配自 [chthollyphile/folia-major](https://github.com/chthollyphile/folia-major)（GNU AGPL-3.0），部分雨滴法线素材致谢 SardineFish（MIT License）。

自 `v0.5.0` 起，本项目基于 [GNU Affero General Public License v3.0 (AGPL-3.0)](./LICENSE) 开源（历史 `v0.4.0` 及更早版本保持发布当时的 MIT License）。
