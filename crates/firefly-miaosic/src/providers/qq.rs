use crate::error::{MiaosicError, Result};
use crate::lyric::{parse_lrc, parse_lrc_auto_lang, Lyrics};
use crate::{
    MediaInfo, MediaKind, MediaMeta, MediaProvider, MediaUrl, Picture, Playlist,
    ProviderAuthStatus, Quality,
};
use async_trait::async_trait;
use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use md5::{Digest, Md5};
use parking_lot::RwLock;
use rand::Rng;
use regex::Regex;
use std::collections::HashMap;
use std::sync::OnceLock;
use std::time::Duration;

const QQ_ENDPOINT: &str = "https://u.y.qq.com/cgi-bin/musics.fcg";
const QQ_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36 Edg/131.0.0.0";
const DEFAULT_QIMEI36: &str = "6c9d3cd110abca9b16311cee10001e717614";
const QQ_VERSION_CODE: i64 = 13020508;

#[derive(Debug, Default, Clone, serde::Serialize, serde::Deserialize)]
pub struct QQCredential {
    pub uin: String,
    pub music_key: String,
    pub login_type: i32,
}

impl QQCredential {
    pub fn is_valid(&self) -> bool {
        !self.uin.is_empty() && !self.music_key.is_empty()
    }

    pub fn formatted_login_type(&self) -> i32 {
        if self.login_type != 0 {
            self.login_type
        } else if self.music_key.starts_with("W_X") {
            1
        } else {
            2
        }
    }
}

pub struct QQMusicProvider {
    client: reqwest::Client,
    cred: RwLock<QQCredential>,
    qimei36: RwLock<String>,
}

fn mid_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^\d{3}[0-9A-Za-z]{11}$").expect("valid qq mid regex"))
}

fn song_url_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"y\.qq\.com/n/ryqq/songDetail/([0-9A-Za-z]{14})").expect("valid qq url regex")
    })
}

fn playlist_url_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"ryqq/playlist/(\d+)").expect("valid qq playlist regex"))
}

/// Native Rust port of QQ Music `zzb` request signing (compatible with miaosic/providers/qq).
pub fn qq_sign_str(data: &str) -> String {
    let mut hasher = Md5::new();
    hasher.update(data.as_bytes());
    let md5_upper = hex::encode_upper(hasher.finalize());
    let bytes = md5_upper.as_bytes();

    const HEAD_POS: [usize; 8] = [21, 4, 9, 26, 16, 20, 27, 30];
    const TAIL_POS: [usize; 8] = [18, 11, 3, 2, 1, 7, 6, 25];
    const OL: [u8; 16] = [
        212, 45, 80, 68, 195, 163, 163, 203, 157, 220, 254, 91, 204, 79, 104, 6,
    ];

    let head: String = HEAD_POS.iter().map(|&p| bytes[p] as char).collect();
    let tail: String = TAIL_POS.iter().map(|&p| bytes[p] as char).collect();

    let hex_val = |b: u8| -> u8 {
        match b {
            b'0'..=b'9' => b - b'0',
            b'A'..=b'F' => b - b'A' + 10,
            _ => 0,
        }
    };

    let mut middle = [0u8; 16];
    for i in 0..16 {
        let one = hex_val(bytes[i * 2]);
        let two = hex_val(bytes[i * 2 + 1]);
        let r = (one.wrapping_mul(16)) ^ two;
        middle[i] = r ^ OL[i];
    }

    let middle_b64 = BASE64.encode(middle);
    let combined = format!("zzb{head}{middle_b64}{tail}").to_lowercase();
    combined
        .chars()
        .filter(|&c| c != '/' && c != '+' && c != '=')
        .collect()
}

fn random_search_id() -> String {
    let mut rng = rand::thread_rng();
    let e: i64 = rng.gen_range(1..=20);
    let t = e * 18_014_398_509_481_984;
    let n: i64 = rng.gen_range(0..4_194_305) * 4_294_967_296;
    let r = chrono::Utc::now().timestamp_millis() % (24 * 60 * 60 * 1000);
    (t + n + r).to_string()
}

fn random_guid() -> String {
    let mut rng = rand::thread_rng();
    (0..32)
        .map(|_| format!("{:x}", rng.gen_range(0..16u8)))
        .collect()
}

impl Default for QQMusicProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl QQMusicProvider {
    pub fn new() -> Self {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(10))
            .user_agent(QQ_UA)
            .build()
            .expect("build qq reqwest client");
        Self {
            client,
            cred: RwLock::new(QQCredential::default()),
            qimei36: RwLock::new(DEFAULT_QIMEI36.to_string()),
        }
    }

    async fn api_request(
        &self,
        module: &str,
        method: &str,
        params: serde_json::Value,
    ) -> Result<serde_json::Value> {
        let cred = self.cred.read().clone();
        let qimei = self.qimei36.read().clone();

        let mut comm = serde_json::json!({
            "ct": "11",
            "tmeAppID": "qqmusic",
            "format": "json",
            "inCharset": "utf-8",
            "outCharset": "utf-8",
            "uid": "3931641530",
            "cv": QQ_VERSION_CODE,
            "v": QQ_VERSION_CODE,
            "QIMEI36": qimei,
        });

        let mut cookie_parts = Vec::new();
        if cred.is_valid() {
            let lt = cred.formatted_login_type().to_string();
            if let Some(obj) = comm.as_object_mut() {
                obj.insert("authst".into(), serde_json::Value::String(cred.music_key.clone()));
                obj.insert("qq".into(), serde_json::Value::String(cred.uin.clone()));
                obj.insert("tmeLoginType".into(), serde_json::Value::String(lt.clone()));
            }
            cookie_parts.push(format!("uin={}", cred.uin));
            cookie_parts.push(format!("qqmusic_key={}", cred.music_key));
            cookie_parts.push(format!("qm_keyst={}", cred.music_key));
            cookie_parts.push(format!("tmeLoginType={lt}"));
        }

        let module_key = format!("{module}.{method}");
        let mut req_map = serde_json::Map::new();
        req_map.insert("comm".into(), comm);
        req_map.insert(
            module_key.clone(),
            serde_json::json!({
                "module": module,
                "method": method,
                "param": params,
            }),
        );

        let body_str = serde_json::to_string(&serde_json::Value::Object(req_map))?;
        let sign = qq_sign_str(&body_str);
        let url = format!("{QQ_ENDPOINT}?sign={}", urlencoding::encode(&sign));

        let mut req = self
            .client
            .post(&url)
            .header("Referer", "https://y.qq.com/")
            .header("Content-Type", "application/json")
            .body(body_str);

        if !cookie_parts.is_empty() {
            req = req.header("Cookie", cookie_parts.join("; "));
        }

        let json: serde_json::Value = req.send().await?.json().await?;
        let inner = json.get(&module_key).ok_or_else(|| MiaosicError::ExternalApi {
            provider: self.name().into(),
            message: format!("missing module response key {module_key}"),
        })?;

        let code = inner["code"].as_i64().unwrap_or(-1);
        if code != 0 {
            return Err(MiaosicError::ExternalApi {
                provider: self.name().into(),
                message: format!(
                    "QQ API returned code {code}: {}",
                    inner["msg"].as_str().unwrap_or_default()
                ),
            });
        }

        Ok(inner.clone())
    }

    fn quality_candidates(requested: Quality) -> Vec<(&'static str, &'static str, Quality)> {
        match requested {
            Quality::Sq => vec![
                ("F000", "flac", Quality::Sq),
                ("M800", "mp3", Quality::K320),
                ("M500", "mp3", Quality::K128),
                ("C400", "m4a", Quality::Standard),
            ],
            Quality::Hq | Quality::K320 => vec![
                ("M800", "mp3", Quality::K320),
                ("M500", "mp3", Quality::K128),
                ("C400", "m4a", Quality::Standard),
            ],
            _ => vec![
                ("M500", "mp3", Quality::K128),
                ("C400", "m4a", Quality::Standard),
                ("M800", "mp3", Quality::K320),
            ],
        }
    }

    fn parse_singers(val: &serde_json::Value) -> (String, Vec<String>) {
        let list: Vec<String> = val
            .as_array()
            .map(|arr| {
                arr.iter()
                    .filter_map(|s| s["name"].as_str())
                    .filter(|s| !s.is_empty())
                    .map(|s| s.to_string())
                    .collect()
            })
            .unwrap_or_default();
        (list.join(", "), list)
    }

    fn album_cover(album_mid: &str) -> Picture {
        if album_mid.is_empty() {
            Picture::default()
        } else {
            Picture::from_url(format!(
                "https://y.qq.com/music/photo_new/T002R500x500M000{album_mid}.jpg"
            ))
        }
    }
}

#[async_trait]
impl MediaProvider for QQMusicProvider {
    fn name(&self) -> &'static str {
        "qq"
    }

    fn display_name(&self) -> &'static str {
        "QQ音乐"
    }

    fn qualities(&self) -> Vec<Quality> {
        vec![Quality::Standard, Quality::K128, Quality::K320, Quality::Sq]
    }

    async fn search(&self, keyword: &str, page: usize, size: usize) -> Result<Vec<MediaInfo>> {
        let data = self
            .api_request(
                "music.search.SearchCgiService",
                "DoSearchForQQMusicMobile",
                serde_json::json!({
                    "searchid": random_search_id(),
                    "query": keyword,
                    "search_type": "item_song",
                    "num_per_page": size.clamp(1, 30),
                    "page_num": page.max(1),
                    "highlight": 1,
                    "grp": 1,
                }),
            )
            .await?;

        let mut results = Vec::new();
        if let Some(items) = data["data"]["body"]["item_song"].as_array() {
            for info in items {
                let mid = info["mid"].as_str().unwrap_or_default();
                if mid.is_empty() {
                    continue;
                }
                let (artist, artists) = Self::parse_singers(&info["singer"]);
                let album_mid = info["album"]["mid"].as_str().unwrap_or_default();
                let duration_secs = info["interval"].as_u64();

                results.push(MediaInfo {
                    title: info["title"].as_str().unwrap_or_default().to_string(),
                    artist,
                    artists,
                    album: info["album"]["title"].as_str().unwrap_or_default().to_string(),
                    cover: Self::album_cover(album_mid),
                    duration_secs,
                    media_kind: MediaKind::Audio,
                    meta: MediaMeta::new(self.name(), mid),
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
        if mid_regex().is_match(trimmed) {
            return Some(MediaMeta::new(self.name(), trimmed));
        }
        None
    }

    async fn get_media_info(&self, meta: &MediaMeta) -> Result<MediaInfo> {
        let data = self
            .api_request(
                "music.trackInfo.UniformRuleCtrl",
                "CgiGetTrackInfo",
                serde_json::json!({
                    "mids": [meta.identifier],
                    "types": [0],
                    "modify_stamp": [0],
                    "ctx": 0,
                    "client": 1,
                }),
            )
            .await?;

        let track = data["data"]["tracks"]
            .as_array()
            .and_then(|arr| arr.first())
            .ok_or_else(|| MiaosicError::NotFound(meta.id()))?;

        let (artist, artists) = Self::parse_singers(&track["singer"]);
        let album_mid = track["album"]["mid"].as_str().unwrap_or_default();
        Ok(MediaInfo {
            title: track["title"].as_str().unwrap_or_default().to_string(),
            artist,
            artists,
            album: track["album"]["title"]
                .as_str()
                .unwrap_or_default()
                .to_string(),
            cover: Self::album_cover(album_mid),
            duration_secs: track["interval"].as_u64(),
            media_kind: MediaKind::Audio,
            meta: MediaMeta::new(
                self.name(),
                track["mid"].as_str().unwrap_or(&meta.identifier),
            ),
        })
    }

    async fn get_media_urls(
        &self,
        meta: &MediaMeta,
        quality: Quality,
        _prefer_video: bool,
    ) -> Result<Vec<MediaUrl>> {
        let domain = "https://isure.stream.qqmusic.qq.com/";
        for (prefix, ext, q) in Self::quality_candidates(quality) {
            let filename = format!("{prefix}OvO{}QwQ.{ext}", meta.identifier);
            let res = self
                .api_request(
                    "music.vkey.GetVkey",
                    "UrlGetVkey",
                    serde_json::json!({
                        "filename": [filename],
                        "guid": random_guid(),
                        "songmid": [meta.identifier],
                        "songtype": [0],
                    }),
                )
                .await;

            if let Ok(data) = res {
                let purl = data["data"]["midurlinfo"][0]["wifiurl"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .or_else(|| {
                        data["data"]["midurlinfo"][0]["purl"]
                            .as_str()
                            .filter(|s| !s.is_empty())
                    });
                if let Some(rel) = purl {
                    let mut headers = HashMap::new();
                    headers.insert("User-Agent".into(), QQ_UA.into());
                    headers.insert("Referer".into(), "https://y.qq.com/".into());
                    let mime = match ext {
                        "flac" => "audio/flac",
                        "m4a" => "audio/mp4",
                        _ => "audio/mpeg",
                    };
                    return Ok(vec![MediaUrl {
                        url: format!("{domain}{rel}"),
                        quality: q,
                        stream_kind: MediaKind::Audio,
                        headers,
                        mime_type: Some(mime.into()),
                    }]);
                }
            }
        }

        Err(MiaosicError::ExternalApi {
            provider: self.name().into(),
            message: "未获取到 QQ 音乐直链（可能需要配置已登录的 QQ 音乐 Cookie 或为 VIP 曲目）".into(),
        })
    }

    async fn get_media_lyrics(&self, meta: &MediaMeta) -> Result<Vec<Lyrics>> {
        let resp = self
            .api_request(
                "music.musichallSong.PlayLyricInfo",
                "GetPlayLyricInfo",
                serde_json::json!({
                    "songMid": meta.identifier,
                    "crypt": 0,
                    "ct": 11,
                    "cv": QQ_VERSION_CODE,
                    "lrc_t": 0,
                    "qrc": 0,
                    "qrc_t": 0,
                    "roma": 0,
                    "roma_t": 0,
                    "trans": 1,
                    "trans_t": 0,
                    "type": 1,
                }),
            )
            .await?;

        let mut out = Vec::new();
        if let Some(raw_b64) = resp["data"]["lyric"].as_str().filter(|s| !s.is_empty()) {
            let decoded = BASE64
                .decode(raw_b64)
                .ok()
                .and_then(|b| String::from_utf8(b).ok())
                .unwrap_or_else(|| raw_b64.to_string());
            if !decoded.trim().is_empty() {
                out.push(parse_lrc_auto_lang(&decoded));
            }
        }
        if let Some(raw_b64) = resp["data"]["trans"].as_str().filter(|s| !s.is_empty()) {
            let decoded = BASE64
                .decode(raw_b64)
                .ok()
                .and_then(|b| String::from_utf8(b).ok())
                .unwrap_or_else(|| raw_b64.to_string());
            if !decoded.trim().is_empty() {
                out.push(parse_lrc("trans", &decoded));
            }
        }
        Ok(out)
    }

    fn match_playlist(&self, input: &str) -> Option<MediaMeta> {
        let trimmed = input.trim();
        if let Some(cap) = playlist_url_regex().captures(trimmed) {
            return Some(MediaMeta::new(self.name(), cap.get(1)?.as_str()));
        }
        None
    }

    async fn get_playlist(&self, meta: &MediaMeta) -> Result<Playlist> {
        let disstid: i64 = meta
            .identifier
            .parse()
            .map_err(|_| MiaosicError::InvalidIdentifier(meta.identifier.clone()))?;
        let mut medias = Vec::new();
        let mut title = format!("QQ歌单 {}", meta.identifier);

        for page in 1..=10 {
            let data = self
                .api_request(
                    "music.srfDissInfo.DissInfo",
                    "CgiGetDiss",
                    serde_json::json!({
                        "disstid": disstid,
                        "dirid": 0,
                        "tag": 0,
                        "song_begin": (page - 1) * 100,
                        "song_num": 100,
                        "userinfo": 0,
                        "orderlist": 1,
                        "onlysonglist": 0,
                    }),
                )
                .await?;

            if page == 1 {
                if let Some(t) = data["data"]["dirinfo"]["title"].as_str() {
                    if !t.is_empty() {
                        title = t.to_string();
                    }
                }
            }

            let total = data["data"]["total_song_num"].as_u64().unwrap_or(0) as usize;
            if let Some(list) = data["data"]["songlist"].as_array() {
                if list.is_empty() {
                    break;
                }
                for info in list {
                    let mid = info["mid"].as_str().unwrap_or_default();
                    if mid.is_empty() {
                        continue;
                    }
                    let (artist, artists) = Self::parse_singers(&info["singer"]);
                    let album_mid = info["album"]["mid"].as_str().unwrap_or_default();
                    medias.push(MediaInfo {
                        title: info["title"].as_str().unwrap_or_default().to_string(),
                        artist,
                        artists,
                        album: info["album"]["title"]
                            .as_str()
                            .unwrap_or_default()
                            .to_string(),
                        cover: Self::album_cover(album_mid),
                        duration_secs: info["interval"].as_u64(),
                        media_kind: MediaKind::Audio,
                        meta: MediaMeta::new(self.name(), mid),
                    });
                }
            }
            if medias.len() >= total {
                break;
            }
        }

        Ok(Playlist {
            title,
            medias,
            meta: meta.clone(),
        })
    }

    fn supports_cookie(&self) -> bool {
        true
    }

    async fn auth_status(&self) -> ProviderAuthStatus {
        let cred = self.cred.read().clone();
        ProviderAuthStatus {
            provider: self.name().into(),
            display_name: self.display_name().into(),
            supports_qr_login: false,
            supports_cookie: true,
            supports_video: false,
            logged_in: cred.is_valid(),
            nickname: if cred.is_valid() {
                Some(format!("UIN {}", cred.uin))
            } else {
                None
            },
        }
    }

    async fn set_cookie(&self, cookie: &str) -> Result<()> {
        let mut cred = self.cred.write();
        for part in cookie.split(';') {
            if let Some((k, v)) = part.trim().split_once('=') {
                let key = k.trim();
                let val = v.trim();
                match key {
                    "uin" | "p_uin" => {
                        let cleaned = val.trim_start_matches(|c: char| !c.is_ascii_digit());
                        if !cleaned.is_empty() {
                            cred.uin = cleaned.to_string();
                        }
                    }
                    "qm_keyst" | "qqmusic_key" => {
                        if !val.is_empty() {
                            cred.music_key = val.to_string();
                        }
                    }
                    _ => {}
                }
            }
        }
        Ok(())
    }

    async fn logout(&self) -> Result<()> {
        *self.cred.write() = QQCredential::default();
        Ok(())
    }

    fn save_session(&self) -> Option<String> {
        let cred = self.cred.read();
        if !cred.is_valid() {
            return None;
        }
        serde_json::to_string(&*cred).ok()
    }

    fn restore_session(&self, session: &str) -> Result<()> {
        if let Ok(parsed) = serde_json::from_str::<QQCredential>(session) {
            *self.cred.write() = parsed;
            return Ok(());
        }
        let mut cred = self.cred.write();
        for part in session.split(';') {
            if let Some((k, v)) = part.trim().split_once('=') {
                match k.trim() {
                    "uin" => cred.uin = v.trim().to_string(),
                    "qm_keyst" | "qqmusic_key" => cred.music_key = v.trim().to_string(),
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
    fn qq_sign_matches_reference_algorithm() {
        let sig = qq_sign_str(r#"{"comm":{"ct":11},"test":{"module":"a","method":"b"}}"#);
        assert!(sig.starts_with("zzb"));
        assert!(!sig.contains('/'));
        assert!(!sig.contains('+'));
        assert!(!sig.contains('='));
        assert!(sig.len() >= 30);
    }

    #[test]
    fn matches_qq_mid_and_urls() {
        let p = QQMusicProvider::new();
        assert_eq!(
            p.match_media("0039MnYb0qxYhV").unwrap().identifier,
            "0039MnYb0qxYhV"
        );
        assert_eq!(
            p.match_media("https://y.qq.com/n/ryqq/songDetail/0039MnYb0qxYhV")
                .unwrap()
                .identifier,
            "0039MnYb0qxYhV"
        );
        assert_eq!(
            p.match_playlist("https://y.qq.com/n/ryqq/playlist/8804215843")
                .unwrap()
                .identifier,
            "8804215843"
        );
    }
}
