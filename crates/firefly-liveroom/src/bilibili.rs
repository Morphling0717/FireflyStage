use crate::protocol::{
    decode_packets, encode_auth_packet, encode_heartbeat_packet, AuthPayload, DecodedPacket,
};
use crate::{
    ConnectionState, DanmakuMessage, FanMedal, GiftEvent, GuardEvent, LiveRoomEvent, LiveUser,
    SuperChatEvent,
};
use firefly_miaosic::wbi::WbiSigner;
use futures_util::{SinkExt, StreamExt};
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{broadcast, watch};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::Message;

const BILI_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

#[derive(Debug, Clone)]
pub struct BilibiliRoomTarget {
    pub slot_id: String,
    pub room_id: u64,
    pub cookie: Option<String>,
}

struct DanmuServerInfo {
    real_room_id: u64,
    uid: u64,
    buvid: String,
    token: String,
    ws_urls: Vec<String>,
}

fn extract_cookie_value(cookie: &str, key: &str) -> Option<String> {
    for part in cookie.split(';') {
        if let Some((k, v)) = part.trim().split_once('=') {
            if k.trim() == key {
                return Some(v.trim().to_string());
            }
        }
    }
    None
}

async fn resolve_danmu_server(
    client: &reqwest::Client,
    wbi: &WbiSigner,
    target: &BilibiliRoomTarget,
) -> Result<DanmuServerInfo, String> {
    let cookie = target.cookie.as_deref().unwrap_or("");
    let uid = extract_cookie_value(cookie, "DedeUserID")
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(0);
    let buvid = extract_cookie_value(cookie, "buvid3").unwrap_or_default();

    // 1. Resolve real room_id (handles short room IDs like 102 -> real id)
    let room_init_url = format!(
        "https://api.live.bilibili.com/room/v1/Room/room_init?id={}",
        target.room_id
    );
    let mut init_req = client
        .get(&room_init_url)
        .header("Referer", "https://live.bilibili.com/");
    if !cookie.is_empty() {
        init_req = init_req.header("Cookie", cookie);
    }
    let init_json: serde_json::Value = init_req
        .send()
        .await
        .map_err(|e| format!("room_init failed: {e}"))?
        .json()
        .await
        .map_err(|e| format!("room_init json failed: {e}"))?;

    let real_room_id = init_json["data"]["room_id"]
        .as_u64()
        .unwrap_or(target.room_id);

    // 2. Fetch danmu host & token via WBI-signed getDanmuInfo
    let mut params = BTreeMap::new();
    params.insert("id".into(), real_room_id.to_string());
    params.insert("type".into(), "0".into());

    let query = wbi
        .sign_params(client, Some(cookie), &params)
        .await
        .unwrap_or_else(|_| format!("id={real_room_id}&type=0"));

    let info_url =
        format!("https://api.live.bilibili.com/xlive/web-room/v1/index/getDanmuInfo?{query}");
    let mut info_req = client
        .get(&info_url)
        .header("Referer", format!("https://live.bilibili.com/{real_room_id}"));
    if !cookie.is_empty() {
        info_req = info_req.header("Cookie", cookie);
    }

    let mut token = String::new();
    let mut ws_urls = Vec::new();
    if let Ok(resp) = info_req.send().await {
        if let Ok(json) = resp.json::<serde_json::Value>().await {
            token = json["data"]["token"]
                .as_str()
                .unwrap_or_default()
                .to_string();
            if let Some(hosts) = json["data"]["host_list"].as_array() {
                for h in hosts {
                    let host = h["host"].as_str().unwrap_or_default();
                    let wss_port = h["wss_port"].as_u64().unwrap_or(443);
                    if !host.is_empty() {
                        ws_urls.push(format!("wss://{host}:{wss_port}/sub"));
                    }
                }
            }
        }
    }

    if ws_urls.is_empty() {
        ws_urls.push("wss://broadcastlv.chat.bilibili.com:443/sub".into());
    }

    Ok(DanmuServerInfo {
        real_room_id,
        uid,
        buvid,
        token,
        ws_urls,
    })
}

/// Parse Bilibili JSON command into structured `LiveRoomEvent`.
pub fn parse_bilibili_command(room_id: u64, val: &serde_json::Value) -> Option<LiveRoomEvent> {
    let cmd = val["cmd"].as_str()?;
    // Handle `DANMU_MSG:4:0:2:2:2:0` variants as well as `DANMU_MSG`
    if cmd == "DANMU_MSG" || cmd.starts_with("DANMU_MSG:") {
        let info = val["info"].as_array()?;
        let text = info.get(1)?.as_str()?.to_string();
        let user_arr = info.get(2)?.as_array()?;
        let uid = user_arr
            .first()
            .and_then(|v| v.as_u64().or_else(|| v.as_str()?.parse().ok()))
            .map(|n| n.to_string())
            .unwrap_or_default();
        let name = user_arr
            .get(1)
            .and_then(|v| v.as_str())
            .unwrap_or("匿名观众")
            .to_string();
        let is_admin = user_arr.get(2).and_then(|v| v.as_u64()).unwrap_or(0) == 1;

        let medal = info.get(3).and_then(|v| v.as_array()).and_then(|arr| {
            if arr.len() >= 2 {
                let level = arr[0].as_u64().unwrap_or(0) as u32;
                let medal_name = arr[1].as_str().unwrap_or_default().to_string();
                if !medal_name.is_empty() {
                    Some(FanMedal {
                        name: medal_name,
                        level,
                    })
                } else {
                    None
                }
            } else {
                None
            }
        });

        let guard_level = info
            .get(7)
            .and_then(|v| v.as_u64())
            .unwrap_or(0) as u8;

        return Some(LiveRoomEvent::Danmaku(DanmakuMessage {
            room_id,
            text,
            user: LiveUser {
                uid,
                name,
                is_admin,
                guard_level,
                medal,
            },
            timestamp_ms: chrono::Utc::now().timestamp_millis(),
        }));
    }

    if cmd == "SEND_GIFT" {
        let data = &val["data"];
        let uid = data["uid"].as_u64().unwrap_or(0).to_string();
        let name = data["uname"].as_str().unwrap_or("观众").to_string();
        let gift_name = data["giftName"].as_str().unwrap_or("礼物").to_string();
        let num = data["num"].as_u64().unwrap_or(1) as u32;
        let total_coin = data["total_coin"].as_u64().unwrap_or(0);
        let coin_type = data["coin_type"].as_str().unwrap_or("silver");
        let is_paid = coin_type == "gold";
        let guard_level = data["guard_level"].as_u64().unwrap_or(0) as u8;

        return Some(LiveRoomEvent::Gift(GiftEvent {
            room_id,
            user: LiveUser {
                uid,
                name,
                is_admin: false,
                guard_level,
                medal: None,
            },
            gift_name,
            num,
            total_coin,
            is_paid,
            timestamp_ms: chrono::Utc::now().timestamp_millis(),
        }));
    }

    if cmd == "GUARD_BUY" {
        let data = &val["data"];
        let uid = data["uid"].as_u64().unwrap_or(0).to_string();
        let name = data["username"].as_str().unwrap_or("大航海").to_string();
        let guard_level = data["guard_level"].as_u64().unwrap_or(3) as u8;
        let gift_name = data["gift_name"].as_str().unwrap_or("舰长").to_string();

        return Some(LiveRoomEvent::GuardBuy(GuardEvent {
            room_id,
            user: LiveUser {
                uid,
                name,
                is_admin: false,
                guard_level,
                medal: None,
            },
            guard_level,
            gift_name,
            timestamp_ms: chrono::Utc::now().timestamp_millis(),
        }));
    }

    if cmd == "SUPER_CHAT_MESSAGE" {
        let data = &val["data"];
        let uid = data["uid"].as_u64().unwrap_or(0).to_string();
        let name = data["user_info"]["uname"]
            .as_str()
            .unwrap_or("SC观众")
            .to_string();
        let message = data["message"].as_str().unwrap_or_default().to_string();
        let price_cny = data["price"].as_u64().unwrap_or(0);
        let guard_level = data["user_info"]["guard_level"].as_u64().unwrap_or(0) as u8;

        return Some(LiveRoomEvent::SuperChat(SuperChatEvent {
            room_id,
            user: LiveUser {
                uid,
                name,
                is_admin: false,
                guard_level,
                medal: None,
            },
            message,
            price_cny,
            timestamp_ms: chrono::Utc::now().timestamp_millis(),
        }));
    }

    None
}

/// Spawn a resilient background task connecting to Bilibili live danmaku WSS with exponential backoff.
pub fn spawn_bilibili_room_task(
    target: BilibiliRoomTarget,
    tx: broadcast::Sender<LiveRoomEvent>,
    mut stop_rx: watch::Receiver<bool>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(10))
            .user_agent(BILI_UA)
            .build()
            .expect("build liveroom http client");
        let wbi = Arc::new(WbiSigner::new());
        let mut backoff_secs = 2u64;

        loop {
            if *stop_rx.borrow() {
                break;
            }

            let _ = tx.send(LiveRoomEvent::StatusChanged {
                slot_id: target.slot_id.clone(),
                room_id: target.room_id,
                state: ConnectionState::Connecting,
                message: Some("正在获取直播间弹幕服务器...".into()),
            });

            let info = match resolve_danmu_server(&client, &wbi, &target).await {
                Ok(i) => i,
                Err(err) => {
                    tracing::warn!(room_id = target.room_id, %err, "Failed to resolve danmu server");
                    let _ = tx.send(LiveRoomEvent::StatusChanged {
                        slot_id: target.slot_id.clone(),
                        room_id: target.room_id,
                        state: ConnectionState::Reconnecting,
                        message: Some(format!("连接失败，{backoff_secs}s 后重试: {err}")),
                    });
                    tokio::select! {
                        _ = tokio::time::sleep(Duration::from_secs(backoff_secs)) => {}
                        _ = stop_rx.changed() => break,
                    }
                    backoff_secs = (backoff_secs * 2).min(30);
                    continue;
                }
            };

            let ws_url = info.ws_urls[0].clone();
            let mut req = match ws_url.into_client_request() {
                Ok(r) => r,
                Err(e) => {
                    tracing::error!(%e, "Invalid WS URL");
                    break;
                }
            };
            req.headers_mut()
                .insert("User-Agent", BILI_UA.parse().unwrap());
            req.headers_mut()
                .insert("Origin", "https://live.bilibili.com".parse().unwrap());

            let ws_stream = match tokio_tungstenite::connect_async(req).await {
                Ok((stream, _)) => stream,
                Err(err) => {
                    tracing::warn!(room_id = info.real_room_id, %err, "WebSocket handshake failed");
                    let _ = tx.send(LiveRoomEvent::StatusChanged {
                        slot_id: target.slot_id.clone(),
                        room_id: target.room_id,
                        state: ConnectionState::Reconnecting,
                        message: Some(format!("WSS 握手失败，{backoff_secs}s 后重试")),
                    });
                    tokio::select! {
                        _ = tokio::time::sleep(Duration::from_secs(backoff_secs)) => {}
                        _ = stop_rx.changed() => break,
                    }
                    backoff_secs = (backoff_secs * 2).min(30);
                    continue;
                }
            };

            let (mut write, mut read) = ws_stream.split();
            let auth = AuthPayload {
                uid: info.uid,
                roomid: info.real_room_id,
                protover: 3,
                platform: "web".into(),
                client_type: 2,
                key: info.token,
                buvid: info.buvid,
            };

            if let Err(err) = write
                .send(Message::Binary(encode_auth_packet(&auth).into()))
                .await
            {
                tracing::warn!(%err, "Failed to send auth packet");
                continue;
            }

            backoff_secs = 2;
            let _ = tx.send(LiveRoomEvent::StatusChanged {
                slot_id: target.slot_id.clone(),
                room_id: info.real_room_id,
                state: ConnectionState::Connected,
                message: Some(format!("已连接直播间 {}", info.real_room_id)),
            });

            let mut hb_interval = tokio::time::interval(Duration::from_secs(30));
            let mut seq = 1u32;

            loop {
                tokio::select! {
                    _ = stop_rx.changed() => {
                        let _ = write.close().await;
                        let _ = tx.send(LiveRoomEvent::StatusChanged {
                            slot_id: target.slot_id.clone(),
                            room_id: target.room_id,
                            state: ConnectionState::Disconnected,
                            message: Some("已手动断开连接".into()),
                        });
                        return;
                    }
                    _ = hb_interval.tick() => {
                        seq = seq.wrapping_add(1);
                        if write.send(Message::Binary(encode_heartbeat_packet(seq).into())).await.is_err() {
                            break;
                        }
                    }
                    msg = read.next() => {
                        match msg {
                            Some(Ok(Message::Binary(bin))) => {
                                for pkt in decode_packets(&bin) {
                                    match pkt {
                                        DecodedPacket::JsonCommand(json) => {
                                            if let Some(ev) = parse_bilibili_command(info.real_room_id, &json) {
                                                let _ = tx.send(ev);
                                            }
                                        }
                                        DecodedPacket::AuthReply { code } => {
                                            tracing::debug!(room_id = info.real_room_id, code, "Auth reply received");
                                        }
                                        DecodedPacket::HeartbeatReply { popularity } => {
                                            tracing::trace!(room_id = info.real_room_id, popularity, "Heartbeat reply");
                                        }
                                    }
                                }
                            }
                            Some(Ok(Message::Close(_))) | None => {
                                break;
                            }
                            Some(Err(err)) => {
                                tracing::warn!(%err, "WebSocket stream error");
                                break;
                            }
                            _ => {}
                        }
                    }
                }
            }

            if *stop_rx.borrow() {
                break;
            }
            let _ = tx.send(LiveRoomEvent::StatusChanged {
                slot_id: target.slot_id.clone(),
                room_id: target.room_id,
                state: ConnectionState::Reconnecting,
                message: Some(format!("连接断开，{backoff_secs}s 后自动重连")),
            });
            tokio::select! {
                _ = tokio::time::sleep(Duration::from_secs(backoff_secs)) => {}
                _ = stop_rx.changed() => break,
            }
            backoff_secs = (backoff_secs * 2).min(30);
        }

        let _ = tx.send(LiveRoomEvent::StatusChanged {
            slot_id: target.slot_id.clone(),
            room_id: target.room_id,
            state: ConnectionState::Disconnected,
            message: None,
        });
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_danmaku_guard_and_medal() {
        let sample = serde_json::json!({
            "cmd": "DANMU_MSG",
            "info": [
                [],
                "点视频 BV1GJ411x7h7",
                [998877, "舰长小明", 1, 0, 0, 10000, 1, ""],
                [21, "萤火", "主播", 666],
                [],
                [],
                0,
                3
            ]
        });
        let ev = parse_bilibili_command(666, &sample).unwrap();
        match ev {
            LiveRoomEvent::Danmaku(dm) => {
                assert_eq!(dm.text, "点视频 BV1GJ411x7h7");
                assert_eq!(dm.user.uid, "998877");
                assert_eq!(dm.user.name, "舰长小明");
                assert!(dm.user.is_admin);
                assert_eq!(dm.user.guard_level, 3);
                assert_eq!(dm.user.medal.as_ref().unwrap().name, "萤火");
                assert_eq!(dm.user.medal.as_ref().unwrap().level, 21);
            }
            _ => panic!("expected danmaku"),
        }
    }
}
