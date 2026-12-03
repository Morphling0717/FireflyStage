# 萤幕 · FireflyStage 项目交接与 Windows 实测手册（HANDOFF）

> 本文档面向 **回家后切换到 Windows 环境实测** 的项目维护者，以及 **后续接手开发的开发者 / AI 助手**。
> 建议新开协作会话时，直接先阅读本文件与 [DEVLOG.md](./DEVLOG.md)。

---

## 1. 当前项目状态速览

- **项目名称**：萤幕 · FireflyStage
- **Git 仓库**：https://github.com/Morphling0717/FireflyStage
- **主分支与代码基线**：`main`（初始代码提交 `1acb086`）
- **当前版本**：`0.1.0`
- **当前完成度**：
  - 核心架构、9/9 音源实现、B 站直播间协议、原生音频引擎、规则系统、桌面端 UI（41 个 IPC 命令）与 OBS 透明叠加层（4 套主题）已全部编码完成并通过离线编译与 21 项单元测试。
  - **核心待办**：**联网真实接口实测（Windows 真机）** + 按实测结果修复各音乐平台/B 站线上接口细节 + 第二批进阶功能开发。

---

## 2. 代码架构与文件导航

核心业务 100% 沉淀在纯 Rust Workspace 中，与 Tauri/React UI 壳彻底解耦：

```text
FireflyStage/
├── Cargo.toml                            # Workspace 根配置（Rust 2021, release thin-LTO）
├── .github/workflows/release.yml         # CI：main 跑 rust-tests；v* tag / 手动触发 Windows 打包
├── docs/
│   ├── DEVLOG.md                         # 开发日志与排坑记录
│   └── HANDOFF.md                        # 本交接文档
├── crates/
│   ├── firefly-miaosic/                  # 9/9 多音源原生实现
│   │   └── src/
│   │       ├── lib.rs                    # MediaProvider trait、MediaRegistry、数据结构
│   │       ├── wbi.rs                    # B站 WBI 签名器
│   │       ├── lyric.rs                  # LRC / 双语歌词解析与高亮计算
│   │       └── providers/                # netease / qq / kuwo / kugou / migu / bilivideo / bilibili / local
│   ├── firefly-liveroom/                 # B站直播间弹幕长连客户端
│   │   └── src/
│   │       ├── protocol.rs               # 二进制封包编解码（Zlib / Brotli 递归解压）
│   │       ├── bilibili.rs               # 房号初始化 / WBI getDanmuInfo / WSS / 心跳 / 指数退避重连
│   │       └── lib.rs                    # LiveRoomManager & 离线模拟弹幕注入
│   ├── firefly-core/                     # 核心引擎与规则系统
│   │   └── src/
│   │       ├── lib.rs                    # FireflyEngine 总编排、并发搜索、双模式切流、MediaProxyStore
│   │       ├── config.rs                 # AppConfig / Diange / Qiege / Yinliang / Overlay / TextInfo
│   │       ├── model.rs                  # QueueItem / SavedPlaylist / BlacklistEntry / StageSnapshot
│   │       ├── player.rs                 # rodio + symphonia 独立播放线程、缓存清理、声卡枚举与热切换
│   │       ├── storage.rs                # SQLite (WAL) 持久化与配置/旧歌单自动迁移
│   │       ├── event.rs                  # tokio::sync::broadcast 强类型事件总线
│   │       └── plugins/                  # diange.rs / qiege.rs / yinliang.rs / textinfo.rs
│   ├── firefly-server/                   # 本地 HTTP + WS + 防盗链流媒体代理
│   │   └── src/
│   │       ├── lib.rs                    # Axum 路由（/ws、/api/*、/overlay.html）
│   │       └── proxy.rs                  # /proxy/media/{token}（支持 Range 206，注入上游 Header）
└── apps/desktop/                         # Tauri v2 + React 19 + Tailwind v4 UI 壳
    ├── vite.config.ts                    # 双入口打包（index.html + overlay.html），开发代理 1420 -> 29580
    ├── pnpm-workspace.yaml               # pnpm v11 onlyBuiltDependencies: [esbuild]
    ├── src/
    │   ├── api/bridge.ts                 # 自动识别 Tauri IPC / 浏览器 HTTP+WS 双模通信桥
    │   ├── types.ts                      # 与 Rust 结构体对齐的 TypeScript 定义
    │   └── components/                   # StageDashboard / SearchRequestPanel / OverlayStudio /
    │                                     # RoomAccountPanel / RulesPanel / ObsOverlayView / Sidebar
    └── src-tauri/
        ├── tauri.conf.json               # 窗口、NSIS 中文安装器、embedBootstrapper、../dist 静态资源打包
        └── src/
            ├── lib.rs                    # 启动引擎、内置 Axum 服务、事件转发、系统托盘
            └── commands.rs               # 41 个 Tauri IPC 命令
```

---

## 3. 全部 9 个音源能力与默认点歌指令速查

| Provider ID | 平台名称 | 默认点歌指令 | 默认优先级 | 默认加入泛搜池 | 鉴权方式 | 歌单/合集导入 | 备注 |
| --- | --- | --- | :---: | :---: | --- | :---: | --- |
| `netease` | 网易云音乐 | `点w歌` | 1 | 是 | 扫码登录 / Cookie | 支持 | WEAPI 加密 |
| `kuwo` | 酷我音乐 | `点k歌` | 2 | 是 | 无需 / Cookie | 支持 | 纯 64 位 KuwoDES，MP3/FLAC |
| `bilibili-video` | B站视频 | `点b歌` / `点视频` | 3 | 是 | 扫码登录 / Cookie | 分 P / 合集 / 收藏夹 | 支持 BV/av/b23.tv、音视频双流 |
| `qq` | QQ音乐 | `点q歌` | 4 | 是 | Cookie（待补扫码） | 支持 | `zzb` 签名 |
| `kugou` | 酷狗音乐 | `点kg歌` | 5 | 是 | 扫码登录 / Cookie | 支持 | Android/Web 双签名 |
| `migu` | 咪咕音乐 | `点m歌` | 6 | 是 | Cookie | 支持 | 多品质直链 |
| `bilibili` | B站音频区 | `点au歌` | 7 | 是 | 复用 / Cookie | 支持 | `au` 音频编号 |
| `local` | 本地曲库 | `点l歌` | 8 | 是 | 无需 | 目录扫描 | `lofty` 读标签 + 同名 `.lrc` |
| `kugou-instr` | 酷狗伴奏 | `点伴奏` | 9 | **否** | 共享酷狗态 | — | 唱见专用，避免普通 `点歌` 误播伴奏 |

> 通用弹幕指令默认值：
> - 点歌：`点歌|点播`
> - 点视频：`点视频|点播视频`
> - 切歌：`切歌|下一首`（默认普通观众 3 人投票切歌，点歌人/舰长/房管可直接切）
> - 调音量：`音量调大|大声点`、`音量调小|小声点`、`音量 <数值>`（默认仅房管可用）

---

## 4. 运行端口、本地数据路径与关键端点

- **本地数据目录**（由 `directories::ProjectDirs::from("io.github", "Morphling0717", "FireflyStage")` 决定）：
  - **Windows**：`%LOCALAPPDATA%\Morphling0717\FireflyStage\data\`（不同版本 `directories` 可能无 `data` 子目录，实际打开看 `%LOCALAPPDATA%\Morphling0717\FireflyStage\`）
    - SQLite 数据库：`firefly.db`（WAL 模式，存放配置、队列、歌单、黑名单、历史、登录 Cookie）
    - 远程音频缓存：`cache\`
  - **macOS**：`~/Library/Application Support/io.github.Morphling0717.FireflyStage/`
- **内置服务端口**：默认 `29580`（默认 `allow_lan_remote = true`，监听 `0.0.0.0:29580`）
  - **OBS 浏览器源 URL**：`http://127.0.0.1:29580/overlay.html`（或 `/overlay` 自动跳转）
  - **局域网手机/副屏控台**：`http://<本机局域网IP>:29580/`（`bridge.ts` 会自动降级为 HTTP + WebSocket 控制模式）
  - **实时状态 WebSocket**：`ws://127.0.0.1:29580/ws`
  - **防盗链媒体代理**：`http://127.0.0.1:29580/proxy/media/{token}`
- **前端开发服务器端口**：`1420`（`vite.config.ts` 已配置 `/api`、`/proxy`、`/ws` 自动反代到 `127.0.0.1:29580`）

---

## 5. Windows 环境搭建、调试与打包指南

### 5.1 前置环境
1. **Rust 工具链**：安装 `rustup`（`stable-x86_64-pc-windows-msvc`）及 Visual Studio Build Tools（勾选「使用 C++ 的桌面开发」）。
2. **Node.js 22 + pnpm**：安装 Node.js 22 LTS，执行 `corepack enable` 或 `npm i -g pnpm`。
3. **WebView2 Runtime**：Windows 11 默认自带，Windows 10 如缺失可安装 Evergreen WebView2 Runtime。
4. **Tauri CLI v2（重要提示）**：
   - `apps/desktop/package.json` 目前未将 `@tauri-apps/cli` 写入 `devDependencies`（云端 CI 由 `tauri-apps/tauri-action@v0` 自带 CLI）。
   - 在 Windows 本地调试前，二选一安装 CLI：
     ```powershell
     # 方式 A（推荐，安装一次全局通用）：
     cargo install tauri-cli --version "^2" --locked

     # 方式 B（作为前端 devDependency 安装到项目）：
     cd apps\desktop
     pnpm add -D @tauri-apps/cli@^2
     ```

### 5.2 拉取代码与启动调试
```powershell
git clone https://github.com/Morphling0717/FireflyStage.git
cd FireflyStage

# 1. 先跑一遍 Rust 核心单元测试确认环境正常
cargo test -p firefly-miaosic -p firefly-liveroom -p firefly-core -p firefly-server

# 2. 安装前端依赖并先打一次静态包（供内置 Axum 服务托管 /overlay.html）
cd apps\desktop
pnpm install
pnpm build

# 3. 启动 Tauri v2 开发窗口（自动热更新前端 + 编译运行 Rust 后端）
cargo tauri dev
# 如已走方式 B 安装 @tauri-apps/cli，也可用：pnpm tauri dev
```

### 5.3 打 Windows 安装包（本地或云端）
- **本地打包**（产出 NSIS `.exe` 与 MSI 安装包，位于 `target\release\bundle\`）：
  ```powershell
  cd apps\desktop
  cargo tauri build
  ```
- **GitHub Actions 云端打包**：
  - 方式 1：打版本标签推送 `git tag v0.1.0 && git push origin v0.1.0`
  - 方式 2：打开 GitHub 仓库 → **Actions** → **Build & Release FireflyStage** → **Run workflow**
  - **CI 小提醒**：`.github/workflows/release.yml` 第 30 行当前写的 `pnpm/action-setup` `version: 9`，而 `pnpm-lock.yaml` 由 pnpm 11 生成（`lockfileVersion: '9.0'` 一般兼容）。如果首次跑云端 Windows 构建时提示 pnpm 版本不匹配，直接把 `version: 9` 改为 `11` 即可。

---

## 6. Windows 真机实测清单（Checklist）

建议回家后按以下顺序逐项验证，记录下每项的报错日志（启动时可加环境变量 `RUST_LOG=debug` 查看详细请求日志）：

### A. 基础启动与声卡播放
- [ ] `cargo tauri dev` 正常弹出主控台窗口，无白屏或 IPC 报错。
- [ ] 系统托盘图标正常显示，右键「打开 / 播放暂停 / 切下一首 / 退出」均生效。
- [ ] 重启软件后，修改过的配置、队列、空闲歌单和黑名单仍能从 SQLite 恢复。
- [ ] 主舞台底部「音频输出设备」下拉框能列出 Windows 扬声器 / 耳机 / VB-Cable 等设备；播放中途切换设备能无缝续播且不崩溃。

### B. 8 个在线音源 + 本地曲库实测（**最高优先级**）
逐个在「搜歌点播」页测试搜索、点击播放出声、歌词同步、以及歌单导入：
- [ ] **网易云 (`netease`)**：搜歌 / 播放 / 歌词 / 歌单导入 / 扫码登录（验证 VIP/无损与登录态持久化）
- [ ] **QQ 音乐 (`qq`)**：搜歌 / 播放 / 歌词 / 歌单导入 / 手动粘贴 Cookie 后播放
- [ ] **酷我 (`kuwo`)**：搜歌 / 播放（验证 `KuwoDES` 协议当前是否仍有效）/ 歌词 / 歌单
- [ ] **酷狗 (`kugou`)**：搜歌 / 播放 / 歌词 / 歌单 / 扫码登录
- [ ] **酷狗伴奏 (`kugou-instr`)**：`点伴奏` 搜歌与播放
- [ ] **咪咕 (`migu`)**：搜歌 / 播放 / 歌词 / 歌单
- [ ] **B 站视频 (`bilibili-video`)**：关键词搜 BV / 直接输 `BV...` / `av...` / `b23.tv` 短链 / 多 P 视频 / 合集与收藏夹导入 / B 站扫码登录
- [ ] **B 站音频 (`bilibili`)**：`au` 编号解析与播放
- [ ] **本地曲库 (`local`)**：在规则页配置本地音乐文件夹 → 点击「重新扫描」→ 搜索、播放及加载同名 `.lrc` 歌词

### C. B 站直播间弹幕与规则引擎实测
- [ ] 先用主控台右下角「模拟弹幕」测试：`点歌`、`点视频`、`点w歌`、`点伴奏`、`切歌`、普通观众 3 人投票切歌、`音量调大/音量 50`、黑名单拦截、时长超限截断（`skip_on_play_exceed` / `skip_on_reach_exceed`）。
- [ ] 连接真实 B 站直播间号（匿名与带 B 站 Cookie 各测一次）：验证弹幕实时流入、30s 心跳保活、断网后自动重连。

### D. BV 双模式 & OBS 浏览器源实测
- [ ] 在 OBS Studio 中添加浏览器源：`http://127.0.0.1:29580/overlay.html`（尺寸 `800×600` 或 `1280×720`，勾选「通过 OBS 控制音频」）。
- [ ] 验证透明背景、4 套主题皮肤切换、透明度/缩放/强调色/布局（卡片/画中画/铺满）实时生效。
- [ ] 发送 `点视频 BV...`：
  - 验证主控台后台静音审片窗正常出画面；
  - 验证 OBS 浏览器源经 `/proxy/media/{token}` 正常出画且有声（**重点观察**：B 站 `fnval=1&platform=html5` 下发的 MP4 编码在 Windows WebView2 与 OBS CEF 中是否流畅解码、播完后能否自动上报 `VideoEnded` 切回下一首）；
  - 验证后台审核按钮：「仅播音频（关画面）」热切换、「紧急切歌」、「拉黑此 BV」。
- [ ] 关闭主控台顶部「BV 画面总开关」，确认此时点播 BV 只走原生音频解码器出声、OBS 不弹视频画面。

---

## 7. 后续迭代路线图（Backlog）

### P0 — 实测驱动修复（第一优先）
1. 根据 Windows 联网实测结果，逐一修复可能失效或触发风控的在线音源接口（重点关注网易云匿名/游客风控、QQ `zzb` 签名与 Cookie 有效期、酷我/酷狗/咪咕上游 API 变动、B 站未登录画质/防盗链 Header）。
2. 验证 Windows WebView2 与 OBS CEF 下 BV 视频流编解码兼容性（如遇到非 H.264 编码或未登录低码率问题，在 `bilivideo.rs` 增加编码过滤或 DASH/MP4 降级策略）。
3. 将 `@tauri-apps/cli` 规范写入 `apps/desktop/package.json`，并校准 `.github/workflows/release.yml` 中的 `pnpm` 版本后试跑一次云端 Windows 构建。

### P1 — 补齐 `AynaLivePlayer + miaosic` 剩余进阶特性（✅ 已编码完成，待联网实测）
1. **QQ 音乐深度增强**：✅ QQ / 微信双渠道扫码登录、动态 QIMEI 生成与持久化、QRC 加密歌词 3DES+Zlib 解密（`crates/firefly-miaosic/src/providers/qq.rs`、`qq_qrc.rs`）。
2. **直播间进阶能力**：✅ 同时挂载多个直播间 + 接入 B 站直播开放平台官方身份码（`openblive` v2 HMAC-SHA256 / 心跳 / 场次释放，`crates/firefly-liveroom/src/openblive.rs`）。
3. **Windows 桌面生态集成**：✅ Windows SMTC 系统媒体传输控制（`apps/desktop/src-tauri/src/smtc.rs`）+ GitHub Release 自动检查更新（`crates/firefly-core/src/updater.rs`）。

### P2 — 体验打磨与发版
1. ✅ 可选 `mpv` IPC 外部播放器后端（Windows Named Pipe / Unix Socket）+ 纯 Rust ITU-R BS.1770-4 / EBU R128 响度均衡（`crates/firefly-core/src/{loudness.rs, mpv.rs, player.rs}`）。
2. ✅ 主控台队列拖拽排序、全局快捷键、实时 R128 徽标、动效润色与 6 套 OBS 皮肤（新增「樱花和风」与「游戏极简横条」）。
3. ⏳ 待 Windows 真机联调通过后，打 `v0.1.0` Tag，通过 GitHub Actions 发布首个正式 Windows 安装包。

---

## 8. 给下一任 AI 协作会话的接棒提示

如果你在 Windows 上新开了一个 AI 编程会话，可以直接发送下面这段开场白：

> 请先阅读本仓库的 `docs/HANDOFF.md` 和 `docs/DEVLOG.md` 了解 **萤幕 FireflyStage** 的当前状态。我现在已经切换到 Windows 环境，准备按交接文档的第 6 节开始真机联网联调与问题修复。
