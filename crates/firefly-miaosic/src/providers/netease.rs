use crate::error::{MiaosicError, Result};
use crate::lyric::{
    detect_lyric_lang_from_lines, fill_cantonese_roma_words, parse_lrc, parse_lrc_auto_lang,
    parse_trans_lrc, validate_roma_words, LyricLine, LyricWord, Lyrics,
};
use crate::{
    MediaInfo, MediaKind, MediaMeta, MediaProvider, MediaUrl, Picture, Playlist,
    ProviderAuthStatus, QrLoginPollResult, QrLoginSession, QrLoginStatus, Quality,
};
use aes::cipher::{block_padding::Pkcs7, BlockEncryptMut, KeyIvInit};
use async_trait::async_trait;
use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use num_bigint::BigUint;
use parking_lot::RwLock;
use rand::Rng;
use regex::Regex;
use std::collections::HashMap;
use std::sync::OnceLock;
use std::time::Duration;

type Aes128CbcEnc = cbc::Encryptor<aes::Aes128>;

const WEAPI_PRESET_KEY: &[u8; 16] = b"0CoJUm6Qyw8W8jud";
const WEAPI_IV: &[u8; 16] = b"0102030405060708";
const WEAPI_MODULUS_HEX: &str = "00e0b509f6259df8642dbc35662901477df22677ec152b5ff68ace615bb7b725152b3ab17a876aea8a5aa76d2e417629ec4ee341f56135fccf695280104e0312ecbda92557c93870114af6c9d05c4f7f0c3685b7a46bee255932575cce10b424d813cfe4875d3e82047b97ddef52741d546b8e289dc6935b3ece0462db0a22b8e7";
const WEAPI_PUBKEY_EXP: u32 = 0x10001;
const BASE62_CHARS: &[u8] = b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
const NETEASE_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

#[derive(Debug, Default, Clone, serde::Serialize, serde::Deserialize)]
struct NeteaseSession {
    music_u: String,
    csrf: String,
    device_id: String,
}

pub struct NeteaseProvider {
    client: reqwest::Client,
    session: RwLock<NeteaseSession>,
}

fn yrc_line_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^\[(\d+),(\d+)\](.*)$").expect("valid yrc line regex"))
}

fn yrc_word_tag_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\((\d+),(\d+),\d+\)").expect("valid yrc word tag regex"))
}

/// Parse NetEase YRC word-level karaoke lyrics (`[line_start,line_dur](w_start,w_dur,0)word`).
/// Automatically skips JSON credit metadata headers (`{"t":...}`) and preserves absolute word timings.
pub fn parse_yrc_lyrics(raw: &str) -> Vec<LyricLine> {
    let cleaned = raw.trim_start_matches('\u{FEFF}');
    let line_re = yrc_line_regex();
    let word_re = yrc_word_tag_regex();
    let mut lines = Vec::new();

    for raw_line in cleaned.lines() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() {
            continue;
        }
        // NetEase YRC prefixes song credits as JSON lines: `{"t":0,"c":[{"tx":"作词: "},...]}`
        if trimmed.starts_with('{') && trimmed.ends_with('}') {
            continue;
        }
        let Some(cap) = line_re.captures(trimmed) else {
            continue;
        };
        let line_start_ms: u64 = cap
            .get(1)
            .and_then(|m| m.as_str().parse().ok())
            .unwrap_or(0);
        let line_dur_ms: u64 = cap
            .get(2)
            .and_then(|m| m.as_str().parse().ok())
            .unwrap_or(0);
        let body = cap.get(3).map(|m| m.as_str()).unwrap_or_default();

        let time = (line_start_ms as f64) / 1000.0;
        let end_time = if line_dur_ms > 0 {
            Some(((line_start_ms.saturating_add(line_dur_ms)) as f64) / 1000.0)
        } else {
            None
        };

        let mut words = Vec::new();
        let mut full_text = String::new();
        let matches: Vec<_> = word_re.captures_iter(body).collect();

        if !matches.is_empty() {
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
                let w_start_ms: u64 = wcap
                    .get(1)
                    .and_then(|m| m.as_str().parse().ok())
                    .unwrap_or(line_start_ms);
                let w_dur_ms: u64 = wcap
                    .get(2)
                    .and_then(|m| m.as_str().parse().ok())
                    .unwrap_or(0);
                full_text.push_str(seg);
                words.push(LyricWord {
                    start: (w_start_ms as f64) / 1000.0,
                    duration: (w_dur_ms as f64) / 1000.0,
                    text: seg.to_string(),
                });
            }
        } else {
            full_text.push_str(body);
        }

        let clean_text = full_text.trim().to_string();
        let final_end = end_time.or_else(|| words.last().map(|w| w.start + w.duration));
        lines.push(LyricLine {
            time,
            end_time: final_end,
            text: clean_text,
            words,
            roma_words: Vec::new(),
            furigana: Vec::new(),
        });
    }

    lines.sort_by(|a, b| {
        a.display_start()
            .total_cmp(&b.display_start())
            .then_with(|| a.time.total_cmp(&b.time))
    });
    lines
}

fn attach_netease_roma_words(primary: &mut Lyrics, roma: &Lyrics) {
    if roma.has_word_timings() {
        const MAX_TOL: f64 = 0.50;
        let times: Vec<f64> = primary.lines.iter().map(|l| l.time).collect();
        let total = times.len();
        for (idx, line) in primary.lines.iter_mut().enumerate() {
            if !line.roma_words.is_empty() || line.text.trim().is_empty() {
                continue;
            }
            let now_t = times[idx];
            let prev_tol = if idx > 0 {
                ((now_t - times[idx - 1]).max(0.0) * 0.45).min(MAX_TOL)
            } else {
                MAX_TOL
            };
            let next_tol = if idx + 1 < total {
                ((times[idx + 1] - now_t).max(0.0) * 0.45).min(MAX_TOL)
            } else {
                MAX_TOL
            };
            let min_t = now_t - prev_tol;
            let max_t = now_t + next_tol;
            let start = roma.lines.partition_point(|l| l.time < min_t);
            let mut best: Option<(f64, &LyricLine)> = None;
            for cand in &roma.lines[start..] {
                if cand.time > max_t {
                    break;
                }
                if cand.words.is_empty() || cand.text.trim().is_empty() {
                    continue;
                }
                let dist = (cand.time - now_t).abs();
                if best.map(|(bd, _)| dist < bd).unwrap_or(true) {
                    best = Some((dist, cand));
                }
            }
            if let Some((_, rl)) = best {
                let validated = validate_roma_words(rl.words.clone());
                if !validated.is_empty() {
                    line.roma_words = validated;
                }
            }
        }
    }
    // Synthesize 1-to-1 Cantonese word-level roma for pure-Han lines when roma is line-level
    fill_cantonese_roma_words(&mut primary.lines, roma);
}

fn id_num_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^(?:wy)?(\d+)$").expect("valid netease id regex"))
}

fn song_url_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"music\.163\.com/.*song[^#\s]*?[?&]id=(\d+)").expect("valid url regex")
    })
}

fn playlist_url_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"music\.163\.com/.*(?:playlist|toplist)(?:/(\d+)|[^#\s]*?[?&]id=(\d+))")
            .expect("valid playlist url regex")
    })
}

fn daily_recommend_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)(?:music\.163\.com/.*discover/recommend/taste|^netease://daily-recommend$)")
            .expect("valid daily recommend regex")
    })
}

fn aes_cbc_encrypt_base64(plaintext: &[u8], key: &[u8; 16]) -> Result<String> {
    let mut buf = vec![0u8; plaintext.len() + 16];
    buf[..plaintext.len()].copy_from_slice(plaintext);
    let ct = Aes128CbcEnc::new(key.into(), WEAPI_IV.into())
        .encrypt_padded_mut::<Pkcs7>(&mut buf, plaintext.len())
        .map_err(|e| MiaosicError::Crypto(format!("AES-CBC encrypt failed: {e}")))?;
    Ok(BASE64.encode(ct))
}

/// Native Rust NetEase WEAPI encryption (`params` + `encSecKey`).
pub fn encrypt_weapi(payload: &str) -> Result<(String, String)> {
    let mut rng = rand::thread_rng();
    let mut sec_key = [0u8; 16];
    for b in &mut sec_key {
        *b = BASE62_CHARS[rng.gen_range(0..BASE62_CHARS.len())];
    }

    let first_pass = aes_cbc_encrypt_base64(payload.as_bytes(), WEAPI_PRESET_KEY)?;
    let params = aes_cbc_encrypt_base64(first_pass.as_bytes(), &sec_key)?;

    // Reverse sec_key, textbook RSA modexp against NetEase modulus
    let mut rev_key = sec_key;
    rev_key.reverse();
    let m = BigUint::from_bytes_be(&rev_key);
    let e = BigUint::from(WEAPI_PUBKEY_EXP);
    let n = BigUint::parse_bytes(WEAPI_MODULUS_HEX.as_bytes(), 16)
        .ok_or_else(|| MiaosicError::Crypto("invalid RSA modulus".into()))?;
    let c = m.modpow(&e, &n);
    let enc_sec_key = format!("{:0>256x}", c);

    Ok((params, enc_sec_key))
}

impl Default for NeteaseProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl NeteaseProvider {
    pub fn new() -> Self {
        let mut rng = rand::thread_rng();
        let device_id: String = (0..32)
            .map(|_| format!("{:x}", rng.gen_range(0..16u8)))
            .collect();

        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(10))
            .user_agent(NETEASE_UA)
            .build()
            .expect("build netease client");

        Self {
            client,
            session: RwLock::new(NeteaseSession {
                music_u: String::new(),
                csrf: String::new(),
                device_id,
            }),
        }
    }

    fn cookie_header(&self) -> String {
        let s = self.session.read();
        let mut parts = vec![format!("os=pc"), format!("appver=2.9.7")];
        if !s.device_id.is_empty() {
            parts.push(format!("deviceId={}", s.device_id));
        }
        if !s.music_u.is_empty() {
            parts.push(format!("MUSIC_U={}", s.music_u));
        }
        if !s.csrf.is_empty() {
            parts.push(format!("__csrf={}", s.csrf));
        }
        parts.join("; ")
    }

    async fn weapi_post(
        &self,
        path: &str,
        mut body: serde_json::Value,
    ) -> Result<(serde_json::Value, Vec<String>)> {
        let csrf = self.session.read().csrf.clone();
        if let Some(obj) = body.as_object_mut() {
            obj.insert("csrf_token".into(), serde_json::Value::String(csrf.clone()));
        }
        let payload = serde_json::to_string(&body)?;
        let (params, enc_sec_key) = encrypt_weapi(&payload)?;

        let url = format!("https://music.163.com{path}?csrf_token={csrf}");
        let resp = self
            .client
            .post(&url)
            .header("Referer", "https://music.163.com/")
            .header("Origin", "https://music.163.com")
            .header("Cookie", self.cookie_header())
            .form(&[("params", params), ("encSecKey", enc_sec_key)])
            .send()
            .await?;

        let set_cookies: Vec<String> = resp
            .headers()
            .get_all(reqwest::header::SET_COOKIE)
            .iter()
            .filter_map(|v| v.to_str().ok())
            .map(|s| s.to_string())
            .collect();

        let json: serde_json::Value = resp.json().await?;
        Ok((json, set_cookies))
    }

    fn map_quality_level(quality: Quality) -> &'static str {
        match quality {
            Quality::Standard | Quality::K128 => "standard",
            Quality::K192 | Quality::K256 => "higher",
            Quality::K320 | Quality::Hq => "exhigh",
            Quality::Sq => "lossless",
            _ => "exhigh",
        }
    }

    fn parse_artists(val: &serde_json::Value) -> (String, Vec<String>) {
        let list: Vec<String> = val
            .as_array()
            .map(|arr| {
                arr.iter()
                    .filter_map(|a| a["name"].as_str())
                    .filter(|s| !s.is_empty())
                    .map(|s| s.to_string())
                    .collect()
            })
            .unwrap_or_default();
        (list.join(", "), list)
    }
}

#[async_trait]
impl MediaProvider for NeteaseProvider {
    fn name(&self) -> &'static str {
        "netease"
    }

    fn display_name(&self) -> &'static str {
        "网易云音乐"
    }

    fn qualities(&self) -> Vec<Quality> {
        vec![Quality::Standard, Quality::K192, Quality::K320, Quality::Sq]
    }

    async fn search(&self, keyword: &str, page: usize, size: usize) -> Result<Vec<MediaInfo>> {
        let limit = size.clamp(1, 30);
        let offset = page.saturating_sub(1).saturating_mul(limit);

        // Primary: PC cloudsearch endpoint (reliable for both logged-in & anonymous sessions;
        // avoids `/weapi/cloudsearch/get/web` returning code=200 with empty `songs` array).
        let pc_json = self
            .client
            .get("https://music.163.com/api/cloudsearch/pc")
            .header("Referer", "https://music.163.com/")
            .header("Cookie", self.cookie_header())
            .query(&[
                ("s", keyword),
                ("type", "1"),
                ("limit", &limit.to_string()),
                ("offset", &offset.to_string()),
                ("total", "true"),
            ])
            .send()
            .await
            .ok();

        let pc_val = match pc_json {
            Some(r) => r.json::<serde_json::Value>().await.ok(),
            None => None,
        };

        let has_songs = |v: &serde_json::Value| -> bool {
            v["code"].as_i64().unwrap_or(-1) == 200
                && v["result"]["songs"]
                    .as_array()
                    .map(|a| !a.is_empty())
                    .unwrap_or(false)
        };

        let json = match pc_val {
            Some(v) if has_songs(&v) => v,
            fallback_pc => {
                let weapi_res = self
                    .weapi_post(
                        "/weapi/cloudsearch/get/web",
                        serde_json::json!({
                            "s": keyword,
                            "type": 1,
                            "limit": limit,
                            "offset": offset,
                            "total": true,
                        }),
                    )
                    .await;
                match weapi_res {
                    Ok((j, _)) if has_songs(&j) => j,
                    _ => fallback_pc.unwrap_or_else(|| serde_json::json!({"code": 200, "result": {"songs": []}})),
                }
            }
        };

        if json["code"].as_i64().unwrap_or(-1) != 200 {
            return Err(MiaosicError::ExternalApi {
                provider: self.name().into(),
                message: format!("cloudsearch failed with code {}", json["code"]),
            });
        }

        let mut results = Vec::new();
        if let Some(songs) = json["result"]["songs"].as_array() {
            for song in songs {
                let id = song["id"].as_i64().unwrap_or(0);
                if id == 0 {
                    continue;
                }
                let (artist, artists) = Self::parse_artists(&song["ar"]);
                let duration_secs = song["dt"].as_u64().map(|ms| ms / 1000);
                results.push(MediaInfo {
                    title: song["name"].as_str().unwrap_or_default().to_string(),
                    artist,
                    artists,
                    album: song["al"]["name"].as_str().unwrap_or_default().to_string(),
                    cover: Picture::from_url(
                        song["al"]["picUrl"].as_str().unwrap_or_default(),
                    ),
                    duration_secs,
                    media_kind: MediaKind::Audio,
                    meta: MediaMeta::new(self.name(), id.to_string()),
                });
            }
        }
        Ok(results)
    }

    fn match_media(&self, input: &str) -> Option<MediaMeta> {
        let trimmed = input.trim();
        if let Some(cap) = song_url_regex().captures(trimmed) {
            return Some(MediaMeta::new(self.name(), cap.get(1)?.as_str()));
        }
        if let Some(cap) = id_num_regex().captures(trimmed) {
            return Some(MediaMeta::new(self.name(), cap.get(1)?.as_str()));
        }
        None
    }

    async fn get_media_info(&self, meta: &MediaMeta) -> Result<MediaInfo> {
        let id: i64 = meta
            .identifier
            .parse()
            .map_err(|_| MiaosicError::InvalidIdentifier(meta.identifier.clone()))?;
        let c = serde_json::to_string(&vec![serde_json::json!({"id": id})])?;
        let (json, _) = self
            .weapi_post("/weapi/v3/song/detail", serde_json::json!({ "c": c }))
            .await?;

        let song = json["songs"]
            .as_array()
            .and_then(|arr| arr.first())
            .ok_or_else(|| MiaosicError::NotFound(meta.id()))?;

        let (artist, artists) = Self::parse_artists(&song["ar"]);
        Ok(MediaInfo {
            title: song["name"].as_str().unwrap_or_default().to_string(),
            artist,
            artists,
            album: song["al"]["name"].as_str().unwrap_or_default().to_string(),
            cover: Picture::from_url(song["al"]["picUrl"].as_str().unwrap_or_default()),
            duration_secs: song["dt"].as_u64().map(|ms| ms / 1000),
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
        let id: i64 = meta
            .identifier
            .parse()
            .map_err(|_| MiaosicError::InvalidIdentifier(meta.identifier.clone()))?;
        let primary_level = Self::map_quality_level(quality);
        let mut levels = vec![primary_level];
        if primary_level != "standard" {
            levels.push("standard");
        }

        let mut urls = Vec::new();
        for level in levels {
            if let Ok((json, _)) = self
                .weapi_post(
                    "/weapi/song/enhance/player/url/v1",
                    serde_json::json!({
                        "ids": serde_json::to_string(&vec![id])?,
                        "level": level,
                        "encodeType": "mp3",
                    }),
                )
                .await
            {
                if let Some(items) = json["data"].as_array() {
                    for item in items {
                        if let Some(u) = item["url"].as_str().filter(|s| !s.is_empty()) {
                            let mut headers = HashMap::new();
                            headers.insert("User-Agent".into(), NETEASE_UA.into());
                            headers.insert("Referer".into(), "https://music.163.com/".into());
                            urls.push(MediaUrl {
                                url: u.replace("http://", "https://"),
                                quality: if level == "standard" { Quality::Standard } else { quality },
                                stream_kind: MediaKind::Audio,
                                headers,
                                mime_type: item["type"].as_str().map(|t| format!("audio/{t}")),
                            });
                        }
                    }
                }
            }
            if !urls.is_empty() {
                break;
            }
        }

        // Legacy fallback endpoint if v1 returned empty (e.g. certain accounts/tracks)
        if urls.is_empty() {
            if let Ok((json, _)) = self
                .weapi_post(
                    "/weapi/song/enhance/player/url",
                    serde_json::json!({
                        "ids": serde_json::to_string(&vec![id])?,
                        "br": 320000,
                    }),
                )
                .await
            {
                if let Some(items) = json["data"].as_array() {
                    for item in items {
                        if let Some(u) = item["url"].as_str().filter(|s| !s.is_empty()) {
                            let mut headers = HashMap::new();
                            headers.insert("User-Agent".into(), NETEASE_UA.into());
                            headers.insert("Referer".into(), "https://music.163.com/".into());
                            urls.push(MediaUrl {
                                url: u.replace("http://", "https://"),
                                quality: Quality::K320,
                                stream_kind: MediaKind::Audio,
                                headers,
                                mime_type: item["type"].as_str().map(|t| format!("audio/{t}")),
                            });
                        }
                    }
                }
            }
        }

        if urls.is_empty() {
            return Err(MiaosicError::ExternalApi {
                provider: self.name().into(),
                message: "无可用播放链接（可能需要登录网易云账号/VIP 或该曲目无版权）".into(),
            });
        }
        Ok(urls)
    }

    async fn get_media_lyrics(&self, meta: &MediaMeta) -> Result<Vec<Lyrics>> {
        let id: i64 = meta
            .identifier
            .parse()
            .map_err(|_| MiaosicError::InvalidIdentifier(meta.identifier.clone()))?;

        // Request NetEase v1 lyric API which unlocks YRC word-level karaoke + ytlrc + yromalrc + romalrc.
        // Fall back seamlessly to legacy `/weapi/song/lyric` if v1 fails.
        let json = match self
            .weapi_post(
                "/weapi/song/lyric/v1",
                serde_json::json!({
                    "id": id,
                    "lv": -1,
                    "kv": -1,
                    "tv": -1,
                    "yv": -1,
                    "ytv": -1,
                    "yrv": -1,
                    "rv": -1,
                    "cp": false,
                }),
            )
            .await
        {
            Ok((j, _)) if j["code"].as_i64().unwrap_or(200) == 200 => j,
            _ => {
                let (j, _) = self
                    .weapi_post(
                        "/weapi/song/lyric",
                        serde_json::json!({
                            "id": id,
                            "lv": -1,
                            "kv": -1,
                            "tv": -1,
                        }),
                    )
                    .await?;
                j
            }
        };

        let mut primary: Option<Lyrics> = None;
        let mut used_yrc = false;

        if let Some(yrc_raw) = json["yrc"]["lyric"].as_str().filter(|s| !s.trim().is_empty()) {
            let yrc_lines = parse_yrc_lyrics(yrc_raw);
            if yrc_lines.iter().any(|l| !l.text.trim().is_empty()) {
                let lang = detect_lyric_lang_from_lines(&yrc_lines);
                primary = Some(Lyrics {
                    lang,
                    lines: yrc_lines,
                });
                used_yrc = true;
            }
        }

        if primary.is_none() {
            if let Some(lrc) = json["lrc"]["lyric"].as_str().filter(|s| !s.trim().is_empty()) {
                let parsed = parse_lrc_auto_lang(lrc);
                if !parsed.lines.is_empty() {
                    primary = Some(parsed);
                }
            }
        }

        let mut trans: Option<Lyrics> = None;
        let trans_candidates: &[Option<&str>] = if used_yrc {
            &[json["ytlrc"]["lyric"].as_str(), json["tlyric"]["lyric"].as_str()]
        } else {
            &[json["tlyric"]["lyric"].as_str(), json["ytlrc"]["lyric"].as_str()]
        };
        for raw in trans_candidates.iter().flatten() {
            if raw.trim().is_empty() {
                continue;
            }
            let parsed = parse_trans_lrc("trans", raw);
            if !parsed.lines.is_empty() {
                trans = Some(parsed);
                break;
            }
        }

        let mut roma: Option<Lyrics> = None;
        let roma_candidates: &[Option<&str>] = if used_yrc {
            &[
                json["yromalrc"]["lyric"].as_str(),
                json["romalrc"]["lyric"].as_str(),
            ]
        } else {
            &[
                json["romalrc"]["lyric"].as_str(),
                json["yromalrc"]["lyric"].as_str(),
            ]
        };
        for raw in roma_candidates.iter().flatten() {
            if raw.trim().is_empty() {
                continue;
            }
            let yrc_roma = parse_yrc_lyrics(raw);
            if yrc_roma.iter().any(|l| !l.text.trim().is_empty()) {
                roma = Some(Lyrics {
                    lang: "roma".to_string(),
                    lines: yrc_roma,
                });
                break;
            }
            let parsed = parse_lrc("roma", raw);
            if !parsed.lines.is_empty() {
                roma = Some(parsed);
                break;
            }
        }

        if let (Some(p), Some(r)) = (primary.as_mut(), roma.as_ref()) {
            attach_netease_roma_words(p, r);
        }

        let mut out = Vec::new();
        if let Some(p) = primary {
            out.push(p);
        }
        if let Some(t) = trans {
            out.push(t);
        }
        if let Some(r) = roma {
            out.push(r);
        }
        Ok(out)
    }

    fn match_playlist(&self, input: &str) -> Option<MediaMeta> {
        let trimmed = input.trim();
        if daily_recommend_regex().is_match(trimmed) {
            return Some(MediaMeta::new(self.name(), "daily_recommend"));
        }
        if let Some(cap) = playlist_url_regex().captures(trimmed) {
            let id = cap.get(1).or_else(|| cap.get(2))?.as_str();
            return Some(MediaMeta::new(self.name(), id));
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
        if !crate::url_host_matches(&url, &["163cn.tv", "music.163.com"]) {
            return Ok(None);
        }
        let resp = match self.client.get(&url).send().await {
            Ok(r) => r,
            Err(_) => return Ok(None),
        };
        let final_url = resp.url().as_str().to_string();
        Ok(self.match_playlist(&final_url))
    }

    async fn get_playlist(&self, meta: &MediaMeta) -> Result<Playlist> {
        if meta.identifier == "daily_recommend" {
            let (json, _) = self
                .weapi_post("/weapi/v3/discovery/recommend/songs", serde_json::json!({}))
                .await?;
            let code = json["code"].as_i64().unwrap_or(-1);
            if code == 301 || code == 20001 {
                return Err(MiaosicError::AuthRequired(
                    "请先登录网易云音乐账号以获取每日推荐歌单".into(),
                ));
            }
            if code != 200 {
                return Err(MiaosicError::ExternalApi {
                    provider: self.name().into(),
                    message: format!(
                        "获取网易云每日推荐失败 (code={code}): {}",
                        json["message"].as_str().unwrap_or("请确认已登录网易云账号")
                    ),
                });
            }
            let arr = json["data"]["dailySongs"]
                .as_array()
                .or_else(|| json["recommend"].as_array())
                .cloned()
                .unwrap_or_default();
            let mut medias = Vec::with_capacity(arr.len());
            for song in &arr {
                let sid = song["id"].as_i64().unwrap_or(0);
                if sid == 0 {
                    continue;
                }
                let ar_val = if song["ar"].is_array() {
                    &song["ar"]
                } else {
                    &song["artists"]
                };
                let al_val = if song["al"].is_object() {
                    &song["al"]
                } else {
                    &song["album"]
                };
                let (artist, artists) = Self::parse_artists(ar_val);
                let dur_ms = song["dt"].as_u64().or_else(|| song["duration"].as_u64());
                medias.push(MediaInfo {
                    title: song["name"].as_str().unwrap_or_default().to_string(),
                    artist,
                    artists,
                    album: al_val["name"].as_str().unwrap_or_default().to_string(),
                    cover: Picture::from_url(al_val["picUrl"].as_str().unwrap_or_default()),
                    duration_secs: dur_ms.map(|ms| ms / 1000),
                    media_kind: MediaKind::Audio,
                    meta: MediaMeta::new(self.name(), sid.to_string()),
                });
            }
            return Ok(Playlist {
                title: "网易云每日推荐".into(),
                medias,
                meta: meta.clone(),
            });
        }

        let id: i64 = meta
            .identifier
            .parse()
            .map_err(|_| MiaosicError::InvalidIdentifier(meta.identifier.clone()))?;
        let (json, _) = self
            .weapi_post(
                "/weapi/v6/playlist/detail",
                serde_json::json!({
                    "id": id,
                    "n": 1000,
                    "s": 8,
                }),
            )
            .await?;

        let pl = &json["playlist"];
        let title = pl["name"]
            .as_str()
            .unwrap_or("网易云歌单")
            .to_string();

        let track_ids: Vec<i64> = pl["trackIds"]
            .as_array()
            .map(|arr| arr.iter().filter_map(|t| t["id"].as_i64()).collect())
            .unwrap_or_default();

        let mut medias = Vec::new();
        for chunk in track_ids.chunks(200) {
            let c_items: Vec<serde_json::Value> =
                chunk.iter().map(|&tid| serde_json::json!({"id": tid})).collect();
            let c = serde_json::to_string(&c_items)?;
            let (detail, _) = self
                .weapi_post("/weapi/v3/song/detail", serde_json::json!({ "c": c }))
                .await?;
            if let Some(songs) = detail["songs"].as_array() {
                for song in songs {
                    let sid = song["id"].as_i64().unwrap_or(0);
                    if sid == 0 {
                        continue;
                    }
                    let (artist, artists) = Self::parse_artists(&song["ar"]);
                    medias.push(MediaInfo {
                        title: song["name"].as_str().unwrap_or_default().to_string(),
                        artist,
                        artists,
                        album: song["al"]["name"].as_str().unwrap_or_default().to_string(),
                        cover: Picture::from_url(
                            song["al"]["picUrl"].as_str().unwrap_or_default(),
                        ),
                        duration_secs: song["dt"].as_u64().map(|ms| ms / 1000),
                        media_kind: MediaKind::Audio,
                        meta: MediaMeta::new(self.name(), sid.to_string()),
                    });
                }
            }
        }

        if medias.is_empty() {
            return Err(MiaosicError::ExternalApi {
                provider: self.name().into(),
                message: format!("未获取到网易云歌单({id})曲目，请确认歌单已公开或先登录网易云账号"),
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
        let mut st = ProviderAuthStatus {
            provider: self.name().into(),
            display_name: self.display_name().into(),
            supports_qr_login: true,
            qr_channels: vec!["default".into()],
            supports_cookie: true,
            supports_video: false,
            logged_in: false,
            nickname: None,
        };
        if self.session.read().music_u.is_empty() {
            return st;
        }
        if let Ok((json, _)) = self
            .weapi_post("/weapi/w/nuser/account/get", serde_json::json!({}))
            .await
        {
            if json["account"]["id"].as_i64().unwrap_or(0) != 0 {
                st.logged_in = true;
                st.nickname = json["profile"]["nickname"].as_str().map(|s| s.to_string());
            }
        }
        st
    }

    async fn qr_login_start(&self) -> Result<QrLoginSession> {
        let (json, _) = self
            .weapi_post(
                "/weapi/login/qrcode/unikey",
                serde_json::json!({ "type": 1 }),
            )
            .await?;
        let key = json["unikey"].as_str().unwrap_or_default().to_string();
        if key.is_empty() {
            return Err(MiaosicError::ExternalApi {
                provider: self.name().into(),
                message: "failed to obtain NetEase QR unikey".into(),
            });
        }
        Ok(QrLoginSession {
            provider: self.name().into(),
            url: format!("https://music.163.com/login?codekey={key}"),
            key,
            channel: None,
            image_data_url: None,
        })
    }

    async fn qr_login_poll(&self, session: &QrLoginSession) -> Result<QrLoginPollResult> {
        let (json, set_cookies) = self
            .weapi_post(
                "/weapi/login/qrcode/client/login",
                serde_json::json!({
                    "key": session.key,
                    "type": 1,
                }),
            )
            .await?;

        let code = json["code"].as_i64().unwrap_or(-1);
        let message = json["message"].as_str().unwrap_or_default().to_string();
        match code {
            803 => {
                {
                    let mut sess = self.session.write();
                    for raw in set_cookies {
                        if let Some(kv) = raw.split(';').next() {
                            if let Some((k, v)) = kv.trim().split_once('=') {
                                match k {
                                    "MUSIC_U" => sess.music_u = v.to_string(),
                                    "__csrf" => sess.csrf = v.to_string(),
                                    _ => {}
                                }
                            }
                        }
                    }
                }
                let st = self.auth_status().await;
                Ok(QrLoginPollResult {
                    status: QrLoginStatus::Success,
                    message: "网易云扫码登录成功".into(),
                    nickname: st.nickname,
                })
            }
            801 => Ok(QrLoginPollResult {
                status: QrLoginStatus::Pending,
                message: "等待扫码".into(),
                nickname: None,
            }),
            802 => Ok(QrLoginPollResult {
                status: QrLoginStatus::Scanned,
                message: "已扫码，请在手机端确认".into(),
                nickname: None,
            }),
            800 => Ok(QrLoginPollResult {
                status: QrLoginStatus::Expired,
                message: "二维码已过期".into(),
                nickname: None,
            }),
            _ => Ok(QrLoginPollResult {
                status: QrLoginStatus::Error,
                message,
                nickname: None,
            }),
        }
    }

    async fn set_cookie(&self, cookie: &str) -> Result<()> {
        let mut sess = self.session.write();
        sess.music_u.clear();
        sess.csrf.clear();
        for part in cookie.split(';') {
            if let Some((k, v)) = part.trim().split_once('=') {
                match k.trim() {
                    "MUSIC_U" => sess.music_u = v.trim().to_string(),
                    "__csrf" => sess.csrf = v.trim().to_string(),
                    "deviceId" => sess.device_id = v.trim().to_string(),
                    _ => {}
                }
            }
        }
        Ok(())
    }

    async fn logout(&self) -> Result<()> {
        let mut sess = self.session.write();
        sess.music_u.clear();
        sess.csrf.clear();
        Ok(())
    }

    fn save_session(&self) -> Option<String> {
        let s = self.session.read();
        if s.music_u.is_empty() {
            return None;
        }
        serde_json::to_string(&*s).ok()
    }

    fn restore_session(&self, session: &str) -> Result<()> {
        if let Ok(parsed) = serde_json::from_str::<NeteaseSession>(session) {
            *self.session.write() = parsed;
            return Ok(());
        }
        // Also allow restoring from plain cookie string
        let mut sess = self.session.write();
        for part in session.split(';') {
            if let Some((k, v)) = part.trim().split_once('=') {
                match k.trim() {
                    "MUSIC_U" => sess.music_u = v.trim().to_string(),
                    "__csrf" => sess.csrf = v.trim().to_string(),
                    _ => {}
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn weapi_encrypt_produces_valid_params_and_256_hex_key() {
        let (params, enc_sec_key) = encrypt_weapi(r#"{"s":"夜曲","type":1}"#).unwrap();
        assert!(!params.is_empty());
        assert_eq!(enc_sec_key.len(), 256);
        assert!(enc_sec_key.chars().all(|c| c.is_ascii_hexdigit()));
    }

    #[test]
    fn matches_netease_ids_and_urls() {
        let p = NeteaseProvider::new();
        assert_eq!(p.match_media("wy186016").unwrap().identifier, "186016");
        assert_eq!(
            p.match_media("https://music.163.com/#/song?id=186016")
                .unwrap()
                .identifier,
            "186016"
        );
        assert_eq!(
            p.match_playlist("https://music.163.com/playlist?id=2382819181&userid=95906480")
                .unwrap()
                .identifier,
            "2382819181"
        );
        assert_eq!(
            p.match_playlist("https://y.music.163.com/m/playlist?userid=95906480&id=2382819181")
                .unwrap()
                .identifier,
            "2382819181"
        );
        assert_eq!(
            p.match_playlist("https://music.163.com/#/discover/toplist?id=3778678")
                .unwrap()
                .identifier,
            "3778678"
        );
    }

    #[test]
    fn parse_yrc_lyrics_skips_json_headers_and_synthesizes_cantonese_roma() {
        let raw = r#"{"t":0,"c":[{"tx":"作词: "},{"tx":"黄家驹"}]}
{"t":1000,"c":[{"tx":"作曲: "},{"tx":"黄家驹"}]}
[12340,2100](12340,400,0)今(12740,500,0)天(13240,600,0)我
[15000,1800](15000,600,0)寒(15600,600,0)夜(16200,600,0)里"#;

        let mut lines = parse_yrc_lyrics(raw);
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].text, "今天我");
        assert!((lines[0].time - 12.34).abs() < 1e-4);
        assert!((lines[0].end_time.unwrap() - 14.44).abs() < 1e-4);
        assert_eq!(lines[0].words.len(), 3);
        assert!((lines[0].words[1].start - 12.74).abs() < 1e-4);
        assert!((lines[0].words[1].duration - 0.5).abs() < 1e-4);

        let roma = parse_lrc("roma", "[00:12.34]gam1 tin1 ngo5\n[00:15.00]hon4 je6 leoi5");
        fill_cantonese_roma_words(&mut lines, &roma);
        assert_eq!(lines[0].roma_words.len(), 3);
        assert_eq!(lines[0].roma_words[0].text, "gam1 ");
        assert_eq!(lines[1].roma_words.len(), 3);
        assert_eq!(lines[1].roma_words[2].text, "leoi5");

        // Mobile share URL with extra query params before `id=` must match cleanly!
        let p = NeteaseProvider::new();
        assert_eq!(
            p.match_media("https://y.music.163.com/m/song?userid=12345&id=186016&dlt=0846")
                .unwrap()
                .identifier,
            "186016"
        );
    }
}
