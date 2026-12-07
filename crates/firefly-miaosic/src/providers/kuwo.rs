use crate::error::{MiaosicError, Result};
use crate::lyric::{
    detect_lyric_lang, is_metadata_credit_line, parse_lrc_auto_lang, sanitize_translation_text,
    LyricLine, Lyrics,
};
use crate::{
    MediaInfo, MediaKind, MediaMeta, MediaProvider, MediaUrl, Picture, Playlist,
    ProviderAuthStatus, QrLoginPollResult, QrLoginSession, QrLoginStatus, Quality,
};
use async_trait::async_trait;
use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use parking_lot::RwLock;
use rand::Rng;
use regex::Regex;
use serde::{Deserialize, Serialize};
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
const KUWO_QQ_CLIENT_ID: &str = "100243533";
const KUWO_QQ_REDIRECT_URI: &str =
    "http://i.kuwo.cn/US/platform/qq.jsp?f=web&callbackUrl=https%3A%2F%2Fwww.kuwo.cn%2Fcallback";
const KUWO_WX_APPID: &str = "wx41c1275bb3e28427";
const KUWO_WX_REDIRECT_URI: &str =
    "http://i.kuwo.cn/US/platform/WeixinCallback.jsp?f=web&callbackUrl=https%3A%2F%2Fwww.kuwo.cn%2Fcallback";
const KUWO_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct KuwoCredential {
    #[serde(default)]
    userid: String,
    #[serde(default)]
    websid: String,
    #[serde(default)]
    sid: String,
    #[serde(default)]
    t3: String,
    #[serde(default)]
    t3kwid: String,
    #[serde(default)]
    uname3: String,
    #[serde(default)]
    username: String,
    #[serde(default)]
    logintype: String,
    #[serde(default)]
    raw_cookies: HashMap<String, String>,
}

impl KuwoCredential {
    fn is_valid(&self) -> bool {
        !self.userid.is_empty() && (!self.websid.is_empty() || !self.sid.is_empty())
    }

    fn display_nickname(&self) -> String {
        let raw = if !self.uname3.is_empty() {
            &self.uname3
        } else if !self.username.is_empty() {
            &self.username
        } else {
            ""
        };
        let decoded = urlencoding::decode(raw)
            .map(|c| c.into_owned())
            .unwrap_or_else(|_| raw.to_string());
        if !decoded.trim().is_empty() {
            decoded.trim().to_string()
        } else if !self.userid.is_empty() {
            format!("酷我 UID {}", self.userid)
        } else {
            "酷我用户".to_string()
        }
    }

    fn apply_kv(&mut self, key: &str, val: &str) {
        let k = key.trim();
        let v = val.trim();
        if k.is_empty() || v.is_empty() {
            return;
        }
        self.raw_cookies.insert(k.to_string(), v.to_string());
        match k {
            "userid" => self.userid = v.to_string(),
            "websid" => self.websid = v.to_string(),
            "sid" => self.sid = v.to_string(),
            "t3" => self.t3 = v.to_string(),
            "t3kwid" => self.t3kwid = v.to_string(),
            "uname3" => self.uname3 = v.to_string(),
            "username" => self.username = v.to_string(),
            "logintype" => self.logintype = v.to_string(),
            _ => {}
        }
    }

    fn to_cookie_header(&self) -> String {
        let mut pairs: Vec<String> = self
            .raw_cookies
            .iter()
            .filter(|(k, v)| !k.starts_with("Hm_Iuvt_") && !v.is_empty())
            .map(|(k, v)| format!("{k}={v}"))
            .collect();
        if !self.userid.is_empty() && !self.raw_cookies.contains_key("userid") {
            pairs.push(format!("userid={}", self.userid));
        }
        if !self.websid.is_empty() && !self.raw_cookies.contains_key("websid") {
            pairs.push(format!("websid={}", self.websid));
        }
        if !self.sid.is_empty() && !self.raw_cookies.contains_key("sid") {
            pairs.push(format!("sid={}", self.sid));
        }
        pairs.join("; ")
    }
}

fn kw_hash33(s: &str, mut hash: u32) -> u32 {
    for &b in s.as_bytes() {
        hash = hash.wrapping_add(hash << 5).wrapping_add(b as u32);
    }
    hash & 0x7fff_ffff
}

fn kw_ptui_cb_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"ptuiCB\('([^']*)','[^']*','([^']*)','[^']*','([^']*)'")
            .expect("valid ptuiCB regex")
    })
}

fn kw_wx_uuid_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"/connect/qrcode/([A-Za-z0-9_-]+)").expect("valid wx uuid regex"))
}

fn kw_wx_errcode_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"wx_errcode\s*=\s*(\d+)").expect("valid wx errcode regex"))
}

fn kw_wx_code_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r#"wx_code\s*=\s*['"]([^'"]*)['"]"#).expect("valid wx code regex"))
}

fn kw_js_cookie_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r#"document\.cookie\s*=\s*["']([^"'=;]+)=([^"';]+)"#).expect("valid js cookie regex")
    })
}

fn kw_extract_set_cookie(resp: &reqwest::Response, name: &str) -> Option<String> {
    for val in resp.headers().get_all(reqwest::header::SET_COOKIE) {
        if let Ok(s) = val.to_str() {
            if let Some(first) = s.split(';').next() {
                if let Some((k, v)) = first.trim().split_once('=') {
                    if k.trim() == name {
                        return Some(v.trim().to_string());
                    }
                }
            }
        }
    }
    None
}

fn kw_collect_set_cookies(resp: &reqwest::Response) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for val in resp.headers().get_all(reqwest::header::SET_COOKIE) {
        if let Ok(s) = val.to_str() {
            if let Some(first) = s.split(';').next() {
                if let Some((k, v)) = first.trim().split_once('=') {
                    let k = k.trim();
                    let v = v.trim();
                    if !k.is_empty() && !v.is_empty() {
                        out.push((k.to_string(), v.to_string()));
                    }
                }
            }
        }
    }
    out
}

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
        let (num1, num2): (u128, u128) = if n.len() - 10 > 19 {
            let a = n[10..11].parse().unwrap_or(0);
            let mut b: u128 = n[19..28].parse().unwrap_or(0);
            b = if b % 10 >= 5 { b / 10 + 1 } else { b / 10 };
            (a, b)
        } else {
            (n[..10].parse().unwrap_or(0), n[10..].parse().unwrap_or(0))
        };
        n = num1.saturating_add(num2).to_string();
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
        Regex::new(r"kuwo\.cn/(?:(?:[^?#\s]*/)?playlist(?:_detail)?/(\d+)|[^#\s]*?[?&]pid=(\d+))")
            .expect("valid kuwo playlist regex")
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

fn parse_kuwo_lrclist(arr: &[serde_json::Value]) -> Vec<Lyrics> {
    let mut entries: Vec<(f64, String)> = Vec::with_capacity(arr.len());
    for item in arr {
        let raw_sec: f64 = item["time"]
            .as_str()
            .and_then(|s| s.parse().ok())
            .or_else(|| item["time"].as_f64())
            .unwrap_or(0.0);
        let sec = if raw_sec.is_finite() {
            raw_sec.clamp(0.0, 864_000.0)
        } else {
            0.0
        };
        let text = decode_basic_html_entities(item["lineLyric"].as_str().unwrap_or_default());
        entries.push((sec, text));
    }
    if entries.is_empty() {
        return Vec::new();
    }

    // Kuwo bilingual lyrics interleave `[orig_0 @ t0, trans_0 @ t1, orig_1 @ t1, trans_1 @ t2, ...]`,
    // where each translation entry at index `2k+1` carries the NEXT line's timestamp `t_{k+1}`!
    // Supports both even-length and odd-length lists (trailing untranslated final line).
    let pair_count = entries.len() / 2;
    let is_interleaved_bilingual = if entries.len() >= 4 {
        let checks = pair_count.saturating_sub(if entries.len() % 2 == 0 { 1 } else { 0 });
        let mut matched = 0usize;
        for k in 0..checks {
            if (entries[2 * k + 1].0 - entries[2 * k + 2].0).abs() < 0.05 {
                matched += 1;
            }
        }
        checks > 0 && matched * 10 >= checks * 6
    } else {
        false
    };

    if is_interleaved_bilingual {
        let mut primary_lines = Vec::with_capacity((entries.len() + 1) / 2);
        let mut trans_lines = Vec::new();
        for k in 0..pair_count {
            let (orig_time, ref orig_text) = entries[2 * k];
            primary_lines.push(LyricLine::simple(orig_time, orig_text.clone()));
            let tr = sanitize_translation_text(&entries[2 * k + 1].1);
            if !tr.is_empty() {
                trans_lines.push(LyricLine::simple(orig_time, tr));
            }
        }
        if entries.len() % 2 == 1 {
            let (orig_time, ref orig_text) = entries[entries.len() - 1];
            primary_lines.push(LyricLine::simple(orig_time, orig_text.clone()));
        }
        primary_lines.sort_by(|a, b| a.time.total_cmp(&b.time));
        trans_lines.sort_by(|a, b| a.time.total_cmp(&b.time));
        let sung_sample: String = primary_lines
            .iter()
            .filter(|l| !is_metadata_credit_line(&l.text))
            .map(|l| l.text.as_str())
            .collect();
        let lang = detect_lyric_lang(&sung_sample);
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
        return out;
    }

    // Standard single-language Kuwo lrclist
    let mut lrc_lines = Vec::with_capacity(entries.len());
    for (sec, text) in entries {
        let m = (sec / 60.0).floor() as u64;
        let s = sec - (m as f64) * 60.0;
        lrc_lines.push(format!("[{m:02}:{s:05.2}]{text}"));
    }
    let parsed = parse_lrc_auto_lang(&lrc_lines.join("\n"));
    if parsed.lines.is_empty() {
        Vec::new()
    } else {
        vec![parsed]
    }
}

pub struct KuwoProvider {
    client: reqwest::Client,
    no_redirect_client: reqwest::Client,
    wx_poll_client: reqwest::Client,
    web_auth: RwLock<(String, String)>,
    web_auth_ready: RwLock<bool>,
    cred: RwLock<KuwoCredential>,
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
            .user_agent(KUWO_UA)
            .build()
            .expect("build kuwo reqwest client");
        let no_redirect_client = reqwest::Client::builder()
            .timeout(Duration::from_secs(12))
            .redirect(reqwest::redirect::Policy::none())
            .user_agent(KUWO_UA)
            .build()
            .expect("build kuwo no-redirect client");
        let wx_poll_client = reqwest::Client::builder()
            .timeout(Duration::from_secs(4))
            .user_agent(KUWO_UA)
            .build()
            .expect("build kuwo wx poll client");
        let default_secret = generate_kuwo_secret(KUWO_COOKIE_VAL, KUWO_COOKIE_KEY);
        let default_cookie = format!("{KUWO_COOKIE_KEY}={KUWO_COOKIE_VAL}");
        Self {
            client,
            no_redirect_client,
            wx_poll_client,
            web_auth: RwLock::new((default_cookie, default_secret)),
            web_auth_ready: RwLock::new(false),
            cred: RwLock::new(KuwoCredential::default()),
        }
    }

    fn current_web_auth(&self) -> (String, String) {
        let (base_cookie, secret) = self.web_auth.read().clone();
        let user_cookie = self.cred.read().to_cookie_header();
        if user_cookie.is_empty() {
            (base_cookie, secret)
        } else {
            (format!("{base_cookie}; {user_cookie}"), secret)
        }
    }

    /// Follow OAuth callback URL (`i.kuwo.cn/US/platform/qq.jsp` or `WeixinCallback.jsp`) across
    /// all 302 redirect hops without losing any intermediate `Set-Cookie` headers.
    async fn complete_kuwo_callback(&self, start_url: &str, login_kind: &str) -> Result<QrLoginPollResult> {
        let mut current_url = start_url.to_string();
        let mut jar: HashMap<String, String> = HashMap::new();
        let mut next_cred = KuwoCredential::default();
        next_cred.logintype = login_kind.to_string();

        for _ in 0..8 {
            let cookie_hdr: String = jar
                .iter()
                .map(|(k, v)| format!("{k}={v}"))
                .collect::<Vec<_>>()
                .join("; ");
            let mut req = self
                .no_redirect_client
                .get(&current_url)
                .header("Referer", "https://www.kuwo.cn/");
            if !cookie_hdr.is_empty() {
                req = req.header("Cookie", cookie_hdr);
            }
            let resp = req.send().await?;
            for (k, v) in kw_collect_set_cookies(&resp) {
                jar.insert(k.clone(), v.clone());
                next_cred.apply_kv(&k, &v);
            }
            let status = resp.status();
            let loc = resp
                .headers()
                .get(reqwest::header::LOCATION)
                .and_then(|v| v.to_str().ok())
                .map(|s| s.to_string());
            let body = resp.text().await.unwrap_or_default();

            // Also scan HTML/JS for inline `document.cookie = "key=val"` set by legacy JSP callbacks
            for cap in kw_js_cookie_regex().captures_iter(&body) {
                if let (Some(k), Some(v)) = (cap.get(1), cap.get(2)) {
                    jar.insert(k.as_str().trim().to_string(), v.as_str().trim().to_string());
                    next_cred.apply_kv(k.as_str(), v.as_str());
                }
            }

            if status.is_redirection() {
                if let Some(next_loc) = loc {
                    if let Ok(base) = url::Url::parse(&current_url) {
                        if let Ok(resolved) = base.join(&next_loc) {
                            current_url = resolved.to_string();
                            continue;
                        }
                    }
                    current_url = next_loc;
                    continue;
                }
            }
            break;
        }

        if !next_cred.is_valid() {
            return Ok(QrLoginPollResult {
                status: QrLoginStatus::Error,
                message: "酷我回调未返回有效的 userid / websid，请重试扫码或手动粘贴 Cookie".into(),
                nickname: None,
            });
        }

        let nick = next_cred.display_nickname();
        *self.cred.write() = next_cred;
        Ok(QrLoginPollResult {
            status: QrLoginStatus::Success,
            message: format!("酷我音乐（{login_kind}）扫码登录成功"),
            nickname: Some(nick),
        })
    }

    async fn start_qq_qr(&self) -> Result<QrLoginSession> {
        let t: f64 = rand::thread_rng().gen();
        let resp = self
            .client
            .get("https://ssl.ptlogin2.qq.com/ptqrshow")
            .query(&[
                ("appid", "716027609"),
                ("e", "2"),
                ("l", "M"),
                ("s", "3"),
                ("d", "72"),
                ("v", "4"),
                ("t", &t.to_string()),
                ("daid", "383"),
                ("pt_3rd_aid", KUWO_QQ_CLIENT_ID),
            ])
            .header("Referer", "https://ssl.ptlogin2.qq.com/")
            .send()
            .await?;

        let qrsig = kw_extract_set_cookie(&resp, "qrsig").ok_or_else(|| {
            MiaosicError::ExternalApi {
                provider: self.name().into(),
                message: "获取酷我 QQ 登录二维码失败：未返回 qrsig".into(),
            }
        })?;
        let png_bytes = resp.bytes().await?;
        if png_bytes.is_empty() {
            return Err(MiaosicError::ExternalApi {
                provider: self.name().into(),
                message: "酷我 QQ 登录二维码图像为空".into(),
            });
        }
        Ok(QrLoginSession {
            provider: self.name().into(),
            url: String::new(),
            key: qrsig,
            channel: Some("qq".into()),
            image_data_url: Some(format!("data:image/png;base64,{}", BASE64.encode(&png_bytes))),
        })
    }

    async fn poll_qq_qr(&self, session: &QrLoginSession) -> Result<QrLoginPollResult> {
        let ptqrtoken = kw_hash33(&session.key, 0).to_string();
        let action = format!("0-0-{}", chrono::Utc::now().timestamp_millis());
        let body = self
            .client
            .get("https://ssl.ptlogin2.qq.com/ptqrlogin")
            .query(&[
                ("u1", "https://graph.qq.com/oauth2.0/login_jump"),
                ("ptqrtoken", ptqrtoken.as_str()),
                ("ptredirect", "0"),
                ("h", "1"),
                ("t", "1"),
                ("g", "1"),
                ("from_ui", "1"),
                ("ptlang", "2052"),
                ("action", action.as_str()),
                ("js_ver", "20102616"),
                ("js_type", "1"),
                ("pt_uistyle", "40"),
                ("aid", "716027609"),
                ("daid", "383"),
                ("pt_3rd_aid", KUWO_QQ_CLIENT_ID),
                ("has_onekey", "1"),
            ])
            .header("Referer", "https://xui.ptlogin2.qq.com/")
            .header("Cookie", format!("qrsig={}", session.key))
            .send()
            .await?
            .text()
            .await?;

        let Some(caps) = kw_ptui_cb_regex().captures(&body) else {
            return Ok(QrLoginPollResult {
                status: QrLoginStatus::Error,
                message: "无法解析酷我 QQ 扫码状态".into(),
                nickname: None,
            });
        };
        let code: i32 = caps.get(1).and_then(|m| m.as_str().parse().ok()).unwrap_or(-1);
        let jump_url = caps.get(2).map(|m| m.as_str()).unwrap_or_default();
        let msg = caps.get(3).map(|m| m.as_str()).unwrap_or_default();

        match code {
            0 => self.authorize_kuwo_qq_jump(jump_url).await,
            66 => Ok(QrLoginPollResult {
                status: QrLoginStatus::Pending,
                message: "请使用手机 QQ 扫描二维码授权酷我音乐".into(),
                nickname: None,
            }),
            67 => Ok(QrLoginPollResult {
                status: QrLoginStatus::Scanned,
                message: "已扫码，请在手机 QQ 上确认登录酷我".into(),
                nickname: None,
            }),
            65 => Ok(QrLoginPollResult {
                status: QrLoginStatus::Expired,
                message: "QQ 二维码已过期，请重新获取".into(),
                nickname: None,
            }),
            68 => Ok(QrLoginPollResult {
                status: QrLoginStatus::Error,
                message: "已取消 / 拒绝授权".into(),
                nickname: None,
            }),
            _ => Ok(QrLoginPollResult {
                status: QrLoginStatus::Pending,
                message: if msg.is_empty() {
                    format!("等待确认 ({code})")
                } else {
                    msg.to_string()
                },
                nickname: None,
            }),
        }
    }

    async fn authorize_kuwo_qq_jump(&self, jump_url: &str) -> Result<QrLoginPollResult> {
        let jump_resp = self
            .no_redirect_client
            .get(jump_url)
            .header("Referer", "https://xui.ptlogin2.qq.com/")
            .send()
            .await?;
        let p_skey = kw_extract_set_cookie(&jump_resp, "p_skey").ok_or_else(|| {
            MiaosicError::AuthRequired("酷我 QQ OAuth 授权失败：未返回 p_skey".into())
        })?;
        let cookies_hdr: String = kw_collect_set_cookies(&jump_resp)
            .into_iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect::<Vec<_>>()
            .join("; ");
        let g_tk = kw_hash33(&p_skey, 5381).to_string();
        let auth_time = chrono::Utc::now().timestamp_millis().to_string();
        let ui = Uuid::new_v4().to_string();

        let auth_resp = self
            .no_redirect_client
            .post("https://graph.qq.com/oauth2.0/authorize")
            .header("Referer", "https://xui.ptlogin2.qq.com/")
            .header("Cookie", cookies_hdr)
            .form(&[
                ("response_type", "code"),
                ("client_id", KUWO_QQ_CLIENT_ID),
                ("redirect_uri", KUWO_QQ_REDIRECT_URI),
                ("scope", "get_user_info,add_share"),
                ("state", "state"),
                ("switch", ""),
                ("from_ptlogin", "1"),
                ("src", "1"),
                ("update_auth", "1"),
                ("openapi", "1010_1030"),
                ("g_tk", g_tk.as_str()),
                ("auth_time", auth_time.as_str()),
                ("ui", ui.as_str()),
            ])
            .send()
            .await?;

        let location = auth_resp
            .headers()
            .get(reqwest::header::LOCATION)
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default()
            .to_string();
        if location.is_empty() {
            return Err(MiaosicError::AuthRequired(
                "酷我 QQ OAuth 授权失败：未返回回调地址".into(),
            ));
        }
        self.complete_kuwo_callback(&location, "qq").await
    }

    async fn start_wechat_qr(&self) -> Result<QrLoginSession> {
        let html = self
            .client
            .get("https://open.weixin.qq.com/connect/qrconnect")
            .query(&[
                ("appid", KUWO_WX_APPID),
                ("redirect_uri", KUWO_WX_REDIRECT_URI),
                ("response_type", "code"),
                ("scope", "snsapi_login"),
                ("state", "STATE"),
            ])
            .header("Referer", "https://www.kuwo.cn/")
            .send()
            .await?
            .text()
            .await?;

        let uuid = kw_wx_uuid_regex()
            .captures(&html)
            .and_then(|c| c.get(1))
            .map(|m| m.as_str().to_string())
            .ok_or_else(|| MiaosicError::ExternalApi {
                provider: self.name().into(),
                message: "获取酷我微信登录二维码 uuid 失败".into(),
            })?;

        let img_data_url = match self
            .client
            .get(format!("https://open.weixin.qq.com/connect/qrcode/{uuid}"))
            .header("Referer", "https://open.weixin.qq.com/connect/qrconnect")
            .send()
            .await
        {
            Ok(resp) => match resp.bytes().await {
                Ok(b) if !b.is_empty() => Some(format!("data:image/jpeg;base64,{}", BASE64.encode(&b))),
                _ => None,
            },
            Err(_) => None,
        };

        Ok(QrLoginSession {
            provider: self.name().into(),
            url: format!("https://open.weixin.qq.com/connect/confirm?uuid={uuid}"),
            key: uuid,
            channel: Some("wechat".into()),
            image_data_url: img_data_url,
        })
    }

    async fn poll_wechat_qr(&self, session: &QrLoginSession) -> Result<QrLoginPollResult> {
        let ts = chrono::Utc::now().timestamp_millis().to_string();
        let resp = match self
            .wx_poll_client
            .get("https://lp.open.weixin.qq.com/connect/l/qrconnect")
            .query(&[("uuid", session.key.as_str()), ("_", ts.as_str())])
            .header("Referer", "https://open.weixin.qq.com/")
            .send()
            .await
        {
            Ok(r) => r,
            Err(e) if e.is_timeout() => {
                return Ok(QrLoginPollResult {
                    status: QrLoginStatus::Pending,
                    message: "请使用手机微信扫描二维码授权酷我音乐".into(),
                    nickname: None,
                });
            }
            Err(e) => return Err(MiaosicError::Http(e)),
        };

        let body = resp.text().await?;
        let errcode = kw_wx_errcode_regex()
            .captures(&body)
            .and_then(|c| c.get(1))
            .and_then(|m| m.as_str().parse::<i32>().ok())
            .unwrap_or(408);

        match errcode {
            405 => {
                let code = kw_wx_code_regex()
                    .captures(&body)
                    .and_then(|c| c.get(1))
                    .map(|m| m.as_str().to_string())
                    .unwrap_or_default();
                if code.is_empty() {
                    return Ok(QrLoginPollResult {
                        status: QrLoginStatus::Error,
                        message: "微信授权未返回 code".into(),
                        nickname: None,
                    });
                }
                let cb_url = format!("{KUWO_WX_REDIRECT_URI}&code={}", urlencoding::encode(&code));
                self.complete_kuwo_callback(&cb_url, "wechat").await
            }
            404 => Ok(QrLoginPollResult {
                status: QrLoginStatus::Scanned,
                message: "微信已扫码，请在手机端确认登录酷我".into(),
                nickname: None,
            }),
            402 | 403 => Ok(QrLoginPollResult {
                status: QrLoginStatus::Expired,
                message: "微信二维码已过期或被取消，请重新获取".into(),
                nickname: None,
            }),
            _ => Ok(QrLoginPollResult {
                status: QrLoginStatus::Pending,
                message: "请使用手机微信扫描二维码授权酷我音乐".into(),
                nickname: None,
            }),
        }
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
                                *self.web_auth.write() = (cookie, secret);
                                *self.web_auth_ready.write() = true;
                                return self.current_web_auth();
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
        let uid_str = {
            let c = self.cred.read();
            if c.userid.is_empty() {
                "0".to_string()
            } else {
                c.userid.clone()
            }
        };
        let query = format!(
            "user={uid_str}&corp=kuwo&source={KUWO_CONVERT_SOURCE}&p2p=1&type=convert_url2&sig=0&format={format}&rid={rid}"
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
        // When lossless FLAC is explicitly requested, probe `convert_url2("flac")` first (with 48KB stub guard)
        if quality == Quality::Sq {
            if let Ok(url) = self.convert_url2(&meta.identifier, "flac").await {
                if self.check_non_stub(&url).await.is_ok() {
                    return Ok(vec![MediaUrl {
                        url,
                        quality: Quality::Sq,
                        stream_kind: MediaKind::Audio,
                        headers: HashMap::new(),
                        mime_type: Some("audio/flac".into()),
                    }]);
                }
            }
        }

        // 1. Primary: Official Web playUrl API (dynamic Hm_Iuvt Cookie + LCG Secret)
        // Works reliably for free tracks across all regions and reports clear VIP/offline messages.
        let mut last_err = match self.fetch_web_play_url(&meta.identifier).await {
            Ok(url) => {
                if let Err(e) = self.check_non_stub(&url).await {
                    Some(e)
                } else {
                    let (q_out, mime) = if url.contains(".flac") {
                        (Quality::Sq, "audio/flac")
                    } else if url.contains(".aac") || url.contains(".m4a") {
                        (Quality::K192, "audio/mp4")
                    } else if quality == Quality::K320 {
                        (Quality::K320, "audio/mpeg")
                    } else {
                        (Quality::K128, "audio/mpeg")
                    };
                    return Ok(vec![MediaUrl {
                        url,
                        quality: q_out,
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

        let Some(arr) = json["data"]["lrclist"].as_array() else {
            return Ok(Vec::new());
        };
        Ok(parse_kuwo_lrclist(arr))
    }

    fn match_playlist(&self, input: &str) -> Option<MediaMeta> {
        let cap = kuwo_playlist_regex().captures(input.trim())?;
        let id = cap.get(1).or_else(|| cap.get(2))?.as_str();
        Some(MediaMeta::new(self.name(), id))
    }

    async fn resolve_playlist(&self, input: &str) -> Result<Option<MediaMeta>> {
        if let Some(meta) = self.match_playlist(input) {
            return Ok(Some(meta));
        }
        let Some(url) = crate::extract_first_http_url(input) else {
            return Ok(None);
        };
        if !crate::url_host_matches(&url, &["kuwo.cn"]) {
            return Ok(None);
        }
        let resp = match self
            .client
            .get(&url)
            .header("Referer", "https://www.kuwo.cn/")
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
        }
        Ok(None)
    }

    async fn get_playlist(&self, meta: &MediaMeta) -> Result<Playlist> {
        let (cookie, _) = self.current_web_auth();
        let mut title = format!("酷我歌单 {}", meta.identifier);
        let mut medias = Vec::new();

        for page in 0..10usize {
            let pn = page.to_string();
            let json: serde_json::Value = self
                .client
                .get("http://nplserver.kuwo.cn/pl.svc")
                .header("Cookie", &cookie)
                .query(&[
                    ("op", "getlistinfo"),
                    ("pid", meta.identifier.as_str()),
                    ("pn", pn.as_str()),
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

            if page == 0 {
                if let Some(t) = json["title"]
                    .as_str()
                    .or_else(|| json["name"].as_str())
                    .or_else(|| json["listname"].as_str())
                    .filter(|s| !s.is_empty())
                {
                    title = decode_basic_html_entities(t);
                }
            }

            let total = json["total"]
                .as_u64()
                .or_else(|| json["total"].as_str().and_then(|s| s.parse().ok()))
                .unwrap_or(0) as usize;

            let Some(list) = json["musiclist"].as_array() else {
                break;
            };
            if list.is_empty() {
                break;
            }
            for item in list {
                let id_owned = item["id"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .map(|s| s.to_string())
                    .or_else(|| item["id"].as_i64().map(|n| n.to_string()))
                    .or_else(|| item["musicrid"].as_str().map(|s| s.to_string()))
                    .unwrap_or_default();
                let rid = id_owned.strip_prefix("MUSIC_").unwrap_or(&id_owned);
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
                let duration_secs = item["duration"]
                    .as_u64()
                    .or_else(|| item["duration"].as_str().and_then(|s| s.parse().ok()));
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
                    duration_secs,
                    media_kind: MediaKind::Audio,
                    meta: MediaMeta::new(self.name(), rid),
                });
            }

            if (total > 0 && medias.len() >= total) || list.len() < 100 {
                break;
            }
        }

        if medias.is_empty() {
            return Err(MiaosicError::ExternalApi {
                provider: self.name().into(),
                message: format!("未获取到酷我歌单({})曲目，请检查链接或歌单是否公开", meta.identifier),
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

    fn qr_login_channels(&self) -> Vec<String> {
        vec!["qq".into(), "wechat".into()]
    }

    fn supports_cookie(&self) -> bool {
        true
    }

    async fn auth_status(&self) -> ProviderAuthStatus {
        let cred = self.cred.read().clone();
        ProviderAuthStatus {
            provider: self.name().into(),
            display_name: self.display_name().into(),
            supports_qr_login: true,
            qr_channels: self.qr_login_channels(),
            supports_cookie: true,
            supports_video: false,
            logged_in: cred.is_valid(),
            nickname: if cred.is_valid() {
                Some(cred.display_nickname())
            } else {
                None
            },
        }
    }

    async fn qr_login_start(&self) -> Result<QrLoginSession> {
        self.start_qq_qr().await
    }

    async fn qr_login_start_channel(&self, channel: Option<&str>) -> Result<QrLoginSession> {
        match channel.unwrap_or("qq") {
            "wechat" | "wx" => self.start_wechat_qr().await,
            _ => self.start_qq_qr().await,
        }
    }

    async fn qr_login_poll(&self, session: &QrLoginSession) -> Result<QrLoginPollResult> {
        match session.channel.as_deref().unwrap_or("qq") {
            "wechat" | "wx" => self.poll_wechat_qr(session).await,
            _ => self.poll_qq_qr(session).await,
        }
    }

    async fn set_cookie(&self, cookie: &str) -> Result<()> {
        let mut next = KuwoCredential::default();
        for part in cookie.split(';') {
            if let Some((k, v)) = part.trim().split_once('=') {
                next.apply_kv(k, v);
            }
        }
        *self.cred.write() = next;
        Ok(())
    }

    async fn logout(&self) -> Result<()> {
        *self.cred.write() = KuwoCredential::default();
        Ok(())
    }

    fn save_session(&self) -> Option<String> {
        let cred = self.cred.read().clone();
        if !cred.is_valid() {
            return None;
        }
        serde_json::to_string(&cred).ok()
    }

    fn restore_session(&self, session: &str) -> Result<()> {
        if let Ok(parsed) = serde_json::from_str::<KuwoCredential>(session) {
            *self.cred.write() = parsed;
            return Ok(());
        }
        let mut cred = self.cred.write();
        for part in session.split(';') {
            if let Some((k, v)) = part.trim().split_once('=') {
                cred.apply_kv(k, v);
            }
        }
        Ok(())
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
        assert_eq!(
            p.match_playlist("https://m.kuwo.cn/newh5app/playlist_detail/1082685104")
                .unwrap()
                .identifier,
            "1082685104"
        );
        assert_eq!(
            p.match_playlist("https://h5app.kuwo.cn/m/playlist/1082685104?from=share")
                .unwrap()
                .identifier,
            "1082685104"
        );
        assert_eq!(
            p.match_playlist("https://m.kuwo.cn/share?pid=1082685104")
                .unwrap()
                .identifier,
            "1082685104"
        );
    }

    #[test]
    fn splits_kuwo_shifted_bilingual_lrclist_accurately() {
        let arr = vec![
            serde_json::json!({"time": "0.0", "lineLyric": "Lemon - 米津玄師"}),
            serde_json::json!({"time": "1.54", "lineLyric": "   "}),
            serde_json::json!({"time": "1.54", "lineLyric": "夢ならば"}),
            serde_json::json!({"time": "2.88", "lineLyric": "如果只是一场梦"}),
            serde_json::json!({"time": "2.88", "lineLyric": "どれほどよかったでしょう"}),
            serde_json::json!({"time": "6.88", "lineLyric": "那该有多好"}),
        ];
        let tracks = parse_kuwo_lrclist(&arr);
        assert_eq!(tracks.len(), 2);
        assert_eq!(tracks[0].lang, "ja");
        assert_eq!(tracks[0].lines.len(), 3);
        assert_eq!(tracks[0].lines[1].text, "夢ならば");
        assert!((tracks[0].lines[1].time - 1.54).abs() < 1e-4);
        assert_eq!(tracks[1].lang, "trans");
        assert_eq!(tracks[1].lines.len(), 2);
        // Translation of 夢ならば MUST be anchored to 1.54s, NOT 2.88s!
        assert_eq!(tracks[1].lines[0].text, "如果只是一场梦");
        assert!((tracks[1].lines[0].time - 1.54).abs() < 1e-4);
        assert_eq!(tracks[1].lines[1].text, "那该有多好");
        assert!((tracks[1].lines[1].time - 2.88).abs() < 1e-4);

        // Odd-length interleaved bilingual lrclist (trailing untranslated final line) must still split cleanly!
        let mut odd_arr = arr;
        odd_arr.push(serde_json::json!({"time": "9.50", "lineLyric": "今でもあなたはわたしの光"}));
        let odd_tracks = parse_kuwo_lrclist(&odd_arr);
        assert_eq!(odd_tracks.len(), 2);
        assert_eq!(odd_tracks[0].lines.len(), 4);
        assert_eq!(odd_tracks[0].lines[3].text, "今でもあなたはわたしの光");
    }
}
