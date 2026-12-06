use crate::error::{MiaosicError, Result};
use crate::lyric::{
    detect_lyric_lang_from_lines, parse_lrc_auto_lang, sanitize_translation_text,
    validate_roma_words, LyricLine, LyricWord, Lyrics,
};
use crate::{
    MediaInfo, MediaKind, MediaMeta, MediaProvider, MediaUrl, Picture, Playlist,
    ProviderAuthStatus, QrLoginPollResult, QrLoginSession, QrLoginStatus, Quality,
};
use async_trait::async_trait;
use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use flate2::read::ZlibDecoder;
use md5::{Digest, Md5};
use parking_lot::RwLock;
use regex::Regex;
use std::collections::{BTreeMap, HashMap};
use std::io::Read;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

const KUGOU_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

const APPID_STD: &str = "1005";
const CLIENTVER_STD: &str = "20489";
const SIGNKEY_STD: &str = "OIlwieks28dk2k092lksi2UIkp";

const APPID_LITE: &str = "3116";
const CLIENTVER_LITE: &str = "11440";
const SIGNKEY_LITE: &str = "LnT6xpN3khm36zse0QzvmgTZ3waWdRSA";
const WEB_SIGN_SALT: &str = "NVPh5oo715z5DIWAeQlhMDsWXXQV4hwt";

#[derive(Debug, Default, Clone, serde::Serialize, serde::Deserialize)]
struct KugouSession {
    token: String,
    userid: String,
    dfid: String,
}

pub struct KugouProvider {
    client: reqwest::Client,
    appid: &'static str,
    clientver: &'static str,
    signkey: &'static str,
    session: RwLock<KugouSession>,
}

fn hash_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^[0-9a-fA-F]{32}$").expect("valid kugou hash regex"))
}

fn gcid_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"gcid_(\w+)").expect("valid gcid regex"))
}

fn collection_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"collection_\d+_\d+_\d+_\d+").expect("valid coll regex"))
}

fn special_url_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"kugou\.com/(?:yy/special/single|plist/list)/(\d+)")
            .expect("valid kugou special url regex")
    })
}

fn special_query_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"kugou\.com/[^\s]*?[?&]specialid=(\d+)").expect("valid kugou specialid regex")
    })
}

fn kugou_html_special_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r#""(?:specialid|special_id)"\s*:\s*"?(\d+)"?"#)
            .expect("valid kugou html specialid regex")
    })
}

const KUGOU_KRC_KEY: [u8; 16] = [
    64, 71, 97, 119, 94, 50, 116, 71, 81, 54, 49, 45, 206, 210, 110, 105,
];

fn krc_line_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^\[(\d+),(\d+)\](.*)$").expect("valid krc line regex"))
}

fn krc_word_tag_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"<(-?\d+),(-?\d+),-?\d+>").expect("valid krc word regex"))
}

fn krc_offset_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)\[offset\s*:\s*([+-]?\d+)\s*\]").expect("valid krc offset regex"))
}

fn krc_word_strip_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"<-?\d+,-?\d+(?:,-?\d+)?>").expect("valid krc word strip regex"))
}

fn krc_language_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)\[language:([^\]]+)\]").expect("valid krc lang regex"))
}

/// Base64 payload cap for KRC `[language:...]` header (512 KiB) to prevent OOM on corrupt/malicious files.
const MAX_KRC_LANG_B64_BYTES: usize = 512 * 1024;

/// Decrypt Kugou KRC binary format (`krc1` magic + 16-byte XOR key + zlib deflate).
pub fn decode_krc_bytes(raw: &[u8]) -> Option<String> {
    if raw.len() <= 4 || &raw[..4] != b"krc1" {
        return None;
    }
    let xored: Vec<u8> = raw[4..]
        .iter()
        .enumerate()
        .map(|(i, &b)| b ^ KUGOU_KRC_KEY[i % KUGOU_KRC_KEY.len()])
        .collect();
    const MAX_KRC_DECOMPRESSED_BYTES: u64 = 4 * 1024 * 1024;
    let decoder = ZlibDecoder::new(xored.as_slice());
    let mut raw_out = Vec::new();
    decoder
        .take(MAX_KRC_DECOMPRESSED_BYTES + 1)
        .read_to_end(&mut raw_out)
        .ok()?;
    if (raw_out.len() as u64) > MAX_KRC_DECOMPRESSED_BYTES {
        return None;
    }
    Some(String::from_utf8_lossy(&raw_out).into_owned())
}

/// Parse decrypted Kugou KRC lyrics into aligned original (word-timed karaoke), Chinese translation (`type == 1`),
/// and word-level romanization (`type == 0`) tracks.
///
/// INVARIANT: `timed_idx` increments on EVERY matched `[start,dur]` line BEFORE any skip/filter
/// so `[language:]` tracks (`type == 1` and `type == 0`) never drift out of alignment.
pub fn parse_krc_lyrics(krc_text: &str) -> Vec<Lyrics> {
    let cleaned = krc_text.trim_start_matches('\u{FEFF}');
    let mut trans_rows: Vec<String> = Vec::new();
    let mut roma_rows: Vec<Vec<String>> = Vec::new();

    if let Some(cap) = krc_language_regex().captures(cleaned) {
        if let Some(b64) = cap.get(1).map(|m| m.as_str().trim()) {
            if b64.len() <= MAX_KRC_LANG_B64_BYTES {
                if let Ok(bytes) = BASE64.decode(b64) {
                    if let Ok(json) = serde_json::from_slice::<serde_json::Value>(&bytes) {
                        if let Some(arr) = json["content"].as_array() {
                            if let Some(entry) = arr.iter().find(|e| e["type"].as_i64() == Some(1))
                            {
                                if let Some(rows) = entry["lyricContent"].as_array() {
                                    for row in rows {
                                        let joined = row
                                            .as_array()
                                            .map(|parts| {
                                                parts
                                                    .iter()
                                                    .filter_map(|p| p.as_str())
                                                    .collect::<String>()
                                            })
                                            .unwrap_or_default();
                                        trans_rows.push(joined);
                                    }
                                }
                            }
                            if let Some(entry) = arr.iter().find(|e| e["type"].as_i64() == Some(0))
                            {
                                if let Some(rows) = entry["lyricContent"].as_array() {
                                    for row in rows {
                                        let frags: Vec<String> = row
                                            .as_array()
                                            .map(|parts| {
                                                parts
                                                    .iter()
                                                    .filter_map(|p| p.as_str().map(String::from))
                                                    .collect()
                                            })
                                            .unwrap_or_default();
                                        roma_rows.push(frags);
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    let line_re = krc_line_regex();
    let word_re = krc_word_tag_regex();
    let strip_re = krc_word_strip_regex();
    // Optional KRC [offset:±ms] header (positive offset shifts lyrics earlier per LRC/KRC convention)
    let offset_secs: f64 = krc_offset_regex()
        .captures(cleaned)
        .and_then(|c| c.get(1)?.as_str().parse::<f64>().ok())
        .filter(|ms| ms.is_finite())
        .map(|ms| (-ms / 1000.0).clamp(-3600.0, 3600.0))
        .unwrap_or(0.0);
    let mut primary_lines = Vec::new();
    let mut trans_lines = Vec::new();
    let mut roma_lines = Vec::new();
    let mut timed_idx = 0usize;

    for raw_line in cleaned.lines() {
        let trimmed = raw_line.trim();
        let Some(cap) = line_re.captures(trimmed) else {
            continue;
        };
        // CRITICAL: Every `[start,dur]` line occupies a slot in `[language:]` `lyricContent`,
        // even if the line has 0 words or empty text. Always claim `cur_idx` BEFORE any skip!
        let cur_idx = timed_idx;
        timed_idx += 1;

        let start_ms: u64 = cap
            .get(1)
            .and_then(|m| m.as_str().parse().ok())
            .unwrap_or(0);
        let dur_ms: u64 = cap
            .get(2)
            .and_then(|m| m.as_str().parse().ok())
            .unwrap_or(0);
        let time = ((start_ms as f64) / 1000.0 + offset_secs).max(0.0);
        let body = cap.get(3).map(|m| m.as_str()).unwrap_or_default();

        // Parse KRC word tags `<rel_offset_ms,dur_ms,0>text` (offset is RELATIVE to line start!)
        // Preserve per-tag index alignment with `roma_rows` even if an intermediate tag has empty text.
        let mut words = Vec::new();
        let mut word_tag_indices = Vec::new();
        let mut joined_words = String::new();
        let matches: Vec<_> = word_re.captures_iter(body).collect();
        for (idx, wcap) in matches.iter().enumerate() {
            let m0 = wcap.get(0).unwrap();
            let next_start = matches
                .get(idx + 1)
                .map(|nc| nc.get(0).unwrap().start())
                .unwrap_or(body.len());
            let seg = &body[m0.end()..next_start];
            if seg.is_empty() {
                continue;
            }
            let off_ms: i64 = wcap
                .get(1)
                .and_then(|m| m.as_str().parse().ok())
                .unwrap_or(0);
            let w_dur_ms: i64 = wcap
                .get(2)
                .and_then(|m| m.as_str().parse().ok())
                .unwrap_or(0);
            let word_start_ms = (start_ms as i128).saturating_add(off_ms as i128).max(0) as f64;
            let word_dur_secs = (w_dur_ms.max(0) as f64) / 1000.0;
            joined_words.push_str(seg);
            word_tag_indices.push(idx);
            words.push(LyricWord {
                start: (word_start_ms / 1000.0 + offset_secs).max(0.0),
                duration: word_dur_secs,
                text: seg.to_string(),
            });
        }

        let orig_text = if !joined_words.is_empty() {
            joined_words.trim().to_string()
        } else {
            strip_re.replace_all(body, "").trim().to_string()
        };

        if orig_text.is_empty() && words.is_empty() {
            continue;
        }

        let end_time = if dur_ms > 0 {
            Some((((start_ms.saturating_add(dur_ms)) as f64) / 1000.0 + offset_secs).max(time))
        } else {
            words.last().map(|w| w.start + w.duration)
        };

        // Build word-level roma when type=0 fragment count matches either non-empty words or total tags
        let mut line_roma_words = Vec::new();
        if let Some(frags) = roma_rows.get(cur_idx) {
            let roma_joined = frags.concat();
            let roma_trimmed = roma_joined.trim();
            if !words.is_empty() && frags.len() == words.len() {
                let paired: Vec<LyricWord> = words
                    .iter()
                    .zip(frags.iter())
                    .map(|(w, frag)| LyricWord {
                        start: w.start,
                        duration: w.duration,
                        text: frag.clone(),
                    })
                    .collect();
                line_roma_words = validate_roma_words(paired);
            } else if !words.is_empty() && frags.len() == matches.len() {
                let paired: Vec<LyricWord> = words
                    .iter()
                    .zip(word_tag_indices.iter())
                    .filter_map(|(w, &ti)| {
                        frags.get(ti).map(|frag| LyricWord {
                            start: w.start,
                            duration: w.duration,
                            text: frag.clone(),
                        })
                    })
                    .collect();
                line_roma_words = validate_roma_words(paired);
            }
            if !roma_trimmed.is_empty() && !sanitize_translation_text(roma_trimmed).is_empty() {
                roma_lines.push(LyricLine {
                    time,
                    end_time,
                    text: roma_trimmed.to_string(),
                    words: line_roma_words.clone(),
                    roma_words: line_roma_words.clone(),
                    furigana: Vec::new(),
                });
            }
        }

        primary_lines.push(LyricLine {
            time,
            end_time,
            text: orig_text,
            words,
            roma_words: line_roma_words,
            furigana: Vec::new(),
        });

        if let Some(raw_tr) = trans_rows.get(cur_idx) {
            let tr = sanitize_translation_text(raw_tr);
            if !tr.is_empty() {
                trans_lines.push(LyricLine::simple(time, tr));
            }
        }
    }

    if primary_lines.is_empty() {
        return Vec::new();
    }

    let sort_by_display = |lines: &mut Vec<LyricLine>| {
        lines.sort_by(|a, b| {
            a.display_start()
                .total_cmp(&b.display_start())
                .then_with(|| a.time.total_cmp(&b.time))
        });
    };
    sort_by_display(&mut primary_lines);
    sort_by_display(&mut trans_lines);
    sort_by_display(&mut roma_lines);

    let lang = detect_lyric_lang_from_lines(&primary_lines);

    let mut out = vec![Lyrics {
        lang,
        lines: primary_lines,
    }];
    if !trans_lines.is_empty() {
        out.push(Lyrics {
            lang: "trans".to_string(),
            lines: trans_lines,
        });
    }
    if !roma_lines.is_empty() {
        out.push(Lyrics {
            lang: "roma".to_string(),
            lines: roma_lines,
        });
    }
    out
}

fn md5_hex(input: &str) -> String {
    let mut h = Md5::new();
    h.update(input.as_bytes());
    hex::encode(h.finalize())
}

pub fn kugou_sign_key(appid: &str, hash: &str, mid: &str, userid: &str) -> String {
    md5_hex(&format!(
        "{hash}57ae12eb6890223e355ccfcb74edf70d{appid}{mid}{userid}"
    ))
}

pub fn signature_android_params(
    signkey: &str,
    params: &BTreeMap<String, String>,
    body: &str,
) -> String {
    let mut joined = String::new();
    for (k, v) in params {
        joined.push_str(k);
        joined.push('=');
        joined.push_str(v);
    }
    md5_hex(&format!("{signkey}{joined}{body}{signkey}"))
}

pub fn signature_web_params(params: &BTreeMap<String, String>) -> String {
    let mut joined = String::new();
    for (k, v) in params {
        joined.push_str(k);
        joined.push('=');
        joined.push_str(v);
    }
    md5_hex(&format!("{WEB_SIGN_SALT}{joined}{WEB_SIGN_SALT}")).to_uppercase()
}

impl Default for KugouProvider {
    fn default() -> Self {
        Self::new(false)
    }
}

impl KugouProvider {
    pub fn new(use_lite: bool) -> Self {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(10))
            .user_agent(KUGOU_UA)
            .build()
            .expect("build kugou reqwest client");
        Self {
            client,
            appid: if use_lite { APPID_LITE } else { APPID_STD },
            clientver: if use_lite { CLIENTVER_LITE } else { CLIENTVER_STD },
            signkey: if use_lite { SIGNKEY_LITE } else { SIGNKEY_STD },
            session: RwLock::new(KugouSession {
                token: String::new(),
                userid: String::new(),
                dfid: "-".into(),
            }),
        }
    }

    fn current_dfid(&self) -> String {
        let s = self.session.read();
        if s.dfid.is_empty() {
            "-".into()
        } else {
            s.dfid.clone()
        }
    }

    fn build_android_params(
        &self,
        mut params: BTreeMap<String, String>,
        body: &str,
    ) -> BTreeMap<String, String> {
        let (token, userid, dfid) = {
            let s = self.session.read();
            (
                s.token.clone(),
                if s.userid.is_empty() {
                    "0".to_string()
                } else {
                    s.userid.clone()
                },
                if s.dfid.is_empty() {
                    "-".to_string()
                } else {
                    s.dfid.clone()
                },
            )
        };
        let mid = md5_hex(&dfid);
        params.insert("token".into(), token);
        params.insert("userid".into(), userid);
        params.insert("appid".into(), self.appid.into());
        params.insert("clientver".into(), self.clientver.into());
        params.insert("dfid".into(), dfid);
        params.insert("mid".into(), mid.clone());
        params.insert("uuid".into(), mid);
        params.insert(
            "clienttime".into(),
            chrono::Utc::now().timestamp().to_string(),
        );
        let sig = signature_android_params(self.signkey, &params, body);
        params.insert("signature".into(), sig);
        params
    }

    fn map_quality_str(quality: Quality) -> &'static str {
        match quality {
            Quality::Standard | Quality::K128 => "128",
            Quality::Sq => "flac",
            Quality::Hq => "high",
            _ => "320",
        }
    }

    pub async fn fetch_media_url_with_quality_str(
        &self,
        hash: &str,
        quality_str: &str,
        mapped_quality: Quality,
    ) -> Result<Vec<MediaUrl>> {
        let dfid = self.current_dfid();
        let mid = md5_hex(&dfid);
        let now_ms = chrono::Utc::now().timestamp_millis().to_string();
        let (token, userid) = {
            let s = self.session.read();
            (s.token.clone(), s.userid.clone())
        };
        let uid_for_key = if userid.is_empty() { "0" } else { &userid };

        let mut params = BTreeMap::new();
        params.insert("album_audio_id".into(), "0".into());
        params.insert("appid".into(), self.appid.into());
        params.insert("clientver".into(), self.clientver.into());
        params.insert("clienttime".into(), now_ms.clone());
        params.insert("area_code".into(), "1".into());
        params.insert("hash".into(), hash.into());
        params.insert("vipType".into(), "0".into());
        params.insert("vipToken".into(), String::new());
        params.insert("behavior".into(), "play".into());
        params.insert("pid".into(), "2".into());
        params.insert("cmd".into(), "26".into());
        params.insert("pidversion".into(), "3001".into());
        params.insert("isFreePart".into(), "0".into());
        params.insert("album_id".into(), "0".into());
        params.insert("ssa_flag".into(), "is_fromtrack".into());
        params.insert("version".into(), "11709".into());
        params.insert("page_id".into(), "312258376".into());
        params.insert("quality".into(), quality_str.into());
        params.insert("ppage_id".into(), "463467626,350369493,788954147".into());
        params.insert("cdnBackup".into(), "1".into());
        params.insert("kcard".into(), "0".into());
        params.insert("ptype".into(), "0".into());
        params.insert("dfid".into(), dfid.clone());
        params.insert("mid".into(), mid.clone());
        params.insert("key".into(), kugou_sign_key(self.appid, hash, &mid, uid_for_key));
        if !token.is_empty() {
            params.insert("token".into(), token);
        }
        if !userid.is_empty() {
            params.insert("userid".into(), userid);
        }
        let sig = signature_android_params(self.signkey, &params, "");
        params.insert("signature".into(), sig);

        let query_pairs: Vec<(String, String)> = params.into_iter().collect();
        let json: serde_json::Value = self
            .client
            .get("https://gateway.kugou.com/v5/url")
            .header("x-router", "tracker.kugou.com")
            .header("dfid", dfid)
            .header("mid", mid)
            .header("clienttime", now_ms)
            .query(&query_pairs)
            .send()
            .await?
            .json()
            .await?;

        let mut urls = Vec::new();
        if let Some(arr) = json["url"].as_array() {
            for v in arr {
                if let Some(u) = v.as_str().filter(|s| !s.is_empty()) {
                    let mut headers = HashMap::new();
                    headers.insert("User-Agent".into(), KUGOU_UA.into());
                    urls.push(MediaUrl {
                        url: u.to_string(),
                        quality: mapped_quality,
                        stream_kind: MediaKind::Audio,
                        headers,
                        mime_type: if quality_str == "flac" {
                            Some("audio/flac".into())
                        } else {
                            Some("audio/mpeg".into())
                        },
                    });
                }
            }
        }
        if urls.is_empty() {
            return Err(MiaosicError::ExternalApi {
                provider: self.name().into(),
                message: "酷狗未返回可播链接（可能需要扫码登录酷狗账号或为 VIP 曲目）".into(),
            });
        }
        Ok(urls)
    }

    async fn resolve_collection_id(&self, identifier: &str) -> Result<String> {
        if identifier.starts_with("collection_") {
            return Ok(identifier.to_string());
        }
        let body = serde_json::to_string(&serde_json::json!({
            "data": [{ "id": identifier, "id_type": "1" }],
            "ret_info": 1
        }))?;
        let params: Vec<(String, String)> = self
            .build_android_params(BTreeMap::new(), &body)
            .into_iter()
            .collect();
        let json: serde_json::Value = self
            .client
            .post("https://t.kugou.com/v1/songlist/batch_decode")
            .query(&params)
            .header("Content-Type", "application/json")
            .body(body)
            .send()
            .await?
            .json()
            .await?;

        let coll = json["data"]["list"][0]["global_collection_id"]
            .as_str()
            .unwrap_or_default();
        if coll.is_empty() {
            return Err(MiaosicError::ExternalApi {
                provider: self.name().into(),
                message: "failed to decode Kugou gcid to collection id".into(),
            });
        }
        Ok(coll.to_string())
    }

    async fn fetch_playlist_title(&self, coll_id: &str) -> Option<String> {
        let body = serde_json::to_string(&serde_json::json!({
            "data": [{ "global_collection_id": coll_id }],
            "userid": "0",
            "token": ""
        }))
        .ok()?;
        let params: Vec<(String, String)> = self
            .build_android_params(BTreeMap::new(), &body)
            .into_iter()
            .collect();
        let json: serde_json::Value = self
            .client
            .post("https://gateway.kugou.com/v3/get_list_info")
            .header("x-router", "pubsongs.kugou.com")
            .header("Content-Type", "application/json")
            .query(&params)
            .body(body)
            .send()
            .await
            .ok()?
            .json()
            .await
            .ok()?;
        json["data"][0]["name"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string())
    }

    async fn fetch_special_playlist(&self, special_id: &str, meta: &MediaMeta) -> Result<Playlist> {
        let mut title = format!("酷狗歌单 {special_id}");
        if let Ok(resp) = self
            .client
            .get("http://mobilecdn.kugou.com/api/v3/special/info")
            .query(&[("specialid", special_id)])
            .send()
            .await
        {
            if let Ok(json) = resp.json::<serde_json::Value>().await {
                if let Some(name) = json["data"]["specialname"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                {
                    title = name.to_string();
                }
            }
        }

        let mut medias = Vec::new();
        for page in 1..=15usize {
            let page_str = page.to_string();
            let json: serde_json::Value = self
                .client
                .get("http://mobilecdn.kugou.com/api/v3/special/song")
                .query(&[
                    ("specialid", special_id),
                    ("page", page_str.as_str()),
                    ("pagesize", "100"),
                    ("plat", "0"),
                    ("version", "9108"),
                ])
                .send()
                .await?
                .json()
                .await?;

            let total = json["data"]["total"].as_u64().unwrap_or(0) as usize;
            let Some(list) = json["data"]["info"].as_array() else {
                break;
            };
            if list.is_empty() {
                break;
            }
            for s in list {
                let hash = s["hash"].as_str().unwrap_or_default();
                if hash.is_empty() {
                    continue;
                }
                let filename = s["filename"].as_str().unwrap_or_default();
                let (artist, song_title) = if let Some((a, t)) = filename.split_once(" - ") {
                    (a.trim().to_string(), t.trim().to_string())
                } else {
                    (String::new(), filename.trim().to_string())
                };
                let artists = if artist.is_empty() {
                    Vec::new()
                } else {
                    artist
                        .split('、')
                        .map(str::trim)
                        .filter(|p| !p.is_empty())
                        .map(|p| p.to_string())
                        .collect()
                };
                let cover = s["trans_param"]["union_cover"]
                    .as_str()
                    .unwrap_or_default()
                    .replace("{size}", "240");
                medias.push(MediaInfo {
                    title: if song_title.is_empty() {
                        s["remark"].as_str().unwrap_or_default().to_string()
                    } else {
                        song_title
                    },
                    artist,
                    artists,
                    album: s["album_name"].as_str().unwrap_or_default().to_string(),
                    cover: Picture::from_url(cover),
                    duration_secs: s["duration"].as_u64(),
                    media_kind: MediaKind::Audio,
                    meta: MediaMeta::new(self.name(), hash.to_lowercase()),
                });
            }
            if (total > 0 && medias.len() >= total) || list.len() < 100 {
                break;
            }
        }

        if medias.is_empty() {
            return Err(MiaosicError::ExternalApi {
                provider: self.name().into(),
                message: format!("未获取到酷狗歌单({special_id})曲目"),
            });
        }
        Ok(Playlist {
            title,
            medias,
            meta: meta.clone(),
        })
    }
}

#[async_trait]
impl MediaProvider for KugouProvider {
    fn name(&self) -> &'static str {
        "kugou"
    }

    fn display_name(&self) -> &'static str {
        "酷狗音乐"
    }

    fn qualities(&self) -> Vec<Quality> {
        vec![Quality::Standard, Quality::K128, Quality::K320, Quality::Sq]
    }

    async fn search(&self, keyword: &str, page: usize, size: usize) -> Result<Vec<MediaInfo>> {
        let json: serde_json::Value = self
            .client
            .get("http://mobilecdn.kugou.com/api/v3/search/song")
            .query(&[
                ("keyword", keyword),
                ("page", &page.max(1).to_string()),
                ("pagesize", &size.clamp(1, 30).to_string()),
            ])
            .send()
            .await?
            .json()
            .await?;

        if json["errcode"].as_i64().unwrap_or(-1) != 0 {
            return Err(MiaosicError::ExternalApi {
                provider: self.name().into(),
                message: json["error"]
                    .as_str()
                    .unwrap_or("search api error")
                    .to_string(),
            });
        }

        let mut results = Vec::new();
        if let Some(items) = json["data"]["info"].as_array() {
            for r in items {
                let hash = r["hash"].as_str().unwrap_or_default();
                if hash.is_empty() {
                    continue;
                }
                let artist = r["singername"].as_str().unwrap_or_default().to_string();
                let artists: Vec<String> = artist
                    .split('、')
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .collect();
                results.push(MediaInfo {
                    title: r["songname"].as_str().unwrap_or_default().to_string(),
                    artist,
                    artists,
                    album: r["album_name"].as_str().unwrap_or_default().to_string(),
                    cover: Picture::default(),
                    duration_secs: r["duration"].as_u64(),
                    media_kind: MediaKind::Audio,
                    meta: MediaMeta::new(self.name(), hash.to_lowercase()),
                });
            }
        }
        Ok(results)
    }

    fn match_media(&self, input: &str) -> Option<MediaMeta> {
        let trimmed = input.trim();
        if hash_regex().is_match(trimmed) {
            return Some(MediaMeta::new(self.name(), trimmed.to_lowercase()));
        }
        None
    }

    async fn get_media_info(&self, meta: &MediaMeta) -> Result<MediaInfo> {
        let body = serde_json::json!({
            "appid": self.appid,
            "area_code": 1,
            "behavior": "play",
            "clientver": self.clientver,
            "need_hash_offset": 1,
            "relate": 1,
            "support_verify": 1,
            "resource": [{
                "type": "audio",
                "page_id": 0,
                "hash": meta.identifier,
                "album_id": 0
            }],
            "qualities": ["128", "320", "flac", "high"]
        });

        let json: serde_json::Value = self
            .client
            .post("http://media.store.kugou.com/v2/get_res_privilege/lite")
            .header("x-router", "media.store.kugou.com")
            .json(&body)
            .send()
            .await?
            .json()
            .await?;

        let d0 = &json["data"][0];
        let raw_name = d0["name"].as_str().unwrap_or_default();
        if raw_name.is_empty() {
            return Err(MiaosicError::NotFound(meta.id()));
        }
        let singer = d0["singername"].as_str().unwrap_or_default();
        let title = raw_name
            .strip_prefix(&format!("{singer} - "))
            .unwrap_or(raw_name)
            .to_string();
        let artists: Vec<String> = singer
            .split('、')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        let img_tpl = d0["info"]["image"].as_str().unwrap_or_default();
        let img_size = d0["info"]["imgsize"][0]
            .as_i64()
            .map(|n| n.to_string())
            .or_else(|| d0["info"]["imgsize"][0].as_str().map(|s| s.to_string()))
            .unwrap_or_else(|| "400".into());
        let cover_url = img_tpl.replace("{size}", &img_size);
        let duration_secs = d0["info"]["duration"].as_u64().map(|ms| {
            if ms > 10_000 {
                ms / 1000
            } else {
                ms
            }
        });

        Ok(MediaInfo {
            title,
            artist: artists.join(", "),
            artists,
            album: d0["albumname"].as_str().unwrap_or_default().to_string(),
            cover: Picture::from_url(cover_url),
            duration_secs,
            media_kind: MediaKind::Audio,
            meta: meta.clone(),
        })
    }

    async fn get_media_urls(
        &self,
        meta: &MediaMeta,
        quality: Quality,
        _prefer_video: bool,
    ) -> Result<Vec<MediaUrl>> {
        let primary = Self::map_quality_str(quality);
        if let Ok(urls) = self
            .fetch_media_url_with_quality_str(&meta.identifier, primary, quality)
            .await
        {
            return Ok(urls);
        }
        if primary != "128" {
            return self
                .fetch_media_url_with_quality_str(&meta.identifier, "128", Quality::K128)
                .await;
        }
        Err(MiaosicError::ExternalApi {
            provider: self.name().into(),
            message: "酷狗获取直链失败（可能需要扫码登录或 VIP 权限）".into(),
        })
    }

    async fn get_media_lyrics(&self, meta: &MediaMeta) -> Result<Vec<Lyrics>> {
        let search: serde_json::Value = self
            .client
            .get("http://lyrics.kugou.com/search")
            .query(&[
                ("ver", "1"),
                ("man", "yes"),
                ("client", "pc"),
                ("keyword", ""),
                ("duration", ""),
                ("hash", &meta.identifier),
            ])
            .send()
            .await?
            .json()
            .await?;

        let first = match search["candidates"].as_array().and_then(|a| a.first()) {
            Some(c) => c,
            None => return Ok(Vec::new()),
        };
        let id = first["id"].as_str().unwrap_or_default();
        let accesskey = first["accesskey"].as_str().unwrap_or_default();
        if id.is_empty() || accesskey.is_empty() {
            return Ok(Vec::new());
        }

        // 1. Prefer KRC format which includes exact 1-to-1 bilingual Chinese translations ([language:...])
        if let Ok(resp) = self
            .client
            .get("http://lyrics.kugou.com/download")
            .query(&[
                ("ver", "1"),
                ("client", "pc"),
                ("fmt", "krc"),
                ("charset", "utf8"),
                ("id", id),
                ("accesskey", accesskey),
            ])
            .send()
            .await
        {
            if let Ok(dl) = resp.json::<serde_json::Value>().await {
                if let Some(content_b64) = dl["content"].as_str().filter(|s| !s.is_empty()) {
                    if let Ok(bytes) = BASE64.decode(content_b64) {
                        if let Some(krc_text) = decode_krc_bytes(&bytes) {
                            let parsed = parse_krc_lyrics(&krc_text);
                            if !parsed.is_empty() {
                                return Ok(parsed);
                            }
                        }
                    }
                }
            }
        }

        // 2. Fallback to plain LRC
        let dl: serde_json::Value = self
            .client
            .get("http://lyrics.kugou.com/download")
            .query(&[
                ("ver", "1"),
                ("client", "pc"),
                ("fmt", "lrc"),
                ("charset", "utf8"),
                ("id", id),
                ("accesskey", accesskey),
            ])
            .send()
            .await?
            .json()
            .await?;

        if let Some(content_b64) = dl["content"].as_str().filter(|s| !s.is_empty()) {
            if let Ok(bytes) = BASE64.decode(content_b64) {
                if let Ok(text) = String::from_utf8(bytes) {
                    let parsed = parse_lrc_auto_lang(&text);
                    if !parsed.lines.is_empty() {
                        return Ok(vec![parsed]);
                    }
                }
            }
        }
        Ok(Vec::new())
    }

    fn match_playlist(&self, input: &str) -> Option<MediaMeta> {
        if let Some(cap) = gcid_regex().captures(input) {
            return Some(MediaMeta::new(
                self.name(),
                format!("gcid_{}", cap.get(1)?.as_str()),
            ));
        }
        if let Some(m) = collection_regex().find(input) {
            return Some(MediaMeta::new(self.name(), m.as_str()));
        }
        if let Some(cap) = special_url_regex().captures(input) {
            return Some(MediaMeta::new(
                self.name(),
                format!("special_{}", cap.get(1)?.as_str()),
            ));
        }
        if let Some(cap) = special_query_regex().captures(input) {
            return Some(MediaMeta::new(
                self.name(),
                format!("special_{}", cap.get(1)?.as_str()),
            ));
        }
        None
    }

    async fn resolve_playlist(&self, input: &str) -> Result<Option<MediaMeta>> {
        if let Some(meta) = self.match_playlist(input) {
            return Ok(Some(meta));
        }
        let Some(url) = crate::extract_first_http_url(input) else {
            return Ok(None);
        };
        if !crate::url_host_matches(&url, &["kugou.com"]) {
            return Ok(None);
        }
        let resp = match self
            .client
            .get(&url)
            .header("Referer", "https://www.kugou.com/")
            .send()
            .await
        {
            Ok(r) => r,
            Err(_) => return Ok(None),
        };
        let final_url = resp.url().as_str().to_string();
        if let Some(meta) = self.match_playlist(&final_url) {
            return Ok(Some(meta));
        }
        if let Ok(html) = resp.text().await {
            if let Some(meta) = self.match_playlist(&html) {
                return Ok(Some(meta));
            }
            if let Some(cap) = kugou_html_special_regex().captures(&html) {
                if let Some(id) = cap.get(1) {
                    return Ok(Some(MediaMeta::new(
                        self.name(),
                        format!("special_{}", id.as_str()),
                    )));
                }
            }
        }
        Ok(None)
    }

    async fn get_playlist(&self, meta: &MediaMeta) -> Result<Playlist> {
        if let Some(special_id) = meta.identifier.strip_prefix("special_") {
            return self.fetch_special_playlist(special_id, meta).await;
        }

        let coll_id = self.resolve_collection_id(&meta.identifier).await?;
        let title = self
            .fetch_playlist_title(&coll_id)
            .await
            .unwrap_or_else(|| format!("酷狗歌单 {coll_id}"));

        let mut medias = Vec::new();
        for page in 0..15usize {
            let mut raw_params = BTreeMap::new();
            raw_params.insert("global_collection_id".into(), coll_id.clone());
            raw_params.insert("pagesize".into(), "100".into());
            raw_params.insert("plat".into(), "1".into());
            raw_params.insert("type".into(), "1".into());
            raw_params.insert("mode".into(), "1".into());
            raw_params.insert("area_code".into(), "1".into());
            raw_params.insert("begin_idx".into(), (page * 100).to_string());

            let signed: Vec<(String, String)> = self
                .build_android_params(raw_params, "")
                .into_iter()
                .collect();

            let json: serde_json::Value = self
                .client
                .get("https://gateway.kugou.com/pubsongs/v2/get_other_list_file_nofilt")
                .query(&signed)
                .send()
                .await?
                .json()
                .await?;

            if json["error_code"].as_i64().unwrap_or(-1) != 0 {
                break;
            }
            let total = json["data"]["count"]
                .as_u64()
                .or_else(|| json["data"]["count"].as_str().and_then(|s| s.parse().ok()))
                .unwrap_or(0) as usize;
            let Some(songs) = json["data"]["songs"].as_array() else {
                break;
            };
            if songs.is_empty() {
                break;
            }
            for s in songs {
                let hash = s["hash"].as_str().unwrap_or_default();
                if hash.is_empty() {
                    continue;
                }
                let artists: Vec<String> = s["singerinfo"]
                    .as_array()
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|x| x["name"].as_str())
                            .map(|x| x.to_string())
                            .collect()
                    })
                    .unwrap_or_default();
                let cover = s["cover"]
                    .as_str()
                    .unwrap_or_default()
                    .replace("{size}", "240");
                let raw_name = s["name"].as_str().unwrap_or_default();
                let clean_title = if let Some((_, song_part)) = raw_name.split_once(" - ") {
                    if !artists.is_empty() && !song_part.trim().is_empty() {
                        song_part.trim().to_string()
                    } else {
                        raw_name.to_string()
                    }
                } else {
                    raw_name.to_string()
                };
                medias.push(MediaInfo {
                    title: clean_title,
                    artist: artists.join(", "),
                    artists,
                    album: s["albuminfo"]["name"]
                        .as_str()
                        .unwrap_or_default()
                        .to_string(),
                    cover: Picture::from_url(cover),
                    duration_secs: s["timelen"].as_u64().map(|ms| ms / 1000),
                    media_kind: MediaKind::Audio,
                    meta: MediaMeta::new(self.name(), hash.to_lowercase()),
                });
            }
            if (total > 0 && (page + 1) * 100 >= total) || songs.len() < 100 {
                break;
            }
        }

        if medias.is_empty() {
            return Err(MiaosicError::ExternalApi {
                provider: self.name().into(),
                message: format!("未获取到酷狗歌单({coll_id})曲目，请检查链接或先扫码登录酷狗"),
            });
        }

        Ok(Playlist {
            title,
            medias,
            meta: meta.clone(),
        })
    }

    fn supports_qr_login(&self) -> bool {
        true
    }

    fn supports_cookie(&self) -> bool {
        true
    }

    async fn auth_status(&self) -> ProviderAuthStatus {
        let s = self.session.read().clone();
        let logged_in = !s.token.is_empty();
        ProviderAuthStatus {
            provider: self.name().into(),
            display_name: self.display_name().into(),
            supports_qr_login: true,
            qr_channels: vec!["default".into()],
            supports_cookie: true,
            supports_video: false,
            logged_in,
            nickname: if logged_in {
                Some(format!("UID {}", s.userid))
            } else {
                None
            },
        }
    }

    async fn qr_login_start(&self) -> Result<QrLoginSession> {
        let dfid = self.current_dfid();
        let mid = md5_hex(&dfid);
        let mut params = BTreeMap::new();
        params.insert("appid".into(), self.appid.into());
        params.insert("clientver".into(), self.clientver.into());
        params.insert(
            "clienttime".into(),
            chrono::Utc::now().timestamp_millis().to_string(),
        );
        params.insert("mid".into(), mid.clone());
        params.insert("uuid".into(), mid);
        params.insert("dfid".into(), dfid);
        params.insert("type".into(), "1".into());
        params.insert("plat".into(), "4".into());
        params.insert(
            "qrcode_txt".into(),
            format!(
                "https://h5.kugou.com/apps/loginQRCode/html/index.html?appid={}&",
                self.appid
            ),
        );
        params.insert("srcappid".into(), "2919".into());
        let sig = signature_web_params(&params);
        params.insert("signature".into(), sig);

        let query_pairs: Vec<(String, String)> = params.into_iter().collect();
        let json: serde_json::Value = self
            .client
            .get("http://login-user.kugou.com/v2/qrcode")
            .query(&query_pairs)
            .send()
            .await?
            .json()
            .await?;

        let key = json["data"]["qrcode"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        if key.is_empty() {
            return Err(MiaosicError::ExternalApi {
                provider: self.name().into(),
                message: "获取酷狗登录二维码失败".into(),
            });
        }
        Ok(QrLoginSession {
            provider: self.name().into(),
            url: format!("https://h5.kugou.com/apps/loginQRCode/html/index.html?qrcode={key}"),
            key,
            channel: None,
            image_data_url: None,
        })
    }

    async fn qr_login_poll(&self, session: &QrLoginSession) -> Result<QrLoginPollResult> {
        let dfid = self.current_dfid();
        let mid = md5_hex(&dfid);
        let mut params = BTreeMap::new();
        params.insert("appid".into(), self.appid.into());
        params.insert("clientver".into(), self.clientver.into());
        params.insert(
            "clienttime".into(),
            chrono::Utc::now().timestamp_millis().to_string(),
        );
        params.insert("mid".into(), mid.clone());
        params.insert("uuid".into(), mid);
        params.insert("dfid".into(), dfid);
        params.insert("plat".into(), "4".into());
        params.insert("qrcode".into(), session.key.clone());
        params.insert("srcappid".into(), "2919".into());
        let sig = signature_web_params(&params);
        params.insert("signature".into(), sig);

        let query_pairs: Vec<(String, String)> = params.into_iter().collect();
        let json: serde_json::Value = self
            .client
            .get("http://login-user.kugou.com/v2/get_userinfo_qrcode")
            .query(&query_pairs)
            .send()
            .await?
            .json()
            .await?;

        match json["data"]["status"].as_i64().unwrap_or(0) {
            4 => {
                let token = json["data"]["token"].as_str().unwrap_or_default().to_string();
                let userid = json["data"]["userid"]
                    .as_i64()
                    .map(|n| n.to_string())
                    .or_else(|| json["data"]["userid"].as_str().map(|s| s.to_string()))
                    .unwrap_or_default();
                let nickname = json["data"]["nickname"].as_str().map(|s| s.to_string());
                {
                    let mut sess = self.session.write();
                    sess.token = token;
                    sess.userid = userid;
                }
                Ok(QrLoginPollResult {
                    status: QrLoginStatus::Success,
                    message: "酷狗扫码登录成功".into(),
                    nickname,
                })
            }
            2 => Ok(QrLoginPollResult {
                status: QrLoginStatus::Scanned,
                message: "已扫码，请在酷狗 App 确认".into(),
                nickname: None,
            }),
            0 => Ok(QrLoginPollResult {
                status: QrLoginStatus::Expired,
                message: "二维码已过期".into(),
                nickname: None,
            }),
            _ => Ok(QrLoginPollResult {
                status: QrLoginStatus::Pending,
                message: "等待扫码".into(),
                nickname: None,
            }),
        }
    }

    async fn set_cookie(&self, cookie: &str) -> Result<()> {
        let mut sess = self.session.write();
        sess.token.clear();
        sess.userid.clear();
        for part in cookie.split(';') {
            if let Some((k, v)) = part.trim().split_once('=') {
                match k.trim() {
                    "token" => sess.token = v.trim().to_string(),
                    "userid" => sess.userid = v.trim().to_string(),
                    "dfid" => sess.dfid = v.trim().to_string(),
                    _ => {}
                }
            }
        }
        Ok(())
    }

    async fn logout(&self) -> Result<()> {
        let mut sess = self.session.write();
        sess.token.clear();
        sess.userid.clear();
        Ok(())
    }

    fn save_session(&self) -> Option<String> {
        let s = self.session.read();
        if s.token.is_empty() {
            return None;
        }
        serde_json::to_string(&*s).ok()
    }

    fn restore_session(&self, session: &str) -> Result<()> {
        if let Ok(parsed) = serde_json::from_str::<KugouSession>(session) {
            *self.session.write() = parsed;
            return Ok(());
        }
        let mut sess = self.session.write();
        for part in session.split(';') {
            if let Some((k, v)) = part.trim().split_once('=') {
                match k.trim() {
                    "token" => sess.token = v.trim().to_string(),
                    "userid" => sess.userid = v.trim().to_string(),
                    "dfid" => sess.dfid = v.trim().to_string(),
                    _ => {}
                }
            }
        }
        Ok(())
    }
}

/// Kugou Instrumental / Accompaniment provider (`kugou-instr`), ideal for VTuber / singer live rooms (`点伴奏`).
pub struct KugouInstrumentalProvider {
    inner: Arc<KugouProvider>,
}

impl KugouInstrumentalProvider {
    pub fn new(inner: Arc<KugouProvider>) -> Self {
        Self { inner }
    }
}

#[async_trait]
impl MediaProvider for KugouInstrumentalProvider {
    fn name(&self) -> &'static str {
        "kugou-instr"
    }

    fn display_name(&self) -> &'static str {
        "酷狗伴奏"
    }

    fn qualities(&self) -> Vec<Quality> {
        vec![Quality::Standard]
    }

    async fn auth_status(&self) -> ProviderAuthStatus {
        let mut st = self.inner.auth_status().await;
        st.provider = self.name().into();
        st.display_name = self.display_name().into();
        st.supports_qr_login = false;
        st.qr_channels = Vec::new();
        st.supports_cookie = false;
        st
    }

    async fn search(&self, keyword: &str, page: usize, size: usize) -> Result<Vec<MediaInfo>> {
        let mut list = self.inner.search(keyword, page, size).await?;
        for item in &mut list {
            item.meta.provider = self.name().into();
        }
        Ok(list)
    }

    fn match_media(&self, input: &str) -> Option<MediaMeta> {
        let mut m = self.inner.match_media(input)?;
        m.provider = self.name().into();
        Some(m)
    }

    async fn get_media_info(&self, meta: &MediaMeta) -> Result<MediaInfo> {
        let mut info = self.inner.get_media_info(meta).await?;
        info.meta.provider = self.name().into();
        Ok(info)
    }

    async fn get_media_urls(
        &self,
        meta: &MediaMeta,
        _quality: Quality,
        _prefer_video: bool,
    ) -> Result<Vec<MediaUrl>> {
        self.inner
            .fetch_media_url_with_quality_str(&meta.identifier, "magic_acappella", Quality::Standard)
            .await
    }

    async fn get_media_lyrics(&self, meta: &MediaMeta) -> Result<Vec<Lyrics>> {
        self.inner.get_media_lyrics(meta).await
    }

    fn match_playlist(&self, input: &str) -> Option<MediaMeta> {
        let mut m = self.inner.match_playlist(input)?;
        m.provider = self.name().into();
        Some(m)
    }

    async fn get_playlist(&self, meta: &MediaMeta) -> Result<Playlist> {
        let mut pl = self.inner.get_playlist(meta).await?;
        pl.meta.provider = self.name().into();
        for item in &mut pl.medias {
            item.meta.provider = self.name().into();
        }
        Ok(pl)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kugou_signatures_and_matching_work() {
        let k = KugouProvider::new(false);
        let hash = "c79c062ff4b362ac253031c6e577e722";
        assert_eq!(k.match_media(hash).unwrap().identifier, hash);
        assert_eq!(
            k.match_playlist("https://www.kugou.com/yy/special/single/gcid_3z21abc.html")
                .unwrap()
                .identifier,
            "gcid_3z21abc"
        );
        assert_eq!(
            k.match_playlist("collection_3_600319512_2_0")
                .unwrap()
                .identifier,
            "collection_3_600319512_2_0"
        );
        assert_eq!(
            k.match_playlist("https://www.kugou.com/yy/special/single/9277467.html")
                .unwrap()
                .identifier,
            "special_9277467"
        );
        assert_eq!(
            k.match_playlist("https://m.kugou.com/plist/list/9277467")
                .unwrap()
                .identifier,
            "special_9277467"
        );
        assert_eq!(
            k.match_playlist("https://m.kugou.com/share/zlist.html?specialid=9277467")
                .unwrap()
                .identifier,
            "special_9277467"
        );

        let key = kugou_sign_key("1005", hash, "mid123", "0");
        assert_eq!(key.len(), 32);

        let mut p = BTreeMap::new();
        p.insert("appid".into(), "1005".into());
        p.insert("plat".into(), "4".into());
        let web_sig = signature_web_params(&p);
        assert_eq!(web_sig.len(), 32);
        assert!(web_sig.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit()));
    }

    #[test]
    fn decodes_kugou_krc_with_bilingual_translation() {
        use flate2::{write::ZlibEncoder, Compression};
        use std::io::Write;

        let lang_json = serde_json::json!({
            "content": [
                { "type": 1, "lyricContent": [[" "], ["要是这是场梦"], ["该有多好"]] }
            ]
        });
        let lang_b64 = BASE64.encode(lang_json.to_string());
        let plain = format!(
            "[language:{lang_b64}]\n[0,500]<0,200,0>作<200,200,0>词\n[1134,1246]<0,328,0>夢<328,272,0>な<600,168,0>ら<768,312,0>ば\n[2380,4002]<0,304,0>ど<304,352,0>れ<656,168,0>ほ<824,448,0>ど\n"
        );
        let mut enc = ZlibEncoder::new(Vec::new(), Compression::default());
        enc.write_all(plain.as_bytes()).unwrap();
        let compressed = enc.finish().unwrap();
        let mut raw = b"krc1".to_vec();
        for (i, &b) in compressed.iter().enumerate() {
            raw.push(b ^ KUGOU_KRC_KEY[i % KUGOU_KRC_KEY.len()]);
        }

        let decoded = decode_krc_bytes(&raw).expect("krc decode");
        let tracks = parse_krc_lyrics(&decoded);
        assert_eq!(tracks.len(), 2);
        assert_eq!(tracks[0].lang, "ja");
        assert_eq!(tracks[0].lines[1].text, "夢ならば");
        assert!((tracks[0].lines[1].time - 1.134).abs() < 1e-4);
        assert_eq!(tracks[1].lang, "trans");
        assert_eq!(tracks[1].lines[0].text, "要是这是场梦");
        assert!((tracks[1].lines[0].time - 1.134).abs() < 1e-4);
        assert_eq!(tracks[1].lines[1].text, "该有多好");
    }

    #[test]
    fn krc_parses_word_timings_and_type0_roma_without_drift_on_empty_lines() {
        let lang_json = serde_json::json!({
            "content": [
                { "type": 1, "lyricContent": [[" "], ["要是这是场梦"], ["该有多好"]] },
                { "type": 0, "lyricContent": [[""], ["yu me ", "na ", "ra ", "ba"], ["do ", "re ", "ho ", "do"]] }
            ]
        });
        let lang_b64 = BASE64.encode(lang_json.to_string());
        // Line 0 is an empty [500,200] spacer line; timed_idx MUST still increment before skipping it!
        let plain = format!(
            "[language:{lang_b64}]\n[500,200]\n[1134,1246]<0,328,0>夢<328,272,0>な<600,168,0>ら<768,312,0>ば\n[2380,4002]<0,304,0>ど<304,352,0>れ<656,168,0>ほ<824,448,0>ど\n"
        );
        let tracks = parse_krc_lyrics(&plain);
        assert_eq!(tracks.len(), 3, "expected primary + trans + roma");
        let primary = &tracks[0];
        let trans = &tracks[1];
        let roma = &tracks[2];

        assert_eq!(primary.lang, "ja");
        assert_eq!(primary.lines.len(), 2);
        assert_eq!(primary.lines[0].text, "夢ならば");
        // Verify relative offset converted to absolute seconds (1134 + 328 = 1462ms)
        assert_eq!(primary.lines[0].words.len(), 4);
        assert!((primary.lines[0].words[1].start - 1.462).abs() < 1e-4);
        assert!((primary.lines[0].words[1].duration - 0.272).abs() < 1e-4);
        assert!((primary.lines[0].end_time.unwrap() - 2.380).abs() < 1e-4);

        // Verify type=0 word-level roma aligned without drift despite skipped empty line 0!
        assert_eq!(primary.lines[0].roma_words.len(), 4);
        assert_eq!(primary.lines[0].roma_words[0].text, "yu me ");
        assert!((primary.lines[0].roma_words[1].start - 1.462).abs() < 1e-4);
        assert_eq!(primary.lines[1].roma_words[3].text, "do");

        assert_eq!(trans.lines[0].text, "要是这是场梦");
        assert_eq!(trans.lines[1].text, "该有多好");
        assert_eq!(roma.lang, "roma");
        assert_eq!(roma.lines[0].text, "yu me na ra ba");
        assert_eq!(roma.lines[1].text, "do re ho do");

        // Verify >512KiB [language:] tag is rejected safely without OOM while primary lyrics still parse
        let huge = "A".repeat(MAX_KRC_LANG_B64_BYTES + 64);
        let huge_krc = format!("[language:{huge}]\n[1000,1000]<0,500,0>夢<500,500,0>よ\n");
        let safe_tracks = parse_krc_lyrics(&huge_krc);
        assert_eq!(safe_tracks.len(), 1);
        assert_eq!(safe_tracks[0].lines[0].words.len(), 2);

        // KRC with [offset:500] and negative word tag must parse cleanly without overflow or dropping words
        let offset_krc = "[offset:500]\n[5000,1000]<-50,250,0>早<200,300,0>安\n[2000,1000]<0,400,0>前奏\n";
        let off_tracks = parse_krc_lyrics(offset_krc);
        assert_eq!(off_tracks.len(), 1);
        assert_eq!(off_tracks[0].lines.len(), 2);
        // Sorted chronologically: 2000ms - 500ms = 1.5s comes before 5000ms - 500ms = 4.5s!
        assert!((off_tracks[0].lines[0].time - 1.5).abs() < 1e-4);
        assert!((off_tracks[0].lines[1].time - 4.5).abs() < 1e-4);
        assert_eq!(off_tracks[0].lines[1].words.len(), 2);
    }
}
