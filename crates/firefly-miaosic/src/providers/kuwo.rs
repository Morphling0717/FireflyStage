use crate::error::{MiaosicError, Result};
use crate::lyric::{parse_lrc_auto_lang, Lyrics};
use crate::{
    MediaInfo, MediaKind, MediaMeta, MediaProvider, MediaUrl, Picture, Playlist, Quality,
};
use async_trait::async_trait;
use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use parking_lot::RwLock;
use rand::Rng;
use regex::Regex;
use std::collections::HashMap;
use std::sync::OnceLock;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use uuid::Uuid;

const KUWO_CONVERT_SOURCE: &str = "kwplayer_ar_5.1.0.0_B_jiakong_vh.apk";
const KUWO_COOKIE_KEY: &str = "Hm_Iuvt_cdb524f42f23cer9b268564v7y735ewrq2324";
const KUWO_COOKIE_VAL: &str = "T3WtFh7AT3ZMkFrrhEGe8iRhA85SdM8b";
const KUWO_DES_KEY: &[u8; 8] = b"ylzsxkwm";

const G_IP: [i8; 64] = [
    57, 49, 41, 33, 25, 17, 9, 1, 59, 51, 43, 35, 27, 19, 11, 3, 61, 53, 45, 37, 29, 21, 13, 5,
    63, 55, 47, 39, 31, 23, 15, 7, 56, 48, 40, 32, 24, 16, 8, 0, 58, 50, 42, 34, 26, 18, 10, 2,
    60, 52, 44, 36, 28, 20, 12, 4, 62, 54, 46, 38, 30, 22, 14, 6,
];

const G_E: [i8; 64] = [
    31, 0, 1, 2, 3, 4, -1, -1, 3, 4, 5, 6, 7, 8, -1, -1, 7, 8, 9, 10, 11, 12, -1, -1, 11, 12, 13,
    14, 15, 16, -1, -1, 15, 16, 17, 18, 19, 20, -1, -1, 19, 20, 21, 22, 23, 24, -1, -1, 23, 24,
    25, 26, 27, 28, -1, -1, 27, 28, 29, 30, 31, 30, -1, -1,
];

const G_SBOX: [[u8; 64]; 8] = [
    [14, 4, 3, 15, 2, 13, 5, 3, 13, 14, 6, 9, 11, 2, 0, 5, 4, 1, 10, 12, 15, 6, 9, 10, 1, 8, 12, 7, 8, 11, 7, 0, 0, 15, 10, 5, 14, 4, 9, 10, 7, 8, 12, 3, 13, 1, 3, 6, 15, 12, 6, 11, 2, 9, 5, 0, 4, 2, 11, 14, 1, 7, 8, 13],
    [15, 0, 9, 5, 6, 10, 12, 9, 8, 7, 2, 12, 3, 13, 5, 2, 1, 14, 7, 8, 11, 4, 0, 3, 14, 11, 13, 6, 4, 1, 10, 15, 3, 13, 12, 11, 15, 3, 6, 0, 4, 10, 1, 7, 8, 4, 11, 14, 13, 8, 0, 6, 2, 15, 9, 5, 7, 1, 10, 12, 14, 2, 5, 9],
    [10, 13, 1, 11, 6, 8, 11, 5, 9, 4, 12, 2, 15, 3, 2, 14, 0, 6, 13, 1, 3, 15, 4, 10, 14, 9, 7, 12, 5, 0, 8, 7, 13, 1, 2, 4, 3, 6, 12, 11, 0, 13, 5, 14, 6, 8, 15, 2, 7, 10, 8, 15, 4, 9, 11, 5, 9, 0, 14, 3, 10, 7, 1, 12],
    [7, 10, 1, 15, 0, 12, 11, 5, 14, 9, 8, 3, 9, 7, 4, 8, 13, 6, 2, 1, 6, 11, 12, 2, 3, 0, 5, 14, 10, 13, 15, 4, 13, 3, 4, 9, 6, 10, 1, 12, 11, 0, 2, 5, 0, 13, 14, 2, 8, 15, 7, 4, 15, 1, 10, 7, 5, 6, 12, 11, 3, 8, 9, 14],
    [2, 4, 8, 15, 7, 10, 13, 6, 4, 1, 3, 12, 11, 7, 14, 0, 12, 2, 5, 9, 10, 13, 0, 3, 1, 11, 15, 5, 6, 8, 9, 14, 14, 11, 5, 6, 4, 1, 3, 10, 2, 12, 15, 0, 13, 2, 8, 5, 11, 8, 0, 15, 7, 14, 9, 4, 12, 7, 10, 9, 1, 13, 6, 3],
    [12, 9, 0, 7, 9, 2, 14, 1, 10, 15, 3, 4, 6, 12, 5, 11, 1, 14, 13, 0, 2, 8, 7, 13, 15, 5, 4, 10, 8, 3, 11, 6, 10, 4, 6, 11, 7, 9, 0, 6, 4, 2, 13, 1, 9, 15, 3, 8, 15, 3, 1, 14, 12, 5, 11, 0, 2, 12, 14, 7, 5, 10, 8, 13],
    [4, 1, 3, 10, 15, 12, 5, 0, 2, 11, 9, 6, 8, 7, 6, 9, 11, 4, 12, 15, 0, 3, 10, 5, 14, 13, 7, 8, 13, 14, 1, 2, 13, 6, 14, 9, 4, 1, 2, 14, 11, 13, 5, 0, 1, 10, 8, 3, 0, 11, 3, 5, 9, 4, 15, 2, 7, 8, 12, 15, 10, 7, 6, 12],
    [13, 7, 10, 0, 6, 9, 5, 15, 8, 4, 3, 10, 11, 14, 12, 5, 2, 11, 9, 6, 15, 12, 0, 3, 4, 1, 14, 13, 1, 2, 7, 8, 1, 2, 12, 15, 10, 4, 0, 3, 13, 14, 6, 9, 7, 8, 9, 6, 15, 1, 5, 12, 3, 10, 14, 5, 8, 7, 11, 0, 4, 13, 2, 11],
];

const G_P: [i8; 32] = [
    15, 6, 19, 20, 28, 11, 27, 16, 0, 14, 22, 25, 4, 17, 30, 9, 1, 7, 23, 13, 31, 26, 2, 8, 18,
    12, 29, 5, 21, 10, 3, 24,
];

const G_IP1: [i8; 64] = [
    39, 7, 47, 15, 55, 23, 63, 31, 38, 6, 46, 14, 54, 22, 62, 30, 37, 5, 45, 13, 53, 21, 61, 29,
    36, 4, 44, 12, 52, 20, 60, 28, 35, 3, 43, 11, 51, 19, 59, 27, 34, 2, 42, 10, 50, 18, 58, 26,
    33, 1, 41, 9, 49, 17, 57, 25, 32, 0, 40, 8, 48, 16, 56, 24,
];

const G_PC1: [i8; 56] = [
    56, 48, 40, 32, 24, 16, 8, 0, 57, 49, 41, 33, 25, 17, 9, 1, 58, 50, 42, 34, 26, 18, 10, 2,
    59, 51, 43, 35, 62, 54, 46, 38, 30, 22, 14, 6, 61, 53, 45, 37, 29, 21, 13, 5, 60, 52, 44, 36,
    28, 20, 12, 4, 27, 19, 11, 3,
];

const G_PC2: [i8; 64] = [
    13, 16, 10, 23, 0, 4, -1, -1, 2, 27, 14, 5, 20, 9, -1, -1, 22, 18, 11, 3, 25, 7, -1, -1, 15,
    6, 26, 19, 12, 1, -1, -1, 40, 51, 30, 36, 46, 54, -1, -1, 29, 39, 50, 44, 32, 47, -1, -1, 43,
    48, 38, 55, 33, 52, -1, -1, 45, 41, 49, 35, 28, 31, -1, -1,
];

const G_LS: [u32; 16] = [1, 1, 2, 2, 2, 2, 2, 2, 1, 2, 2, 2, 2, 2, 2, 1];
const G_LS_MASK: [u64; 3] = [0x0, 0x0000_0000_0010_0001, 0x0000_0000_0030_0003];

#[inline]
fn bit_transform(table: &[i8], input: u64) -> u64 {
    let mut dest = 0u64;
    for (bti, &src_bit) in table.iter().enumerate() {
        if src_bit >= 0 && ((input >> (src_bit as u32)) & 1) != 0 {
            dest |= 1u64 << bti;
        }
    }
    dest
}

fn kuwo_des_subkeys(key: u64, decrypt: bool) -> [u64; 16] {
    let mut temp = bit_transform(&G_PC1, key);
    let mut subkeys = [0u64; 16];
    for j in 0..16 {
        let shift = G_LS[j];
        let mask = G_LS_MASK[shift as usize];
        let left = (temp & mask) << (28 - shift);
        let right = (temp & !mask) >> shift;
        temp = (left | right) & 0x00FF_FFFF_FFFF_FFFF;
        subkeys[j] = bit_transform(&G_PC2, temp);
    }
    if decrypt {
        subkeys.reverse();
    }
    subkeys
}

fn kuwo_des_block(subkeys: &[u64; 16], data: u64) -> u64 {
    let out = bit_transform(&G_IP, data);
    let mut p0 = out & 0xFFFF_FFFF;
    let mut p1 = (out >> 32) & 0xFFFF_FFFF;

    for &sk in subkeys {
        let mut r = bit_transform(&G_E, p1);
        r ^= sk;
        let mut s_out = 0u64;
        for sbi in (0..8).rev() {
            let idx = ((r >> (sbi * 8)) & 0x3F) as usize;
            s_out = (s_out << 4) | (G_SBOX[sbi][idx] as u64);
        }
        let f = bit_transform(&G_P, s_out);
        let next_p1 = p0 ^ f;
        p0 = p1;
        p1 = next_p1;
    }

    // Swap halves & apply IP-1
    let combined = ((p0 & 0xFFFF_FFFF) << 32) | (p1 & 0xFFFF_FFFF);
    bit_transform(&G_IP1, combined)
}

/// Pure 64-bit native Rust implementation of Kuwo's custom DES cipher (`ylzsxkwm`).
pub fn kuwo_des_encrypt(src: &[u8]) -> Vec<u8> {
    kuwo_des_crypt(src, false)
}

pub fn kuwo_des_decrypt(src: &[u8]) -> Vec<u8> {
    kuwo_des_crypt(src, true)
}

fn kuwo_des_crypt(src: &[u8], decrypt: bool) -> Vec<u8> {
    let mut key_u64 = 0u64;
    for (i, &b) in KUWO_DES_KEY.iter().enumerate() {
        key_u64 |= (b as u64) << (i * 8);
    }
    let subkeys = kuwo_des_subkeys(key_u64, decrypt);

    let full_blocks = src.len() / 8;
    let total_blocks = if decrypt && src.len() % 8 == 0 {
        full_blocks
    } else {
        full_blocks + 1
    };

    let mut out = Vec::with_capacity(total_blocks * 8);
    for blk in 0..full_blocks {
        let mut v = 0u64;
        for j in 0..8 {
            v |= (src[blk * 8 + j] as u64) << (j * 8);
        }
        let enc = kuwo_des_block(&subkeys, v);
        out.extend_from_slice(&enc.to_le_bytes());
    }

    if total_blocks > full_blocks {
        let mut tail = 0u64;
        let rem = src.len() - full_blocks * 8;
        for j in 0..rem {
            tail |= (src[full_blocks * 8 + j] as u64) << (j * 8);
        }
        let enc = kuwo_des_block(&subkeys, tail);
        out.extend_from_slice(&enc.to_le_bytes());
    }
    out
}

fn generate_kuwo_secret(token: &str, key: &str) -> String {
    let mut n = String::new();
    for b in key.as_bytes() {
        n.push_str(&b.to_string());
    }
    let r = n.len() / 5;
    let nb = n.as_bytes();
    let mut o_str = String::new();
    for mult in 1..=4 {
        o_str.push(nb[mult * r] as char);
    }
    if 5 * r < n.len() {
        o_str.push(nb[5 * r] as char);
    }
    let o: i64 = o_str.parse().unwrap_or(2);
    let l: i64 = ((key.len() as f64) / 2.0).ceil() as i64;
    let c: i64 = (1i64 << 31) - 1;

    let d: u32 = rand::thread_rng().gen_range(0..100_000_000);
    n.push_str(&d.to_string());

    while n.len() > 10 {
        let (num1, num2): (i64, i64) = if n.len() - 10 > 19 {
            let a = n[10..11].parse().unwrap_or(0);
            let mut b: i64 = n[19..28].parse().unwrap_or(0);
            b = if b % 10 >= 5 { b / 10 + 1 } else { b / 10 };
            (a, b)
        } else {
            (n[..10].parse().unwrap_or(0), n[10..].parse().unwrap_or(0))
        };
        n = (num1 + num2).to_string();
    }

    let mut n_val: i64 = n.parse().unwrap_or(0);
    n_val = (o.wrapping_mul(n_val).wrapping_add(l)) % c;

    let mut out = String::new();
    for b in token.as_bytes() {
        let h = (*b as i64) ^ (((n_val as f64) / (c as f64) * 255.0).floor() as i64);
        out.push_str(&format!("{:02x}", h & 0xFF));
        n_val = (o.wrapping_mul(n_val).wrapping_add(l)) % c;
    }
    out.push_str(&format!("{:08x}", d));
    out
}

fn kuwo_id_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^kw(\d+)$").expect("valid kuwo id regex"))
}

fn kuwo_song_url_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"kuwo\.cn/play_detail/(\d+)").expect("valid kuwo url regex"))
}

fn kuwo_playlist_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"kuwo\.cn/playlist(?:_detail)?/(\d+)").expect("valid kuwo playlist regex")
    })
}

fn kuwo_dl_url_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r#"https?://[^\s"]+"#).expect("valid url regex"))
}

fn decode_basic_html_entities(s: &str) -> String {
    s.replace("&amp;", "&")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&nbsp;", " ")
        .trim()
        .to_string()
}

pub struct KuwoProvider {
    client: reqwest::Client,
    web_auth: RwLock<(String, String)>,
    web_auth_ready: RwLock<bool>,
}

impl Default for KuwoProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl KuwoProvider {
    pub fn new() -> Self {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(10))
            .user_agent("Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36")
            .build()
            .expect("build kuwo reqwest client");
        let default_secret = generate_kuwo_secret(KUWO_COOKIE_VAL, KUWO_COOKIE_KEY);
        let default_cookie = format!("{KUWO_COOKIE_KEY}={KUWO_COOKIE_VAL}");
        Self {
            client,
            web_auth: RwLock::new((default_cookie, default_secret)),
            web_auth_ready: RwLock::new(false),
        }
    }

    fn current_web_auth(&self) -> (String, String) {
        self.web_auth.read().clone()
    }

    async fn ensure_web_auth(&self, force_refresh: bool) -> (String, String) {
        if !force_refresh && *self.web_auth_ready.read() {
            return self.current_web_auth();
        }
        if let Ok(resp) = self.client.get("https://www.kuwo.cn/").send().await {
            for val in resp.headers().get_all(reqwest::header::SET_COOKIE) {
                if let Ok(s) = val.to_str() {
                    if let Some(first) = s.split(';').next() {
                        if let Some((k, v)) = first.trim().split_once('=') {
                            let k = k.trim();
                            let v = v.trim();
                            if k.starts_with("Hm_Iuvt_") && !v.is_empty() {
                                let secret = generate_kuwo_secret(v, k);
                                let cookie = format!("{k}={v}");
                                *self.web_auth.write() = (cookie.clone(), secret.clone());
                                *self.web_auth_ready.write() = true;
                                return (cookie, secret);
                            }
                        }
                    }
                }
            }
        }
        *self.web_auth_ready.write() = true;
        self.current_web_auth()
    }

    /// Official Kuwo Web `playUrl` API (returns full MP3s for free tracks and explicit JSON reason for VIP/offline).
    /// Returns `Ok(url)` on playable link, `Err((is_definitive_unavailable, err))` otherwise.
    async fn fetch_web_play_url(&self, rid: &str) -> std::result::Result<String, (bool, MiaosicError)> {
        for attempt in 0..2 {
            let (cookie, secret) = self.ensure_web_auth(attempt > 0).await;
            let req_id = Uuid::new_v4().to_string();
            let resp = self
                .client
                .get("https://www.kuwo.cn/api/v1/www/music/playUrl")
                .header("Referer", format!("https://www.kuwo.cn/play_detail/{rid}"))
                .header("Cookie", &cookie)
                .header("Secret", &secret)
                .query(&[
                    ("mid", rid),
                    ("type", "music"),
                    ("httpsStatus", "1"),
                    ("reqId", req_id.as_str()),
                    ("plat", "web_www"),
                    ("from", ""),
                ])
                .send()
                .await
                .map_err(|e| (false, MiaosicError::Http(e)))?;

            let json: serde_json::Value = resp
                .json()
                .await
                .map_err(|e| (false, MiaosicError::Http(e)))?;

            if json["code"].as_i64() == Some(200) {
                if let Some(u) = json["data"]["url"].as_str().filter(|s| !s.is_empty()) {
                    return Ok(u.to_string());
                }
            }

            // Refresh cookie+Secret once if rejected as illegal request
            if attempt == 0
                && json["success"].as_bool() == Some(false)
                && json["code"].is_null()
            {
                continue;
            }

            let code = json["code"].as_i64().unwrap_or(0);
            let msg = json["msg"]
                .as_str()
                .or_else(|| json["message"].as_str())
                .unwrap_or("酷我未返回可用直链")
                .to_string();
            let definitive = code == -1 || code == -1001;
            return Err((
                definitive,
                MiaosicError::ExternalApi {
                    provider: self.name().into(),
                    message: msg,
                },
            ));
        }

        Err((
            false,
            MiaosicError::ExternalApi {
                provider: self.name().into(),
                message: "酷我 Web 播放接口鉴权失败".into(),
            },
        ))
    }

    async fn check_non_stub(&self, url: &str) -> std::result::Result<(), MiaosicError> {
        // Guard against Kuwo's 16 KB (~2s) silent/VIP copyright placeholder MP3 stub
        if let Ok(head_resp) = self.client.head(url).send().await {
            if let Some(len) = head_resp
                .headers()
                .get(reqwest::header::CONTENT_LENGTH)
                .and_then(|v| v.to_str().ok())
                .and_then(|s| s.parse::<u64>().ok())
            {
                if len > 0 && len < 48_000 {
                    return Err(MiaosicError::ExternalApi {
                        provider: self.name().into(),
                        message: format!("酷我返回 {len}B VIP/版权占位片段，已跳过"),
                    });
                }
            }
        }
        Ok(())
    }

    async fn convert_url2(&self, rid: &str, format: &str) -> Result<String> {
        let query = format!(
            "user=0&corp=kuwo&source={KUWO_CONVERT_SOURCE}&p2p=1&type=convert_url2&sig=0&format={format}&rid={rid}"
        );
        let q_b64 = BASE64.encode(kuwo_des_encrypt(query.as_bytes()));
        let path = format!("/mobi.s?f=kuwo&q={}", urlencoding::encode(&q_b64));

        // Use raw HTTP/1.1 TCP request like miaosic because mobi.kuwo.cn returns non-standard headers
        let mut stream = tokio::time::timeout(
            Duration::from_secs(6),
            TcpStream::connect("mobi.kuwo.cn:80"),
        )
        .await
        .map_err(|_| MiaosicError::ExternalApi {
            provider: self.name().into(),
            message: "connect mobi.kuwo.cn timed out".into(),
        })??;

        let req = format!(
            "GET {path} HTTP/1.1\r\nHost: mobi.kuwo.cn\r\nUser-Agent: okhttp/3.10.0\r\nConnection: close\r\n\r\n"
        );
        stream.write_all(req.as_bytes()).await?;

        let mut buf = Vec::new();
        let _ = tokio::time::timeout(Duration::from_secs(8), stream.read_to_end(&mut buf)).await;
        let text = String::from_utf8_lossy(&buf);

        let url = kuwo_dl_url_regex()
            .find(&text)
            .map(|m| m.as_str().to_string())
            .ok_or_else(|| MiaosicError::ExternalApi {
                provider: self.name().into(),
                message: "酷我未返回可用直链".into(),
            })?;
        Ok(url)
    }
}

#[async_trait]
impl MediaProvider for KuwoProvider {
    fn name(&self) -> &'static str {
        "kuwo"
    }

    fn display_name(&self) -> &'static str {
        "酷我音乐"
    }

    fn qualities(&self) -> Vec<Quality> {
        vec![Quality::Standard, Quality::K128, Quality::K320, Quality::Sq]
    }

    async fn search(&self, keyword: &str, page: usize, size: usize) -> Result<Vec<MediaInfo>> {
        let (cookie, secret) = self.current_web_auth();
        let json: serde_json::Value = self
            .client
            .get("http://www.kuwo.cn/search/searchMusicBykeyWord/searchMusicBykeyWord")
            .header("Cookie", &cookie)
            .header("Secret", &secret)
            .query(&[
                ("vipver", "1"),
                ("client", "kt"),
                ("ft", "music"),
                ("cluster", "0"),
                ("strategy", "2012"),
                ("encoding", "utf8"),
                ("rformat", "json"),
                ("mobi", "1"),
                ("issubtitle", "1"),
                ("show_copyright_off", "1"),
                ("all", keyword),
                ("pn", &page.saturating_sub(1).to_string()),
                ("rn", &size.clamp(1, 30).to_string()),
            ])
            .send()
            .await?
            .json()
            .await?;

        let mut out = Vec::new();
        if let Some(items) = json["abslist"].as_array() {
            for v in items {
                let rid = v["DC_TARGETID"].as_str().unwrap_or_default();
                if rid.is_empty() {
                    continue;
                }
                let artist = decode_basic_html_entities(v["ARTIST"].as_str().unwrap_or_default());
                let pic_short = v["web_albumpic_short"].as_str().unwrap_or_default();
                let cover = if pic_short.is_empty() {
                    Picture::default()
                } else {
                    Picture::from_url(format!("https://img2.kuwo.cn/star/albumcover/{pic_short}"))
                };
                out.push(MediaInfo {
                    title: decode_basic_html_entities(v["SONGNAME"].as_str().unwrap_or_default()),
                    artist: artist.clone(),
                    artists: if artist.is_empty() { vec![] } else { vec![artist] },
                    album: decode_basic_html_entities(v["ALBUM"].as_str().unwrap_or_default()),
                    cover,
                    duration_secs: v["DURATION"]
                        .as_str()
                        .and_then(|s| s.parse::<u64>().ok())
                        .or_else(|| v["DURATION"].as_u64()),
                    media_kind: MediaKind::Audio,
                    meta: MediaMeta::new(self.name(), rid),
                });
            }
        }
        Ok(out)
    }

    fn match_media(&self, input: &str) -> Option<MediaMeta> {
        let trimmed = input.trim();
        if let Some(cap) = kuwo_song_url_regex().captures(trimmed) {
            return Some(MediaMeta::new(self.name(), cap.get(1)?.as_str()));
        }
        if let Some(cap) = kuwo_id_regex().captures(trimmed) {
            return Some(MediaMeta::new(self.name(), cap.get(1)?.as_str()));
        }
        None
    }

    async fn get_media_info(&self, meta: &MediaMeta) -> Result<MediaInfo> {
        let (cookie, secret) = self.ensure_web_auth(false).await;
        let json: serde_json::Value = self
            .client
            .get("http://www.kuwo.cn/api/www/music/musicInfo")
            .header("Cookie", &cookie)
            .header("Secret", &secret)
            .query(&[("httpsStatus", "1"), ("mid", &meta.identifier)])
            .send()
            .await?
            .json()
            .await?;

        let d = &json["data"];
        if d["musicrid"].as_str().unwrap_or_default().is_empty() {
            return Err(MiaosicError::NotFound(meta.id()));
        }
        let artist = decode_basic_html_entities(d["artist"].as_str().unwrap_or_default());
        Ok(MediaInfo {
            title: decode_basic_html_entities(d["name"].as_str().unwrap_or_default()),
            artist: artist.clone(),
            artists: if artist.is_empty() { vec![] } else { vec![artist] },
            album: decode_basic_html_entities(d["album"].as_str().unwrap_or_default()),
            cover: Picture::from_url(d["pic"].as_str().unwrap_or_default()),
            duration_secs: d["duration"].as_u64(),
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
        // 1. Primary: Official Web playUrl API (dynamic Hm_Iuvt Cookie + LCG Secret)
        // Works reliably for free tracks across all regions and reports clear VIP/offline messages.
        let mut last_err = match self.fetch_web_play_url(&meta.identifier).await {
            Ok(url) => {
                if let Err(e) = self.check_non_stub(&url).await {
                    Some(e)
                } else {
                    let mime = if url.contains(".flac") {
                        "audio/flac"
                    } else if url.contains(".aac") || url.contains(".m4a") {
                        "audio/mp4"
                    } else {
                        "audio/mpeg"
                    };
                    return Ok(vec![MediaUrl {
                        url,
                        quality: Quality::K128,
                        stream_kind: MediaKind::Audio,
                        headers: HashMap::new(),
                        mime_type: Some(mime.into()),
                    }]);
                }
            }
            Err((true, definitive_err)) => {
                // Song is definitively VIP/paid or offline — avoid mobi.s 16KB stub
                return Err(definitive_err);
            }
            Err((false, e)) => Some(e),
        };

        // 2. Fallback: mobi.kuwo.cn DES-encrypted convert_url2 (with strict 48KB stub guard)
        let candidates: Vec<(&str, Quality, &str)> = if quality == Quality::Sq {
            vec![
                ("flac", Quality::Sq, "audio/flac"),
                ("mp3", Quality::K320, "audio/mpeg"),
            ]
        } else {
            vec![("mp3", Quality::K320, "audio/mpeg")]
        };

        for (fmt, q, mime) in candidates {
            match self.convert_url2(&meta.identifier, fmt).await {
                Ok(url) => {
                    if let Err(e) = self.check_non_stub(&url).await {
                        last_err = Some(e);
                        continue;
                    }
                    return Ok(vec![MediaUrl {
                        url,
                        quality: q,
                        stream_kind: MediaKind::Audio,
                        headers: HashMap::new(),
                        mime_type: Some(mime.into()),
                    }]);
                }
                Err(e) => last_err = Some(e),
            }
        }
        Err(last_err.unwrap_or_else(|| MiaosicError::ExternalApi {
            provider: self.name().into(),
            message: "酷我拉流失败".into(),
        }))
    }

    async fn get_media_lyrics(&self, meta: &MediaMeta) -> Result<Vec<Lyrics>> {
        let (cookie, _) = self.current_web_auth();
        let json: serde_json::Value = match self
            .client
            .get("https://kuwo.cn/openapi/v1/www/lyric/getlyric")
            .header("Cookie", &cookie)
            .query(&[("musicId", &meta.identifier)])
            .send()
            .await
        {
            Ok(r) => match r.json::<serde_json::Value>().await {
                Ok(v) if v["data"]["lrclist"].is_array() => v,
                _ => {
                    self.client
                        .get("http://m.kuwo.cn/newh5/singles/songinfoandlrc")
                        .header("Cookie", &cookie)
                        .query(&[("musicId", &meta.identifier)])
                        .send()
                        .await?
                        .json()
                        .await?
                }
            },
            Err(_) => {
                self.client
                    .get("http://m.kuwo.cn/newh5/singles/songinfoandlrc")
                    .header("Cookie", &cookie)
                    .query(&[("musicId", &meta.identifier)])
                    .send()
                    .await?
                    .json()
                    .await?
            }
        };

        let mut lines = Vec::new();
        if let Some(arr) = json["data"]["lrclist"].as_array() {
            for item in arr {
                let sec: f64 = item["time"]
                    .as_str()
                    .and_then(|s| s.parse().ok())
                    .unwrap_or(0.0);
                let text = item["lineLyric"].as_str().unwrap_or_default();
                let m = (sec / 60.0).floor() as u64;
                let s = sec - (m as f64) * 60.0;
                lines.push(format!("[{m:02}:{s:05.2}]{text}"));
            }
        }
        if lines.is_empty() {
            return Ok(Vec::new());
        }
        Ok(vec![parse_lrc_auto_lang(&lines.join("\n"))])
    }

    fn match_playlist(&self, input: &str) -> Option<MediaMeta> {
        if let Some(cap) = kuwo_playlist_regex().captures(input.trim()) {
            return Some(MediaMeta::new(self.name(), cap.get(1)?.as_str()));
        }
        None
    }

    async fn get_playlist(&self, meta: &MediaMeta) -> Result<Playlist> {
        let (cookie, _) = self.current_web_auth();
        let json: serde_json::Value = self
            .client
            .get("http://nplserver.kuwo.cn/pl.svc")
            .header("Cookie", &cookie)
            .query(&[
                ("op", "getlistinfo"),
                ("pid", &meta.identifier),
                ("pn", "0"),
                ("rn", "100"),
                ("encode", "utf8"),
                ("keyset", "pl2012"),
                ("identity", "kuwo"),
                ("pcmp4", "1"),
                ("vipver", "1"),
                ("newver", "1"),
            ])
            .send()
            .await?
            .json()
            .await?;

        let title = json["title"]
            .as_str()
            .or_else(|| json["name"].as_str())
            .or_else(|| json["listname"].as_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("酷我歌单")
            .to_string();

        let mut medias = Vec::new();
        if let Some(list) = json["musiclist"].as_array() {
            for item in list {
                let raw_id = item["id"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .or_else(|| item["musicrid"].as_str())
                    .unwrap_or_default();
                let rid = raw_id.strip_prefix("MUSIC_").unwrap_or(raw_id);
                if rid.is_empty() {
                    continue;
                }
                let artist = decode_basic_html_entities(
                    item["artist"]
                        .as_str()
                        .or_else(|| item["artist_name"].as_str())
                        .unwrap_or_default(),
                );
                let raw_pic = item["albumpic"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .or_else(|| item["pic"].as_str())
                    .unwrap_or_default();
                let cover = if raw_pic.starts_with("http") {
                    Picture::from_url(raw_pic)
                } else if !raw_pic.is_empty() {
                    Picture::from_url(format!(
                        "https://img2.kuwo.cn/star/albumcover/{}",
                        raw_pic.trim_start_matches('/')
                    ))
                } else {
                    Picture::default()
                };
                medias.push(MediaInfo {
                    title: decode_basic_html_entities(
                        item["name"]
                            .as_str()
                            .or_else(|| item["song_name"].as_str())
                            .unwrap_or_default(),
                    ),
                    artist: artist.clone(),
                    artists: if artist.is_empty() { vec![] } else { vec![artist] },
                    album: decode_basic_html_entities(item["album"].as_str().unwrap_or_default()),
                    cover,
                    duration_secs: item["duration"].as_u64(),
                    media_kind: MediaKind::Audio,
                    meta: MediaMeta::new(self.name(), rid),
                });
            }
        }

        Ok(Playlist {
            title,
            medias,
            meta: meta.clone(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kuwo_des_encrypt_decrypt_roundtrip_works() {
        let plain = b"user=0&corp=kuwo&type=convert_url2&format=mp3&rid=123456";
        let ct = kuwo_des_encrypt(plain);
        assert_eq!(ct.len() % 8, 0);
        let pt = kuwo_des_decrypt(&ct);
        assert!(pt.starts_with(plain));
    }

    #[test]
    fn matches_kuwo_ids_and_urls() {
        let p = KuwoProvider::new();
        assert_eq!(p.match_media("kw228908").unwrap().identifier, "228908");
        assert_eq!(
            p.match_media("https://www.kuwo.cn/play_detail/228908")
                .unwrap()
                .identifier,
            "228908"
        );
        assert_eq!(
            p.match_playlist("https://www.kuwo.cn/playlist_detail/1082685104")
                .unwrap()
                .identifier,
            "1082685104"
        );
    }
}
