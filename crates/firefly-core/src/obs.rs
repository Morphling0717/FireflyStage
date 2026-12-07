//! OBS Studio process detection & official OBS WebSocket v5 client (OBS 28+ built-in).
//! Supports:
//! - Zero-dependency Windows process detection (`obs64.exe` / `obs32.exe`)
//! - Official obs-websocket v5 Hello/Identify SHA-256 challenge-response handshake
//! - Listing OBS scenes & existing FireflyStage browser sources
//! - One-click upsert (CreateInput / SetInputSettings + SetSceneItemTransform) for
//!   `board`, `video` (auto-enabling `reroute_audio`), and `lyrics` browser sources
//! - One-click cache refresh (`PressInputPropertiesButton` -> `refreshnocache`)

use crate::config::{AppConfig, VideoAudioOutput};
use anyhow::{anyhow, Result};
use base64::Engine as _;
use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::time::Duration;
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{connect_async, MaybeTlsStream, WebSocketStream};
use uuid::Uuid;

pub const SOURCE_NAME_BOARD: &str = "萤幕 · 点歌板";
pub const SOURCE_NAME_VIDEO: &str = "萤幕 · 独立视频源";
pub const SOURCE_NAME_LYRICS: &str = "萤幕 · 独立歌词源";
pub const SOURCE_NAME_SPECTRUM: &str = "萤幕 · 音频频谱";
pub const SOURCE_NAME_EFFECT: &str = "萤幕 · 特效字幕源";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ObsProbeStatus {
    pub obs_running: bool,
    pub obs_process_name: Option<String>,
    pub ws_reachable: bool,
    pub ws_authenticated: bool,
    pub auth_required: bool,
    pub obs_version: Option<String>,
    pub obs_ws_version: Option<String>,
    pub current_scene: Option<String>,
    pub scenes: Vec<String>,
    pub existing_firefly_sources: Vec<String>,
    /// OBS canvas base width reported by `GetVideoSettings` (e.g. 2560, 1920, 1080)
    #[serde(default)]
    pub canvas_width: Option<u32>,
    /// OBS canvas base height reported by `GetVideoSettings` (e.g. 1600, 1080, 1920)
    #[serde(default)]
    pub canvas_height: Option<u32>,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ObsInjectResult {
    pub scene_name: String,
    pub created: Vec<String>,
    pub updated: Vec<String>,
    pub refreshed: Vec<String>,
    pub message: String,
}

/// Detect whether OBS Studio (`obs64.exe` / `obs32.exe`) is currently running on Windows.
#[cfg(windows)]
pub fn detect_obs_process() -> (bool, Option<String>) {
    use std::ffi::c_void;

    const TH32CS_SNAPPROCESS: u32 = 0x0000_0002;
    const MAX_PATH: usize = 260;

    #[repr(C)]
    struct ProcessEntry32W {
        dw_size: u32,
        cnt_usage: u32,
        th32_process_id: u32,
        th32_default_heap_id: usize,
        th32_module_id: u32,
        cnt_threads: u32,
        th32_parent_process_id: u32,
        pc_pri_class_base: i32,
        dw_flags: u32,
        sz_exe_file: [u16; MAX_PATH],
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn CreateToolhelp32Snapshot(dw_flags: u32, th32_process_id: u32) -> *mut c_void;
        fn Process32FirstW(h_snapshot: *mut c_void, lppe: *mut ProcessEntry32W) -> i32;
        fn Process32NextW(h_snapshot: *mut c_void, lppe: *mut ProcessEntry32W) -> i32;
        fn CloseHandle(h_object: *mut c_void) -> i32;
    }

    let invalid = (-1isize) as *mut c_void;
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap.is_null() || snap == invalid {
            return (false, None);
        }
        let mut entry = ProcessEntry32W {
            dw_size: std::mem::size_of::<ProcessEntry32W>() as u32,
            cnt_usage: 0,
            th32_process_id: 0,
            th32_default_heap_id: 0,
            th32_module_id: 0,
            cnt_threads: 0,
            th32_parent_process_id: 0,
            pc_pri_class_base: 0,
            dw_flags: 0,
            sz_exe_file: [0; MAX_PATH],
        };

        let mut found: Option<String> = None;
        if Process32FirstW(snap, &mut entry) != 0 {
            loop {
                let len = entry
                    .sz_exe_file
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(entry.sz_exe_file.len());
                let name = String::from_utf16_lossy(&entry.sz_exe_file[..len]);
                let lower = name.to_ascii_lowercase();
                if lower == "obs64.exe" || lower == "obs32.exe" || lower == "obs.exe" {
                    found = Some(name);
                    break;
                }
                if Process32NextW(snap, &mut entry) == 0 {
                    break;
                }
            }
        }
        CloseHandle(snap);
        (found.is_some(), found)
    }
}

#[cfg(not(windows))]
pub fn detect_obs_process() -> (bool, Option<String>) {
    (false, None)
}

/// Official OBS WebSocket v5 authentication challenge-response hash:
/// `secret = base64(sha256(password + salt))`
/// `auth   = base64(sha256(secret + challenge))`
pub fn compute_obs_v5_auth(password: &str, salt: &str, challenge: &str) -> String {
    let mut h1 = Sha256::new();
    h1.update(password.as_bytes());
    h1.update(salt.as_bytes());
    let secret = base64::engine::general_purpose::STANDARD.encode(h1.finalize());

    let mut h2 = Sha256::new();
    h2.update(secret.as_bytes());
    h2.update(challenge.as_bytes());
    base64::engine::general_purpose::STANDARD.encode(h2.finalize())
}

struct ObsWsClient {
    ws: WebSocketStream<MaybeTlsStream<TcpStream>>,
    obs_ws_version: Option<String>,
    auth_required: bool,
}

#[derive(Debug)]
enum ConnectError {
    Unreachable(String),
    AuthFailed {
        obs_ws_version: Option<String>,
        reason: String,
    },
    Protocol(String),
}

impl ObsWsClient {
    async fn connect(host: &str, port: u16, password: &str) -> std::result::Result<Self, ConnectError> {
        let clean_host = if host.trim().is_empty() {
            "127.0.0.1"
        } else {
            host.trim()
        };
        let url = format!("ws://{clean_host}:{port}");
        let (mut ws, _) = tokio::time::timeout(Duration::from_secs(3), connect_async(&url))
            .await
            .map_err(|_| ConnectError::Unreachable(format!("连接 {url} 超时")))?
            .map_err(|e| ConnectError::Unreachable(format!("无法连接 {url}: {e}")))?;

        // Step 1: Expect Op 0 (Hello)
        let hello = read_next_json(&mut ws, Duration::from_secs(3))
            .await
            .map_err(ConnectError::Protocol)?;
        let op = hello["op"].as_u64().unwrap_or(999);
        if op != 0 {
            return Err(ConnectError::Protocol(format!(
                "OBS WebSocket 握手异常（期望 Hello op=0，收到 op={op}）"
            )));
        }

        let obs_ws_version = hello["d"]["obsWebSocketVersion"]
            .as_str()
            .map(|s| s.to_string());
        let auth_obj = hello["d"].get("authentication").filter(|v| v.is_object());
        let auth_required = auth_obj.is_some();

        // Step 2: Send Op 1 (Identify)
        let mut identify_d = json!({
            "rpcVersion": 1,
            "eventSubscriptions": 0
        });
        if let Some(auth) = auth_obj {
            let challenge = auth["challenge"].as_str().unwrap_or_default();
            let salt = auth["salt"].as_str().unwrap_or_default();
            if password.is_empty() {
                return Err(ConnectError::AuthFailed {
                    obs_ws_version,
                    reason: "OBS 已开启身份验证，请填写 OBS WebSocket 密码后重试".into(),
                });
            }
            let auth_str = compute_obs_v5_auth(password, salt, challenge);
            identify_d["authentication"] = Value::String(auth_str);
        }

        let identify = json!({ "op": 1, "d": identify_d });
        ws.send(Message::Text(identify.to_string().into()))
            .await
            .map_err(|e| ConnectError::Protocol(format!("发送 Identify 失败: {e}")))?;

        // Step 3: Expect Op 2 (Identified) or Close(4009)
        let reply = tokio::time::timeout(Duration::from_secs(3), ws.next())
            .await
            .map_err(|_| ConnectError::Protocol("等待 OBS 认证响应超时".into()))?;
        match reply {
            Some(Ok(Message::Text(txt))) => {
                let parsed: Value = serde_json::from_str(&txt)
                    .map_err(|e| ConnectError::Protocol(format!("解析 Identified JSON 失败: {e}")))?;
                if parsed["op"].as_u64() == Some(2) {
                    Ok(Self {
                        ws,
                        obs_ws_version,
                        auth_required,
                    })
                } else {
                    Err(ConnectError::Protocol(format!(
                        "OBS 认证响应异常: {parsed}"
                    )))
                }
            }
            Some(Ok(Message::Close(frame))) => {
                let code = frame.as_ref().map(|f| u16::from(f.code)).unwrap_or(0);
                if code == 4009 || auth_required {
                    Err(ConnectError::AuthFailed {
                        obs_ws_version,
                        reason: "OBS WebSocket 密码错误，请核对 OBS「工具 → WebSocket 服务器设置 → 显示连接信息」中的密码".into(),
                    })
                } else {
                    Err(ConnectError::Protocol(format!(
                        "OBS 关闭了连接（code={code}）"
                    )))
                }
            }
            Some(Err(e)) => Err(ConnectError::Protocol(format!("OBS 连接读取失败: {e}"))),
            _ => Err(ConnectError::AuthFailed {
                obs_ws_version,
                reason: "OBS 拒绝了连接，请检查 WebSocket 密码是否正确".into(),
            }),
        }
    }

    async fn call(&mut self, request_type: &str, request_data: Option<Value>) -> Result<Value> {
        let req_id = Uuid::new_v4().simple().to_string();
        let mut d = json!({
            "requestType": request_type,
            "requestId": req_id,
        });
        if let Some(data) = request_data {
            d["requestData"] = data;
        }
        let msg = json!({ "op": 6, "d": d });
        self.ws
            .send(Message::Text(msg.to_string().into()))
            .await
            .map_err(|e| anyhow!("发送 OBS 指令 {request_type} 失败: {e}"))?;

        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        while tokio::time::Instant::now() < deadline {
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            let parsed = read_next_json(&mut self.ws, remaining)
                .await
                .map_err(|e| anyhow!(e))?;
            if parsed["op"].as_u64() == Some(7)
                && parsed["d"]["requestId"].as_str() == Some(req_id.as_str())
            {
                let ok = parsed["d"]["requestStatus"]["result"]
                    .as_bool()
                    .unwrap_or(false);
                if ok {
                    return Ok(parsed["d"]["responseData"].clone());
                } else {
                    let code = parsed["d"]["requestStatus"]["code"].as_i64().unwrap_or(-1);
                    let comment = parsed["d"]["requestStatus"]["comment"]
                        .as_str()
                        .unwrap_or("未知错误");
                    return Err(anyhow!(
                        "OBS 指令 {request_type} 失败 (code={code}): {comment}"
                    ));
                }
            }
        }
        Err(anyhow!("等待 OBS 指令 {request_type} 响应超时"))
    }

    async fn close(mut self) {
        let _ = self.ws.close(None).await;
    }
}

async fn read_next_json(
    ws: &mut WebSocketStream<MaybeTlsStream<TcpStream>>,
    timeout: Duration,
) -> std::result::Result<Value, String> {
    let deadline = tokio::time::Instant::now() + timeout;
    while tokio::time::Instant::now() < deadline {
        let rem = deadline.saturating_duration_since(tokio::time::Instant::now());
        match tokio::time::timeout(rem, ws.next()).await {
            Ok(Some(Ok(Message::Text(txt)))) => {
                return serde_json::from_str::<Value>(&txt)
                    .map_err(|e| format!("JSON 解析失败: {e}"));
            }
            Ok(Some(Ok(Message::Ping(p)))) => {
                let _ = ws.send(Message::Pong(p)).await;
            }
            Ok(Some(Ok(Message::Close(frame)))) => {
                let code = frame.as_ref().map(|f| u16::from(f.code)).unwrap_or(0);
                return Err(format!("连接被 OBS 关闭 (code={code})"));
            }
            Ok(Some(Err(e))) => return Err(format!("WebSocket 错误: {e}")),
            Ok(None) => return Err("OBS WebSocket 连接已断开".into()),
            Err(_) => return Err("读取 OBS WebSocket 响应超时".into()),
            _ => {}
        }
    }
    Err("读取 OBS WebSocket 响应超时".into())
}

/// Probe local OBS process + OBS WebSocket v5 connectivity, scenes, and existing FireflyStage sources.
pub async fn probe_obs_status(host: &str, port: u16, password: &str) -> ObsProbeStatus {
    let (obs_running, obs_process_name) = detect_obs_process();
    match ObsWsClient::connect(host, port, password).await {
        Ok(mut client) => {
            let obs_version = client
                .call("GetVersion", None)
                .await
                .ok()
                .and_then(|v| v["obsVersion"].as_str().map(|s| s.to_string()));

            let (current_scene, scenes) = match client.call("GetSceneList", None).await {
                Ok(v) => {
                    let cur = v["currentProgramSceneName"]
                        .as_str()
                        .map(|s| s.to_string());
                    // OBS returns scenes bottom-to-top; reverse to match OBS UI list order
                    let mut list: Vec<String> = v["scenes"]
                        .as_array()
                        .map(|arr| {
                            arr.iter()
                                .filter_map(|s| s["sceneName"].as_str().map(|x| x.to_string()))
                                .collect()
                        })
                        .unwrap_or_default();
                    list.reverse();
                    (cur, list)
                }
                Err(_) => (None, Vec::new()),
            };

            let existing_firefly_sources = client
                .call("GetInputList", Some(json!({ "inputKind": "browser_source" })))
                .await
                .ok()
                .and_then(|v| v["inputs"].as_array().cloned())
                .map(|arr| {
                    arr.into_iter()
                        .filter_map(|i| i["inputName"].as_str().map(|s| s.to_string()))
                        .filter(|name| {
                            name == SOURCE_NAME_BOARD
                                || name == SOURCE_NAME_VIDEO
                                || name == SOURCE_NAME_LYRICS
                                || name == SOURCE_NAME_SPECTRUM
                                || name == SOURCE_NAME_EFFECT
                        })
                        .collect()
                })
                .unwrap_or_default();

            let (canvas_width, canvas_height) = client
                .call("GetVideoSettings", None)
                .await
                .ok()
                .and_then(|v| {
                    let w = v["baseWidth"].as_u64()? as u32;
                    let h = v["baseHeight"].as_u64()? as u32;
                    (w >= 360 && h >= 360).then_some((Some(w), Some(h)))
                })
                .unwrap_or((None, None));

            let ws_ver = client.obs_ws_version.clone();
            let auth_req = client.auth_required;
            client.close().await;

            let ver_label = obs_version
                .as_deref()
                .map(|v| format!("OBS {v}"))
                .unwrap_or_else(|| "OBS Studio".into());
            ObsProbeStatus {
                obs_running: true,
                obs_process_name: obs_process_name.or_else(|| Some("obs64.exe".into())),
                ws_reachable: true,
                ws_authenticated: true,
                auth_required: auth_req,
                obs_version,
                obs_ws_version: ws_ver,
                current_scene: current_scene.clone(),
                scenes,
                existing_firefly_sources,
                canvas_width,
                canvas_height,
                message: format!(
                    "已连接 {ver_label}（当前场景：{}）",
                    current_scene.as_deref().unwrap_or("默认")
                ),
            }
        }
        Err(ConnectError::AuthFailed {
            obs_ws_version,
            reason,
        }) => ObsProbeStatus {
            obs_running: true,
            obs_process_name: obs_process_name.or_else(|| Some("obs64.exe".into())),
            ws_reachable: true,
            ws_authenticated: false,
            auth_required: true,
            obs_version: None,
            obs_ws_version,
            current_scene: None,
            scenes: Vec::new(),
            existing_firefly_sources: Vec::new(),
            canvas_width: None,
            canvas_height: None,
            message: reason,
        },
        Err(ConnectError::Unreachable(_)) => {
            let msg = if obs_running {
                format!(
                    "已检测到 OBS 正在运行，但端口 {port} 未开启 WebSocket；请在 OBS 菜单「工具 → WebSocket 服务器设置」勾选「开启 WebSocket 服务器」"
                )
            } else {
                "未检测到正在运行的 OBS 进程，请先打开 OBS Studio".into()
            };
            ObsProbeStatus {
                obs_running,
                obs_process_name,
                ws_reachable: false,
                ws_authenticated: false,
                auth_required: false,
                obs_version: None,
                obs_ws_version: None,
                current_scene: None,
                scenes: Vec::new(),
                existing_firefly_sources: Vec::new(),
                canvas_width: None,
                canvas_height: None,
                message: msg,
            }
        }
        Err(ConnectError::Protocol(err)) => ObsProbeStatus {
            obs_running,
            obs_process_name,
            ws_reachable: true,
            ws_authenticated: false,
            auth_required: false,
            obs_version: None,
            obs_ws_version: None,
            current_scene: None,
            scenes: Vec::new(),
            existing_firefly_sources: Vec::new(),
            canvas_width: None,
            canvas_height: None,
            message: err,
        },
    }
}

struct PlannedSource {
    input_name: &'static str,
    url: String,
    width: u32,
    height: u32,
    fps: u32,
    reroute_audio: bool,
    pos_x: f64,
    pos_y: f64,
    fit_canvas_bounds: bool,
}

/// Choose the best FireflyStage HTTP host to inject into OBS Browser Sources:
/// - Single-PC (OBS on `127.0.0.1` / `localhost` / `::1`, or targeting this PC's own LAN IP):
///   always use `127.0.0.1` for zero firewall overhead.
/// - Dual-PC (OBS on a remote LAN host and `allow_lan_remote == true`):
///   probe the OS routing table via an unbound UDP `connect()` (zero packets sent) to pick
///   the exact local interface IP reachable from the streaming PC!
pub fn resolve_overlay_host_for_obs(obs_host: &str, obs_port: u16, allow_lan: bool) -> String {
    let trimmed = obs_host.trim().trim_matches(['[', ']']);
    if trimmed.is_empty()
        || !allow_lan
        || trimmed.eq_ignore_ascii_case("localhost")
        || trimmed == "127.0.0.1"
        || trimmed == "::1"
    {
        return "127.0.0.1".to_string();
    }

    if let Ok(sock) = std::net::UdpSocket::bind("0.0.0.0:0") {
        if sock.connect((trimmed, obs_port.max(1))).is_ok() {
            if let Ok(local_addr) = sock.local_addr() {
                let local_ip = local_addr.ip();
                let local_str = local_ip.to_string();
                // If OBS target IP equals our own local interface IP, OBS is on the SAME machine!
                if !local_ip.is_loopback() && !local_ip.is_unspecified() && local_str != trimmed {
                    return local_str;
                }
            }
        }
    }

    "127.0.0.1".to_string()
}

/// One-click upsert (create or update) requested FireflyStage Browser Sources into an OBS scene.
/// `source_opt`: `"auto"` | `"internal"` | `"wesing"` (if `None`, preserves existing custom
/// `?source=` on updates and defaults to `"auto"` on creation).
pub async fn inject_firefly_sources(
    cfg: &AppConfig,
    host: &str,
    port: u16,
    password: &str,
    scene_name_opt: Option<&str>,
    widgets: &[String],
    source_opt: Option<&str>,
) -> Result<ObsInjectResult> {
    let mut client = ObsWsClient::connect(host, port, password)
        .await
        .map_err(|e| match e {
            ConnectError::Unreachable(m) => anyhow!("无法连接 OBS WebSocket（请确认 OBS 已开启「工具 → WebSocket 服务器设置」）：{m}"),
            ConnectError::AuthFailed { reason, .. } => anyhow!(reason),
            ConnectError::Protocol(m) => anyhow!(m),
        })?;

    // Resolve target scene (explicit or current active program scene)
    let scene_list = client.call("GetSceneList", None).await?;
    let target_scene = scene_name_opt
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
        .or_else(|| {
            scene_list["currentProgramSceneName"]
                .as_str()
                .map(|s| s.to_string())
        })
        .ok_or_else(|| anyhow!("未能获取到 OBS 当前活动场景"))?;

    // Fetch canvas base resolution so initial placement fits cleanly on any aspect ratio
    let (base_w, base_h) = client
        .call("GetVideoSettings", None)
        .await
        .ok()
        .map(|v| {
            (
                v["baseWidth"].as_f64().unwrap_or(1920.0).max(640.0),
                v["baseHeight"].as_f64().unwrap_or(1080.0).max(360.0),
            )
        })
        .unwrap_or((1920.0, 1080.0));

    // Existing browser inputs globally & items already inside target_scene
    let existing_inputs: std::collections::HashSet<String> = client
        .call("GetInputList", Some(json!({ "inputKind": "browser_source" })))
        .await
        .ok()
        .and_then(|v| v["inputs"].as_array().cloned())
        .map(|arr| {
            arr.into_iter()
                .filter_map(|i| i["inputName"].as_str().map(|s| s.to_string()))
                .collect()
        })
        .unwrap_or_default();

    let scene_item_ids: std::collections::HashMap<String, i64> = client
        .call("GetSceneItemList", Some(json!({ "sceneName": target_scene })))
        .await
        .ok()
        .and_then(|v| v["sceneItems"].as_array().cloned())
        .map(|arr| {
            arr.into_iter()
                .filter_map(|i| {
                    let name = i["sourceName"].as_str()?.to_string();
                    let id = i["sceneItemId"].as_i64()?;
                    Some((name, id))
                })
                .collect()
        })
        .unwrap_or_default();

    let overlay_host = resolve_overlay_host_for_obs(host, port, cfg.allow_lan_remote);
    let base_url = format!("http://{overlay_host}:{}/overlay.html", cfg.server_port);
    let effect_base_url = format!("http://{overlay_host}:{}/effect.html", cfg.server_port);
    let explicit_source: Option<&str> = source_opt
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| match s.to_ascii_lowercase().as_str() {
            "wesing" => "wesing",
            "internal" => "internal",
            _ => "auto",
        });
    let append_source = |url: String, src_mode: Option<&str>| -> String {
        match src_mode {
            Some("wesing") => {
                if url.contains('?') {
                    format!("{url}&source=wesing")
                } else {
                    format!("{url}?source=wesing")
                }
            }
            Some("internal") => {
                if url.contains('?') {
                    format!("{url}&source=internal")
                } else {
                    format!("{url}?source=internal")
                }
            }
            _ => url,
        }
    };
    let wanted: Vec<String> = if widgets.is_empty() {
        vec!["board".into(), "video".into(), "lyrics".into()]
    } else {
        widgets.to_vec()
    };

    let mut planned = Vec::new();
    for w in wanted {
        match w.trim().to_ascii_lowercase().as_str() {
            "board" => {
                let bw = ((cfg.overlay.card_width as f32) * cfg.overlay.scale.max(0.5))
                    .round()
                    .clamp(420.0, 1280.0) as u32
                    + 40;
                let bh = 720u32;
                let raw_url = if cfg.overlay.separate_video_source {
                    format!("{base_url}?widget=board")
                } else {
                    base_url.clone()
                };
                let url = append_source(raw_url, explicit_source);
                planned.push(PlannedSource {
                    input_name: SOURCE_NAME_BOARD,
                    url,
                    width: bw,
                    height: bh,
                    fps: 30,
                    reroute_audio: false,
                    pos_x: 36.0,
                    pos_y: 36.0,
                    fit_canvas_bounds: false,
                });
            }
            "video" => {
                let (vw, vh) = if cfg.overlay.video.fill_canvas {
                    (1280u32, 720u32)
                } else {
                    let w = ((cfg.overlay.video.width as f32) * cfg.overlay.video.scale.max(0.5))
                        .round()
                        .clamp(480.0, 1920.0) as u32
                        + 32;
                    let h = ((w as f32) * 9.0 / 16.0).round() as u32 + 24;
                    (w, h)
                };
                planned.push(PlannedSource {
                    input_name: SOURCE_NAME_VIDEO,
                    url: format!("{base_url}?widget=video"),
                    width: vw,
                    height: vh,
                    fps: 30,
                    reroute_audio: cfg.video_audio_output == VideoAudioOutput::ObsOverlay,
                    pos_x: ((base_w - vw as f64) / 2.0).max(0.0),
                    pos_y: ((base_h - vh as f64) / 2.0).max(0.0),
                    fit_canvas_bounds: false,
                });
            }
            "lyrics" => {
                let lcfg = &cfg.overlay.lyrics;
                let lw = ((lcfg.width as f32) * lcfg.scale.max(0.5))
                    .round()
                    .clamp(420.0, 1600.0) as u32
                    + 40;
                // Compute dynamic lyrics box height based on effect style, font_scale, scale, and
                // extra tracks so ScaledStageBox never shrinks enlarged lyrics back into a 260px strip!
                let mut base_lh: f32 = if lcfg.effect_style == "apple_depth" {
                    320.0
                } else if lcfg.show_prev_next {
                    230.0
                } else {
                    160.0
                };
                if lcfg.show_translation {
                    base_lh += 44.0;
                }
                if lcfg.show_roma || lcfg.show_furigana {
                    base_lh += 42.0;
                }
                let lh = (base_lh * lcfg.font_scale.clamp(0.7, 2.0) * lcfg.scale.clamp(0.5, 2.0))
                    .round()
                    .clamp(220.0, 720.0) as u32;
                planned.push(PlannedSource {
                    input_name: SOURCE_NAME_LYRICS,
                    url: append_source(format!("{base_url}?widget=lyrics"), explicit_source),
                    width: lw,
                    height: lh,
                    fps: 60,
                    reroute_audio: false,
                    pos_x: ((base_w - lw as f64) / 2.0).max(0.0),
                    pos_y: (base_h - lh as f64 - 140.0).max(36.0),
                    fit_canvas_bounds: false,
                });
            }
            "spectrum" => {
                let sp = &cfg.overlay.spectrum;
                let sw = ((sp.width as f32) * sp.scale.max(0.5))
                    .round()
                    .clamp(320.0, 1920.0) as u32
                    + 32;
                let sh = ((sp.height as f32) * sp.scale.max(0.5))
                    .round()
                    .clamp(80.0, 640.0) as u32
                    + 32;
                planned.push(PlannedSource {
                    input_name: SOURCE_NAME_SPECTRUM,
                    url: append_source(format!("{base_url}?widget=spectrum"), explicit_source),
                    width: sw,
                    height: sh,
                    fps: 60,
                    reroute_audio: false,
                    pos_x: ((base_w - sw as f64) / 2.0).max(0.0),
                    pos_y: (base_h - sh as f64 - 28.0).max(28.0),
                    fit_canvas_bounds: false,
                });
            }
            "effect" => {
                let ef = &cfg.overlay.effect;
                let ew = (ef.width as u32).clamp(360, 5120);
                let eh = (ef.height as u32).clamp(360, 3840);
                planned.push(PlannedSource {
                    input_name: SOURCE_NAME_EFFECT,
                    url: append_source(effect_base_url.clone(), explicit_source),
                    width: ew,
                    height: eh,
                    fps: 60,
                    reroute_audio: false,
                    pos_x: 0.0,
                    pos_y: 0.0,
                    fit_canvas_bounds: true,
                });
            }
            _ => {}
        }
    }

    if planned.is_empty() {
        client.close().await;
        return Err(anyhow!("请至少选择一个要添加的 OBS 源"));
    }

    let mut created = Vec::new();
    let mut updated = Vec::new();
    let mut refreshed = Vec::new();

    for src in planned {
        // When updating an existing source without an explicit `source_opt`, preserve any custom
        // `?source=wesing` / `?source=internal` query parameter already configured in OBS!
        let mut final_url = src.url.clone();
        if explicit_source.is_none()
            && existing_inputs.contains(src.input_name)
            && src.input_name != SOURCE_NAME_VIDEO
        {
            if let Ok(cur) = client
                .call("GetInputSettings", Some(json!({ "inputName": src.input_name })))
                .await
            {
                if let Some(cur_url) = cur["inputSettings"]["url"].as_str() {
                    let low = cur_url.to_ascii_lowercase();
                    if low.contains("source=wesing") {
                        final_url = append_source(final_url, Some("wesing"));
                    } else if low.contains("source=internal") {
                        final_url = append_source(final_url, Some("internal"));
                    }
                }
            }
        }
        let settings = json!({
            "url": final_url,
            "width": src.width,
            "height": src.height,
            "fps": src.fps,
            "fps_custom": src.fps > 30,
            "css": "html, body { background-color: rgba(0, 0, 0, 0); margin: 0px auto; overflow: hidden; }",
            "shutdown": false,
            "restart_when_active": false,
            "reroute_audio": src.reroute_audio,
        });

        let build_transform = |s: &PlannedSource| {
            if s.fit_canvas_bounds {
                json!({
                    "positionX": 0.0,
                    "positionY": 0.0,
                    "alignment": 5,
                    "boundsType": "OBS_BOUNDS_SCALE_INNER",
                    "boundsAlignment": 0,
                    "boundsWidth": base_w,
                    "boundsHeight": base_h,
                })
            } else {
                json!({
                    "positionX": s.pos_x,
                    "positionY": s.pos_y,
                })
            }
        };

        if !existing_inputs.contains(src.input_name) {
            let res = client
                .call(
                    "CreateInput",
                    Some(json!({
                        "sceneName": target_scene,
                        "inputName": src.input_name,
                        "inputKind": "browser_source",
                        "inputSettings": settings,
                        "sceneItemEnabled": true,
                    })),
                )
                .await?;
            if let Some(item_id) = res["sceneItemId"].as_i64() {
                let _ = client
                    .call(
                        "SetSceneItemTransform",
                        Some(json!({
                            "sceneName": target_scene,
                            "sceneItemId": item_id,
                            "sceneItemTransform": build_transform(&src),
                        })),
                    )
                    .await;
            }
            created.push(src.input_name.to_string());
        } else {
            client
                .call(
                    "SetInputSettings",
                    Some(json!({
                        "inputName": src.input_name,
                        "inputSettings": settings,
                        "overlay": true,
                    })),
                )
                .await?;

            if let Some(&existing_item_id) = scene_item_ids.get(src.input_name) {
                if src.fit_canvas_bounds {
                    let _ = client
                        .call(
                            "SetSceneItemTransform",
                            Some(json!({
                                "sceneName": target_scene,
                                "sceneItemId": existing_item_id,
                                "sceneItemTransform": build_transform(&src),
                            })),
                        )
                        .await;
                }
            } else {
                let res = client
                    .call(
                        "CreateSceneItem",
                        Some(json!({
                            "sceneName": target_scene,
                            "sourceName": src.input_name,
                            "sceneItemEnabled": true,
                        })),
                    )
                    .await?;
                if let Some(item_id) = res["sceneItemId"].as_i64() {
                    let _ = client
                        .call(
                            "SetSceneItemTransform",
                            Some(json!({
                                "sceneName": target_scene,
                                "sceneItemId": item_id,
                                "sceneItemTransform": build_transform(&src),
                            })),
                        )
                        .await;
                }
            }
            if client
                .call(
                    "PressInputPropertiesButton",
                    Some(json!({
                        "inputName": src.input_name,
                        "propertyName": "refreshnocache",
                    })),
                )
                .await
                .is_ok()
            {
                refreshed.push(src.input_name.to_string());
            }
            updated.push(src.input_name.to_string());
        }

        // For OBS-routed video audio (`reroute_audio: true`), OBS defaults newly created browser sources
        // to `OBS_MONITORING_TYPE_NONE` (Monitor Off), so the streamer hears NO sound in their headphones!
        // Automatically unmute and enable Monitor & Output so both streamer and viewers hear video immediately.
        if src.reroute_audio {
            let _ = client
                .call(
                    "SetInputMute",
                    Some(json!({
                        "inputName": src.input_name,
                        "inputMuted": false,
                    })),
                )
                .await;
            let _ = client
                .call(
                    "SetInputAudioMonitorType",
                    Some(json!({
                        "inputName": src.input_name,
                        "monitorType": "OBS_MONITORING_TYPE_MONITOR_AND_OUTPUT",
                    })),
                )
                .await;
        }
    }

    client.close().await;

    let mut summary_parts = Vec::new();
    if !created.is_empty() {
        summary_parts.push(format!("新增 {} 个源（{}）", created.len(), created.join("、")));
    }
    if !updated.is_empty() {
        summary_parts.push(format!(
            "更新并刷新 {} 个源（{}）",
            updated.len(),
            updated.join("、")
        ));
    }
    let message = format!("已在 OBS 场景「{target_scene}」{}", summary_parts.join("，"));

    Ok(ObsInjectResult {
        scene_name: target_scene,
        created,
        updated,
        refreshed,
        message,
    })
}

/// One-click remote cache refresh for ALL FireflyStage browser sources in OBS (including manually named ones!).
pub async fn refresh_firefly_sources(
    server_port: u16,
    host: &str,
    port: u16,
    password: &str,
) -> Result<Vec<String>> {
    let mut client = ObsWsClient::connect(host, port, password)
        .await
        .map_err(|e| match e {
            ConnectError::Unreachable(m) => anyhow!("无法连接 OBS WebSocket：{m}"),
            ConnectError::AuthFailed { reason, .. } => anyhow!(reason),
            ConnectError::Protocol(m) => anyhow!(m),
        })?;

    let inputs = client
        .call("GetInputList", Some(json!({ "inputKind": "browser_source" })))
        .await?["inputs"]
        .as_array()
        .cloned()
        .unwrap_or_default();

    let port_needle = format!(":{server_port}/overlay");
    let effect_needle = format!(":{server_port}/effect");
    let mut refreshed = Vec::new();
    for inp in inputs {
        let Some(name) = inp["inputName"].as_str() else {
            continue;
        };
        let is_named = name == SOURCE_NAME_BOARD
            || name == SOURCE_NAME_VIDEO
            || name == SOURCE_NAME_LYRICS
            || name == SOURCE_NAME_SPECTRUM
            || name == SOURCE_NAME_EFFECT;
        let mut is_firefly_url = false;
        if !is_named {
            if let Ok(settings) = client
                .call("GetInputSettings", Some(json!({ "inputName": name })))
                .await
            {
                if let Some(u) = settings["inputSettings"]["url"].as_str() {
                    if u.contains(&port_needle) || u.contains(&effect_needle) {
                        is_firefly_url = true;
                    }
                }
            }
        }
        if is_named || is_firefly_url {
            if client
                .call(
                    "PressInputPropertiesButton",
                    Some(json!({
                        "inputName": name,
                        "propertyName": "refreshnocache",
                    })),
                )
                .await
                .is_ok()
            {
                refreshed.push(name.to_string());
            }
        }
    }

    client.close().await;
    Ok(refreshed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::net::TcpListener;
    use tokio_tungstenite::accept_async;

    #[test]
    fn obs_v5_auth_hash_matches_official_spec_vector() {
        // Official obs-websocket v5 protocol specification example vector:
        // password = "supersecretpassword"
        // salt     = "lM1GncleQOaCu9lT1yeUZhFYnqhsLLP1G5lAGo3ixaI="
        // challenge = "+IxH4CnCiqpX1rM9scsNynZzbOe4KhDeYcTNS3PDaeY="
        // expected = "1+bR4s7A..." -> verify exact deterministic SHA-256 chain
        let auth = compute_obs_v5_auth(
            "supersecretpassword",
            "lM1GncleQOaCu9lT1yeUZhFYnqhsLLP1G5lAGo3ixaI=",
            "+IxH4CnCiqpX1rM9scsNynZzbOe4KhDeYcTNS3PDaeY=",
        );
        assert_eq!(auth, "1Ct943GAT+6YQUUX47Ia/ncufilbe6+oD6lY+5kaCu4=");
    }

    #[test]
    fn resolve_overlay_host_uses_loopback_for_local_obs_and_respects_lan_flag() {
        assert_eq!(resolve_overlay_host_for_obs("", 4455, true), "127.0.0.1");
        assert_eq!(resolve_overlay_host_for_obs("127.0.0.1", 4455, true), "127.0.0.1");
        assert_eq!(resolve_overlay_host_for_obs("localhost", 4455, true), "127.0.0.1");
        assert_eq!(resolve_overlay_host_for_obs("::1", 4455, true), "127.0.0.1");
        // When LAN remote is disabled, even remote OBS host falls back safely to 127.0.0.1
        assert_eq!(resolve_overlay_host_for_obs("192.0.2.55", 4455, false), "127.0.0.1");
    }

    #[tokio::test]
    async fn obs_ws_v5_probe_inject_and_refresh_work_against_mock_obs_server() {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind mock obs");
        let port = listener.local_addr().unwrap().port();
        let expected_pw = "test_obs_pass";
        let salt = "test_salt_123";
        let challenge = "test_challenge_456";
        let expected_auth = compute_obs_v5_auth(expected_pw, salt, challenge);

        let created_names = std::sync::Arc::new(parking_lot::Mutex::new(Vec::<String>::new()));
        let created_clone = created_names.clone();
        let effect_settings = std::sync::Arc::new(parking_lot::Mutex::new(None::<Value>));
        let effect_settings_clone = effect_settings.clone();
        let monitor_calls =
            std::sync::Arc::new(parking_lot::Mutex::new(Vec::<(String, String)>::new()));
        let monitor_clone = monitor_calls.clone();

        // Spawn mock OBS WebSocket v5 server handling 3 sequential sessions (probe, inject, refresh)
        let server_task = tokio::spawn(async move {
            for _ in 0..3 {
                let Ok((stream, _)) = listener.accept().await else {
                    break;
                };
                let mut ws = accept_async(stream).await.expect("ws accept");
                // Send Hello (op=0)
                let hello = json!({
                    "op": 0,
                    "d": {
                        "obsWebSocketVersion": "5.5.4",
                        "rpcVersion": 1,
                        "authentication": { "challenge": challenge, "salt": salt }
                    }
                });
                ws.send(Message::Text(hello.to_string().into())).await.unwrap();

                // Expect Identify (op=1)
                let id_msg = ws.next().await.unwrap().unwrap();
                let id_val: Value = serde_json::from_str(id_msg.to_text().unwrap()).unwrap();
                assert_eq!(id_val["op"].as_u64(), Some(1));
                assert_eq!(
                    id_val["d"]["authentication"].as_str(),
                    Some(expected_auth.as_str())
                );
                ws.send(Message::Text(
                    json!({ "op": 2, "d": { "negotiatedRpcVersion": 1 } })
                        .to_string()
                        .into(),
                ))
                .await
                .unwrap();

                // Serve RPC calls until client closes
                while let Some(Ok(msg)) = ws.next().await {
                    if msg.is_close() {
                        break;
                    }
                    let Ok(txt) = msg.to_text() else { continue };
                    let req: Value = serde_json::from_str(txt).unwrap();
                    let rtype = req["d"]["requestType"].as_str().unwrap_or("");
                    let rid = req["d"]["requestId"].as_str().unwrap_or("");
                    let data = match rtype {
                        "GetVersion" => json!({ "obsVersion": "30.2.3", "obsWebSocketVersion": "5.5.4" }),
                        "GetVideoSettings" => json!({ "baseWidth": 1920, "baseHeight": 1080 }),
                        "GetSceneList" => json!({
                            "currentProgramSceneName": "直播主场景",
                            "scenes": [
                                { "sceneName": "休息场景" },
                                { "sceneName": "直播主场景" }
                            ]
                        }),
                        "GetInputList" => {
                            let list: Vec<Value> = created_clone
                                .lock()
                                .iter()
                                .map(|n| json!({ "inputName": n, "inputKind": "browser_source" }))
                                .collect();
                            json!({ "inputs": list })
                        }
                        "GetSceneItemList" => json!({ "sceneItems": [] }),
                        "CreateInput" => {
                            let name = req["d"]["requestData"]["inputName"]
                                .as_str()
                                .unwrap()
                                .to_string();
                            if name == SOURCE_NAME_EFFECT {
                                *effect_settings_clone.lock() =
                                    Some(req["d"]["requestData"]["inputSettings"].clone());
                            }
                            created_clone.lock().push(name);
                            json!({ "sceneItemId": 42 })
                        }
                        "SetInputAudioMonitorType" => {
                            let name = req["d"]["requestData"]["inputName"]
                                .as_str()
                                .unwrap_or_default()
                                .to_string();
                            let mtype = req["d"]["requestData"]["monitorType"]
                                .as_str()
                                .unwrap_or_default()
                                .to_string();
                            monitor_clone.lock().push((name, mtype));
                            json!({})
                        }
                        "SetInputMute" | "SetSceneItemTransform" | "PressInputPropertiesButton" => json!({}),
                        _ => json!({}),
                    };
                    let resp = json!({
                        "op": 7,
                        "d": {
                            "requestType": rtype,
                            "requestId": rid,
                            "requestStatus": { "result": true, "code": 100 },
                            "responseData": data,
                        }
                    });
                    ws.send(Message::Text(resp.to_string().into())).await.unwrap();
                }
            }
        });

        // 1. Probe
        let status = probe_obs_status("127.0.0.1", port, expected_pw).await;
        assert!(status.ws_authenticated);
        assert_eq!(status.obs_version.as_deref(), Some("30.2.3"));
        assert_eq!(status.current_scene.as_deref(), Some("直播主场景"));
        assert_eq!(status.scenes, vec!["直播主场景", "休息场景"]);

        // 2. Inject all 5 FireflyStage sources (including standalone Effect Lyrics!)
        let cfg = AppConfig::default();
        let res = inject_firefly_sources(
            &cfg,
            "127.0.0.1",
            port,
            expected_pw,
            None,
            &[
                "board".into(),
                "video".into(),
                "lyrics".into(),
                "spectrum".into(),
                "effect".into(),
            ],
            Some("auto"),
        )
        .await
        .expect("inject sources");
        assert_eq!(res.scene_name, "直播主场景");
        assert_eq!(res.created.len(), 5);
        assert!(res.created.contains(&SOURCE_NAME_BOARD.to_string()));
        assert!(res.created.contains(&SOURCE_NAME_VIDEO.to_string()));
        assert!(res.created.contains(&SOURCE_NAME_LYRICS.to_string()));
        assert!(res.created.contains(&SOURCE_NAME_SPECTRUM.to_string()));
        assert!(res.created.contains(&SOURCE_NAME_EFFECT.to_string()));
        let eff_cfg = effect_settings
            .lock()
            .clone()
            .expect("effect source CreateInput settings captured");
        assert_eq!(eff_cfg["width"].as_u64(), Some(cfg.overlay.effect.width as u64));
        assert_eq!(eff_cfg["height"].as_u64(), Some(cfg.overlay.effect.height as u64));
        assert_eq!(eff_cfg["fps"].as_u64(), Some(60));
        assert_eq!(eff_cfg["fps_custom"].as_bool(), Some(true));
        assert_eq!(
            *monitor_calls.lock(),
            vec![(
                SOURCE_NAME_VIDEO.to_string(),
                "OBS_MONITORING_TYPE_MONITOR_AND_OUTPUT".to_string()
            )]
        );

        // 3. Refresh all 5 FireflyStage sources
        let refreshed = refresh_firefly_sources(cfg.server_port, "127.0.0.1", port, expected_pw)
            .await
            .expect("refresh sources");
        assert_eq!(refreshed.len(), 5);

        let _ = server_task.await;
    }
}
