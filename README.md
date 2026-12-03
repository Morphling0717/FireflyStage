# 萤幕 · FireflyStage

> 基于 `AynaLivePlayer + miaosic` 架构理念，从零使用 **原生 Rust + Tauri v2** 重新打造的 B站直播自动点歌 & BV 点视频工作台。
> 面向 Windows 泛用户设计：**零外部依赖（无需安装 mpv / ffmpeg / Python / Node）**，双击即用，自带高颜值主控台、后台 BV 审片窗与所见即所得 OBS 透明叠加层。

---

## 核心亮点

- **100% 原生 Rust 核心 Workspace**
  - `crates/firefly-miaosic`：原生 Rust 多音源库（**100% 9/9 对齐 `miaosic` 全平台**），支持 **网易云音乐**（WEAPI + 扫码登录）、**QQ 音乐**（`zzb` 签名 + Cookie）、**酷狗音乐**（Android/Web 签名 + 扫码登录 + 歌单）、**酷狗伴奏**（`点伴奏` 唱见神器）、**酷我音乐**（纯 64 位 KuwoDES + MP3/FLAC 直链）、**咪咕音乐**（多品质 + 歌单）、**B站视频/音频**（`BV`/`av`/`b23.tv`/分 P/合集/收藏夹 + WBI + 扫码 + **音视频双流**）、**B站音频区 (`au`)** 与 **本地曲库**（`lofty` 自动读标签）。
  - `crates/firefly-liveroom`：原生 Rust B站直播间弹幕长连客户端（WSS + `Brotli/Zlib` 解压 + 30s 心跳 + 指数退避断线重连 + 离线模拟弹幕注入测试）。
  - `crates/firefly-core`：强类型异步事件总线、纯 Rust 音频解码内核（`rodio + symphonia`，原生支持 MP3/FLAC/AAC/M4A/OGG/WAV）、SQLite 队列与配置持久化（崩溃重启不丢队列）、升级版点歌/切歌/黑名单/时长防搞事/OBS 文本源插件。
  - `crates/firefly-server`：Axum HTTP + WebSocket 服务 + **本地防盗链 Range 流媒体代理**（自动补齐 B站 `Referer` / `User-Agent` / `Cookie`，解决 OBS `<video>` 403 与跨域问题）。
- **「点歌仅音频 / 点视频出画面」双模式自由切换**
  - 观众发送 `点歌 夜曲` / `点w歌 ...` / `点q歌 ...` / `点b歌 BV...` 走点歌音频 + 同步双语歌词；
  - 观众发送 `点视频 BV1xxxxxxxxx` 直接在 OBS 浏览器源中无缝切出视频画面，播完自动淡出切回歌单；
  - 主播可在舞台总控**一键全局开关 BV 视频画面**，或在**后台静音审片窗**随时把当前 BV 改播纯音频、紧急切歌或一键拉黑 BV。
- **OBS 视觉工坊（所见即所得）**
  - 内置 4 套高颜值皮肤：**萤火微光（Firefly）**、**极简毛玻璃（Glass）**、**黑胶唱片机（Vinyl）**、**赛博霓虹（Cyber）**；
  - 透明度、缩放、圆角、强调色、视频布局（精致卡片 / 画中画 / 铺满画面）拖动实时生效，一键复制 OBS 浏览器源链接。

---

## 项目结构

```text
FireflyStage/
├── Cargo.toml                  # Rust Workspace 根配置
├── crates/
│   ├── firefly-miaosic/        # 多音源库（网易云 / QQ / B站 BV / 本地 + 歌词 + WBI + 登录）
│   ├── firefly-liveroom/       # B站直播间弹幕 / 礼物 / 大航海 / SC WebSocket 客户端
│   ├── firefly-core/           # 核心引擎（事件总线 / 音频播放 / SQLite / 点歌切歌规则插件）
│   └── firefly-server/         # Axum WS 服务 / 防盗链流媒体代理 / OBS 静态托管
└── apps/
    └── desktop/                # Tauri v2 桌面端 + React/Tailwind 主控台 & OBS Overlay
```

---

## 本地开发与构建

### 1. 运行 Rust 单元测试
```bash
cargo test -p firefly-miaosic -p firefly-liveroom -p firefly-core -p firefly-server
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

本项目架构设计与多音源抽象深受开源项目 [AynaLivePlayer](https://github.com/AynaLivePlayer/AynaLivePlayer) 与 [miaosic](https://github.com/AynaLivePlayer/miaosic)（MIT License）启发，核心功能以原生 Rust 完全重写并扩展。

采用 [MIT License](./LICENSE) 开源。
