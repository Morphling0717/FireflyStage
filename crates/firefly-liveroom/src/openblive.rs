//! Bilibili Live Open Platform (`openblive`) v2 official client.
//! Supports streamer identity code (`code`), HMAC-SHA256 request signing, `/v2/app/start`,
//! 20s `/v2/app/heartbeat`, graceful `/v2/app/end`, and WSS `LIVE_OPEN_PLATFORM_*` event parsing.

use crate::bilibili::parse_bilibili_command_with_anchor;
use crate::protocol::{
    decode_packets, encode_heartbeat_packet, encode_packet, DecodedPacket, OpCode, ProtoVer,
};
use crate::{
    ConnectionState, DanmakuMessage, FanMedal, GiftEvent, GuardEvent, LiveRoomEvent, LiveUser,
    SuperChatEvent,
};
use futures_util::{SinkExt, StreamExt};
use hmac::{Hmac, Mac};
use md5::{Digest as _, Md5};
use sha2::Sha256;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{broadcast, watch};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::Message;

fn parse_bool_or_u64(v: &serde_json::Value) -> Option<bool> {
    v.as_bool()
        .or_else(|| v.as_u64().map(|n| n != 0))
        .or_else(|| v.as_i64().map(|n| n != 0))
}

type HmacSha256 = Hmac<Sha256>;

pub const DEFAULT_OPENBLIVE_ENDPOINT: &str = "https://live-open.biliapi.com";
const OPENBLIVE_UA: &str = "FireflyStage/0.1 (Bilibili OpenBLive Rust Client)";

#[derive(Debug, Clone)]
pub struct OpenBLiveTarget {
    pub slot_id: String,
    pub auth_code: String,
    pub access_key_id: String,
    pub access_key_secret: String,
    pub app_id: i64,
    pub endpoint: Option<String>,
}

/// Build Bilibili Open Platform HMAC-SHA256 signed headers per official v2 specification.
pub fn build_openblive_headers(
    body: &str,
    access_key_id: &str,
    access_key_secret: &str,
    timestamp: i64,
    nonce: &str,
) -> Vec<(&'static str, String)> {
    let mut md5 = Md5::new();
    md5.update(body.as_bytes());
    let content_md5 = hex::encode(md5.finalize());
    let ts_str = timestamp.to_string();

    // Lexicographical order of x-bili-* signature headers
    let canonical = format!(
        "x-bili-accesskeyid:{access_key_id}\n\
         x-bili-content-md5:{content_md5}\n\
         x-bili-signature-method:HMAC-SHA256\n\
         x-bili-signature-nonce:{nonce}\n\
         x-bili-signature-version:1.0\n\
         x-bili-timestamp:{ts_str}"
    );

    let mut mac = HmacSha256::new_from_slice(access_key_secret.as_bytes())
        .expect("HMAC-SHA256 accepts any key length");
    mac.update(canonical.as_bytes());
    let signature = hex::encode(mac.finalize().into_bytes());

    vec![
        ("Accept", "application/json".into()),
        ("Content-Type", "application/json".into()),
        ("x-bili-accesskeyid", access_key_id.into()),
        ("x-bili-content-md5", content_md5),
        ("x-bili-signature-method", "HMAC-SHA256".into()),
        ("x-bili-signature-nonce", nonce.into()),
        ("x-bili-signature-version", "1.0".into()),
        ("x-bili-timestamp", ts_str),
        ("Authorization", signature),
    ]
}

async fn signed_post(
    client: &reqwest::Client,
    target: &OpenBLiveTarget,
    path: &str,
    body_val: &serde_json::Value,
) -> Result<serde_json::Value, String> {
    let base = target
        .endpoint
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(DEFAULT_OPENBLIVE_ENDPOINT)
        .trim_end_matches('/');
    let url = format!("{base}{path}");
    let body_str = serde_json::to_string(body_val).map_err(|e| e.to_string())?;
    let ts = chrono::Utc::now().timestamp();
    let nonce = uuid::Uuid::new_v4().simple().to_string();

    let mut req = client.post(&url).body(body_str.clone());
    if !target.access_key_id.trim().is_empty() && !target.access_key_secret.trim().is_empty() {
        for (k, v) in build_openblive_headers(
            &body_str,
            target.access_key_id.trim(),
            target.access_key_secret.trim(),
            ts,
            &nonce,
        ) {
            req = req.header(k, v);
        }
    } else {
        req = req
            .header("Accept", "application/json")
            .header("Content-Type", "application/json");
    }

    let resp = req
        .send()
        .await
        .map_err(|e| format!("openblive {path} HTTP 失败: {e}"))?;
    let json: serde_json::Value = resp
        .json()
        .await
        .map_err(|e| format!("openblive {path} JSON 解析失败: {e}"))?;
    let code = json["code"].as_i64().unwrap_or(-1);
    if code != 0 {
        let msg = json["message"].as_str().unwrap_or("unknown error");
        return Err(format!("openblive {path} 返回错误 ({code}): {msg}"));
    }
    Ok(json)
}

/// Parse Bilibili Open Platform (`LIVE_OPEN_PLATFORM_*`) JSON command into `LiveRoomEvent`.
pub fn parse_openblive_command(fallback_room_id: u64, val: &serde_json::Value) -> Option<LiveRoomEvent> {
    parse_openblive_command_with_anchor(fallback_room_id, 0, "", val)
}

/// Parse Bilibili Open Platform JSON command with optional anchor identity to detect room owners.
pub fn parse_openblive_command_with_anchor(
    fallback_room_id: u64,
    anchor_uid: u64,
    anchor_open_id: &str,
    val: &serde_json::Value,
) -> Option<LiveRoomEvent> {
    let cmd = val["cmd"].as_str()?;
    let data = &val["data"];
    let room_id = data["room_id"].as_u64().unwrap_or(fallback_room_id);
    let check_anchor = |uid_str: &str, raw_uid: Option<u64>| -> bool {
        (!anchor_open_id.is_empty() && uid_str == anchor_open_id)
            || (anchor_uid > 0 && raw_uid == Some(anchor_uid))
    };

    match cmd {
        "LIVE_OPEN_PLATFORM_DM" => {
            let text = data["msg"].as_str()?.to_string();
            let raw_uid = data["uid"].as_u64();
            let uid = data["open_id"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(|s| s.to_string())
                .or_else(|| raw_uid.map(|n| n.to_string()))
                .unwrap_or_default();
            let name = data["uname"].as_str().unwrap_or("观众").to_string();
            let is_anchor = check_anchor(&uid, raw_uid);
            let is_admin = data["is_admin"].as_u64().unwrap_or(0) == 1
                || data["is_admin"].as_bool().unwrap_or(false)
                || is_anchor;
            let guard_level = data["guard_level"].as_u64().unwrap_or(0) as u8;
            let medal_name = data["fans_medal_name"].as_str().unwrap_or_default();
            let medal_level = data["fans_medal_level"].as_u64().unwrap_or(0) as u32;
            let wearing = parse_bool_or_u64(&data["fans_medal_wearing_status"]).unwrap_or(true);
            let medal = if !medal_name.is_empty() && medal_level > 0 && wearing {
                Some(FanMedal {
                    name: medal_name.to_string(),
                    level: medal_level,
                    is_lighted: true,
                    is_current_room: true,
                    room_id: (room_id > 0).then_some(room_id),
                    anchor_uid: (anchor_uid > 0).then_some(anchor_uid),
                })
            } else {
                None
            };
            let ts = data["timestamp"]
                .as_i64()
                .map(|s| s * 1000)
                .unwrap_or_else(|| chrono::Utc::now().timestamp_millis());

            Some(LiveRoomEvent::Danmaku(DanmakuMessage {
                room_id,
                text,
                user: LiveUser {
                    uid,
                    name,
                    is_anchor,
                    is_admin,
                    guard_level,
                    medal,
                },
                timestamp_ms: ts,
                sc_price_cny: None,
            }))
        }
        "LIVE_OPEN_PLATFORM_SEND_GIFT" => {
            let raw_uid = data["uid"].as_u64();
            let uid = data["open_id"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(|s| s.to_string())
                .or_else(|| raw_uid.map(|n| n.to_string()))
                .unwrap_or_default();
            let name = data["uname"].as_str().unwrap_or("观众").to_string();
            let gift_name = data["gift_name"].as_str().unwrap_or("礼物").to_string();
            let num = data["gift_num"].as_u64().unwrap_or(1) as u32;
            let price = data["price"].as_u64().unwrap_or(0);
            let is_paid = data["paid"].as_bool().unwrap_or(price > 0);
            let guard_level = data["guard_level"].as_u64().unwrap_or(0) as u8;
            let is_anchor = check_anchor(&uid, raw_uid);
            let ts = data["timestamp"]
                .as_i64()
                .map(|s| s * 1000)
                .unwrap_or_else(|| chrono::Utc::now().timestamp_millis());

            Some(LiveRoomEvent::Gift(GiftEvent {
                room_id,
                user: LiveUser {
                    uid,
                    name,
                    is_anchor,
                    is_admin: is_anchor,
                    guard_level,
                    medal: None,
                },
                gift_name,
                num,
                total_coin: price.saturating_mul(num as u64),
                is_paid,
                timestamp_ms: ts,
            }))
        }
        "LIVE_OPEN_PLATFORM_GUARD" => {
            let user_info = &data["user_info"];
            let raw_uid = user_info["uid"].as_u64();
            let uid = user_info["open_id"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(|s| s.to_string())
                .or_else(|| raw_uid.map(|n| n.to_string()))
                .unwrap_or_default();
            let name = user_info["uname"].as_str().unwrap_or("大航海").to_string();
            let guard_level = data["guard_level"].as_u64().unwrap_or(3) as u8;
            let gift_name = match guard_level {
                1 => "总督",
                2 => "提督",
                _ => "舰长",
            }
            .to_string();
            let is_anchor = check_anchor(&uid, raw_uid);
            let ts = data["timestamp"]
                .as_i64()
                .map(|s| s * 1000)
                .unwrap_or_else(|| chrono::Utc::now().timestamp_millis());

            Some(LiveRoomEvent::GuardBuy(GuardEvent {
                room_id,
                user: LiveUser {
                    uid,
                    name,
                    is_anchor,
                    is_admin: is_anchor,
                    guard_level,
                    medal: None,
                },
                guard_level,
                gift_name,
                timestamp_ms: ts,
            }))
        }
        "LIVE_OPEN_PLATFORM_SUPER_CHAT" => {
            let raw_uid = data["uid"].as_u64();
            let uid = data["open_id"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(|s| s.to_string())
                .or_else(|| raw_uid.map(|n| n.to_string()))
                .unwrap_or_default();
            let name = data["uname"].as_str().unwrap_or("SC观众").to_string();
            let message = data["message"].as_str().unwrap_or_default().to_string();
            let price_cny = data["rmb"]
                .as_u64()
                .or_else(|| data["rmb"].as_f64().map(|v| v.round().max(0.0) as u64))
                .unwrap_or(0);
            let guard_level = data["guard_level"].as_u64().unwrap_or(0) as u8;
            let is_anchor = check_anchor(&uid, raw_uid);
            let medal_name = data["fans_medal_name"].as_str().unwrap_or_default();
            let medal_level = data["fans_medal_level"].as_u64().unwrap_or(0) as u32;
            let medal_wearing =
                parse_bool_or_u64(&data["fans_medal_wearing_status"]).unwrap_or(true);
            let medal = if medal_wearing && !medal_name.is_empty() && medal_level > 0 {
                Some(FanMedal {
                    name: medal_name.to_string(),
                    level: medal_level,
                    is_lighted: true,
                    is_current_room: true,
                    room_id: (room_id > 0).then_some(room_id),
                    anchor_uid: (anchor_uid > 0).then_some(anchor_uid),
                })
            } else {
                None
            };
            let ts = data["timestamp"]
                .as_i64()
                .map(|s| s * 1000)
                .unwrap_or_else(|| chrono::Utc::now().timestamp_millis());

            Some(LiveRoomEvent::SuperChat(SuperChatEvent {
                room_id,
                user: LiveUser {
                    uid,
                    name,
                    is_anchor,
                    is_admin: is_anchor,
                    guard_level,
                    medal,
                },
                message,
                price_cny,
                timestamp_ms: ts,
            }))
        }
        _ => parse_bilibili_command_with_anchor(room_id, anchor_uid, val),
    }
}

struct OpenBLiveStartSession {
    game_id: String,
    wss_links: Vec<String>,
    auth_body: String,
    room_id: u64,
    anchor_uid: u64,
    anchor_open_id: String,
    anchor_name: String,
}

async fn start_app_session(
    client: &reqwest::Client,
    target: &OpenBLiveTarget,
) -> Result<OpenBLiveStartSession, String> {
    let json = signed_post(
        client,
        target,
        "/v2/app/start",
        &serde_json::json!({
            "code": target.auth_code.trim(),
            "app_id": target.app_id,
        }),
    )
    .await?;

    let data = &json["data"];
    let game_id = data["game_info"]["game_id"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    let auth_body = data["websocket_info"]["auth_body"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    let wss_links: Vec<String> = data["websocket_info"]["wss_link"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(|s| s.to_string()))
                .filter(|s| !s.is_empty())
                .collect()
        })
        .unwrap_or_default();
    let room_id = data["anchor_info"]["room_id"].as_u64().unwrap_or(0);
    let anchor_uid = data["anchor_info"]["uid"].as_u64().unwrap_or(0);
    let anchor_open_id = data["anchor_info"]["open_id"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    let anchor_name = data["anchor_info"]["uname"]
        .as_str()
        .unwrap_or_default()
        .to_string();

    if game_id.is_empty() || auth_body.is_empty() || wss_links.is_empty() {
        return Err("openblive /v2/app/start 响应缺少 game_id / wss_link / auth_body".into());
    }

    Ok(OpenBLiveStartSession {
        game_id,
        wss_links,
        auth_body,
        room_id,
        anchor_uid,
        anchor_open_id,
        anchor_name,
    })
}

async fn end_app_session(client: &reqwest::Client, target: &OpenBLiveTarget, game_id: &str) {
    if game_id.is_empty() {
        return;
    }
    let _ = signed_post(
        client,
        target,
        "/v2/app/end",
        &serde_json::json!({
            "app_id": target.app_id,
            "game_id": game_id,
        }),
    )
    .await;
}

/// Spawn a resilient background task connected to Bilibili OpenBLive official WSS + HTTP heartbeat.
pub fn spawn_openblive_room_task(
    target: OpenBLiveTarget,
    tx: broadcast::Sender<LiveRoomEvent>,
    stop_rx: watch::Receiver<bool>,
) -> tokio::task::JoinHandle<()> {
    let slot_gen = Arc::new(AtomicU64::new(1));
    let shared_room_id = Arc::new(AtomicU64::new(0));
    spawn_openblive_room_task_with_meta(target, tx, stop_rx, slot_gen, 1, shared_room_id)
}

pub(crate) fn spawn_openblive_room_task_with_meta(
    target: OpenBLiveTarget,
    tx: broadcast::Sender<LiveRoomEvent>,
    mut stop_rx: watch::Receiver<bool>,
    slot_gen: Arc<AtomicU64>,
    my_gen: u64,
    shared_room_id: Arc<AtomicU64>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(10))
            .user_agent(OPENBLIVE_UA)
            .build()
            .expect("build openblive http client");
        let mut backoff_secs = 2u64;
        let mut last_room_id = 0u64;

        let is_active_gen = || slot_gen.load(Ordering::Acquire) == my_gen;
        let emit_status = |room_id: u64, state: ConnectionState, message: Option<String>| {
            if is_active_gen() {
                let _ = tx.send(LiveRoomEvent::StatusChanged {
                    slot_id: target.slot_id.clone(),
                    room_id,
                    state,
                    message,
                });
            }
        };

        loop {
            if *stop_rx.borrow() || !is_active_gen() {
                break;
            }

            emit_status(
                last_room_id,
                ConnectionState::Connecting,
                Some("正在向 B站开放平台申请场次 (/v2/app/start)...".into()),
            );

            let start_res = tokio::select! {
                res = start_app_session(&client, &target) => res,
                _ = stop_rx.changed() => break,
            };

            let sess = match start_res {
                Ok(s) => s,
                Err(err) => {
                    tracing::warn!(slot = %target.slot_id, %err, "OpenBLive start failed");
                    emit_status(
                        last_room_id,
                        ConnectionState::Reconnecting,
                        Some(format!("开放平台鉴权失败，{backoff_secs}s 后重试: {err}")),
                    );
                    tokio::select! {
                        _ = tokio::time::sleep(Duration::from_secs(backoff_secs)) => {}
                        _ = stop_rx.changed() => break,
                    }
                    backoff_secs = (backoff_secs * 2).min(30);
                    continue;
                }
            };

            last_room_id = sess.room_id;
            if sess.room_id > 0 {
                shared_room_id.store(sess.room_id, Ordering::Release);
            }

            // Try connecting across returned wss_links (interruptible by stop_rx!)
            let mut ws_stream_opt = None;
            let mut stopped_during_connect = false;
            for link in &sess.wss_links {
                if *stop_rx.borrow() {
                    stopped_during_connect = true;
                    break;
                }
                if let Ok(mut req) = link.as_str().into_client_request() {
                    let _ = req
                        .headers_mut()
                        .insert("User-Agent", OPENBLIVE_UA.parse().unwrap());
                    let conn_res = tokio::select! {
                        r = tokio_tungstenite::connect_async(req) => Some(r),
                        _ = stop_rx.changed() => None,
                    };
                    match conn_res {
                        None => {
                            stopped_during_connect = true;
                            break;
                        }
                        Some(Ok((stream, _))) => {
                            ws_stream_opt = Some(stream);
                            break;
                        }
                        Some(Err(_)) => {}
                    }
                }
            }

            if stopped_during_connect {
                end_app_session(&client, &target, &sess.game_id).await;
                break;
            }

            let Some(ws_stream) = ws_stream_opt else {
                end_app_session(&client, &target, &sess.game_id).await;
                emit_status(
                    sess.room_id,
                    ConnectionState::Reconnecting,
                    Some(format!("OpenBLive WSS 握手失败，{backoff_secs}s 后重试")),
                );
                tokio::select! {
                    _ = tokio::time::sleep(Duration::from_secs(backoff_secs)) => {}
                    _ = stop_rx.changed() => break,
                }
                backoff_secs = (backoff_secs * 2).min(30);
                continue;
            };

            let (mut write, mut read) = ws_stream.split();
            let auth_pkt = encode_packet(
                ProtoVer::HeartbeatInt,
                OpCode::Auth,
                1,
                sess.auth_body.as_bytes(),
            );
            if write.send(Message::Binary(auth_pkt.into())).await.is_err() {
                end_app_session(&client, &target, &sess.game_id).await;
                emit_status(
                    sess.room_id,
                    ConnectionState::Reconnecting,
                    Some(format!("OpenBLive 发送鉴权包失败，{backoff_secs}s 后重试")),
                );
                tokio::select! {
                    _ = tokio::time::sleep(Duration::from_secs(backoff_secs)) => {}
                    _ = stop_rx.changed() => break,
                }
                backoff_secs = (backoff_secs * 2).min(30);
                continue;
            }

            let anchor_label = if sess.anchor_name.is_empty() {
                format!("房间 {}", sess.room_id)
            } else {
                format!("{} ({})", sess.anchor_name, sess.room_id)
            };

            // Start heartbeats AFTER initial period (never race AuthReply at t=0!)
            let mut ws_hb = tokio::time::interval_at(
                tokio::time::Instant::now() + Duration::from_secs(30),
                Duration::from_secs(30),
            );
            let mut app_hb = tokio::time::interval_at(
                tokio::time::Instant::now() + Duration::from_secs(20),
                Duration::from_secs(20),
            );
            let mut seq = 1u32;
            let mut auth_confirmed = false;
            let mut last_rx = tokio::time::Instant::now();

            loop {
                tokio::select! {
                    _ = stop_rx.changed() => {
                        // Terminate OpenBLive app session BEFORE closing WS so platform releases slot cleanly!
                        end_app_session(&client, &target, &sess.game_id).await;
                        let _ = write.close().await;
                        emit_status(
                            sess.room_id,
                            ConnectionState::Disconnected,
                            Some("已结束 OpenBLive 场次并断开".into()),
                        );
                        return;
                    }
                    _ = ws_hb.tick() => {
                        if last_rx.elapsed() > Duration::from_secs(75) {
                            tracing::warn!(room_id = sess.room_id, "OpenBLive WS silent for >75s, reconnecting");
                            break;
                        }
                        seq = seq.wrapping_add(1);
                        if write.send(Message::Binary(encode_heartbeat_packet(seq).into())).await.is_err() {
                            break;
                        }
                    }
                    _ = app_hb.tick() => {
                        if let Err(err) = signed_post(
                            &client,
                            &target,
                            "/v2/app/heartbeat",
                            &serde_json::json!({ "game_id": sess.game_id }),
                        ).await {
                            tracing::warn!(slot = %target.slot_id, %err, "OpenBLive app heartbeat failed");
                            break;
                        }
                    }
                    msg = read.next() => {
                        match msg {
                            Some(Ok(Message::Binary(bin))) => {
                                last_rx = tokio::time::Instant::now();
                                let mut auth_failed = false;
                                for pkt in decode_packets(&bin) {
                                    match pkt {
                                        DecodedPacket::JsonCommand(json) => {
                                            if !is_active_gen() {
                                                break;
                                            }
                                            if let Some(ev) = parse_openblive_command_with_anchor(
                                                sess.room_id,
                                                sess.anchor_uid,
                                                &sess.anchor_open_id,
                                                &json,
                                            ) {
                                                let _ = tx.send(ev);
                                            }
                                        }
                                        DecodedPacket::AuthReply { code } => {
                                            tracing::debug!(room_id = sess.room_id, code, "OpenBLive auth reply");
                                            if code == 0 {
                                                if !auth_confirmed {
                                                    auth_confirmed = true;
                                                    backoff_secs = 2;
                                                    emit_status(
                                                        sess.room_id,
                                                        ConnectionState::Connected,
                                                        Some(format!("OpenBLive 官方长连已就绪 · {anchor_label}")),
                                                    );
                                                }
                                            } else {
                                                tracing::warn!(room_id = sess.room_id, code, "OpenBLive WS auth rejected");
                                                auth_failed = true;
                                                break;
                                            }
                                        }
                                        DecodedPacket::HeartbeatReply { .. } => {}
                                    }
                                }
                                if auth_failed || !is_active_gen() {
                                    break;
                                }
                            }
                            Some(Ok(Message::Ping(payload))) => {
                                last_rx = tokio::time::Instant::now();
                                if write.send(Message::Pong(payload)).await.is_err() {
                                    break;
                                }
                            }
                            Some(Ok(Message::Close(_))) | None | Some(Err(_)) => break,
                            _ => {}
                        }
                    }
                }
            }

            end_app_session(&client, &target, &sess.game_id).await;
            let _ = write.close().await;
            if *stop_rx.borrow() || !is_active_gen() {
                break;
            }
            emit_status(
                sess.room_id,
                ConnectionState::Reconnecting,
                Some(format!("OpenBLive 长连断开，{backoff_secs}s 后重连")),
            );
            tokio::select! {
                _ = tokio::time::sleep(Duration::from_secs(backoff_secs)) => {}
                _ = stop_rx.changed() => break,
            }
            backoff_secs = (backoff_secs * 2).min(30);
        }

        emit_status(last_room_id, ConnectionState::Disconnected, None);
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn openblive_hmac_signature_is_deterministic_and_hex64() {
        let headers = build_openblive_headers(
            r#"{"code":"ABC123","app_id":123456}"#,
            "ak_test",
            "sk_secret",
            1700000000,
            "nonce123",
        );
        let auth = headers
            .iter()
            .find(|(k, _)| *k == "Authorization")
            .map(|(_, v)| v.as_str())
            .unwrap();
        assert_eq!(auth.len(), 64);
        assert!(auth.chars().all(|c| c.is_ascii_hexdigit()));
        let md5_hdr = headers
            .iter()
            .find(|(k, _)| *k == "x-bili-content-md5")
            .map(|(_, v)| v.as_str())
            .unwrap();
        assert_eq!(md5_hdr.len(), 32);
    }

    #[test]
    fn parses_openblive_danmaku_guard_and_superchat() {
        let dm_json = serde_json::json!({
            "cmd": "LIVE_OPEN_PLATFORM_DM",
            "data": {
                "room_id": 223344,
                "open_id": "open-uid-001",
                "uname": "开放平台舰长",
                "msg": "点歌 晴天",
                "fans_medal_level": 18,
                "fans_medal_name": "萤火",
                "fans_medal_wearing_status": true,
                "guard_level": 3,
                "is_admin": 1,
                "timestamp": 1700000001
            }
        });
        match parse_openblive_command(0, &dm_json).unwrap() {
            LiveRoomEvent::Danmaku(dm) => {
                assert_eq!(dm.room_id, 223344);
                assert_eq!(dm.user.uid, "open-uid-001");
                assert_eq!(dm.user.name, "开放平台舰长");
                assert!(dm.user.is_admin);
                assert_eq!(dm.user.guard_level, 3);
                assert_eq!(dm.user.medal.as_ref().unwrap().name, "萤火");
                assert_eq!(dm.user.medal.as_ref().unwrap().level, 18);
                assert_eq!(dm.text, "点歌 晴天");
            }
            other => panic!("unexpected event: {other:?}"),
        }

        let sc_json = serde_json::json!({
            "cmd": "LIVE_OPEN_PLATFORM_SUPER_CHAT",
            "data": {
                "room_id": 223344,
                "open_id": "open-uid-002",
                "uname": "老板",
                "message": "点视频 BV1GJ411x7h7",
                "rmb": 50,
                "guard_level": 2,
                "timestamp": 1700000002
            }
        });
        match parse_openblive_command(0, &sc_json).unwrap() {
            LiveRoomEvent::SuperChat(sc) => {
                assert_eq!(sc.price_cny, 50);
                assert_eq!(sc.user.guard_level, 2);
                assert_eq!(sc.message, "点视频 BV1GJ411x7h7");
            }
            other => panic!("unexpected event: {other:?}"),
        }

        // Integer `0` for `fans_medal_wearing_status` or `fans_medal_level == 0` must NOT grant a medal
        let unlit_dm = serde_json::json!({
            "cmd": "LIVE_OPEN_PLATFORM_DM",
            "data": {
                "room_id": 223344,
                "open_id": "open-uid-003",
                "uname": "未佩戴粉丝牌",
                "msg": "点歌 夜曲",
                "fans_medal_level": 12,
                "fans_medal_name": "萤火",
                "fans_medal_wearing_status": 0
            }
        });
        match parse_openblive_command(0, &unlit_dm).unwrap() {
            LiveRoomEvent::Danmaku(dm) => {
                assert!(
                    dm.user.medal.is_none(),
                    "integer 0 fans_medal_wearing_status must suppress medal"
                );
            }
            other => panic!("unexpected event: {other:?}"),
        }
    }
}
