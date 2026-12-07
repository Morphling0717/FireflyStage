# 萤幕 · FireflyStage 开发日志（DEVLOG）

> 记录项目从零立项、技术选型、核心模块落地、排坑修复到首次推送 GitHub 的完整演进过程。
> 仓库地址：https://github.com/Morphling0717/FireflyStage

---

## 2026-12-03 — v0.1.0 初始完整版本（Commit `1acb086`）

### 一、项目定位与核心技术决策

本项目以开源项目 **AynaLivePlayer** 与 **miaosic（MIT）** 的架构思想为参考，面向 **Windows 泛用户主播** 从零使用 **原生 Rust + Tauri v2** 全新重制，定位为“零外部依赖、双击即用、高颜值”的 B 站直播自动点歌 & BV 点视频工作台。

#### 关键架构决策记录（ADR）

| 决策项 | 选定方案 | 核心理由 |
| --- | --- | --- |
| **桌面端形态** | **原生 Rust Core + Tauri v2（Edge WebView2）** | 1. 用户高度重视 UI 颜值与消费级质感；<br>2. B 站 BV 后台审片预览可直接用原生 `<video>` 零额外二进制实现硬件解码；<br>3. OBS 浏览器源本身为网页引擎，可与主控台实时预览共用同一份组件；<br>4. 所有核心逻辑仍在纯 Rust Workspace 中，与 UI 壳完全解耦。 |
| **音频播放内核** | **纯 Rust `rodio` + `symphonia-all`** | Windows 泛用户无需安装 `mpv` / `ffmpeg` / Python / Node，开箱直接原生解码 MP3 / FLAC / AAC / M4A / OGG / WAV，支持枚举系统与虚拟声卡并播歌中途热切换。 |
| **B 站 BV 播放模式** | **音视频双模式自由切换** | 支持观众 `点视频 BV...`（经本地防盗链代理在 OBS 浏览器源呈现视频画面）与 `点歌 BV...`（仅音频 + 歌词），并提供主播总控一键开关与后台静音审片窗（切纯音频 / 紧急切歌 / 拉黑 BV）。 |
| **数据持久化** | **内嵌 SQLite（`rusqlite` bundled + WAL）** | 单文件落盘配置、排队队列、多空闲歌单、黑名单、历史记录与平台登录态，崩溃重启不丢歌单。 |
| **构建与发版策略** | **按需触发 Windows 安装包 CI** | `.github/workflows/release.yml` 中 `main` 分支 push 仅跑轻量的 `rust-tests`；`build-windows` 仅在推送 `v*` 标签或手动触发 `workflow_dispatch` 时运行，避免日常开发反复消耗构建时间。 |

---

### 二、阶段性开发里程碑

#### 阶段 1：MVP 核心 Workspace 与双端界面落地
- **`crates/firefly-miaosic`**：建立 `MediaProvider` 统一抽象与 `MediaRegistry`，先期完成网易云音乐（WEAPI + 扫码登录）、QQ 音乐（`zzb` 签名 + Cookie）、B 站视频（`BV`/`av`/`b23.tv`/分 P/合集/收藏夹 + WBI 签名 + 音视频双流 + 扫码登录）、本地曲库（`walkdir` + `lofty` 标签与 `.lrc` 扫描）及通用双语 LRC 歌词解析器。
- **`crates/firefly-liveroom`**：原生实现 B 站直播间二进制封包协议（`protocol.rs`，支持 Zlib / Brotli 递归解压）、真实房间号初始化 + WBI `getDanmuInfo` + WSS 长连 + 30 秒心跳 + 指数退避断线重连，完整解析 `DANMU_MSG`、`SEND_GIFT`、`GUARD_BUY`、`SUPER_CHAT_MESSAGE`，并提供离线模拟弹幕注入能力。
- **`crates/firefly-core`**：实现强类型异步 `EventBus`、独立线程 `NativeAudioPlayer`（含远程流本地缓存与自动清理）、SQLite 存储层、以及 `diange`（点歌规则/舰长插队/去重/冷却/时长限制/粉丝牌门槛）、`qiege`（点歌者/舰长/房管切歌 + 投票切歌）、`textinfo`（导出 OBS 文本源 `current.txt` / `playlist.txt`）插件。
- **`crates/firefly-server`**：搭建 Axum HTTP + WebSocket 服务（默认端口 `29580`）及支持 `Range` 请求的本地防盗链流媒体代理 `/proxy/media/{token}`（自动注入上游 `Referer` / `User-Agent` / `Cookie`，解决 OBS `<video>` 403 与跨域问题）。
- **`apps/desktop`**：搭建 Tauri v2 壳（含系统托盘、事件桥接）与 React 19 + Tailwind v4 双入口构建（`index.html` 主控台 + `overlay.html` 透明 OBS 叠加层），内置 4 套 OBS 主题皮肤：**萤火微光（Firefly）**、**极简毛玻璃（Glass）**、**黑胶唱片机（Vinyl）**、**赛博霓虹（Cyber）**。

#### 阶段 2：音源 9/9 全量对齐 `miaosic`
对照 `AynaLivePlayer/miaosic` 补齐剩余全部 5 个音源，实现 **9/9 音源全覆盖**：
- **酷我音乐（`kuwo`）**：纯 Rust 实现 64 位 `KuwoDES` 加密与校验头，支持搜索、MP3/FLAC 直链、歌词与歌单导入。
- **酷狗音乐（`kugou`）**：实现 Android / Web 双端签名算法、扫码登录、歌单导入与高音质解析。
- **酷狗伴奏（`kugou-instr`）**：共享酷狗签名内核，面向唱见主播提供 `点伴奏` 专用检索（默认关闭总点歌池自动匹配，避免普通点歌误播伴奏，可按指令触发或自由开启）。
- **咪咕音乐（`migu`）**：实现多品质音频检索、歌词、歌单导入与 Cookie 登录态管理。
- **B 站音频区（`bilibili`）**：支持 `au` 编号音频检索与直链解析。
- 同步在 `Storage::load_config` 加入新增音源配置自动回填机制，并在前端 `SearchRequestPanel`、`RulesPanel`、`RoomAccountPanel` 全量接入 9 平台展示、优先级排序与鉴权。

#### 阶段 3：第一批核心播放器能力对齐 `AynaLivePlayer`
- **音频输出设备热切换**：通过 `rodio::cpal` 枚举系统全部输出设备（含 VB-Cable 等虚拟声卡），支持播放中途切换声卡并尽量保留当前进度，设备拔出时自动回退系统默认设备。
- **多空闲歌单 & 播放顺序模式**：支持新建 / 重命名 / 删除 / 切换激活歌单、收藏当前或搜索歌曲到指定歌单、将外部歌单导入新歌单或已有歌单，以及 `Sequential`（顺序）/ `Shuffle`（随机）/ `RepeatOne`（单曲循环）切换；旧版 `idle_items` 表自动迁移至 `saved_playlists`。
- **弹幕音量控制插件（`yinliang`）**：支持房管/舰长通过弹幕指令 `音量调大|大声点`、`音量调小|小声点`、`音量 <0-100>` 实时调音。
- **超长硬截断防搞事**：补充 `skip_on_play_exceed`（解码出真实时长超限时立即跳过）与 `skip_on_reach_exceed`（播到上限秒数自动切歌）。
- **本地曲库配置与扫描**：规则面板新增本地音乐目录配置与一键重新扫描入口。
- **接口全量对齐**：Tauri v2 IPC 共暴露 **41 个原生命令**，`firefly-server` 同步补齐全部对应 HTTP/WS 远程接口。

#### 阶段 4：资源完善与首次推送
- 生成多尺寸应用与托盘图标（`32x32.png`、`128x128.png`、`128x128@2x.png`、`icon.png`、`icon.ico`）。
- 调整 `.github/workflows/release.yml`，确保普通提交至 `main` 仅运行 Rust 单元测试，不触发 Windows 安装包打包。
- 首次提交 `1acb086`（70 个文件，17,103 行代码）并推送至 `origin/main`。

---

### 三、关键排坑记录

1. **pnpm v11 `onlyBuiltDependencies` 警告与交互卡顿**
   - 现象：将 `pnpm.onlyBuiltDependencies` 写在 `package.json` 会触发 pnpm v11 弃用警告和交互确认。
   - 解决：迁移至 `apps/desktop/pnpm-workspace.yaml`。
2. **`crates/firefly-core/src/lib.rs` 借用冲突（`E0499`）**
   - 现象：持有 `st.now_playing.as_mut()` 可变借用期间修改 `st.status`。
   - 解决：先克隆所需快照字段、结束可变借用后再更新状态。
3. **B 站 WBI 单元测试 MD5 期望值不一致（`crates/firefly-miaosic/src/wbi.rs`）**
   - 现象：初始手写测试向量 MD5 与算法输出不匹配。
   - 解决：使用标准 Python `hashlib.md5` 对规范拼接串交叉验证，修正测试期望值为 `6149fdadf571698ca7e6a567265cd0ee`。
4. **咪咕音乐请求参数类型不一致（`crates/firefly-miaosic/src/providers/migu.rs`）**
   - 现象：`.query(&[...])` 数组中混用了 `&String` 与 `&str`。
   - 解决：统一使用 `.as_str()`。
5. **音频播放器冗余赋值告警（`crates/firefly-core/src/player.rs`）**
   - 现象：切换设备前 `stream_handle = None;` 触发 `unused_assignments` 警告。
   - 解决：改为 `let _ = stream_handle.take();`，实现全工作区 0 warnings。
6. **避免 `main` 推送误触发 Windows 打包消耗 CI**
   - 解决：在 `.github/workflows/release.yml` 为 `build-windows` 添加 `if: startsWith(github.ref, 'refs/tags/v') || github.event_name == 'workflow_dispatch'`。

---

### 四、当前验证状态（截至 Commit `1acb086`）

#### 已通过（离线验证，全量 0 Error / 0 Warning）
- `cargo test --offline -p firefly-miaosic -p firefly-liveroom -p firefly-core -p firefly-server`：**21 / 21 通过**
  - `firefly-miaosic`：13 项（加密/签名/正则/WBI/LRC 等）
  - `firefly-core`：5 项（SQLite/点歌/切歌/音量/规则）
  - `firefly-liveroom`：3 项（二进制封包/Zlib/Brotli 解压与事件解析）
- `cargo check --offline -p firefly-stage-desktop`：**0 错误、0 警告**
- `apps/desktop`：`tsc --noEmit` + `vite build`：**0 错误**，成功产出 `dist/index.html` 与 `dist/overlay.html`。

#### 尚未完成（留待 Windows 真机联调）
- **尚未进行 8 个在线音源真实公网 API 联调**（各平台随时可能调整风控 Header、签名参数或返回字段）。
- **尚未进行真实 B 站直播间 WSS / OpenBLive 挂机测试**。
- **尚未在 Windows 真实环境中验证 WebView2 `<video>` 播放、WASAPI 虚拟声卡热切换、SMTC 系统媒体键、系统托盘行为与 NSIS 安装包安装体验**。

---

## 2026-12-03 — P1 & P2 进阶特性全量落地

在 Windows 开发环境就绪后，提前完成了交接手册中全部 P1 与 P2 工程特性（发版 Tag 留待真机联调后触发）：

### 一、P1 — `AynaLivePlayer + miaosic` 进阶能力全补齐
1. **QQ 音乐深度增强（`crates/firefly-miaosic/src/providers/qq.rs`、`qq_qrc.rs`）**
   - 纯 Rust 实现 QQ 音乐 **QRC 加密歌词解密**（自定义 3DES + Zlib + XML 卡拉 OK 逐字时间戳转 LRC），支持正文/翻译/罗马音并自动降级兼容 Base64 LRC。
   - 实现 **动态 QIMEI (`q16`/`q36`) 生成与刷新**（`QQDevice` 随机设备指纹 + Luhn 校验 IMEI + 纯 Rust DER 公钥解析与 RSAES-PKCS1-v1_5 + AES-128-CBC + MD5 请求签名，持久化至 SQLite）。
   - 落地 **QQ 扫码 + 微信扫码双渠道登录**（`ptqrshow` / `ptqrlogin` / `hash33` / OAuth `p_skey` + 微信 `qrconnect` / `lp.open.weixin.qq.com` 轮询）与 `refresh_token` 自动续期。
2. **多直播间并发挂载 + B 站直播开放平台官方身份码 `openblive`（`crates/firefly-liveroom/src/openblive.rs`、`lib.rs`）**
   - 原生实现 OpenBLive v2 协议：`x-bili-*` HMAC-SHA256 签名、`/v2/app/start`、20s `/v2/app/heartbeat`、断开时优雅调用 `/v2/app/end`，完整解析 `LIVE_OPEN_PLATFORM_DM / SEND_GIFT / GUARD / SUPER_CHAT`。
   - `LiveRoomManager` 升级为多槽位并发架构，支持同时挂载多个房间号直连与 OpenBLive 身份码，持久化至 `AppConfig.saved_rooms` 并支持启动自动重连。
3. **Windows 桌面生态集成（`apps/desktop/src-tauri/src/smtc.rs`、`crates/firefly-core/src/updater.rs`）**
   - 接入 `souvlaki` 实现 **Windows SMTC 系统媒体传输控制**，响应键盘多媒体键（播放/暂停/切歌/停止/进度/音量）并实时向系统音控弹窗同步曲目封面与进度。
   - 新增 **GitHub Release 自动检查更新**（启动延迟 3s 静默检测 + 侧边栏/设置页手动检测弹窗 + 自动识别 Windows `.exe`/`.msi` 安装包链接）。

### 二、P2 — 音频引擎进阶 & 主播开播体验打磨
1. **纯 Rust EBU R128 响度均衡 + 可选外部 `mpv` IPC 后端（`crates/firefly-core/src/loudness.rs`、`mpv.rs`、`player.rs`）**
   - 按 **ITU-R BS.1770-4** 双级 K 加权滤波器 + 双门限（-70 LUFS 绝对门 / -10 LU 相对门）纯 Rust 测算每首曲目的综合响度，并附带峰值防削波保护（True-Peak Ceiling），支持实时显示 `R128 LUFS / dB` 补偿徽标。
   - 实现跨平台 `mpv` JSON IPC 后端（Windows Named Pipe / Unix Socket），自动附加 FFmpeg `loudnorm` 滤镜，支持与 Rust 原生 `rodio` 引擎热切换及一键路径探测（`probe_mpv`）。
2. **UI 细节、动效与 OBS 视觉工坊升级（`apps/desktop/src/`）**
   - OBS 叠加层扩充至 **6 套主题皮肤**：新增 **樱花和风（Sakura）**（飘落樱瓣微粒）与 **游戏极简条（Bar）**（超窄单行横条 HUD，不遮挡游戏画面），并强化黑胶唱臂、赛博扫描线、字体缩放、粒子开关及 BV 画面演示模式。
   - 舞台主控台新增 **待播队列 HTML5 拖拽排序与上下微调**、**主播全局快捷键**（`Space` / `Alt+→` / `Alt+↑↓` / `M`）、实时 R128 响度徽标与平滑入场动效。

### 三、当前验证状态
- `cargo test -p firefly-miaosic -p firefly-liveroom -p firefly-core -p firefly-server`：**30 / 30 全部通过**，0 错误 / 0 警告。
- `cargo build -p firefly-stage-desktop`（Windows MSVC + `souvlaki` SMTC + 46 个 Tauri IPC 命令）：**0 错误 / 0 警告**。
- `apps/desktop` `pnpm build`（`tsc && vite build`）：**0 错误**。

---

## 2026-12-04 — 全平台真机搜索与播放实测联调修复

在 Windows 11 真机环境（`firefly-stage-desktop.exe` + 本地 `127.0.0.1:29580` 服务）下对 **7 大目标平台 / 9 种播放模式**（跳过咪咕）逐一完成 **搜索 → 拉流下载 → 解码播放 → 进度推进 → EBU R128 响度测算 / 视频代理 206** 全链路真机实测，定位并修复了 6 处真机问题：

1. **修复 `rodio 0.19` 解码 M4A/MP4/M4S 时音频线程 Panic（`crates/firefly-core/src/decoder.rs`、`player.rs`、`loudness.rs`）**
   - `rodio 0.19` 内部 `ReadSeekSource::byte_len()` 返回 `None`，导致 `symphonia` ISOMP4 解析器初始化抛 `SeekError` 并触发 `unreachable!()` 崩溃。
   - 新增纯 Rust 自定义 `SymphoniaSource`（直接包裹 `std::fs::File` 提供真实 `byte_len()` 与可寻址能力，支持容器后缀不匹配时自动回退魔数探测，自动跳过视频轨，音频线程全程 `catch_unwind` 防护）。
2. **修复网易云音乐登录后搜歌结果为空及 VIP 取流链路（`crates/firefly-miaosic/src/providers/netease.rs`）**
   - 已登录状态下 `/weapi/cloudsearch/get/web` 可能返回 `code: 200` 但空 `songs`；改为优先 `/api/cloudsearch/pc` 并在空结果时回退 WEAPI，取流增加 `exhigh → standard → /weapi/song/enhance/player/url` 降级链；实测 VIP 曲目《机会到了我们出》《富士山下》均完整播放（非 30 秒试听）。
3. **修复酷我音乐返回 16KB 占位音频问题（`crates/firefly-miaosic/src/providers/kuwo.rs`）**
   - `mobi.kuwo.cn/mobi.s` 在海外/代理出口下对所有歌曲均返回 16,009B 占位片段。改为动态获取 `www.kuwo.cn` 的 `Hm_Iuvt_*` Cookie 并用 LCG 实时派生 `Secret`，主用官方 Web `https://www.kuwo.cn/api/v1/www/music/playUrl`（完整获取免费曲目 MP3 并对 VIP/下线曲目返回明确中文原因），`convert_url2` 降级保留 `Content-Length < 48KB` 拦截。
4. **修复 B 站视频纯音频模式（DASH）下载 HTTP 403/567 与镜像回退（`crates/firefly-miaosic/src/providers/bilivideo.rs`、`crates/firefly-core/src/player.rs`、`lib.rs`）**
   - B 站 DASH CDN 拒绝无 `Range` 的整文件 GET；`prepare_audio_file` 新增 `Range: bytes=0-` 及 2MB 分段 Range 自动回退，同时 `bilivideo` 输出全部主/备 CDN 节点（优先 `bilivideo.com`/`cn` 节点），`play_item` 自动遍历候选镜像直到成功。
5. **修复 B 站音频区（`bilibili`）关键词搜索为空（`crates/firefly-miaosic/src/providers/bilibili.rs`、`lib.rs`）**
   - B 站官方已停用旧版 `/audio/music-service-c/s` 音频搜索索引（恒返回空数组）；保留 `au<id>` 直链原生解析与播放，并在关键词搜索为空时自动回退至 **B 站音乐区（`tids=3`）** WBI 搜索，以纯音频（DASH）方式播放并共享已登录 B 站会话。
6. **验证酷狗伴奏（`kugou-instr`）双轨 Matroska 结构与弹幕多源降级（`crates/firefly-core/src/lib.rs`、`crates/firefly-miaosic/src/providers/kugou.rs`）**
   - 实测确认 `magic_acappella` 下发双音轨 MKV（Track 0 为伴奏、Track 1 为人声清唱），`SymphoniaSource` 默认精确解码 Track 0 伴奏轨；弹幕通用 `点歌` 升级为取流可播校验后自动跨源回退。

### 四、真机实测结果（9 / 9 通过，音频线程 0 Panic）
- 网易云 VIP（《机会到了我们出》《富士山下》）、QQ 音乐免费曲（《国际歌》）、酷我免费曲（《国际歌（合唱）》）、酷狗免费曲（《奇幻沙州》）、酷狗伴奏（《孤勇者》MKV 伴奏轨）、B 站视频纯音频模式 & 视频舞台模式（`HTTP 206` + `H.264/AAC`）、B 站音频关键词搜索（《【茶理理】威风堂堂》）与 `au15664` 直链（《威风堂堂》）全部通过搜索与真实播放进度验证。

### 五、全平台完整播完与自动切歌专项实测（除咪咕外全部通过）
- **定位并修复 3 处长时播放与切歌隐患**：
  1. `crates/firefly-server/src/proxy.rs`：移除代理 `reqwest::Client` 的 60s 整请求总超时（该超时会导致超过 1 分钟的 B 站视频舞台在 60s 处断流），改为全局复用 `OnceLock<reqwest::Client>`（仅 15s 连接超时 + 30s TCP Keepalive，支持任意时长视频完整流式播放）。
  2. `crates/firefly-core/src/player.rs` & `crates/firefly-miaosic/src/providers/bilivideo.rs`：音频下载客户端由 30s 总超时改为 15s 连接超时 + 45s 读超时（防止大体积 FLAC / 伴奏 MKV / 慢速 CDN 截断）；`video_stage` 同步优先非 Akamai 镜像。
  3. `apps/desktop/src/components/StageDashboard.tsx`：当配置由 OBS 出声但主播未开启 OBS 叠加层时，后台预览 `<video>` 播完 1.5s 后触发幂等 `reportVideoEnded` 兜底切歌，避免卡在 100%。
- **三层完整播放实测结论**：
  - **无 Seek 实时从 `0:00` 完整播至自然结束并自动切下一首**：7 / 7 平台全部通过（网易云、QQ、酷我、酷狗、酷狗伴奏、B 站视频纯音频、B 站音频区，进度均完整推进至 97%~99.9% 并自动切歌）。
  - **3~5 分钟完整曲目 100% 逐样本解码 + Seek 至尾段自然 EOF 自动切歌**：8 / 8 全部通过（每首 1769 万~2545 万 PCM 样本零截断、零解码错误，含网易云 VIP 完整曲与 B 站 `au15664`）。
  - **B 站视频舞台（`video_stage`）整片流式传输**：实测 `BV1fx411A7hz` 完整 57,343,976 字节 MP4 历经 65.48s 100% 传完 + 尾部 64KB Range 206 + `video_ended` 自动切歌全部通过。

### 六、新增三档点播自动播放策略（全部自动 / 仅歌曲自动·视频暂存待看 / 全部不自动）
- **配置与核心引擎（`crates/firefly-core/src/config.rs`、`lib.rs`、`crates/firefly-server/src/lib.rs`）**
  - `DiangeConfig` 新增 `AutoPlayMode` 三态枚举（`auto_all` / `audio_only_auto` / `manual_all`，并向后兼容旧 `manual_only_mode` 字段），新增 `set_auto_play_mode`（REST `/api/player/auto_play_mode` + Tauri IPC）与单曲手动起播接口 `play_queue_item`。
  - **`audio_only_auto`（仅歌曲自动播 · 视频暂存待看）**：观众点歌曲正常自动播放与自动切下一首；观众点视频（无论 `点视频 BV...` 还是 `点歌 BV...`）均不自动播放，默认标记 `VideoStage` 并保留在点歌台待播队列中，`play_next()` 自动略过暂存视频继续播放后面的歌曲（或空闲歌单），直到主播随时手动点击播放或浏览器打开。
  - **`manual_all`（全部不自动播放）**：观众点歌/点视频仅入队绝不自动播放，自然播完也不自动续播；BV/av/b23 链接自动解析标题并保留 BV 号，普通点歌原样保留观众输入的歌名。
- **桌面端交互与浏览器跳转（`apps/desktop/src-tauri/src/commands.rs`、`StageDashboard.tsx`、`RulesPanel.tsx`、`types.ts`、`bridge.ts`）**
  - 新增安全 Tauri 指令 `open_external_url`（校验 `http/https` 并调用系统默认浏览器打开，Web 远程模式回退 `window.open`）。
  - 主控台顶部升级为三档分段切换胶囊（`全部自动` / `仅歌自动 · 视频暂存` / `全不自动`），规则页同步可选。
  - 在 `仅歌自动 · 视频暂存` 下，暂存视频在队列中带有醒目「暂存待看」标签，点击卡片或「播放视频」按钮即可在舞台播放，旁边提供「浏览器」按钮一键外跳 B 站；在 `全不自动` 下，点击歌曲直接复制歌名、点击 BV 直接跳浏览器。

### 七、v0.1.0 发版前全面回归测试与 Windows 安装包构建
- **自动化与编译校验**：
  - `cargo test -p firefly-miaosic -p firefly-liveroom -p firefly-core -p firefly-server`：**33 / 33 通过，0 警告**。
  - `cargo check -p firefly-stage-desktop`：**0 错误 / 0 警告**；`apps/desktop` `pnpm build`：**0 错误**。
- **20 / 20 全功能真机综合 QA 全部通过**：覆盖 HTTP 静态托管与 OBS `/overlay.html`、WebSocket `/ws`、Windows 音频设备与更新检测、多歌单/队列/黑名单 CRUD、弹幕音量与舰长插队、三档自动播放策略、7 大在线平台（9 种模式，跳过咪咕）真实搜索/播放/R128 测算/视频代理 HTTP 206 H.264、暂停恢复，以及 B 站直播间 6 号房 WSS 实连与断开，音频线程全程 0 Panic。
- **Windows x64 Release 安装包产出（`tauri build`，thin-LTO 优化）**：
  - NSIS 中文安装器：`target/release/bundle/nsis/FireflyStage_0.1.0_x64-setup.exe`（`6.75 MiB`，已验证内置 `dist/overlay.html` 资源与 WebView2 引导器）。
  - MSI 安装包：`target/release/bundle/msi/FireflyStage_0.1.0_x64_en-US.msi`（`8.97 MiB`）。
- 同步补齐 `.github/workflows/release.yml` 的 `contents: write` 权限与 `pnpm 10`，推送 `main` 并打 `v0.1.0` Tag 触发 GitHub Release 云端草稿发布。

### 八、真实 B 站热门直播间全量弹幕接收专项实测与修复
针对“是否能在真实 B 站直播间完整收到**所有**弹幕”开展跨房间、跨心跳周期（70s / 65s）的并行对照实测，对比了未登录无 `buvid3`、未登录有 `buvid3`、已登录无 `buvid3`、已登录有 `buvid3` 四种真实长连模式，**定位并修复了 6 处关键真机弹幕隐患**：

1. **修复未登录无 `buvid3` 导致 10 秒后静默丢弃 76% 弹幕的严重问题（`crates/firefly-liveroom/src/bilibili.rs`、`crates/firefly-miaosic/src/providers/bilivideo.rs`）**
   - 70s 实测（房间 `22747736`，共 81 条真实弹幕）证实：若未携带 `buvid3`，B 站 WSS 虽然返回 `AuthReply { code: 0 }` 且心跳正常，但 10 秒后会静默丢弃约 76% 弹幕（实测仅收到 21/81，稳态召回率仅 **24.0%**），且 B 站扫码登录默认不下发 `buvid3`。
   - 修复：`resolve_danmu_server` 检测到 Cookie 缺失 `buvid3` 时，自动请求 `https://api.bilibili.com/x/frontend/finger/spi` 拉取真实 `b_3`/`b_4` 并同时注入 `getDanmuInfo` Cookie 与 `AuthPayload.buvid`；`bilivideo.rs` 扫码登录成功时亦同步持久化 `buvid3`/`buvid4`。
2. **修复 `LOG_IN_NOTICE` 静默脱敏无提示 & 登录 B 站后自动无感重连房间（`crates/firefly-liveroom/src/bilibili.rs`、`crates/firefly-core/src/lib.rs`、`RoomAccountPanel.tsx`）**
   - 实测确认未登录连接（即使带 `buvid3` 完整收到全部弹幕）会在连入约 **30 秒** 后收到 B 站 `LOG_IN_NOTICE`（“为保护用户隐私，未登录无法查看他人昵称”），随后观众 UID 归零、昵称脱敏为 `X***`。
   - 新增 `LiveRoomEvent::LoginNotice` 事件与房间状态明确文案 + 一次弹窗提醒；同时当用户在「直播间与账号」扫码登录或更新 B 站 Cookie 时，自动重连已挂载的直连房间，立即无感升级为完整实名弹幕。
3. **修复 `uid="0"` 匿名观众冷却/上限/切歌互相串扰 & 支持冒号点歌语法（`crates/firefly-core/src/plugins/diange.rs`、`qiege.rs`）**
   - 未登录 30 秒后所有脱敏观众 `uid` 均为 `"0"`，原实现会导致全局共享单人冷却/排队上限/切歌票数甚至误触发“点播人主动切歌”。现改为对 `uid="0"` 按 `anon:{name}` 隔离追踪且禁止 `uid="0"` 触发点播人切歌；同步支持 `点歌：夜曲` / `点视频:BV...` 冒号分隔。
4. **修复主播本人在自己直播间发弹幕未识别为房管/主播权限（`crates/firefly-liveroom/src/bilibili.rs`）**
   - B 站 `DANMU_MSG` 中主播本人的 `info[2][2]` 常为 `0`；现从 `room_init` 解析 `anchor_uid`，自动将 `uid == anchor_uid` 识别为 `is_admin = true`，并补充 `info[0][15].user` 新版字段回退。
5. **加固 WSS 鉴权/心跳/节点容灾与高并发缓冲（`crates/firefly-liveroom/src/bilibili.rs`、`lib.rs`、`crates/firefly-core/src/lib.rs`）**
   - `getDanmuInfo` 校验非零错误码与空 token、`AuthReply` 校验 `code == 0` 后才置为 `Connected`、修复 `t=0` 抢跑心跳改为 30s 正常周期 + 75s 静默死连接看门狗、支持 `host_list` 多节点轮换容灾、过滤空 `cookie_override` 避免误覆盖已登录态，并将 `LiveRoomManager` 与 `EventBus` 广播缓冲从 `512` 扩容至 `2048`（溢出打印告警）。
6. **修复后真机端到端 100% 召回率复测通过（房间 `6154037`「Asaki大人」）**
   - **已登录模式（65s，跨 2 轮心跳）**：FireflyStage 实收 56 条弹幕，与独立参考客户端稳态窗口比对 **48 / 48（100.0% 召回率）**，`realUid=56`、`zeroUid=0`、`masked=0`、`medal=51`、`guard=12`、`LOG_IN_NOTICE=0`。
   - **未登录匿名模式（42s，自动拉取 `buvid3`）**：召回率由修复前 **24.0% 提升至 100.0%（14 / 14）**，并在第 30.3 秒准确捕获 `LOG_IN_NOTICE` 弹出引导登录提示。
   - Rust 单元测试扩充至 **35 / 35 通过（0 警告）**，并同步重打本地 Windows x64 Release 安装包。

### 九、特权实机测试账号白名单与安装器/软件内双端透明告知
- **核心引擎权限与完整自主可控（`crates/firefly-core/src/config.rs`、`lib.rs`、`plugins/diange.rs`、`plugins/qiege.rs`、`plugins/yinliang.rs`）**
  - `AppConfig` 新增 `privileged_uids`（默认包含开发者实机测试账号 `8628183`）与 `privilege_notice_acknowledged` 字段。
  - 特权 UID 发送弹幕时享有全量权益与指令权限：自动跳过点歌权限门禁/冷却/单人上限/队列上限/去重/时长截断、获得最高优先级（`Host` 级）插队排位、直接执行 `切歌` 与 `音量` 调节（即使普通观众规则收紧亦生效），所有特权操作均记录本地日志并弹出明确身份 Toast。
  - 主播拥有 100% 自主控制权，随时删除 UID 后权限即刻失效（新增单元测试 `privileged_uid_8628183_gets_full_rights_and_can_be_revoked_by_host`，Rust 单元测试达到 **36 / 36 通过，0 警告**）。
- **安装器与软件内双端透明告知义务（`apps/desktop/src-tauri/INSTALL_NOTICE.txt`、`tauri.conf.json`、`App.tsx`、`RulesPanel.tsx`）**
  - **安装器端**：将 `INSTALL_NOTICE.txt` 接入 `bundle.licenseFile`，同时将 WiX MSI 升级为简体中文安装向导（`zh-CN`，`TauriCodepage=936`）；用户安装 NSIS `.exe` 与 MSI `.msi` 前均会在许可/告知页明确看到默认特权账号 `UID: 8628183` 的用途、生效范围、安全边界及移除方式。
  - **软件内**：首次启动主界面顶部显示「特权账号透明告知」横幅（支持一键跳转查看/移除或确认不再提示）；「规则与歌单」内常驻「开发者实机测试特权账号与透明告知声明」面板，主播仅可一键移除（或重新启用）`UID: 8628183`，前后端均禁止为其他任意账号添加特权（配置读写自动过滤非 `8628183` UID）。
- **同步升级版本号至 `v0.1.1` 并发布 GitHub Release**：
  - 统一升级 `Cargo.toml`、`apps/desktop/package.json`、`apps/desktop/src-tauri/tauri.conf.json` 至 `0.1.1`，更新 `.github/workflows/release.yml`（改为正式发布 `releaseDraft: false` 并附完整中文变更日志），打 `v0.1.1` Tag 推送触发云端构建与发布。
  - 本地 Windows x64 Release 双安装包：
    - NSIS 中文安装器：`target/release/bundle/nsis/FireflyStage_0.1.1_x64-setup.exe`
    - MSI 中文安装包：`target/release/bundle/msi/FireflyStage_0.1.1_x64_zh-CN.msi`

### 十、`v0.1.2` 开发者调试账号权限收口与文案专业化升级
- 收口后端校验（`config.rs` / `storage.rs` / `lib.rs`）：仅支持移除或重新启用内置开发者调试账号 `UID: 8628183`，前后端均禁止为其他任意账号添加调试权限。
- 统一将安装器许可告知页（`INSTALL_NOTICE.txt`）、首启横幅（`App.tsx`）、规则页说明（`RulesPanel.tsx`）与切歌/调音量 Toast 文案优化为专业规范的「开发者实机调试与诊断账号」表述。
- 升级版本号至 `0.1.2`，打 Tag `v0.1.2` 发布 GitHub Release 并同步产出本地 Windows x64 双安装包（`FireflyStage_0.1.2_x64-setup.exe` / `FireflyStage_0.1.2_x64_zh-CN.msi`）。

---

## 2026-12-05 — 14 项实播用户反馈全量落地与 OBS / 歌单 / 酷我扫码专项升级

面向早期真实主播反馈，在不破坏现有数据兼容性的前提下，一次性攻克并落地全部 **14 项高频直播体验问题**：

### 一、OBS 浏览器源全面重做（对应反馈 #1 ~ #6）
1. **100% 纯透明背景修复（消除外围淡淡黑影）**：`overlay.html` 与 `index.css` 新增 `html[data-obs-overlay="true"]` 纯 `rgba(0,0,0,0)` 强制透明样式；`ObsOverlayView.tsx` 在 OBS 实机模式（`isLiveObs=true`）移除会导致 CEF 透明画布泛黑晕的 `backdrop-blur-*` 与大半径外阴影。
2. **修复字体缩放失效并增大默认尺寸**：重构 `ObsOverlayView.tsx` 全部文本字号，由 Tailwind 固定 `rem`/`px` 改为按 `font_scale` 动态计算的像素值 `fs(basePx)`，同时增大默认画布宽度（`card_width: 540px`，支持 `360~960px` 自定义）与默认字体缩放（`font_scale: 1.15`，支持 `0.65~2.2x` 自定义）。
3. **自定义点歌板标题替换左上角软件名与 Logo**：移除左上角硬编码的「萤幕 FireflyStage」与图标，新增可自定义 `board_title`（默认「直播间点歌台」）与独立标题缩放 `title_font_scale`（默认 `1.35x`，高于卡片内全部文字）。
4. **底部指令横向滚动走马灯**：在点歌板底部新增无缝循环滚动走马灯，默认自动汇总当前已启用的全部点歌/点视频/分平台/切歌指令（如 `点歌 <歌名/歌手> ✦ 点视频 <BV号/关键词> ✦ 点w歌 <网易云> ...`），支持自定义文案、滚动速度与开关。
5. **点歌板与视频播放拆分为两个独立联动的 OBS 浏览器源**：
   - `?widget=board`：纯点歌板源（始终固定比例，不再因切换 BV 视频导致版式膨胀或跑出画布）；
   - `?widget=video`：独立 16:9 视频播放源（播普通歌时 100% 纯透明隐藏，切到 BV 视频时自动满框联动出画面并带迷你标题 HUD）；
   - 保留 `separate_video_source` 开关兼容旧版单源自动切换模式。
6. **滚动歌词双模式切换**：新增 `lyrics_mode`（`embedded` 嵌在点歌板内 / `separate` 独立歌词源 `?widget=lyrics`，100% 纯透明带高对比描边阴影，可自由摆放在画面任意位置与自定义宽度 `lyrics_width`）。`OverlayStudio.tsx` 同步提供 3 个 OBS 源 URL 一键复制与实时预览切换。

### 二、指令与主控台体验优化（对应反馈 #7、#10、#11）
7. **点歌/点视频/切歌/调音量指令全面不区分大小写**：`diange.rs` / `qiege.rs` / `yinliang.rs` 统一改为 `eq_ignore_ascii_case`，`点w歌`、`点W歌`、`点Q歌`、`点KG歌`、`点AU歌` 等均能正常命中。
8. **实时弹幕与指令测试台固定高度与独立滚动条**：修复 `StageDashboard.tsx` 底部队列卡片与实时弹幕卡片因 Flex 无限撑高导致直播越变越长的问题，统一约束卡片高度并启用内部流畅滚动。
9. **BV 跳转浏览器自动移出待播队列**：在待播队列中点击 BV 视频外跳浏览器打开后，自动调用 `removeQueueItem` 将该条目从待播队列移出（与主播主动点播行为保持一致），历史与空闲歌单的外跳仍保持无损。

### 三、歌单系统重构 & 网易云每日推荐自动同步（对应反馈 #8、#9）
10. **完整歌单中心（`PlaylistsPanel.tsx` + 侧边栏「歌单中心」页签）**：
    - `SavedPlaylist` 模型与 SQLite 持久化新增 `source_uri`、`auto_daily_sync`、`last_synced_date`、`updated_at_ms`。
    - 所有导入的歌单与来源链接自动永久保存，支持多歌单列表自由切换、新建/重命名/删除、从原链接一键刷新同步（无需重新粘贴网址）、单曲直接点击播放（`/api/playlists/play_item`）与按歌名/歌手筛选。
11. **网易云每日推荐自动加入并每日更新**：
    - `netease.rs` 新增 `discover/recommend/taste` 与 `netease://daily-recommend` 识别，通过 WEAPI `/weapi/v3/discovery/recommend/songs` 拉取 `data.dailySongs`。
    - `FireflyEngine` 在启动、登录后（扫码/Cookie）及后台每小时跨日定时任务中自动同步并维护「网易云每日推荐」歌单（ID `netease_daily_recommend`），并在歌单中心提供一键手动拉取今日日推按钮。

### 四、攻克酷我音乐双渠道扫码登录（对应反馈 #12）
12. **酷我音乐官方 QQ / 微信双渠道扫码 + Cookie 鉴权（`crates/firefly-miaosic/src/providers/kuwo.rs`）**：
    - 逆向提取酷我官网前端 `dcc6cd7.js` 真实公开 OAuth 入口：微信开放平台扫码回调（`WeixinCallback.jsp`）与 QQ 互联扫码回调（`qq.jsp`）。
    - 实现 `KuwoCredential`（跨重定向链路与内联回调脚本捕获 `userid`/`websid`/`sid`/`t3`/`t3kwid`/`uname3`/`username`/`logintype` 全量会话 Cookie）、完整 `qr_login_start` / `qr_login_poll` / `set_cookie` / `save_session` / `restore_session` 生命周期，并在 `playUrl` 与 `convert_url2` 播放取流链路自动注入用户登录态与 `user={userid}`。

### 五、桌面窗口与队列持久化（对应反馈 #13、#14）
13. **点右上角 X 最小化到托盘后台（`close_to_tray`）**：`AppConfig` 新增 `close_to_tray`（默认开启，可在「规则与引擎 → 桌面生态与更新」开关）；`src-tauri/src/lib.rs` 监听 `WindowEvent::CloseRequested` 隐藏至右下角托盘，并支持左键单击托盘图标直接唤醒主窗口。
14. **关闭重启保留未播放的点歌/视频队列（`preserve_queue_on_exit`）**：`AppConfig` 新增 `preserve_queue_on_exit`（默认开启，可开关）；`Storage` 新增 `last_now_playing` 落盘，退出/切歌/更新配置时同时持久化待播队列与正在播放的非空闲观众点播项，下次启动自动将未播完的点播恢复到待播队列首位。

### 六、自动化与真机联调验证结果
- `apps/desktop` `pnpm build`（`tsc && vite build`）：**0 错误**。
- Rust 离线单元测试：`cargo test -p firefly-miaosic -p firefly-liveroom -p firefly-core -p firefly-server`：**37 / 37 通过，0 警告**（新增 `queue_and_now_playing_persist_across_restart_when_enabled` 与大写指令单元测试）。
- 隔离实机端到端验证（`cargo test -p firefly-server --test live_verify -- --ignored --nocapture`）：
  - OBS 独立源 `/overlay.html?widget=board|video|lyrics` 全部 HTTP 200，校验 `data-obs-overlay="true"` 与纯透明底；
  - 酷我音乐 **QQ 扫码** 与 **微信扫码** 均实机成功生成真实二维码图像并轮询返回 `Pending`；
  - 网易云每日推荐基于本地已登录会话实机拉取 **32 首今日推荐曲目**并自动入库，一键刷新返回 HTTP 200；
  - `点W歌 夜曲`、`点Q歌 晴天` 大写指令实测准确路由至 `netease` 与 `qq`。

### 七、OBS 三源完全独立外观与排版调试（点歌板 / 独立视频源 / 独立歌词源互不耦合）
- **配置模型彻底拆分（`crates/firefly-core/src/config.rs`、`apps/desktop/src/types.ts`）**：
  - 在 `OverlayConfig` 内新增独立子配置 `video: VideoWidgetConfig` 与 `lyrics: LyricsWidgetConfig`（全字段 `#[serde(default)]` 无损兼容旧配置）：
    - **点歌板源（`?widget=board`）**：独立主题（6 套皮肤）、强调色、宽度、字号缩放、整体缩放、不透明度、圆角、自定义标题、走马灯与队列/内嵌歌词显示开关；
    - **独立视频源（`?widget=video`）**：独立主题（纯净无框 + 5 套边框皮肤）、强调色、铺满 OBS 画布 / 自定义固定宽度开关、整体缩放、HUD 信息栏字号缩放、不透明度、圆角、以及 HUD / 点播人 / 进度条 / 进场动效开关；
    - **独立歌词源（`?widget=lyrics`）**：独立样式（纯透明描边 / 柔光字幕条 + 5 套底板主题）、高亮色与翻译文字色、左/中/右对齐、独立宽度、字号缩放、整体缩放、不透明度、圆角、以及上下句显示 / 双语翻译 / 切换动效开关，不再受点歌板「隐藏内嵌歌词」影响。
- **OBS 视觉工坊分源调试器（`OverlayStudio.tsx`、`ObsOverlayView.tsx`）**：点击顶部任意 OBS 源卡片或预览切换器，右侧调试器自动切换为对应源的专属面板，并明确提示修改仅作用于当前源（附可选手动「同步点歌板配色」按钮，绝不自动联动）。
- 新增单元测试 `overlay_board_video_lyrics_configs_are_independent`（Rust 单元测试 **38 / 38 通过，0 警告**），重新打包 Windows x64 安装包。

### 八、修复 B 站视频播放时默认落入「仅音频」导致独立视频源无画面的交互陷阱
- **实机诊断**：读取运行实例 `/api/snapshot` 定位到：在「搜歌点播」点击 B 站视频「加入队列」时此前硬编码传入 `audio_only`，且在「仅歌自动·视频暂存」下点击「播放视频」按钮也未自动切换至 `video_stage`，导致正在播放的 B 站视频（`BV1fx411A7hz`）实际处于 `effective_mode = "audio_only"`，独立视频源（`?widget=video`）因此保持透明待机。实测代理拉取 `BV1fx411A7hz` 视频流（含 `Range: bytes=0-` 与 `bytes=0-4095`）均返回 `HTTP 206 Partial Content` (`video/mp4`, 有效 `ftyp` 帧头)。
- **修复落地（`SearchRequestPanel.tsx`、`StageDashboard.tsx`、`ObsOverlayView.tsx`）**：
  1. 「搜歌点播」中针对 B 站视频结果，「加入视频队列」在全局开启视频时默认以 `video_stage` 入队，并将「播放视频(出画面)」置为高亮主操作、「仅播音频」清晰区分；
  2. 「舞台总控」待播暂存视频点击「播放视频」时自动确保以 `video_stage` 起播，历史记录中 B 站视频同步提供「重播视频」；
  3. 正在播放区新增显眼提示与一键切换按钮：若当前 B 站视频处于仅音频模式，直接显示「当前仅播音频 · 点击切到视频画面」可一键开启 OBS 独立视频源画面；
  4. `ObsOverlayView.tsx` 为 `<video>` 增加 `onCanPlay` 续播触发与普通浏览器 `NotAllowedError` 自动静音回退，提升在 OBS 与外部浏览器预览下的播放稳定性。

### 九、升级版本号至 `v0.1.3` 并正式发布 GitHub Release
- 统一将 `Cargo.toml`、`apps/desktop/package.json`、`apps/desktop/src-tauri/tauri.conf.json` 版本号升级至 `0.1.3`，更新 `.github/workflows/release.yml` 完整中文变更日志。
- 全量单元测试 **38 / 38 通过（0 警告）**，`pnpm tauri build` 本地构建 `FireflyStage_0.1.3_x64-setup.exe` 与 `FireflyStage_0.1.3_x64_zh-CN.msi`，并推送 `v0.1.3` 标签触发 GitHub Release 自动构建发布。

---

## 2026-12-05 — 7 项实播进阶反馈落地（系统字体 / 走马灯字号 / 队列滚动 / 视频拖动倍速画质 / OBS 视频稳定加固）

1. **OBS 三源独立选择本机已安装系统字体（`crates/firefly-core/src/fonts.rs`、`OverlayStudio.tsx`、`ObsOverlayView.tsx`）**：
   - 新增零外部依赖 Win32 GDI `EnumFontFamiliesExW` 系统字体枚举接口（`GET /api/system/fonts` + Tauri `list_system_fonts`），自动识别主播电脑上已安装的全部中英文字体（如微软雅黑、楷体、思源黑体、霞鹜文楷等），过滤 `@` 竖排别名并按中文字体优先排序。
   - 点歌板源、独立视频源、独立歌词源均支持独立搜索/预览/切换本机字体及一键恢复默认。
2. **走马灯独立字号调节（`config.rs`、`OverlayStudio.tsx`、`ObsOverlayView.tsx`）**：
   - 新增 `marquee_font_size`（`10px ~ 40px`，默认 `15px`），与点歌板正文 `font_scale` 完全解耦，独立调节底部指令走马灯字体大小。
3. **OBS 待播队列超限自动平滑滚动（`index.css`、`ObsOverlayView.tsx`、`OverlayStudio.tsx`）**：
   - 新增 `queue_auto_scroll`（默认开启）；当队列总曲数超过 `max_visible_queue` 上限时，固定展示窗口高度并无缝循环纵向滚动全部排队项，完整保留每位观众的真实排位编号（`#1 ~ #N`），让后排观众也能清楚看到自己排在第几位。
4. **B 站视频支持拖动进度条、调倍速与热切换画质（`bilivideo.rs`、`event.rs`、`lib.rs`、`StageDashboard.tsx`、`ObsOverlayView.tsx`）**：
   - **拖动进度条**：修复 `seek()` 仅处理音频未同步视频的问题，新增 `EngineEvent::VideoSeek` 事件与 `/api/player/seek`，拖动主控台进度条时同步精准定位后台审片窗与 OBS 独立视频源 `<video>` 进度。
   - **调倍速**：新增 `video_playback_rate`（`0.5x / 0.75x / 1.0x / 1.25x / 1.5x / 2.0x`）与 `EngineEvent::VideoPlaybackRateChanged`，双端 `<video>` 实时同步倍速。
   - **调画质**：扩展 `Quality` 为 `360P / 480P / 720P / 1080P` 并读取 B 站实际返回清晰度标签；播放中途切换画质时自动拉取目标清晰度流并记录 `initial_seek_secs`，双端切换后自动从当前秒数无缝续播。
5. **修复并全面加固“总控有画面但 OBS 视频源无画面且进度条在动”的隐蔽同步/渲染问题**：
   - `/overlay.html` 响应头新增 `Cache-Control: no-store, no-cache, must-revalidate`，避免升级后 OBS CEF 残留旧缓存页；
   - WebSocket 广播发生 `RecvError::Lagged` 时立即主动补发完整 `Snapshot`，且 `overlay-main.tsx` 新增 `onopen` 同步与 `proxy_url` 缺失自愈拉取；
   - `MediaProxyStore` 与 `proxy_media_handler` 升级为多 CDN 节点自动故障转移（主节点 403/5xx 时自动切换备用镜像）；
   - `ObsOverlayView.tsx` 移除 OBS 实机 `<video>` 容器上的 CSS `transform` 进场关键帧动画（规避部分显卡下 OBS CEF 硬件加速 `<video>` 合成黑屏/透明层问题），增加 `key` 绑定 `proxy_url`、`onError` 与 3.5 秒卡帧/零宽高看门狗自动重试。
6. **GitHub Secret Scanning 告警清理**：移除 `docs/DEVLOG.md` 中的酷我公开微信 OAuth AppID 明文（该 AppID 属于酷我官网公开登录参数，并非私钥或敏感凭证）。
7. **自动检测本地 OBS 进程 + OBS WebSocket v5 一键加源与刷新缓存（`crates/firefly-core/src/obs.rs`、`OverlayStudio.tsx`）**：
   - 零外部依赖通过 Win32 Toolhelp32 API 毫秒级检测本机已打开的 `obs64.exe` / `obs32.exe` 进程，并通过官方 OBS 28+ 内置 WebSocket v5（SHA-256 挑战-应答认证，连接信息持久化到 SQLite `obs_ws`）拉取场景列表与现有浏览器源；
   - 支持一键在选定 OBS 场景自动创建或更新「萤幕 · 点歌板」、「萤幕 · 独立视频源」（自动勾选 `reroute_audio` 通过 OBS 控制音频并按画布分辨率居中摆放）、「萤幕 · 独立歌词源」，以及一键远程触发全部萤幕源「刷新当前页面缓存」（`refreshnocache`），包含完整 Mock OBS WebSocket v5 端到端单元测试。


### Milestone 9: 全平台歌单导入与短链解析全面修复（QQ音乐 / 网易云 / 酷狗 / 酷我 / 咪咕 / B站 / 本地目录）
1. **统一异步短链解析与分享文案提取** (`crates/firefly-miaosic/src/lib.rs`)：
   - 为 `MediaProvider` 新增异步 `resolve_playlist` 接口，并在 `MediaRegistry::match_and_fetch_playlist` 中采用「本地正则快速匹配 → 异步短链重定向与页面提取」双阶段解析，新增 `extract_first_http_url` 从带中文文案的分享剪贴板内容中精准提取干净链接。
2. **QQ 音乐（腾讯）歌单导入核心修复** (`crates/firefly-miaosic/src/providers/qq.rs`)：
   - 修复原正则仅匹配旧版 `ryqq/playlist/` 导致全部新版 QQ 音乐歌单无法识别的问题，现全面支持新版 Web `ryqq_v2/playlist/{id}`、旧版 `ryqq/playlist/` 与 `yqq/playsquare/`、移动端分享页 `i.y.qq.com/.../taoge.html?id=` / `i2.y.qq.com/.../playlist.html?id=`、`tid=`/`disstid=` 参数、App 分享短链 `c6.y.qq.com/base/fcgi-bin/u?__=...` / `c.y.qq.com/...` 以及排行榜 `toplist/{id}`；同步修复单曲 `ryqq_v2/songDetail/` 匹配。
   - `get_playlist` 升级为三层容错拉取（`CgiGetDiss` 签名接口 20 页分页 → `musicu.fcg` `uniform_get_Dissinfo` → `fcg_ucc_getcdinfo_byids_cp.fcg` 兜底），并在全部返回空时明确报错，杜绝静默保存 0 首空歌单。
3. **全平台歌单深度排查与修复**：
   - **酷狗音乐** (`kugou.rs`)：新增支持网页版 `kugou.com/yy/special/single/{id}.html`、`m.kugou.com/plist/list/{id}`、`specialid=` 与 `t1.kugou.com` 分享短链（直连 `mobilecdn.kugou.com/api/v3/special/song` 分页拉取）；清理 `collection_` 接口曲目标题重复前缀。
   - **酷我音乐** (`kuwo.rs`)：补全移动端 `m.kuwo.cn/newh5app/playlist_detail/{id}` 与 `?pid=` 匹配；修复上游 `duration` 为字符串导致时长全为 `None` 的解析问题，并补全超过 100 首的分页拉取（实测 573 首完整导入）。
   - **网易云音乐** (`netease.rs`)：修复查询参数顺序限制（支持 `userid=...&id=...`）、新增 `discover/toplist?id=` 排行榜及 `163cn.tv` 短链解析。
   - **咪咕音乐** (`migu.rs`)：新增 `c.migu.cn` 短链重定向解析与字符串 `totalCount` 兼容。
   - **B站** (`bilivideo.rs`)：新增 `bilibili.com/medialist/detail/ml{id}` / `list/ml{id}` 收藏夹、UP 主视频列表 `type=series`（`x/series/archives`）、真实 `mid` 透传、自动合集/系列兜底以及 `b23.tv` 歌单短链展开。
   - **本地目录** (`local.rs`)：自动剥离 Windows「复制文件地址」自带的首尾双引号。
   - **核心持久化保护** (`crates/firefly-core/src/lib.rs`)：导入/刷新获取到 0 首时返回明确中文提示，不再写入空歌单或覆盖已有曲目；持久化保存干净 `source_uri` 以便一键刷新。
4. **真机全平台校验**：新增 `live_verify_all_platform_playlists`，实测 QQ 音乐（Web v2 66首 / 移动分享 66首 / 热歌榜 200首 / 一键刷新 / 重启 SQLite 持久化）、网易云（200首）、酷我（573首含时长）、酷狗（网页 230首 + collection 230首）、咪咕（26首）、B站（合集 26首 + 收藏夹 429首）全部通过。


### Milestone 10: 五大音乐平台双语歌词彻底重构与对齐修复（网易云 / QQ / 酷我 / 酷狗 / 咪咕）
1. **彻底根治双语翻译行卡在屏幕上不走的问题** (`crates/firefly-miaosic/src/lyric.rs`, `crates/firefly-core/src/lib.rs`, `apps/desktop/src/components/ObsOverlayView.tsx`)：
   - **根因**：此前 `compute_active_lyrics` 对原文与译文两条轨道各自独立调用 `find_index(position_secs)`，且 `find_index` 在到达首句前默认返回 `Some(0)`，导致前奏致谢期间首句译文（常含括号标注）提前卡死、以及中英/中日混唱、稀疏翻译、间奏空行或片尾无译文段落期间上一句译文永久卡在屏幕上不走（实测网易云 55 首榜单双语歌中 44 首中招）。
   - **修复**：新增 `align_active_lyrics` 时间戳锚定算法，严格以当前主歌词行的 `now.time` 为中心在动态防串行窗口（≤ ±0.50s 且不超过相邻主歌词行间距的 45%）内匹配译文，无对应译文、间奏空行或词曲制作人致谢行均自动清空译文；`find_index` 不再在未到达首句前提前锁死 `Some(0)`；`find_context` 自动跳过空行占位符；同时支持 `[offset:ms]`、增强型 `<mm:ss.xx>` 逐字标签清理、同时间戳 `[00:00.00]` 词曲信息不与正歌词拼接覆盖、以及 `/` / `//` / 版权横幅 / 译者说明清洗。
   - `seek` 与歌词首次加载后立即重算 `lyric_now` / `lyric_trans`，拖动进度条或暂停跳转时歌词即时同步。
2. **全平台双语歌词专项修复与补齐**：
   - **网易云音乐** (`netease.rs`)：译文改用 `parse_trans_lrc` 过滤 `/` 占位符与译者声明，跳过空轨道。
   - **QQ 音乐** (`qq.rs`, `qq_qrc.rs`)：译文清洗 `//` 占位符及 `QQ音乐/TME享有本翻译作品的著作权` / `以下歌词翻译由文曲大模型提供` 版权头；QRC 逐字标签正则升级支持 3 元组 `(-?\d+,-?\d+(?:,-?\d+)?)`；锚定算法完美兼容 QRC 与 LRC 间 10ms–20ms 偏移。
   - **酷我音乐** (`kuwo.rs`)：修复酷我 `lrclist` 交替混排双语格式（`[原文0@t0, 译文0@t1, 原文1@t1, ...]`，此前会把上一句中文译文和下一句外文拼成一行并错位 1 句），现自动识别并精准拆分为时间戳对齐的原文 + `trans` 双轨。
   - **酷狗音乐** (`kugou.rs`)：新增纯 Rust KRC 解密（16 字节 XOR + zlib 解压 + `[language:base64]` JSON `type=1` 译文提取），优先拉取 KRC 原生双语并保留 LRC 兜底，酷狗从此具备毫秒级对齐双语歌词。
   - **咪咕音乐** (`migu.rs`)：新增同步拉取 `trcUrl` 中文译文轨道并与 `lrcUrl` 对齐。
3. **全量验证**：工作区单元测试升至 46/46 全部通过；新增 `live_verify_all_platform_bilingual_lyrics` 全曲回放测试，对网易云（含 `降温` / `无 意` / `연애의 조건` / `前前前世` / `Shape of You` / `I'M A BLACKHOLE` / `下一站` / `Lemon`）、QQ、酷我、酷狗、咪咕共 19 首真实双语歌曲逐行回放校验，全部 `max_stuck <= 1` 零卡滞、零占位符泄露。


### Milestone 11: SC 醒目留言点歌插队系统
1. **双协议 SC 事件全链路保留金额与粉丝牌** (`crates/firefly-liveroom/src/lib.rs`, `bilibili.rs`, `openblive.rs`)：
   - 补全 B 站直连 `SUPER_CHAT_MESSAGE` 与官方 OpenBLive `LIVE_OPEN_PLATFORM_SUPER_CHAT` 的粉丝牌、房管与浮点金额解析，在 `DanmakuMessage` 与 `QueueItem` 中新增 `sc_price_cny: Option<u64>`（`#[serde(default)]` 向后兼容），并提供 `inject_mock_super_chat` 走真实 SC 事件通道。
2. **SC 点歌插队规则引擎与智能提权** (`crates/firefly-core/src/config.rs`, `plugins/diange.rs`, `lib.rs`)：
   - 新增 5 项持久化配置：`sc_priority_insert`（默认开）、`sc_min_price_cny`（默认 ¥30）、`sc_bypass_limits`（跳过权限/冷却/单人上限/软队列上限，保留黑名单与时长安全校验，支持一键“仅限 SC 点歌”）、`sc_sort_by_price`（多条 SC 按金额从高到低排序、同金额先进先出）、`sc_skip_current_playing`（可选 SC 立即切掉当前歌曲直接开播）。
   - SC 优先级位于 `RequestPriority::Gift`（高于舰长 `Guard` 与普通观众 `Normal`，仅次于主播手动置顶 `Host`）；若 SC 点的曲目已在队列后排，自动将其提权并插队置顶而不触发重复点歌拦截。
3. **规则面板、指令测试台与 OBS 叠加层全套可视化** (`RulesPanel.tsx`, `StageDashboard.tsx`, `ObsOverlayView.tsx`)：
   - 「规则与指令」新增「SC 醒目留言点歌插队」专属配置区与 `¥30/¥50/¥100/¥200` 快捷门槛按钮；
   - 「实时弹幕与指令测试台」新增 SC 身份切换、金额输入框与一键「SC 点歌插队」模拟按钮，队列/正在播放/弹幕流均显示金色 `SC ¥XX` 徽标；
   - OBS 点歌板、队列项、独立视频 HUD 显示 `SC ¥XX` 标识，底部指令走马灯自动追加 `SC ≥¥XX 点歌插队` 提示。


### Milestone 12: 修复 OBS 独立视频源默认「关闭监听」导致主播听不到视频声音的问题
1. **OBS 一键加源自动开启「监听并输出」** (`crates/firefly-core/src/obs.rs`)：
   - 对开启 `reroute_audio: true`（「通过 OBS 控制音频」）的 `萤幕 · 独立视频源`，在创建/更新后自动调用 OBS WebSocket v5 `SetInputMute(false)` 与 `SetInputAudioMonitorType("OBS_MONITORING_TYPE_MONITOR_AND_OUTPUT")`，避免 OBS 默认「关闭监听」导致主播自己耳机无声。
2. **后台审片窗一键切换视频出声通道** (`apps/desktop/src/components/StageDashboard.tsx`)：
   - 将「后台审片窗」右上角的状态徽标升级为一键切换按钮（`🔇 OBS 出声（没声点此切本窗）` ↔ `🔊 本窗口出声（点此切 OBS）`），主播无需翻找设置即可 1 秒切到桌面出声或切回 OBS 独立混音器。
3. **OBS CEF 静音自动回退恢复** (`apps/desktop/src/components/ObsOverlayView.tsx`)：
   - 在 `<video>` `onPlaying` 中补充自动解除静音恢复逻辑，防止瞬时自动播放拦截后一直保持静音。


### Milestone 13: 点歌优先权八级分级体系（开发者＞主播＞房管＞总督＞提督＞舰长＞粉丝团灯牌粉丝＞无粉丝牌用户）
1. **直播间身份与本房灯牌精准识别** (`crates/firefly-liveroom/src/lib.rs`, `bilibili.rs`, `openblive.rs`)：
   - `LiveUser` 新增 `is_anchor` 区分「主播本人」与「房管」，`FanMedal` 新增 `is_lighted` / `is_current_room` / `room_id` / `anchor_uid`（全部 `#[serde(default)]` 无损向后兼容）。
   - B 站直连 WSS（`DANMU_MSG` `info[3]` + `extra_user.medal` 与 `SUPER_CHAT_MESSAGE`）与官方 OpenBLive（`/v2/app/start` `anchor_info` + `LIVE_OPEN_PLATFORM_*`）均自动识别本直播间主播身份与**本直播间且已点亮**的粉丝团灯牌（佩戴其他主播粉丝牌或未点亮灰牌自动视作无本房粉丝牌，避免跨房牌子蹭插队）。
2. **八级优先权枚举 + SC 付费插队完整梯队** (`crates/firefly-core/src/model.rs`, `plugins/diange.rs`, `lib.rs`)：
   - 升级 `RequestPriority` 完整有序梯队：`Developer (开发者) > Host (主播) > Gift (SC 付费插队) > Admin (房管) > Governor (总督) > Admiral (提督) > Captain (舰长, serde alias = "guard" 兼容旧数据库队列) > Medal (粉丝团灯牌粉丝) > Normal (无粉丝牌用户)`。
   - 多身份重叠自动取最高优先权；同优先权内严格 FIFO 先来后到；主播端手动加队列（`enqueue_manual`）同步遵循 `Host` 优先级排位；主播本人弹幕在 `diange` / `qiege` / `yinliang` 与超长跳过逻辑中均享有主播权限。
3. **总控台、规则页、9 身份测试台与 OBS 叠加层全套可视化** (`types.ts`, `RulesPanel.tsx`, `StageDashboard.tsx`, `ObsOverlayView.tsx`)：
   - 「规则与引擎」新增「点歌优先权分级梯队」可视化卡片与总开关；
   - 队列行、正在播放区、实时弹幕流（精确区分总督/提督/舰长及点亮/灰牌/别家牌）与 OBS 点歌板/视频 HUD 统一展示对应分级彩色徽标；
   - 扩展 `inject_mock_danmaku` 并在「指令测试台」提供 9 身份下拉选择器（无粉丝牌 / 灯牌粉丝 / 舰长 / 提督 / 总督 / 房管 / SC 留言 / 主播 / 开发者），无需开播即可离线实测全部梯队排位。


### Milestone 14: 稳定版深度体检与全面加固（防竞态 / 防刷屏 / 单实例 / 熔断 / 滚动日志 / 撤回点歌 / 备份恢复）
1. **P0 核心稳定性加固**：
   - **切歌异步竞态防护 (`play_generation`)**：`play_item` 与 `stop` 递增播放代数并在每次 `await`（拉元信息 / 拉流 / 拉歌词 / 分片下载）后严格校验，彻底杜绝快切时旧任务覆盖新歌或误触发失败切歌。
   - **弹幕刷屏并发占位 (`in_flight` + 冷却原子预占)**：`handle_danmaku` 在异步搜歌前即原子检查并发占位并预占冷却（通过 `DanmakuReservationGuard` RAII 在搜歌失败/拦截时自动回滚），并在入队写锁内二次校验去重，彻底封堵 1 秒连刷穿透冷却与单人上限。
   - **连续播放失败 3 次熔断器**：`handle_play_failure` 与 `PlayerBackendEvent::Error` 累计连续失败满 3 次自动暂停自动连跳并 Toast 提示检查网络/登录态，避免断网时无限循环报错。
   - **Windows 单实例保护与托盘自动唤起** (`single_instance.rs`)：零外部依赖 Win32 命名互斥锁，重复双击启动时自动向已运行实例（读取 `runtime_port`）发送 `/api/system/focus_window` 唤起托盘窗口并聚焦，杜绝 `29580` 端口冲突与 SQLite 双进程竞争。
   - **真实 SC 写入实时弹幕流**：`LiveRoomEvent::SuperChat` 同步写入 `recent_danmaku` 并发布 `DanmakuReceived`，总控台实时弹幕区完整展示金色 `SC ¥XX` 记录。
   - **无 OBS 时审片窗视频进度自动兜底**：`OBS 出声` 模式下若 OBS 未开启导致外部进度停滞 >1.5s，后台审片窗自动接管上报进度与歌词。
   - **长播媒体代理 Token 环形淘汰 & 端口冲突弹窗提醒**：`MediaProxyStore` 从整表 `clear()` 改为 64 槽 FIFO 环形淘汰避免长播第 65 首歌误清空活跃流；`spawn_server` 端口绑定失败主动弹 Toast 提醒。
2. **P1 收口体验打磨**：
   - **按天滚动本地日志** (`logging.rs`)：自动写入 `%LOCALAPPDATA%/.../logs/firefly-YYYY-MM-DD.log` 并保留最近 7 天，规则页新增一键打开「日志目录 / 数据目录」。
   - **配置 / 歌单 / 黑名单一键导出与导入恢复** (`export_backup` / `import_backup`)：安全排除敏感登录 Cookie，换机/重装 1 秒还原全部 OBS 皮肤、字体、规则与歌单。
   - **观众弹幕撤回点歌 (`取消点歌|撤回点歌`)**：普通观众可撤回自己最新/指定歌名的待播曲目，房管/主播支持按序号（如 `取消点歌 2`）或关键词撤回。
   - **直播间输入框兼容完整 URL**：支持直接粘贴 `https://live.bilibili.com/房间号` 自动提取房号，并展示清晰表单校验提示。
3. **`v0.2.0` 正式封版与开播级实机烟雾自检 (`live_verify_v020_broadcast_smoke`)**：
   - 统一将 `Cargo.toml`、`apps/desktop/package.json`、`apps/desktop/src-tauri/tauri.conf.json` 升级至 `0.2.0`，更新 `.github/workflows/release.yml` 完整 `v0.2.0` 发行说明。
   - 离线全量单元测试 **55 / 55 通过（0 警告）**；隔离端口实机烟雾自检全部通过：OBS 三源 `no-store` 透明页、1,868 款本机字体枚举、Win32 OBS 进程探测、滚动日志落盘、HTTP 9 身份优先权精准排位 + SC 弹幕写入 + 撤回点歌、HTTP 备份导出/恢复往返、B 站 BV 真实音画代理流（HTTP 206 `ftyp/avc/audio` 全绿）及网易云/QQ 实网搜歌。

---

## 2026-12-07 — v0.5.0 独立特效字幕舞台（Folia 18 套文字 PV 引擎）× PlayerCap v4 纯 Rust 兼容层 × 浏览器端第三方模组沙盒

> 完整实施 3 个 Wave / 7 个 Sprint，**100% 保持纯 Rust 零 Node / 零 Electron / 零 Sidecar 内核**，并实现「一般歌词源（轻量）」与「特效字幕源（全量文字 PV）」双 OBS 源物理隔离。

### 一、AGPL-3.0 合规升级与双轨 DSP 音频升级（Wave 1 · Sprint 1–2）
1. **许可证与上游致谢合规**：
   - 仓库根目录 `LICENSE`、Workspace `Cargo.toml`（`AGPL-3.0-only`）、`README.md`、`INSTALL_NOTICE.txt` 完整升级至 **GNU AGPL-3.0**，新增 `apps/desktop/src/folia-effect/NOTICE.md` 与 `nebbiaRaindrop.LICENSE.txt`（MIT），完整保留 Folia 上游版权声明。
2. **纯 Rust 5 感知频段 + 频谱通量节拍检测 + 512 线性频段**（`crates/firefly-audiocap/src/{dsp,tap,lib}.rs`）：
   - 保留既有 32 段对数频谱，同时新增 `bass` / `low_mid` / `mid` / `vocal` / `treble` 5 路感知频段、半波整流频谱通量（Spectral Flux）节拍脉冲（`beat_pulse` / `downbeat_pulse` / `beat_seq` / `downbeat_seq` / `vocal_onset_seq`），以及供 PlayerCap `/audio-ws` 直出的 512 点线性 FFT 频谱帧 `LinearAudioFrame`。
3. **OBS 第 5 独立源 & Vite 物理隔离**（`crates/firefly-core/src/{config,obs}.rs`, `crates/firefly-server/src/lib.rs`, `apps/desktop/effect.html`）：
   - 新增独立配置 `EffectWidgetConfig` 与 `PlayerCapCompatConfig`，OBS WebSocket v5 一键加源新增第 5 源 `萤幕 · 特效字幕源`（`/effect.html`，`Cache-Control: no-store`）。
   - 新增自动化隔离守卫 `scripts/verify-effect-bundle-isolation.mjs`，硬校验 `index.html` / `overlay.html` / `desktop-lyrics.html` 绝不静态引入 PixiJS、Three.js、Framer Motion 或 Paper Shaders。
   - 完成 Wave 1 首批 10 套 DOM & Canvas 2D 模式（`classic` / `partita` / `tilt` / `claddagh` / `cappella` / `still` / `cadenza` / `fume` / `monet` / `pendolo`）。
   - **排坑**：将 `framer-motion` 从 `15.0.1` 回退对齐至 Folia 上游 `13.5.1`，根治 `motion-dom@15` 覆盖 `GlowWord` `custom` 导致 `classic`（流光）与 `partita`（云阶）挂载崩溃问题；修复 `i18nShim` 空字符串字典值 `ui.waitingForMusic: ""` 泄露原键问题。

### 二、全量 18 套特效引擎 + 6 套动态背景 + 工作室微调（Wave 2 · Sprint 3–4）
1. **补齐全部剩余 8 套高端图形渲染模式**（全量懒加载分块）：
   - **PixiJS 8（4 套）**：`sonnet`（商籁，支持胶片画框与后处理色散开关）、`tempera`（凝彩）、`lumiere`（绘光）、`hanabi`（花火）。
   - **Raw WebGL（1 套）**：`nebbia`（雾笺，支持雨夜/水母/通用背景与雨滴/凝露/飘雪玻璃切换）。
   - **Three.js / R3F 3D（3 套）**：`metaphor`（隐喻）、`machi`（町景，支持便利店/电车站台/九龙霓虹 3D 街区与光照/天气切换）、`diorama`（镜台）。
2. **6 套可切换动态背景**（开启「OBS 纯透明背景」时自动休眠零 GPU 占用）：`latent`（潜影流光）、`common`（几何流光）、`monet`（莫奈油画）、`nomand`（水墨流体）、`sora`（晴空云卷）、`url`（自定义背景）。
3. **关键标定修复**：将 `EffectStageApp` 写入 `motionSignals` 的音频幅度从 `0..1` 标定为 Folia Web Audio 字节量纲 `0..255`，恢复完整音频律动灵敏度；并为 `classic` / `partita` 在工坊暴露 `avoidOverlap`（防长句叠字）快捷开关。

### 三、纯 Rust PlayerCap v4 兼容服务 × 浏览器沙盒第三方模组宿主（Wave 3 · Sprint 5–7）
1. **独立纯 Rust PlayerCap v4 兼容服务**（`crates/firefly-server/src/playercap.rs`，默认 `127.0.0.1:8765`）：
   - 完整支持配置热启停与端口热重绑，默认关闭按需开启，开放只读 CORS（`ACAO: *`）供第三方网页挂件直连。
   - 完整实现 `/health-check`、`/service-status`、`/status`、`/song_info`、`/all_lyrics`、`/lyric`、`/ws`、`/sse` 以及 `/{player}/*` 路径（`firefly` / `wesing` / `cloudmusicv3` / `qqmusic` / `kugou` / `kuwo` / `applemusic` / `spotify`）。
   - 字节级精确实现 `WATV` v1 二进制 `/audio-ws`（48B Little-Endian 头 + 512 × `f32` 线性频段 + UTF-8 播放器名）。
2. **安全 Rust ZIP 特效模组管理器与静态 ESM 托管**（`crates/firefly-core/src/effect_mods.rs`, `crates/firefly-server/src/lib.rs`, `apps/desktop/src-tauri/src/commands.rs`）：
   - 纯 Rust 解压校验：防 Zip Slip 目录穿越、禁符号链接、流式字节限额防炸弹（单文件 ≤ 8 MiB、总计 ≤ 32 MiB、最多 200 文件）、白名单后缀（含无后缀纯 UTF-8 许可说明如 `vendor/PIXI-LICENSE`）。
   - **安全红线**：遇到 `mod.json` 含非空 `main`（Node 系统脚本）硬拦截并给出清晰中文提示；静态托管 `/effects/{mod_id}/{*path}` 附带规范化路径越界校验、`no-store` 与 `X-Content-Type-Options: nosniff`。
3. **浏览器端 Folium 视觉模组宿主与 UI**（`apps/desktop/src/folia-effect/mods/foliumModHost.tsx`, `EffectModsManagerCard.tsx`, `PlayerCapCompatCard.tsx`）：
   - 模组脚本仅在隔离的 `/effect.html` 浏览器沙盒中动态 `import()`，主控台通过 `postMessage` 接收已注册模组与 `settings` Schema 并自动渲染滑块/开关/下拉微调控件，主入口 `index.html` 保持 100% 零污染。
   - **真机实测**：直接导入上游真实 `visualizer52hz.zip`（16 个文件 / 976.8 KB，内置 `vendor/pixi.min.mjs`），实机透明舞台成功渲染 52Hz 逐字光晕与节拍年轮扩散，同步在工坊动态呈现全部 5 项中文参数滑块；`127.0.0.1:8765` 实机验证 HTTP / WS 与 2103B `WATV` v1 二进制帧全绿。


### 四、v0.5.0 正式版地毯式除虫、多比例特效适配、BV 免歌词与音画同步加固
1. **特效字幕全画幅多比例原生适配**：
   - 在 `OverlayStudio` 特效工坊新增 10 组比例预设（`16:9`、`16:10`、`21:9`、`32:9`、`4:3`、`1:1`、`9:16` 竖屏等）、自定义宽高像素、一键「匹配本机屏幕（高 DPI 自动偶数像素对齐）」及「匹配 OBS 画布（经 OBS WS v5 `GetVideoSettings` 自动同步）」。
   - 重构 `/effect.html` 全量 18 套特效模式、6 套背景与 Folium 模组宿主：彻底消除硬编码 `1920/1080` 与 `aspect-video` 限制，统一使用 `ResizeObserver` + `min(w/1920, h/1080)` 自适应排版比例，并支持工坊预览卡片粘性吸顶（`xl:sticky`）与 `8:5 → 16:10` 规范比例标注。
   - 修复实机测试中发现的两项暂停态渲染缺陷：`Partita` / `GlowWord` 首帧同步按当前时间初始化显示状态；`Diorama` 3D 舞台在首个 WebGL 帧完成编译稳定后再切换按需渲染，彻底杜绝暂停切换比例或切模式时黑屏/空白。
2. **B 站视频免歌词与倍速隔离**：
   - `firefly-core` 与 `firefly-miaosic` 对 `bilibili-video`（含 `VideoStage` 与 `AudioOnly` 双模式）彻底跳过歌词获取与跨源补词；WinRT GSMTC 自动屏蔽 B 站桌面客户端（`bilibili.exe`），保留 B 站音频区 `au` 正常歌词。
   - 切离视频轨道时自动将 `stage_output.playback_rate` 复位为 `1.0`，杜绝视频 1.5x 倍速串台至下一首普通歌曲。
3. **内外全链路音画同步与 WebGL 稳定性根治**：
   - **后端时钟与状态机**：修复 GSMTC 暂停恢复因陈旧 `last_updated_time` 造成的时钟前跳（`tl_frozen_by_pause` 精确冻结锚点，实机 Spotify 暂停 6 秒后恢复零跳变，漂移 0.000s）；修复 NetEase 内存时钟跨平台漂移、WeSing 暂停冻结与窗口宽限、`mpv` 真实时间戳上报、`rodio` 跨歌曲/Seek 代次隔离、以及音量指令 `音量 1%` 误当 100% 等全栈缺陷。
   - **特效前端时钟与显存防护**：重写 `EffectStageApp` 单调平滑时钟（基于 `performance.now()` 锚点外推 + 播放态/暂停态/切歌硬复位 + `songHandover` 防旧词闪现 + 透明模式跳过 WebGL 背景初始化 + `webglcontextlost` 自愈）。
   - **界面与协议加固**：修复 HTTP JSON 缺少 `charset=utf-8` 导致的配置文字乱码与启动自愈、桌面悬浮提词窗彻底解耦 OBS 歌词上下句设置、规则页失焦即点防回滚（`draftRef` 原子合并）、PlayerCap `allow_lan` 无冲突热重绑、`api/system/backup` 敏感凭证脱敏与恢复回填、以及 Tauri 异步命令主线程防阻塞。
4. **全量校验与实机 Computer-Use 闭环验收**：
   - `cargo test --workspace --exclude firefly-stage-desktop` **123/123 通过**、`cargo clippy` **0 错误 0 警告**、`tsc --noEmit` & `vite build` & `verify-effect-bundle-isolation.mjs` 全绿。
   - 完成 6 种主流比例全特效视觉矩阵验收与实机 Computer-Use 全功能闭环（主控台传输与 R128、B 站 BV 1080P 免歌词与倍速隔离、弹幕防搞事与 SC 插队、规则页失焦持久化、中国高速镜像 Ed25519 验签更新弹窗、独立悬浮提词窗、PixiJS 8 蓝闪蝶/52Hz 模组、PlayerCap v4 `8765`、以及 Spotify / QQ 音乐 / 酷狗 / 全民K歌与自动避让续播），正式封版 **`v0.5.0`**。


### 五、v0.5.1 正式版：OBS 特效字幕真「所见即所得」全栈修复
针对 `v0.5.0` 上线后实测暴露的工坊预览与 OBS 浏览器源四大割裂问题（字号比例差 2×~4.44×、少字/裁切、少特效/透明背景失活、双机跨端字体不一致），一次性完成从 Rust 后端到全量 18 套特效引擎的底层重写与真机对拍验收：
1. **1:1 真实画布预览与全引擎字号基准统一**：
   - `OverlayStudio` 特效工坊预览 iframe 不再按小卡片 CSS 视口排版，改为按目标真实像素（如 `2560×1600` / `1920×1080` / `1080×1920`）渲染后再通过 `transform: scale(...)` 等比微缩展示，同时通过 `postMessage` 下发 `previewVisualScale` 与 VRAM 安全分辨率限幅（OBS 侧单边上限 `3840px` 防 PixiJS 8 跨 `4096` 跳入 `8192×8192` 纹理池、预览侧按视口等比限幅 ≤ `2048px`）。
   - 新增 `apps/desktop/src/folia-effect/utils/stageResScale.ts` 与动态根字号缩放（`document.documentElement.style.fontSize = 16 * clamp(min(w, h) / 1080, 0.5, 2.5)`），确保 `1080p` / `2560×1600` / `4K` / 竖屏下 DOM `rem`、`Pendolo`、四大 PixiJS 8 特效（`Sonnet` / `Tempera` / `Lumiere` / `Hanabi`）及角落歌曲卡在工坊预览与 OBS 中 **1:1 等比所见即所得**。
   - 新增工坊预览三态底布切换（`透明棋盘` / `深色画面` / `亮色画面`）、`1:1 真实画布` 缩放徽章与 OBS `60fps` 提示；OBS WebSocket 一键同步时默认写入 `fps_custom: true, fps: 60` 与透明背景 CSS。
2. **四大 PixiJS 8 特效与 `Pendolo` 时钟专项根治**：
   - 补全 `Hanabi` 与 `Lumiere` 缺失的 `lyricsFontScale` 完整传递链路；修复 `pixiWebGLContext.ts` 死代码版本判断；通过 `createPixiSafeCanvasSource` 根治 PixiJS 8 `CanvasSource` 小数分辨率 `resize()` 清空画布导致的 `Hanabi` 贴纸/胶片/文字空白。
   - 修复透明叠加模式下的混合模式失活与暗色遮罩伪影：`Pendolo` WebGL 预乘 alpha 保护 + 光晕切 `normal`、`Sonnet` 透明去黑 vignette 盒与色差字切 `normal`、`Tempera` 透明禁用反色背景、`Lumiere` 透明改软边径向对比垫层、`Hanabi` 烟花/环境/光字透明切 `normal`。
   - 为 `Sonnet` / `Tempera` / `Pendolo` 等引擎打通 `fontRevision` 缓存失效联动，字体就绪后立即重算字宽并重排，消除右侧截字与文字裁切。
3. **其余引擎少字、少特效与透明 OSR 全量对齐**：
   - `fireflyEffectAdapter.ts` 重写普通 LRC 分词与逐字时间对账：杜绝吞掉空格/标点或尾部省略字符，为重叠合唱短句提供 `0.45s` 最小可读驻留时长；`Classic` / `Partita` 默认开启 `avoidOverlap`。
   - 逐一修复 `Machi`（`lensPass` 透明天空光晕 alpha 保留 + 30fps 降级阈值放宽至 `46ms`）、`Diorama`（去除 `-10000px` 离屏阴影偏移 hack 与透明模式雾效黑块）、`Nebbia`（预乘 alpha 守恒 + 复杂繁体/生僻字骨架防断笔，实测「阿鲲」笔画 100% 完整）、`Tilt`（修复 `ctx.font` 非法尾置 `italic`）、`Cappella`（移除高度硬截断并加安全边距）、`Claddagh` / `Partita` / `Monet` / `Cadenza` / `Fume` 等分辨率缩放与裁切细节。
4. **纯 Rust 系统字体服务与双机推流字体一致**：
   - 新增 `crates/firefly-core/src/fonts.rs`（纯 Rust 解析 OpenType/TTF/TTC `name` 表，联合 Windows 注册表索引并白名单限定系统字体目录）与 `GET /api/fonts/aliases`、`GET /api/fonts/face` 只读跨域端点（支持双机局域网 OBS 通过 `@font-face` 自动拉取主播机选中字体，字体堆栈统一锁定确定性中文显式回退，不再依赖系统默认 `system-ui`）。
5. **全量验证**：
   - `cargo test --workspace --exclude firefly-stage-desktop` **125/125 通过**、`cargo clippy` **0 错误 0 警告**、`tsc --noEmit` & `vite build` & `verify-effect-bundle-isolation.mjs` 全绿；实机对 `2560×1600`、`1920×1080`、`1080×1920` 下的 `Pendolo` / `Sonnet` / `Tempera` / `Lumiere` / `Hanabi` / `Tilt` / `Cappella` / `Machi` / `Diorama` / `Nebbia` 及工坊三态底布完成逐屏截图对比验收，正式打包 **`v0.5.1`**。
