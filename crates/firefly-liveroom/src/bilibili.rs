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
use std::sync::atomic::{AtomicU64, Ordering};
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
    anchor_uid: u64,
    uid: u64,
    is_logged_in: bool,
    buvid: String,
    token: String,
    ws_urls: Vec<String>,
}

fn extract_cookie_value(cookie: &str, key: &str) -> Option<String> {
    for part in cookie.split(';') {
        if let Some((k, v)) = part.trim().split_once('=') {
            if k.trim() == key {
                let val = v.trim();
                if !val.is_empty() {
                    return Some(val.to_string());
                }
            }
        }
    }
    None
}

fn merge_buvid_into_cookie(cookie: &str, b3: &str, b4: &str) -> String {
    let mut parts: Vec<String> = cookie
        .split(';')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect();
    if !b3.is_empty() && extract_cookie_value(cookie, "buvid3").is_none() {
        parts.push(format!("buvid3={b3}"));
    }
    if !b4.is_empty() && extract_cookie_value(cookie, "buvid4").is_none() {
        parts.push(format!("buvid4={b4}"));
    }
    parts.join("; ")
}

async fn fetch_spi_buvid(client: &reqwest::Client) -> Option<(String, String)> {
    let resp = client
        .get("https://api.bilibili.com/x/frontend/finger/spi")
        .header("Referer", "https://www.bilibili.com/")
        .send()
        .await
        .ok()?;
    let json: serde_json::Value = resp.json().await.ok()?;
    let b3 = json["data"]["b_3"].as_str().unwrap_or_default().trim().to_string();
    let b4 = json["data"]["b_4"].as_str().unwrap_or_default().trim().to_string();
    if b3.is_empty() {
        None
    } else {
        Some((b3, b4))
    }
}

async fn resolve_danmu_server(
    client: &reqwest::Client,
    wbi: &WbiSigner,
    target: &BilibiliRoomTarget,
) -> Result<DanmuServerInfo, String> {
    let raw_cookie = target.cookie.as_deref().unwrap_or("").trim();
    let uid = extract_cookie_value(raw_cookie, "DedeUserID")
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(0);
    let has_sessdata = extract_cookie_value(raw_cookie, "SESSDATA").is_some();
    let is_logged_in = uid > 0 && has_sessdata;

    // Bilibili live WSS requires a valid `buvid3` in BOTH `getDanmuInfo` Cookie and AuthPayload.buvid.
    // Without `buvid3`, anonymous connections suffer ~75% silent danmaku drops after 10s, and QR-login
    // cookies from passport.bilibili.com do not include `buvid3` by default.
    let (effective_cookie, buvid) = match extract_cookie_value(raw_cookie, "buvid3") {
        Some(existing) => (raw_cookie.to_string(), existing),
        None => match fetch_spi_buvid(client).await {
            Some((b3, b4)) => {
                let merged = merge_buvid_into_cookie(raw_cookie, &b3, &b4);
                (merged, b3)
            }
            None => {
                tracing::warn!(room_id = target.room_id, "Failed to fetch buvid3 from finger/spi");
                (raw_cookie.to_string(), String::new())
            }
        },
    };

    // 1. Resolve real room_id & anchor_uid (handles short room IDs like 102 -> real id)
    let room_init_url = format!(
        "https://api.live.bilibili.com/room/v1/Room/room_init?id={}",
        target.room_id
    );
    let mut init_req = client
        .get(&room_init_url)
        .header("Referer", "https://live.bilibili.com/");
    if !effective_cookie.is_empty() {
        init_req = init_req.header("Cookie", &effective_cookie);
    }
    let init_json: serde_json::Value = init_req
        .send()
        .await
        .map_err(|e| format!("room_init failed: {e}"))?
        .json()
        .await
        .map_err(|e| format!("room_init json failed: {e}"))?;

    if let Some(code) = init_json["code"].as_i64() {
        if code != 0 {
            let msg = init_json["message"]
                .as_str()
                .or_else(|| init_json["msg"].as_str())
                .unwrap_or("房间不存在或接口异常");
            return Err(format!("room_init 返回错误 ({code}): {msg}"));
        }
    }

    let real_room_id = init_json["data"]["room_id"]
        .as_u64()
        .unwrap_or(target.room_id);
    let anchor_uid = init_json["data"]["uid"].as_u64().unwrap_or(0);

    // 2. Fetch danmu host & token via WBI-signed getDanmuInfo
    let mut params = BTreeMap::new();
    params.insert("id".into(), real_room_id.to_string());
    params.insert("type".into(), "0".into());

    let query = wbi
        .sign_params(client, Some(&effective_cookie), &params)
        .await
        .unwrap_or_else(|_| format!("id={real_room_id}&type=0"));

    let info_url =
        format!("https://api.live.bilibili.com/xlive/web-room/v1/index/getDanmuInfo?{query}");
    let mut info_req = client
        .get(&info_url)
        .header("Referer", format!("https://live.bilibili.com/{real_room_id}"));
    if !effective_cookie.is_empty() {
        info_req = info_req.header("Cookie", &effective_cookie);
    }

    let resp = info_req
        .send()
        .await
        .map_err(|e| format!("getDanmuInfo 请求失败: {e}"))?;
    let json: serde_json::Value = resp
        .json()
        .await
        .map_err(|e| format!("getDanmuInfo JSON 解析失败: {e}"))?;

    let info_code = json["code"].as_i64().unwrap_or(-1);
    if info_code != 0 {
        let msg = json["message"].as_str().unwrap_or("风控拦截或接口错误");
        tracing::warn!(room_id = real_room_id, code = info_code, %msg, "getDanmuInfo returned non-zero code");
        return Err(format!("getDanmuInfo 返回错误 ({info_code}): {msg}"));
    }

    let token = json["data"]["token"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    if token.is_empty() {
        return Err("getDanmuInfo 未返回鉴权 token".into());
    }

    let mut ws_urls = Vec::new();
    if let Some(hosts) = json["data"]["host_list"].as_array() {
        for h in hosts {
            let host = h["host"].as_str().unwrap_or_default();
            let wss_port = h["wss_port"].as_u64().unwrap_or(443);
            if !host.is_empty() {
                ws_urls.push(format!("wss://{host}:{wss_port}/sub"));
            }
        }
    }

    if ws_urls.is_empty() {
        ws_urls.push("wss://broadcastlv.chat.bilibili.com:443/sub".into());
    }

    tracing::info!(
        room_id = real_room_id,
        anchor_uid,
        uid,
        is_logged_in,
        has_buvid = !buvid.is_empty(),
        hosts = ws_urls.len(),
        "Resolved Bilibili danmu server"
    );

    Ok(DanmuServerInfo {
        real_room_id,
        anchor_uid,
        uid,
        is_logged_in,
        buvid,
        token,
        ws_urls,
    })
}

/// Parse Bilibili JSON command into structured `LiveRoomEvent`.
pub fn parse_bilibili_command(room_id: u64, val: &serde_json::Value) -> Option<LiveRoomEvent> {
    parse_bilibili_command_with_anchor(room_id, 0, val)
}

/// Parse Bilibili JSON command with optional `anchor_uid` so the room owner is automatically recognized as admin.
pub fn parse_bilibili_command_with_anchor(
    room_id: u64,
    anchor_uid: u64,
    val: &serde_json::Value,
) -> Option<LiveRoomEvent> {
    let cmd = val["cmd"].as_str()?;

    if cmd == "LOG_IN_NOTICE" {
        let msg = val["data"]["notice_msg"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("为保护用户隐私，未登录无法查看他人昵称")
            .to_string();
        return Some(LiveRoomEvent::LoginNotice {
            slot_id: String::new(),
            room_id,
            message: msg,
        });
    }

    // Handle `DANMU_MSG:4:0:2:2:2:0` variants as well as `DANMU_MSG`
    if cmd == "DANMU_MSG" || cmd.starts_with("DANMU_MSG:") {
        let info = val["info"].as_array()?;
        let text = info.get(1)?.as_str()?.to_string();
        let user_arr = info.get(2)?.as_array()?;
        let extra_user = info
            .first()
            .and_then(|v| v.as_array())
            .and_then(|arr| arr.get(15))
            .and_then(|v| v.get("user"));

        let uid_num = user_arr
            .first()
            .and_then(|v| v.as_u64().or_else(|| v.as_str()?.parse().ok()))
            .filter(|&n| n > 0)
            .or_else(|| {
                extra_user
                    .and_then(|u| u.get("uid"))
                    .and_then(|v| v.as_u64().or_else(|| v.as_str()?.parse().ok()))
            })
            .unwrap_or(0);
        let uid = uid_num.to_string();

        let name = user_arr
            .get(1)
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .or_else(|| {
                extra_user
                    .and_then(|u| u.get("base"))
                    .and_then(|b| b.get("name"))
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.is_empty())
            })
            .unwrap_or("匿名观众")
            .to_string();

        let is_room_mod = user_arr.get(2).and_then(|v| v.as_u64()).unwrap_or(0) == 1;
        let is_anchor = anchor_uid > 0 && uid_num == anchor_uid;
        let is_admin = is_room_mod || is_anchor;

        let extra_medal = extra_user.and_then(|u| u.get("medal"));
        let parse_bool_or_u64 = |v: &serde_json::Value| -> Option<bool> {
            v.as_bool().or_else(|| v.as_u64().map(|n| n != 0))
        };

        let medal = info
            .get(3)
            .and_then(|v| v.as_array())
            .and_then(|arr| {
                if arr.len() >= 2 {
                    let level = arr[0].as_u64().unwrap_or(0) as u32;
                    let medal_name = arr[1].as_str().unwrap_or_default().to_string();
                    if !medal_name.is_empty() {
                        let medal_room_id = arr
                            .get(3)
                            .and_then(|v| v.as_u64())
                            .filter(|&n| n > 0)
                            .or_else(|| {
                                extra_medal
                                    .and_then(|m| m.get("room_id"))
                                    .and_then(|v| v.as_u64())
                                    .filter(|&n| n > 0)
                            });
                        let medal_anchor_uid = arr
                            .get(12)
                            .and_then(|v| v.as_u64())
                            .filter(|&n| n > 0)
                            .or_else(|| {
                                extra_medal
                                    .and_then(|m| m.get("ruid"))
                                    .and_then(|v| v.as_u64())
                                    .filter(|&n| n > 0)
                            });
                        let is_lighted = arr
                            .get(11)
                            .and_then(parse_bool_or_u64)
                            .or_else(|| {
                                extra_medal
                                    .and_then(|m| m.get("is_light"))
                                    .and_then(parse_bool_or_u64)
                            })
                            .unwrap_or(true);
                        let is_current_room = (room_id > 0 && medal_room_id == Some(room_id))
                            || (anchor_uid > 0 && medal_anchor_uid == Some(anchor_uid));
                        Some(FanMedal {
                            name: medal_name,
                            level,
                            is_lighted,
                            is_current_room,
                            room_id: medal_room_id,
                            anchor_uid: medal_anchor_uid,
                        })
                    } else {
                        None
                    }
                } else {
                    None
                }
            })
            .or_else(|| {
                let m = extra_medal?;
                let medal_name = m.get("name")?.as_str()?.to_string();
                let level = m.get("level").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
                if !medal_name.is_empty() {
                    let medal_room_id = m
                        .get("room_id")
                        .and_then(|v| v.as_u64())
                        .filter(|&n| n > 0);
                    let medal_anchor_uid = m
                        .get("ruid")
                        .and_then(|v| v.as_u64())
                        .filter(|&n| n > 0);
                    let is_lighted = m
                        .get("is_light")
                        .and_then(parse_bool_or_u64)
                        .unwrap_or(true);
                    let is_current_room = (room_id > 0 && medal_room_id == Some(room_id))
                        || (anchor_uid > 0 && medal_anchor_uid == Some(anchor_uid));
                    Some(FanMedal {
                        name: medal_name,
                        level,
                        is_lighted,
                        is_current_room,
                        room_id: medal_room_id,
                        anchor_uid: medal_anchor_uid,
                    })
                } else {
                    None
                }
            });

        let guard_level = info
            .get(7)
            .and_then(|v| v.as_u64())
            .filter(|&g| g > 0)
            .or_else(|| {
                extra_user
                    .and_then(|u| u.get("guard"))
                    .and_then(|g| g.get("level"))
                    .and_then(|v| v.as_u64())
            })
            .unwrap_or(0) as u8;

        return Some(LiveRoomEvent::Danmaku(DanmakuMessage {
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
            timestamp_ms: chrono::Utc::now().timestamp_millis(),
            sc_price_cny: None,
        }));
    }

    if cmd == "SEND_GIFT" {
        let data = &val["data"];
        let uid_num = data["uid"]
            .as_u64()
            .or_else(|| data["uid"].as_str().and_then(|s| s.parse::<u64>().ok()))
            .unwrap_or(0);
        let uid = uid_num.to_string();
        let name = data["uname"].as_str().unwrap_or("观众").to_string();
        let gift_name = data["giftName"].as_str().unwrap_or("礼物").to_string();
        let num = data["num"].as_u64().unwrap_or(1) as u32;
        let total_coin = data["total_coin"].as_u64().unwrap_or(0);
        let coin_type = data["coin_type"].as_str().unwrap_or("silver");
        let is_paid = coin_type == "gold";
        let guard_level = data["guard_level"].as_u64().unwrap_or(0) as u8;
        let is_anchor = anchor_uid > 0 && uid_num == anchor_uid;
        let medal_name = data["medal_info"]["medal_name"].as_str().unwrap_or_default();
        let medal_level = data["medal_info"]["medal_level"].as_u64().unwrap_or(0) as u32;
        let medal_room_id = data["medal_info"]["anchor_roomid"]
            .as_u64()
            .filter(|&n| n > 0);
        let medal_anchor_uid = data["medal_info"]["target_id"]
            .as_u64()
            .filter(|&n| n > 0);
        let is_lighted = data["medal_info"]["is_lighted"]
            .as_bool()
            .or_else(|| data["medal_info"]["is_lighted"].as_u64().map(|n| n != 0))
            .unwrap_or(true);
        let is_current_room = (room_id > 0 && medal_room_id == Some(room_id))
            || (anchor_uid > 0 && medal_anchor_uid == Some(anchor_uid));
        let medal = if !medal_name.is_empty() && medal_level > 0 {
            Some(FanMedal {
                name: medal_name.to_string(),
                level: medal_level,
                is_lighted,
                is_current_room,
                room_id: medal_room_id,
                anchor_uid: medal_anchor_uid,
            })
        } else {
            None
        };

        return Some(LiveRoomEvent::Gift(GiftEvent {
            room_id,
            user: LiveUser {
                uid,
                name,
                is_anchor,
                is_admin: is_anchor,
                guard_level,
                medal,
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
        let uid_num = data["uid"]
            .as_u64()
            .or_else(|| data["uid"].as_str().and_then(|s| s.parse::<u64>().ok()))
            .unwrap_or(0);
        let uid = uid_num.to_string();
        let name = data["username"].as_str().unwrap_or("大航海").to_string();
        let guard_level = data["guard_level"].as_u64().unwrap_or(3) as u8;
        let gift_name = data["gift_name"].as_str().unwrap_or("舰长").to_string();
        let is_anchor = anchor_uid > 0 && uid_num == anchor_uid;

        return Some(LiveRoomEvent::GuardBuy(GuardEvent {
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
            timestamp_ms: chrono::Utc::now().timestamp_millis(),
        }));
    }

    if cmd == "SUPER_CHAT_MESSAGE" {
        let data = &val["data"];
        let uid_num = data["uid"]
            .as_u64()
            .or_else(|| data["uid"].as_str().and_then(|s| s.parse::<u64>().ok()))
            .unwrap_or(0);
        let uid = data["uid"]
            .as_u64()
            .map(|n| n.to_string())
            .or_else(|| data["uid"].as_str().map(|s| s.to_string()))
            .unwrap_or_else(|| "0".to_string());
        let name = data["user_info"]["uname"]
            .as_str()
            .unwrap_or("SC观众")
            .to_string();
        let message = data["message"].as_str().unwrap_or_default().to_string();
        let price_cny = data["price"]
            .as_u64()
            .or_else(|| data["price"].as_f64().map(|v| v.round().max(0.0) as u64))
            .unwrap_or(0);
        let guard_level = data["user_info"]["guard_level"]
            .as_u64()
            .or_else(|| data["medal_info"]["guard_level"].as_u64())
            .unwrap_or(0) as u8;
        let is_anchor = anchor_uid > 0 && uid_num == anchor_uid;
        let is_admin = data["user_info"]["manager"].as_u64().unwrap_or(0) == 1 || is_anchor;
        let medal_name = data["medal_info"]["medal_name"].as_str().unwrap_or_default();
        let medal_level = data["medal_info"]["medal_level"].as_u64().unwrap_or(0) as u32;
        let medal_room_id = data["medal_info"]["anchor_roomid"]
            .as_u64()
            .filter(|&n| n > 0);
        let medal_anchor_uid = data["medal_info"]["target_id"]
            .as_u64()
            .filter(|&n| n > 0);
        let is_lighted = data["medal_info"]["is_lighted"]
            .as_bool()
            .or_else(|| data["medal_info"]["is_lighted"].as_u64().map(|n| n != 0))
            .unwrap_or(true);
        let is_current_room = (room_id > 0 && medal_room_id == Some(room_id))
            || (anchor_uid > 0 && medal_anchor_uid == Some(anchor_uid));
        let medal = if !medal_name.is_empty() && medal_level > 0 {
            Some(FanMedal {
                name: medal_name.to_string(),
                level: medal_level,
                is_lighted,
                is_current_room,
                room_id: medal_room_id,
                anchor_uid: medal_anchor_uid,
            })
        } else {
            None
        };

        return Some(LiveRoomEvent::SuperChat(SuperChatEvent {
            room_id,
            user: LiveUser {
                uid,
                name,
                is_anchor,
                is_admin,
                guard_level,
                medal,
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
    stop_rx: watch::Receiver<bool>,
) -> tokio::task::JoinHandle<()> {
    let slot_gen = Arc::new(AtomicU64::new(1));
    let shared_room_id = Arc::new(AtomicU64::new(target.room_id));
    spawn_bilibili_room_task_with_meta(target, tx, stop_rx, slot_gen, 1, shared_room_id)
}

pub(crate) fn spawn_bilibili_room_task_with_meta(
    target: BilibiliRoomTarget,
    tx: broadcast::Sender<LiveRoomEvent>,
    mut stop_rx: watch::Receiver<bool>,
    slot_gen: Arc<AtomicU64>,
    my_gen: u64,
    shared_room_id: Arc<AtomicU64>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(10))
            .user_agent(BILI_UA)
            .build()
            .expect("build liveroom http client");
        let wbi = Arc::new(WbiSigner::new());
        let mut backoff_secs = 2u64;
        let mut host_attempt = 0usize;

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
                target.room_id,
                ConnectionState::Connecting,
                Some("正在获取直播间弹幕服务器...".into()),
            );

            let resolve_res = tokio::select! {
                res = resolve_danmu_server(&client, &wbi, &target) => res,
                _ = stop_rx.changed() => break,
            };

            let info = match resolve_res {
                Ok(i) => i,
                Err(err) => {
                    tracing::warn!(room_id = target.room_id, %err, "Failed to resolve danmu server");
                    emit_status(
                        target.room_id,
                        ConnectionState::Reconnecting,
                        Some(format!("连接失败，{backoff_secs}s 后重试: {err}")),
                    );
                    tokio::select! {
                        _ = tokio::time::sleep(Duration::from_secs(backoff_secs)) => {}
                        _ = stop_rx.changed() => break,
                    }
                    backoff_secs = (backoff_secs * 2).min(30);
                    continue;
                }
            };
            shared_room_id.store(info.real_room_id, Ordering::Release);

            let ws_url = info.ws_urls[host_attempt % info.ws_urls.len()].clone();
            host_attempt = host_attempt.wrapping_add(1);
            let mut req = match ws_url.as_str().into_client_request() {
                Ok(r) => r,
                Err(e) => {
                    tracing::warn!(%ws_url, %e, "Invalid WS URL in host_list; retrying next host");
                    tokio::select! {
                        _ = tokio::time::sleep(Duration::from_secs(backoff_secs)) => {}
                        _ = stop_rx.changed() => break,
                    }
                    backoff_secs = (backoff_secs * 2).min(30);
                    continue;
                }
            };
            req.headers_mut()
                .insert("User-Agent", BILI_UA.parse().unwrap());
            req.headers_mut()
                .insert("Origin", "https://live.bilibili.com".parse().unwrap());

            let conn_res = tokio::select! {
                res = tokio_tungstenite::connect_async(req) => Some(res),
                _ = stop_rx.changed() => None,
            };
            let Some(ws_res) = conn_res else {
                break;
            };
            let ws_stream = match ws_res {
                Ok((stream, _)) => stream,
                Err(err) => {
                    tracing::warn!(room_id = info.real_room_id, %ws_url, %err, "WebSocket handshake failed");
                    emit_status(
                        target.room_id,
                        ConnectionState::Reconnecting,
                        Some(format!("WSS 握手失败，{backoff_secs}s 后切换节点重试")),
                    );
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
                emit_status(
                    info.real_room_id,
                    ConnectionState::Reconnecting,
                    Some(format!("发送鉴权包失败，{backoff_secs}s 后重试")),
                );
                tokio::select! {
                    _ = tokio::time::sleep(Duration::from_secs(backoff_secs)) => {}
                    _ = stop_rx.changed() => break,
                }
                backoff_secs = (backoff_secs * 2).min(30);
                continue;
            }

            let connected_msg = if info.is_logged_in {
                format!("已连接直播间 {}（已登录·完整弹幕）", info.real_room_id)
            } else {
                format!("已连接直播间 {}（未登录·30秒后昵称脱敏，建议扫码登录B站）", info.real_room_id)
            };

            // Start 30s heartbeat AFTER initial 30s (do not race AuthReply at t=0!)
            let mut hb_interval = tokio::time::interval_at(
                tokio::time::Instant::now() + Duration::from_secs(30),
                Duration::from_secs(30),
            );
            let mut seq = 1u32;
            let mut auth_confirmed = false;
            let mut login_notice_emitted = false;
            let mut last_rx = tokio::time::Instant::now();

            loop {
                tokio::select! {
                    _ = stop_rx.changed() => {
                        let _ = write.close().await;
                        emit_status(
                            target.room_id,
                            ConnectionState::Disconnected,
                            Some("已手动断开连接".into()),
                        );
                        return;
                    }
                    _ = hb_interval.tick() => {
                        if last_rx.elapsed() > Duration::from_secs(75) {
                            tracing::warn!(room_id = info.real_room_id, "WebSocket silent for >75s, reconnecting");
                            break;
                        }
                        seq = seq.wrapping_add(1);
                        if write.send(Message::Binary(encode_heartbeat_packet(seq).into())).await.is_err() {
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
                                            if let Some(ev) = parse_bilibili_command_with_anchor(
                                                info.real_room_id,
                                                info.anchor_uid,
                                                &json,
                                            ) {
                                                match ev {
                                                    LiveRoomEvent::LoginNotice { room_id, message, .. } => {
                                                        if !login_notice_emitted {
                                                            login_notice_emitted = true;
                                                            tracing::warn!(room_id, %message, "Bilibili LOG_IN_NOTICE received");
                                                            let _ = tx.send(LiveRoomEvent::LoginNotice {
                                                                slot_id: target.slot_id.clone(),
                                                                room_id,
                                                                message,
                                                            });
                                                            emit_status(
                                                                info.real_room_id,
                                                                ConnectionState::Connected,
                                                                Some(format!(
                                                                    "已连接直播间 {}（未登录·昵称/UID已脱敏，建议扫码登录B站）",
                                                                    info.real_room_id
                                                                )),
                                                            );
                                                        }
                                                    }
                                                    other => {
                                                        let _ = tx.send(other);
                                                    }
                                                }
                                            }
                                        }
                                        DecodedPacket::AuthReply { code } => {
                                            if code == 0 {
                                                if !auth_confirmed {
                                                    auth_confirmed = true;
                                                    backoff_secs = 2;
                                                    tracing::info!(room_id = info.real_room_id, %ws_url, is_logged_in = info.is_logged_in, "Bilibili WSS auth succeeded");
                                                    emit_status(
                                                        info.real_room_id,
                                                        ConnectionState::Connected,
                                                        Some(connected_msg.clone()),
                                                    );
                                                }
                                            } else {
                                                tracing::warn!(room_id = info.real_room_id, code, "Bilibili WSS auth rejected");
                                                emit_status(
                                                    info.real_room_id,
                                                    ConnectionState::Reconnecting,
                                                    Some(format!("直播间鉴权失败 (code={code})，正在重试")),
                                                );
                                                auth_failed = true;
                                                break;
                                            }
                                        }
                                        DecodedPacket::HeartbeatReply { popularity } => {
                                            tracing::trace!(room_id = info.real_room_id, popularity, "Heartbeat reply");
                                        }
                                    }
                                }
                                if auth_failed || !is_active_gen() {
                                    break;
                                }
                            }
                            Some(Ok(Message::Ping(payload))) => {
                                last_rx = tokio::time::Instant::now();
                                let _ = write.send(Message::Pong(payload)).await;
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

            if *stop_rx.borrow() || !is_active_gen() {
                break;
            }
            emit_status(
                target.room_id,
                ConnectionState::Reconnecting,
                Some(format!("连接断开，{backoff_secs}s 后自动重连")),
            );
            tokio::select! {
                _ = tokio::time::sleep(Duration::from_secs(backoff_secs)) => {}
                _ = stop_rx.changed() => break,
            }
            backoff_secs = (backoff_secs * 2).min(30);
        }

        emit_status(target.room_id, ConnectionState::Disconnected, None);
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

    #[test]
    fn recognizes_room_owner_as_admin_and_parses_login_notice() {
        let owner_dm = serde_json::json!({
            "cmd": "DANMU_MSG:4:0:2:2:2:0",
            "info": [
                [],
                "切歌",
                [406986743, "主播本人", 0, 0, 0, 10000, 1, ""],
                [],
                [],
                [],
                0,
                0
            ]
        });
        match parse_bilibili_command_with_anchor(22747736, 406986743, &owner_dm).unwrap() {
            LiveRoomEvent::Danmaku(dm) => {
                assert!(dm.user.is_anchor, "room owner should be recognized as anchor");
                assert!(dm.user.is_admin, "room owner should be recognized as admin");
                assert_eq!(dm.user.uid, "406986743");
            }
            other => panic!("expected danmaku, got {other:?}"),
        }

        // Lighted current-room medal vs unlit grey medal vs other streamer's medal
        let lighted_room_dm = serde_json::json!({
            "cmd": "DANMU_MSG",
            "info": [
                [],
                "点歌 晴天",
                [10001, "点亮粉", 0, 0, 0, 10000, 1, ""],
                [12, "萤火", "主播", 22747736, 0, "", 0, 0, 0, 0, 0, 1, 406986743],
                [], [], 0, 0
            ]
        });
        match parse_bilibili_command_with_anchor(22747736, 406986743, &lighted_room_dm).unwrap() {
            LiveRoomEvent::Danmaku(dm) => {
                let m = dm.user.medal.as_ref().unwrap();
                assert!(m.is_current_room);
                assert!(m.is_lighted);
                assert!(dm.user.has_lighted_fan_medal("", 0));
            }
            other => panic!("expected danmaku, got {other:?}"),
        }

        let grey_room_dm = serde_json::json!({
            "cmd": "DANMU_MSG",
            "info": [
                [],
                "点歌 晴天",
                [10002, "灰牌粉", 0, 0, 0, 10000, 1, ""],
                [12, "萤火", "主播", 22747736, 0, "", 0, 0, 0, 0, 0, 0, 406986743],
                [], [], 0, 0
            ]
        });
        match parse_bilibili_command_with_anchor(22747736, 406986743, &grey_room_dm).unwrap() {
            LiveRoomEvent::Danmaku(dm) => {
                let m = dm.user.medal.as_ref().unwrap();
                assert!(m.is_current_room);
                assert!(!m.is_lighted);
                assert!(!dm.user.has_lighted_fan_medal("", 0));
            }
            other => panic!("expected danmaku, got {other:?}"),
        }

        let other_room_dm = serde_json::json!({
            "cmd": "DANMU_MSG",
            "info": [
                [],
                "点歌 晴天",
                [10003, "别家粉", 0, 0, 0, 10000, 1, ""],
                [25, "别家牌子", "别的主播", 999999, 0, "", 0, 0, 0, 0, 0, 1, 888888],
                [], [], 0, 0
            ]
        });
        match parse_bilibili_command_with_anchor(22747736, 406986743, &other_room_dm).unwrap() {
            LiveRoomEvent::Danmaku(dm) => {
                let m = dm.user.medal.as_ref().unwrap();
                assert!(!m.is_current_room);
                assert!(m.is_lighted);
                assert!(!dm.user.has_lighted_fan_medal("", 0));
            }
            other => panic!("expected danmaku, got {other:?}"),
        }

        let notice = serde_json::json!({
            "cmd": "LOG_IN_NOTICE",
            "data": { "notice_msg": "为保护用户隐私，未登录无法查看他人昵称" }
        });
        match parse_bilibili_command(22747736, &notice).unwrap() {
            LiveRoomEvent::LoginNotice { room_id, message, .. } => {
                assert_eq!(room_id, 22747736);
                assert!(message.contains("未登录"));
            }
            other => panic!("expected LoginNotice, got {other:?}"),
        }

        let merged = merge_buvid_into_cookie("SESSDATA=abc; DedeUserID=123", "B3VAL", "B4VAL");
        assert!(merged.contains("SESSDATA=abc"));
        assert!(merged.contains("buvid3=B3VAL"));
        assert!(merged.contains("buvid4=B4VAL"));
        // Does not duplicate if buvid3 already exists
        let already = merge_buvid_into_cookie("buvid3=OLD; SESSDATA=abc", "NEW", "");
        assert_eq!(extract_cookie_value(&already, "buvid3").as_deref(), Some("OLD"));
    }
}
