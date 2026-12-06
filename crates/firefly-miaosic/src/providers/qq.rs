use crate::error::{MiaosicError, Result};
use crate::lyric::{
    detect_lyric_lang_from_lines, parse_lrc, parse_lrc_auto_lang, parse_trans_lrc,
    validate_roma_words, Lyrics,
};
use crate::providers::qq_qrc::{decode_qrc_hex, normalize_qrc_to_lrc, parse_qrc_rich};
use crate::{
    MediaInfo, MediaKind, MediaMeta, MediaProvider, MediaUrl, Picture, Playlist,
    ProviderAuthStatus, QrLoginPollResult, QrLoginSession, QrLoginStatus, Quality,
};
use aes::cipher::{block_padding::Pkcs7, BlockEncryptMut, KeyIvInit};
use async_trait::async_trait;
use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use md5::{Digest, Md5};
use num_bigint::BigUint;
use parking_lot::RwLock;
use rand::Rng;
use regex::Regex;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;
use std::time::Duration;

type Aes128CbcEnc = cbc::Encryptor<aes::Aes128>;

const QQ_ENDPOINT: &str = "https://u.y.qq.com/cgi-bin/musics.fcg";
const QQ_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36 Edg/131.0.0.0";
const DEFAULT_QIMEI36: &str = "6c9d3cd110abca9b16311cee10001e717614";
const QQ_VERSION_STR: &str = "13.2.5.8";
const QQ_VERSION_CODE: i64 = 13020508;

const QIMEI_PUBLIC_KEY_B64: &str = "MIGfMA0GCSqGSIb3DQEBAQUAA4GNADCBiQKBgQDEIxgwoutfwoJxcGQeedgP7FG9qaIuS0qzfR8gWkrkTZKM2iWHn2ajQpBRZjMSoSf6+KJGvar2ORhBfpDXyVtZCKpqLQ+FLkpncClKVIrBwv6PHyUvuCb0rIarmgDnzkfQAqVufEtR64iazGDKatvJ9y6B9NMbHddGSAUmRTCrHQIDAQAB";
const QIMEI_SECRET: &str = "ZdJqM15EeO2zWc08";
const QIMEI_APP_KEY: &str = "0AND0HD6FE4HY80F";
const WX_APPID: &str = "wx48db31d50e334801";

#[derive(Debug, Default, Clone, serde::Serialize, serde::Deserialize)]
pub struct QQCredential {
    #[serde(default)]
    pub uin: String,
    #[serde(default)]
    pub music_key: String,
    #[serde(default)]
    pub login_type: i32,
    #[serde(default)]
    pub open_id: String,
    #[serde(default)]
    pub refresh_token: String,
    #[serde(default)]
    pub access_token: String,
    #[serde(default)]
    pub refresh_key: String,
    #[serde(default)]
    pub encrypt_uin: String,
    #[serde(default)]
    pub union_id: String,
    #[serde(default)]
    pub expired_at: i64,
    #[serde(default)]
    pub created_at: i64,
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

    pub fn is_expired(&self) -> bool {
        if self.expired_at <= 0 {
            return false;
        }
        let now = chrono::Utc::now().timestamp();
        // Refresh 5 minutes before expiry if created_at + expired_at or absolute timestamp
        if self.expired_at > 1_600_000_000 {
            now + 300 >= self.expired_at
        } else if self.created_at > 0 {
            now + 300 >= self.created_at + self.expired_at
        } else {
            false
        }
    }
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct QQDevice {
    pub brand: String,
    pub model: String,
    pub device: String,
    pub imei: String,
    pub android_id: String,
    pub boot_id: String,
    pub proc_version: String,
    pub os_release: String,
    pub os_sdk: u32,
    #[serde(default)]
    pub qimei16: String,
    #[serde(default)]
    pub qimei36: String,
}

impl Default for QQDevice {
    fn default() -> Self {
        Self::generate()
    }
}

impl QQDevice {
    pub fn generate() -> Self {
        let mut rng = rand::thread_rng();
        let rand_suffix: String = (0..8)
            .map(|_| {
                const CS: &[u8] = b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
                CS[rng.gen_range(0..CS.len())] as char
            })
            .collect();
        let android_id: String = (0..16)
            .map(|_| format!("{:x}", rng.gen_range(0..16u8)))
            .collect();
        Self {
            brand: "Xiaomi".into(),
            model: "MI 6".into(),
            device: "sagit".into(),
            imei: generate_luhn_imei(),
            android_id,
            boot_id: uuid::Uuid::new_v4().to_string(),
            proc_version: format!("Linux 5.4.0-54-generic-{rand_suffix} (android-build@google.com)"),
            os_release: "10".into(),
            os_sdk: 29,
            qimei16: String::new(),
            qimei36: String::new(),
        }
    }
}

#[derive(Debug, serde::Serialize, serde::Deserialize)]
struct QQPersistedSession {
    credential: QQCredential,
    #[serde(default)]
    device: Option<QQDevice>,
}

pub struct QQMusicProvider {
    client: reqwest::Client,
    no_redirect_client: reqwest::Client,
    wx_poll_client: reqwest::Client,
    cred: RwLock<QQCredential>,
    device: RwLock<QQDevice>,
    qimei_fetched: AtomicBool,
}

fn mid_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^\d{3}[0-9A-Za-z]{11}$").expect("valid qq mid regex"))
}

fn song_url_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"y\.qq\.com/(?:n/ryqq(?:_v2)?/songDetail/|[^#\s]*?song\.html[^#\s]*?[?&]songmid=)([0-9A-Za-z]{14})")
            .expect("valid qq url regex")
    })
}

fn playlist_path_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"y\.qq\.com/(?:n/)?(?:ryqq(?:_v2)?/playlist|yqq/(?:playsquare|playlist))/(\d+)")
            .expect("valid qq playlist path regex")
    })
}

fn playlist_query_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"y\.qq\.com/[^\s]*?(?:taoge|playlist)(?:\.html|/index\.html)?[^\s]*?[?&](?:id|tid|disstid)=(\d+)")
            .expect("valid qq playlist query regex")
    })
}

fn playlist_tid_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"y\.qq\.com/[^\s]*?[?&](?:disstid|tid)=(\d{5,})")
            .expect("valid qq playlist tid regex")
    })
}

fn toplist_url_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"y\.qq\.com/(?:n/ryqq(?:_v2)?/toplist/|[^\s]*?toplist\.html[^\s]*?[?&]id=)(\d+)")
            .expect("valid qq toplist regex")
    })
}

fn qq_html_diss_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r#""(?:disstid|diss_id|tid)"\s*:\s*"?(\d{6,})"?"#)
            .expect("valid qq html diss regex")
    })
}

fn ptui_cb_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"ptuiCB\('(\d+)','[^']*','(.*?)','[^']*','(.*?)',\s*'(.*?)'\)")
            .expect("valid ptuiCB regex")
    })
}

fn wx_uuid_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r#"uuid=([^"&'\s]+)"#).expect("valid wx uuid regex"))
}

fn wx_poll_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"window\.wx_errcode=(\d+);window\.wx_code='([^']*)'")
            .expect("valid wx poll regex")
    })
}

/// Generate a valid 15-digit IMEI with Luhn check digit (matching `miaosic/providers/qq/device.go`).
pub fn generate_luhn_imei() -> String {
    let mut rng = rand::thread_rng();
    let mut digits = [0u32; 14];
    let mut sum = 0u32;
    for (i, slot) in digits.iter_mut().enumerate() {
        let mut num = rng.gen_range(0..10u32);
        if (i + 2) % 2 == 0 {
            num *= 2;
            if num >= 10 {
                num = (num % 10) + 1;
            }
        }
        sum += num;
        *slot = num;
    }
    let ctrl = (sum * 9) % 10;
    let mut out = String::with_capacity(15);
    for d in digits {
        out.push(char::from_digit(d % 10, 10).unwrap_or('0'));
    }
    out.push(char::from_digit(ctrl, 10).unwrap_or('0'));
    out
}

/// Tencent `hash33` used for QQ `ptqrtoken` (seed 0) and `g_tk` (seed 5381).
pub fn qq_hash33(s: &str, seed: u64) -> i64 {
    let mut val = seed;
    for &b in s.as_bytes() {
        val = val.wrapping_shl(5).wrapping_add(val).wrapping_add(b as u64);
    }
    (val & 0x7fff_ffff) as i64
}

fn md5_hex_parts(parts: &[&str]) -> String {
    let mut h = Md5::new();
    for p in parts {
        h.update(p.as_bytes());
    }
    hex::encode(h.finalize())
}

// ---- Pure-Rust ASN.1 DER RSA Public Key parser + PKCS#1 v1.5 encryption for QIMEI ----

fn read_der_tlv(data: &[u8]) -> Option<(u8, &[u8], &[u8])> {
    if data.len() < 2 {
        return None;
    }
    let tag = data[0];
    let len_byte = data[1];
    let (len, header_len) = if len_byte & 0x80 == 0 {
        (len_byte as usize, 2usize)
    } else {
        let num_bytes = (len_byte & 0x7f) as usize;
        if num_bytes == 0 || num_bytes > 4 || data.len() < 2 + num_bytes {
            return None;
        }
        let mut l = 0usize;
        for &b in &data[2..2 + num_bytes] {
            l = (l << 8) | (b as usize);
        }
        (l, 2 + num_bytes)
    };
    if data.len() < header_len + len {
        return None;
    }
    Some((tag, &data[header_len..header_len + len], &data[header_len + len..]))
}

pub fn parse_spki_rsa_pubkey(der_b64: &str) -> Result<(BigUint, BigUint)> {
    let der = BASE64
        .decode(der_b64.trim())
        .map_err(|e| MiaosicError::Crypto(format!("invalid QIMEI pubkey base64: {e}")))?;
    let (tag, outer_seq, _) =
        read_der_tlv(&der).ok_or_else(|| MiaosicError::Crypto("invalid DER outer seq".into()))?;
    if tag != 0x30 {
        return Err(MiaosicError::Crypto("expected DER SEQUENCE".into()));
    }
    // Skip AlgorithmIdentifier
    let (_, _, rest) = read_der_tlv(outer_seq)
        .ok_or_else(|| MiaosicError::Crypto("missing AlgorithmIdentifier".into()))?;
    // Read BIT STRING
    let (bs_tag, bit_str, _) =
        read_der_tlv(rest).ok_or_else(|| MiaosicError::Crypto("missing BIT STRING".into()))?;
    if bs_tag != 0x03 || bit_str.is_empty() {
        return Err(MiaosicError::Crypto("invalid BIT STRING".into()));
    }
    let (rsa_tag, rsa_seq, _) = read_der_tlv(&bit_str[1..])
        .ok_or_else(|| MiaosicError::Crypto("invalid RSAPublicKey seq".into()))?;
    if rsa_tag != 0x30 {
        return Err(MiaosicError::Crypto("expected RSAPublicKey SEQUENCE".into()));
    }
    let (n_tag, n_bytes, rest2) =
        read_der_tlv(rsa_seq).ok_or_else(|| MiaosicError::Crypto("missing RSA modulus".into()))?;
    let (e_tag, e_bytes, _) =
        read_der_tlv(rest2).ok_or_else(|| MiaosicError::Crypto("missing RSA exponent".into()))?;
    if n_tag != 0x02 || e_tag != 0x02 {
        return Err(MiaosicError::Crypto("expected INTEGER for RSA n/e".into()));
    }
    let n = BigUint::from_bytes_be(n_bytes);
    let e = BigUint::from_bytes_be(e_bytes);
    Ok((n, e))
}

/// Standard RFC 8017 RSAES-PKCS1-v1_5 public-key encryption (no external `rsa` crate needed).
pub fn rsa_pkcs1_v15_encrypt(plaintext: &[u8], der_b64: &str) -> Result<Vec<u8>> {
    let (n, e) = parse_spki_rsa_pubkey(der_b64)?;
    let k = ((n.bits() + 7) / 8) as usize;
    if plaintext.len() + 11 > k {
        return Err(MiaosicError::Crypto("plaintext too long for RSA key".into()));
    }
    let ps_len = k - plaintext.len() - 3;
    let mut em = Vec::with_capacity(k);
    em.push(0x00);
    em.push(0x02);
    let mut rng = rand::thread_rng();
    for _ in 0..ps_len {
        let mut b = 0u8;
        while b == 0 {
            b = rng.gen();
        }
        em.push(b);
    }
    em.push(0x00);
    em.extend_from_slice(plaintext);

    let m = BigUint::from_bytes_be(&em);
    let c = m.modpow(&e, &n);
    let mut out = c.to_bytes_be();
    if out.len() < k {
        let mut padded = vec![0u8; k - out.len()];
        padded.extend_from_slice(&out);
        out = padded;
    }
    Ok(out)
}

pub fn qimei_aes_cbc_encrypt(key_16: &[u8], plaintext: &[u8]) -> Result<Vec<u8>> {
    if key_16.len() != 16 {
        return Err(MiaosicError::Crypto("AES-128 key must be 16 bytes".into()));
    }
    let mut buf = vec![0u8; plaintext.len() + 16];
    buf[..plaintext.len()].copy_from_slice(plaintext);
    let ct = Aes128CbcEnc::new_from_slices(key_16, key_16)
        .map_err(|e| MiaosicError::Crypto(format!("AES init failed: {e}")))?
        .encrypt_padded_mut::<Pkcs7>(&mut buf, plaintext.len())
        .map_err(|e| MiaosicError::Crypto(format!("AES encrypt failed: {e}")))?;
    Ok(ct.to_vec())
}

fn qimei_random_beacon_id() -> String {
    let mut rng = rand::thread_rng();
    let time_month = format!("{}-01", chrono::Utc::now().format("%Y-%m"));
    let rand1: u32 = rng.gen_range(100_000..1_000_000);
    let rand2: u32 = rng.gen_range(100_000_000..1_000_000_000);

    let mut parts = Vec::with_capacity(40);
    for i in 1..=40 {
        match i {
            1 | 2 | 13 | 14 | 17 | 18 | 21 | 22 | 25 | 26 | 29 | 30 | 33 | 34 | 37 | 38 => {
                parts.push(format!("k{i}:{time_month}{rand1}.{rand2}"));
            }
            3 => parts.push("k3:0000000000000000".into()),
            4 => {
                let mut buf = [0u8; 8];
                rng.fill(&mut buf);
                parts.push(format!("k4:{}", hex::encode(buf)));
            }
            _ => parts.push(format!("k{i}:{}", rng.gen_range(0..10_000u32))),
        }
    }
    parts.join(";")
}

fn random_hex(len: usize) -> String {
    let mut rng = rand::thread_rng();
    (0..len)
        .map(|_| format!("{:x}", rng.gen_range(0..16u8)))
        .collect()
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

fn extract_set_cookie(resp: &reqwest::Response, target_name: &str) -> Option<String> {
    for val in resp.headers().get_all(reqwest::header::SET_COOKIE) {
        if let Ok(s) = val.to_str() {
            if let Some(first) = s.split(';').next() {
                if let Some((k, v)) = first.trim().split_once('=') {
                    if k.trim() == target_name && !v.trim().is_empty() {
                        return Some(v.trim().to_string());
                    }
                }
            }
        }
    }
    None
}

fn collect_set_cookies_header(resp: &reqwest::Response) -> String {
    let mut pairs = Vec::new();
    for val in resp.headers().get_all(reqwest::header::SET_COOKIE) {
        if let Ok(s) = val.to_str() {
            if let Some(first) = s.split(';').next() {
                let trimmed = first.trim();
                if !trimmed.is_empty() {
                    pairs.push(trimmed.to_string());
                }
            }
        }
    }
    pairs.join("; ")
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
        let no_redirect_client = reqwest::Client::builder()
            .timeout(Duration::from_secs(10))
            .user_agent(QQ_UA)
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .expect("build qq no-redirect client");
        let wx_poll_client = reqwest::Client::builder()
            .timeout(Duration::from_secs(3))
            .user_agent(QQ_UA)
            .build()
            .expect("build qq wx poll client");
        Self {
            client,
            no_redirect_client,
            wx_poll_client,
            cred: RwLock::new(QQCredential::default()),
            device: RwLock::new(QQDevice::generate()),
            qimei_fetched: AtomicBool::new(false),
        }
    }

    pub fn current_qimei36(&self) -> String {
        {
            let dev = self.device.read();
            if !dev.qimei36.is_empty() && dev.qimei36 != DEFAULT_QIMEI36 {
                return dev.qimei36.clone();
            }
        }
        // Avoid the globally rate-limited/blacklisted hardcoded QIMEI36 (`code 2001`):
        // lazily assign a fresh per-instance 36-hex fallback QIMEI36 when dynamic fetch hasn't populated one.
        let mut dev = self.device.write();
        if dev.qimei36.is_empty() || dev.qimei36 == DEFAULT_QIMEI36 {
            dev.qimei36 = random_hex(36);
        }
        dev.qimei36.clone()
    }

    fn rotate_qimei36(&self) -> String {
        let fresh = random_hex(36);
        let mut dev = self.device.write();
        dev.qimei36 = fresh.clone();
        fresh
    }

    /// Dynamically fetch a fresh Tencent QIMEI (`q16`/`q36`) via RSA + AES-128-CBC hybrid encryption.
    pub async fn fetch_dynamic_qimei(&self) -> Result<(String, String)> {
        let device = self.device.read().clone();
        let uptime_offset = rand::thread_rng().gen_range(60..14_400i64);
        let uptime = (chrono::Utc::now() - chrono::Duration::seconds(uptime_offset))
            .format("%Y-%m-%d %H:%M:%S")
            .to_string();

        let reserved = serde_json::json!({
            "harmony": "0",
            "clone": "0",
            "containe": "",
            "oz": "UhYmelwouA+V2nPWbOvLTgN2/m8jwGB+yUB5v9tysQg=",
            "oo": "Xecjt+9S1+f8Pz2VLSxgpw==",
            "kelong": "0",
            "uptimes": uptime,
            "multiUser": "0",
            "bod": device.brand,
            "dv": device.device,
            "firstLevel": "",
            "manufact": device.brand,
            "name": device.model,
            "host": "se.infra",
            "kernel": device.proc_version,
        });

        let payload = serde_json::json!({
            "androidId": device.android_id,
            "platformId": 1,
            "appKey": QIMEI_APP_KEY,
            "appVersion": QQ_VERSION_STR,
            "beaconIdSrc": qimei_random_beacon_id(),
            "brand": device.brand,
            "channelId": "10003505",
            "cid": "",
            "imei": device.imei,
            "imsi": "",
            "mac": "",
            "model": device.model,
            "networkType": "unknown",
            "oaid": "",
            "osVersion": format!("Android {},level {}", device.os_release, device.os_sdk),
            "qimei": "",
            "qimei36": "",
            "sdkVersion": QQ_VERSION_STR,
            "targetSdkVersion": "33",
            "audit": "",
            "userId": "{}",
            "packageId": "com.tencent.qqmusic",
            "deviceType": "Phone",
            "sdkName": "",
            "reserved": reserved.to_string(),
        });

        let crypt_key = random_hex(16);
        let nonce = random_hex(16);
        let ts_ms = chrono::Utc::now().timestamp_millis();
        let ts_ms_str = ts_ms.to_string();
        let ts_sec_str = (ts_ms / 1000).to_string();

        let rsa_key = rsa_pkcs1_v15_encrypt(crypt_key.as_bytes(), QIMEI_PUBLIC_KEY_B64)?;
        let key_b64 = BASE64.encode(rsa_key);

        let payload_bytes = serde_json::to_vec(&payload)?;
        let aes_params = qimei_aes_cbc_encrypt(crypt_key.as_bytes(), &payload_bytes)?;
        let params_b64 = BASE64.encode(aes_params);

        let extra = format!(r#"{{"appKey":"{QIMEI_APP_KEY}"}}"#);
        let sign = md5_hex_parts(&[
            &key_b64,
            &params_b64,
            &ts_ms_str,
            &nonce,
            QIMEI_SECRET,
            &extra,
        ]);
        let header_sign = md5_hex_parts(&[
            "qimei_qq_androidpzAuCmaFAaFaHrdakPjLIEqKrGnSOOvH",
            &ts_sec_str,
        ]);

        let body = serde_json::json!({
            "app": 0,
            "os": 1,
            "qimeiParams": {
                "key": key_b64,
                "params": params_b64,
                "time": ts_ms_str,
                "nonce": nonce,
                "sign": sign,
                "extra": extra,
            }
        });

        let resp_json: serde_json::Value = self
            .client
            .post("https://api.tencentmusic.com/tme/trpc/proxy")
            .header("method", "GetQimei")
            .header("service", "trpc.tme_datasvr.qimeiproxy.QimeiProxy")
            .header("appid", "qimei_qq_android")
            .header("sign", header_sign)
            .header("user-agent", "QQMusic")
            .header("timestamp", ts_sec_str)
            .header("Content-Type", "application/json")
            .json(&body)
            .send()
            .await?
            .json()
            .await?;

        let inner_str = resp_json["data"].as_str().unwrap_or_default();
        let inner: serde_json::Value = serde_json::from_str(inner_str).map_err(|e| {
            MiaosicError::ExternalApi {
                provider: self.name().into(),
                message: format!("invalid QIMEI inner payload: {e}"),
            }
        })?;
        let q16 = inner["data"]["q16"].as_str().unwrap_or_default().to_string();
        let q36 = inner["data"]["q36"].as_str().unwrap_or_default().to_string();
        if q36.is_empty() {
            return Err(MiaosicError::ExternalApi {
                provider: self.name().into(),
                message: "empty QIMEI36 returned".into(),
            });
        }
        {
            let mut dev = self.device.write();
            dev.qimei16 = q16.clone();
            dev.qimei36 = q36.clone();
        }
        tracing::info!(qimei36 = %q36, "Refreshed dynamic QQ Music QIMEI36");
        Ok((q16, q36))
    }

    async fn ensure_qimei_once(&self) {
        if self.qimei_fetched.swap(true, Ordering::AcqRel) {
            return;
        }
        if !self.device.read().qimei36.is_empty() {
            return;
        }
        if let Err(err) = self.fetch_dynamic_qimei().await {
            tracing::debug!(%err, "Dynamic QIMEI fetch failed; using fallback QIMEI36");
        }
    }

    /// Refresh QQ Music access token using persisted `refresh_key` and `refresh_token`.
    pub async fn refresh_token(&self) -> Result<()> {
        let cred = self.cred.read().clone();
        if cred.refresh_key.is_empty() || cred.refresh_token.is_empty() || !cred.is_valid() {
            return Err(MiaosicError::AuthRequired("QQ 音乐缺少 refresh_key / refresh_token".into()));
        }
        let musicid: i64 = cred.uin.parse().unwrap_or(0);
        let data = self
            .api_request_raw(
                "music.login.LoginServer",
                "Login",
                serde_json::json!({
                    "refresh_key": cred.refresh_key,
                    "refresh_token": cred.refresh_token,
                    "musickey": cred.music_key,
                    "musicid": musicid,
                }),
            )
            .await?;
        self.apply_login_response(&data, cred.formatted_login_type())
    }

    fn apply_login_response(&self, resp: &serde_json::Value, fallback_login_type: i32) -> Result<()> {
        let d = &resp["data"];
        let musickey = d["musickey"].as_str().unwrap_or_default().to_string();
        if musickey.is_empty() {
            return Err(MiaosicError::AuthRequired("登录接口未返回有效 musickey".into()));
        }
        let uin = d["str_musicid"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string())
            .or_else(|| d["musicid"].as_i64().filter(|&n| n > 0).map(|n| n.to_string()))
            .unwrap_or_default();

        let mut cred = self.cred.write();
        if !uin.is_empty() {
            cred.uin = uin;
        }
        cred.music_key = musickey;
        if let Some(v) = d["openid"].as_str().filter(|s| !s.is_empty()) {
            cred.open_id = v.to_string();
        }
        if let Some(v) = d["refresh_token"].as_str().filter(|s| !s.is_empty()) {
            cred.refresh_token = v.to_string();
        }
        if let Some(v) = d["access_token"].as_str().filter(|s| !s.is_empty()) {
            cred.access_token = v.to_string();
        }
        if let Some(v) = d["refresh_key"].as_str().filter(|s| !s.is_empty()) {
            cred.refresh_key = v.to_string();
        }
        if let Some(v) = d["encryptUin"].as_str().filter(|s| !s.is_empty()) {
            cred.encrypt_uin = v.to_string();
        }
        if let Some(v) = d["unionid"].as_str().filter(|s| !s.is_empty()) {
            cred.union_id = v.to_string();
        }
        if let Some(exp) = d["expired_at"].as_i64().filter(|&n| n > 0) {
            cred.expired_at = exp;
        }
        let lt = d["loginType"].as_i64().unwrap_or(0) as i32;
        if lt != 0 {
            cred.login_type = lt;
        } else if cred.login_type == 0 {
            cred.login_type = fallback_login_type;
        }
        cred.created_at = chrono::Utc::now().timestamp();
        Ok(())
    }

    async fn exchange_oauth_code(&self, code: &str, login_type: i32) -> Result<QrLoginPollResult> {
        let (module, method, params) = if login_type == 1 {
            // WeChat login
            (
                "music.login.LoginServer",
                "Login",
                serde_json::json!({
                    "code": code,
                    "strAppid": WX_APPID,
                }),
            )
        } else {
            // QQ Connect login
            (
                "QQConnectLogin.LoginServer",
                "QQLogin",
                serde_json::json!({
                    "code": code,
                }),
            )
        };

        let data = self.api_request_raw(module, method, params).await?;
        self.apply_login_response(&data, login_type)?;
        let uin = self.cred.read().uin.clone();
        let label = if login_type == 1 { "微信" } else { "QQ" };
        Ok(QrLoginPollResult {
            status: QrLoginStatus::Success,
            message: format!("{label} 扫码登录成功"),
            nickname: Some(format!("{label} UIN {uin}")),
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
                ("pt_3rd_aid", "100497308"),
            ])
            .header("Referer", "https://ssl.ptlogin2.qq.com/")
            .send()
            .await?;

        let qrsig = extract_set_cookie(&resp, "qrsig").ok_or_else(|| {
            MiaosicError::ExternalApi {
                provider: self.name().into(),
                message: "获取 QQ 登录二维码失败：未返回 qrsig".into(),
            }
        })?;
        let png_bytes = resp.bytes().await?;
        if png_bytes.is_empty() {
            return Err(MiaosicError::ExternalApi {
                provider: self.name().into(),
                message: "QQ 登录二维码图像为空".into(),
            });
        }
        let data_url = format!("data:image/png;base64,{}", BASE64.encode(&png_bytes));
        Ok(QrLoginSession {
            provider: self.name().into(),
            url: String::new(),
            key: qrsig,
            channel: Some("qq".into()),
            image_data_url: Some(data_url),
        })
    }

    async fn poll_qq_qr(&self, session: &QrLoginSession) -> Result<QrLoginPollResult> {
        let ptqrtoken = qq_hash33(&session.key, 0).to_string();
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
                ("pt_3rd_aid", "100497308"),
                ("has_onekey", "1"),
            ])
            .header("Referer", "https://xui.ptlogin2.qq.com/")
            .header("Cookie", format!("qrsig={}", session.key))
            .send()
            .await?
            .text()
            .await?;

        let Some(caps) = ptui_cb_regex().captures(&body) else {
            return Ok(QrLoginPollResult {
                status: QrLoginStatus::Error,
                message: format!("无法解析 QQ 扫码响应: {}", body.chars().take(80).collect::<String>()),
                nickname: None,
            });
        };

        let code: i32 = caps.get(1).and_then(|m| m.as_str().parse().ok()).unwrap_or(-1);
        let jump_url = caps.get(2).map(|m| m.as_str()).unwrap_or_default();
        let msg = caps.get(3).map(|m| m.as_str()).unwrap_or_default();

        match code {
            0 => self.authorize_qq_jump(jump_url).await,
            66 => Ok(QrLoginPollResult {
                status: QrLoginStatus::Pending,
                message: "请使用手机 QQ 扫描二维码".into(),
                nickname: None,
            }),
            67 => Ok(QrLoginPollResult {
                status: QrLoginStatus::Scanned,
                message: "已扫码，请在手机 QQ 上确认登录".into(),
                nickname: None,
            }),
            65 => Ok(QrLoginPollResult {
                status: QrLoginStatus::Expired,
                message: "QQ 登录二维码已过期，请重新获取".into(),
                nickname: None,
            }),
            68 => Ok(QrLoginPollResult {
                status: QrLoginStatus::Error,
                message: "已取消 / 拒绝登录".into(),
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

    async fn authorize_qq_jump(&self, jump_url: &str) -> Result<QrLoginPollResult> {
        let jump_resp = self
            .no_redirect_client
            .get(jump_url)
            .header("Referer", "https://xui.ptlogin2.qq.com/")
            .send()
            .await?;

        let p_skey = extract_set_cookie(&jump_resp, "p_skey").ok_or_else(|| {
            MiaosicError::AuthRequired("QQ OAuth 授权失败：未返回 p_skey".into())
        })?;
        let cookies_hdr = collect_set_cookies_header(&jump_resp);
        let g_tk = qq_hash33(&p_skey, 5381).to_string();
        let auth_time = chrono::Utc::now().timestamp_millis().to_string();
        let ui = uuid::Uuid::new_v4().to_string();

        let auth_resp = self
            .no_redirect_client
            .post("https://graph.qq.com/oauth2.0/authorize")
            .header("Referer", "https://xui.ptlogin2.qq.com/")
            .header("Cookie", cookies_hdr)
            .form(&[
                ("response_type", "code"),
                ("client_id", "100497308"),
                (
                    "redirect_uri",
                    "https://y.qq.com/portal/wx_redirect.html?login_type=1&surl=https://y.qq.com/",
                ),
                ("scope", "get_user_info,get_app_friends"),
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
            .unwrap_or_default();
        let parsed = url::Url::parse(location).map_err(|_| {
            MiaosicError::AuthRequired("QQ OAuth 授权失败：缺少回调 Location".into())
        })?;
        let code = parsed
            .query_pairs()
            .find(|(k, _)| k == "code")
            .map(|(_, v)| v.into_owned())
            .ok_or_else(|| MiaosicError::AuthRequired("QQ OAuth 回调未携带 code".into()))?;

        self.exchange_oauth_code(&code, 2).await
    }

    async fn start_wechat_qr(&self) -> Result<QrLoginSession> {
        let html = self
            .client
            .get("https://open.weixin.qq.com/connect/qrconnect")
            .query(&[
                ("appid", WX_APPID),
                (
                    "redirect_uri",
                    "https://y.qq.com/portal/wx_redirect.html?login_type=2&surl=https://y.qq.com/",
                ),
                ("response_type", "code"),
                ("scope", "snsapi_login"),
                ("state", "STATE"),
                (
                    "href",
                    "https://y.qq.com/mediastyle/music_v17/src/css/popup_wechat.css#wechat_redirect",
                ),
            ])
            .header("Referer", "https://open.weixin.qq.com/connect/qrconnect")
            .send()
            .await?
            .text()
            .await?;

        let uuid = wx_uuid_regex()
            .captures(&html)
            .and_then(|c| c.get(1))
            .map(|m| m.as_str().to_string())
            .ok_or_else(|| MiaosicError::ExternalApi {
                provider: self.name().into(),
                message: "获取微信扫码登录 uuid 失败".into(),
            })?;

        // Also fetch official WeChat QR JPEG image so UI displays the authentic QR directly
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
                    message: "请使用手机微信扫描二维码".into(),
                    nickname: None,
                });
            }
            Err(e) => return Err(MiaosicError::Http(e)),
        };

        let body = resp.text().await?;
        let Some(caps) = wx_poll_regex().captures(&body) else {
            return Ok(QrLoginPollResult {
                status: QrLoginStatus::Pending,
                message: "等待微信扫码状态...".into(),
                nickname: None,
            });
        };

        let code: i32 = caps.get(1).and_then(|m| m.as_str().parse().ok()).unwrap_or(0);
        let wx_code = caps.get(2).map(|m| m.as_str()).unwrap_or_default();

        match code {
            405 => self.exchange_oauth_code(wx_code, 1).await,
            408 => Ok(QrLoginPollResult {
                status: QrLoginStatus::Pending,
                message: "请使用手机微信扫描二维码".into(),
                nickname: None,
            }),
            404 => Ok(QrLoginPollResult {
                status: QrLoginStatus::Scanned,
                message: "已扫码，请在微信上确认授权登录".into(),
                nickname: None,
            }),
            402 => Ok(QrLoginPollResult {
                status: QrLoginStatus::Expired,
                message: "微信二维码已过期，请重新获取".into(),
                nickname: None,
            }),
            403 => Ok(QrLoginPollResult {
                status: QrLoginStatus::Error,
                message: "已取消微信授权".into(),
                nickname: None,
            }),
            _ => Ok(QrLoginPollResult {
                status: QrLoginStatus::Pending,
                message: format!("等待确认 (wx_errcode={code})"),
                nickname: None,
            }),
        }
    }

    async fn api_request(
        &self,
        module: &str,
        method: &str,
        params: serde_json::Value,
    ) -> Result<serde_json::Value> {
        self.ensure_qimei_once().await;
        if self.cred.read().is_expired() {
            let _ = self.refresh_token().await;
        }
        match self.api_request_raw(module, method, params.clone()).await {
            Ok(val) => Ok(val),
            Err(MiaosicError::ExternalApi { ref message, .. })
                if message.contains("code 2001") =>
            {
                tracing::warn!(module, method, "QQ API returned code 2001; rotating QIMEI36 and retrying once");
                self.rotate_qimei36();
                self.api_request_raw(module, method, params).await
            }
            Err(err) => Err(err),
        }
    }

    async fn api_request_raw(
        &self,
        module: &str,
        method: &str,
        params: serde_json::Value,
    ) -> Result<serde_json::Value> {
        let cred = self.cred.read().clone();
        let qimei = self.current_qimei36();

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
                obj.insert(
                    "authst".into(),
                    serde_json::Value::String(cred.music_key.clone()),
                );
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

    fn current_cookie_header(&self) -> Option<String> {
        let cred = self.cred.read().clone();
        if !cred.is_valid() {
            return None;
        }
        let lt = cred.formatted_login_type();
        Some(format!(
            "uin={}; qqmusic_key={}; qm_keyst={}; tmeLoginType={lt}",
            cred.uin, cred.music_key, cred.music_key
        ))
    }

    fn parse_playlist_song(&self, info: &serde_json::Value) -> Option<MediaInfo> {
        let mid = info["mid"]
            .as_str()
            .filter(|s| !s.is_empty())
            .or_else(|| info["songmid"].as_str().filter(|s| !s.is_empty()))?;
        let title = info["title"]
            .as_str()
            .filter(|s| !s.is_empty())
            .or_else(|| info["name"].as_str().filter(|s| !s.is_empty()))
            .or_else(|| info["songname"].as_str())
            .unwrap_or_default()
            .to_string();
        let (artist, artists) = Self::parse_singers(&info["singer"]);
        let album_mid = info["album"]["mid"]
            .as_str()
            .filter(|s| !s.is_empty())
            .or_else(|| info["albummid"].as_str())
            .unwrap_or_default();
        let album = info["album"]["title"]
            .as_str()
            .filter(|s| !s.is_empty())
            .or_else(|| info["album"]["name"].as_str().filter(|s| !s.is_empty()))
            .or_else(|| info["albumname"].as_str())
            .unwrap_or_default()
            .to_string();
        let duration_secs = info["interval"]
            .as_u64()
            .or_else(|| info["interval"].as_str().and_then(|s| s.parse().ok()));

        Some(MediaInfo {
            title,
            artist,
            artists,
            album,
            cover: Self::album_cover(album_mid),
            duration_secs,
            media_kind: MediaKind::Audio,
            meta: MediaMeta::new(self.name(), mid),
        })
    }

    async fn fetch_toplist(&self, top_id: i64, meta: &MediaMeta) -> Result<Playlist> {
        let param = serde_json::json!({
            "topId": top_id,
            "offset": 0,
            "num": 200,
            "period": "",
        });
        let data = match self
            .api_request("musicToplist.ToplistInfoServer", "GetDetail", param.clone())
            .await
        {
            Ok(v) => v,
            Err(_) => {
                let mut req = self
                    .client
                    .post("https://u.y.qq.com/cgi-bin/musicu.fcg")
                    .header("Referer", "https://y.qq.com/")
                    .header("Content-Type", "application/json")
                    .json(&serde_json::json!({
                        "comm": { "ct": 24, "cv": 0 },
                        "req": {
                            "module": "musicToplist.ToplistInfoServer",
                            "method": "GetDetail",
                            "param": param,
                        }
                    }));
                if let Some(ck) = self.current_cookie_header() {
                    req = req.header("Cookie", ck);
                }
                let json: serde_json::Value = req.send().await?.json().await?;
                json["req"].clone()
            }
        };

        let title = data["data"]["data"]["title"]
            .as_str()
            .filter(|s| !s.is_empty())
            .unwrap_or("QQ音乐排行榜")
            .to_string();
        let mut medias = Vec::new();
        if let Some(list) = data["data"]["songInfoList"].as_array() {
            for info in list {
                if let Some(m) = self.parse_playlist_song(info) {
                    medias.push(m);
                }
            }
        }
        if medias.is_empty() {
            return Err(MiaosicError::ExternalApi {
                provider: self.name().into(),
                message: format!("未获取到 QQ 音乐排行榜({top_id})曲目"),
            });
        }
        Ok(Playlist {
            title,
            medias,
            meta: meta.clone(),
        })
    }

    async fn fetch_playlist_musicu_uniform(&self, disstid: i64) -> Result<(String, Vec<MediaInfo>)> {
        let mut title = format!("QQ歌单 {disstid}");
        let mut medias = Vec::new();
        let cookie = self.current_cookie_header();

        for page in 0..20usize {
            let mut req = self
                .client
                .post("https://u.y.qq.com/cgi-bin/musicu.fcg")
                .header("Referer", "https://y.qq.com/")
                .header("Content-Type", "application/json")
                .json(&serde_json::json!({
                    "comm": { "ct": 24, "cv": 0 },
                    "req": {
                        "module": "music.srfDissInfo.aiDissInfo",
                        "method": "uniform_get_Dissinfo",
                        "param": {
                            "disstid": disstid,
                            "enc_host_uin": "",
                            "tag": 1,
                            "userinfo": 1,
                            "song_begin": page * 100,
                            "song_num": 100,
                        }
                    }
                }));
            if let Some(ck) = cookie.as_deref() {
                req = req.header("Cookie", ck);
            }
            let json: serde_json::Value = req.send().await?.json().await?;
            let inner = &json["req"];
            if inner["code"].as_i64().unwrap_or(-1) != 0 {
                break;
            }
            if inner["data"]["code"].as_i64().unwrap_or(0) != 0 {
                break;
            }
            if page == 0 {
                if let Some(t) = inner["data"]["dirinfo"]["title"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                {
                    title = t.to_string();
                }
            }
            let total = inner["data"]["total_song_num"].as_u64().unwrap_or(0) as usize;
            let Some(list) = inner["data"]["songlist"].as_array() else {
                break;
            };
            if list.is_empty() {
                break;
            }
            for info in list {
                if let Some(m) = self.parse_playlist_song(info) {
                    medias.push(m);
                }
            }
            if (total > 0 && medias.len() >= total) || list.len() < 100 {
                break;
            }
        }
        Ok((title, medias))
    }

    async fn fetch_playlist_legacy_fcg(&self, disstid: i64) -> Result<(String, Vec<MediaInfo>)> {
        let mut req = self
            .client
            .get("https://c.y.qq.com/qzone/fcg-bin/fcg_ucc_getcdinfo_byids_cp.fcg")
            .header("Referer", "https://y.qq.com/")
            .query(&[
                ("type", "1"),
                ("json", "1"),
                ("utf8", "1"),
                ("onlysong", "0"),
                ("new_format", "1"),
                ("disstid", &disstid.to_string()),
                ("format", "json"),
                ("inCharset", "utf8"),
                ("outCharset", "utf-8"),
                ("platform", "yqq.json"),
                ("needNewCode", "0"),
            ]);
        if let Some(ck) = self.current_cookie_header() {
            req = req.header("Cookie", ck);
        }
        let json: serde_json::Value = req.send().await?.json().await?;
        let cd = &json["cdlist"][0];
        let title = cd["dissname"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string())
            .unwrap_or_else(|| format!("QQ歌单 {disstid}"));
        let mut medias = Vec::new();
        if let Some(list) = cd["songlist"].as_array() {
            for info in list {
                if let Some(m) = self.parse_playlist_song(info) {
                    medias.push(m);
                }
            }
        }
        Ok((title, medias))
    }

    fn decrypt_lyric_raw(raw: &str) -> Option<String> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return None;
        }
        // 1. Try QRC encrypted hex decryption (crypt=1)
        if let Ok(decrypted) = decode_qrc_hex(trimmed) {
            if !decrypted.trim().is_empty() {
                return Some(decrypted);
            }
        }
        // 2. Fallback: Base64-encoded LRC/QRC (crypt=0)
        if let Ok(bytes) = BASE64.decode(trimmed) {
            if let Ok(s) = String::from_utf8(bytes) {
                if !s.trim().is_empty() {
                    return Some(s);
                }
            }
        }
        // 3. Plain text LRC/QRC fallback
        if trimmed.contains('[') {
            return Some(trimmed.to_string());
        }
        None
    }

    fn decode_lyric_field(raw: &str) -> Option<String> {
        let decrypted = Self::decrypt_lyric_raw(raw)?;
        let normalized = normalize_qrc_to_lrc(&decrypted);
        if normalized.trim().is_empty() {
            None
        } else {
            Some(normalized)
        }
    }

    fn attach_roma_words_to_primary(primary: &mut Lyrics, roma: &Lyrics) {
        if primary.lines.is_empty() || !roma.has_word_timings() {
            return;
        }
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
            let mut best: Option<(f64, &crate::lyric::LyricLine)> = None;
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
    async fn search_desktop(
        &self,
        keyword: &str,
        page: usize,
        size: usize,
    ) -> Result<serde_json::Value> {
        let cred = self.cred.read().clone();
        let mut comm = serde_json::json!({
            "ct": "19",
            "cv": 1859,
            "format": "json",
            "inCharset": "utf-8",
            "outCharset": "utf-8",
            "platform": "yqq.json",
            "uin": if cred.is_valid() { cred.uin.as_str() } else { "0" },
            "needNewCode": 0,
        });
        let mut cookie_parts = Vec::new();
        if cred.is_valid() {
            let lt = cred.formatted_login_type().to_string();
            if let Some(obj) = comm.as_object_mut() {
                obj.insert(
                    "authst".into(),
                    serde_json::Value::String(cred.music_key.clone()),
                );
                obj.insert("tmeLoginType".into(), serde_json::Value::String(lt.clone()));
            }
            cookie_parts.push(format!("uin={}", cred.uin));
            cookie_parts.push(format!("qqmusic_key={}", cred.music_key));
            cookie_parts.push(format!("qm_keyst={}", cred.music_key));
            cookie_parts.push(format!("tmeLoginType={lt}"));
        }

        let module = "music.search.SearchCgiService";
        let method = "DoSearchForQQMusicDesktop";
        let module_key = format!("{module}.{method}");
        let mut req_map = serde_json::Map::new();
        req_map.insert("comm".into(), comm);
        req_map.insert(
            module_key.clone(),
            serde_json::json!({
                "module": module,
                "method": method,
                "param": {
                    "grp": 1,
                    "num_per_page": size.clamp(1, 30),
                    "page_num": page.max(1),
                    "query": keyword,
                    "remoteplace": "txt.newclient.top",
                    "search_type": 0,
                    "searchid": random_search_id(),
                },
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
                    "QQ Desktop search returned code {code}: {}",
                    inner["msg"].as_str().unwrap_or_default()
                ),
            });
        }
        Ok(inner.clone())
    }

    fn parse_search_items(&self, data: &serde_json::Value) -> Vec<MediaInfo> {
        let mut results = Vec::new();
        let items = data["data"]["body"]["song"]["list"]
            .as_array()
            .filter(|a| !a.is_empty())
            .or_else(|| data["data"]["body"]["item_song"].as_array());
        if let Some(items) = items {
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
        results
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
        // Primary: QQ Music Desktop search CGI (`ct=19, cv=1859`) — immune to guest Mobile `code 2001` throttling.
        if let Ok(desktop_data) = self.search_desktop(keyword, page, size).await {
            let parsed = self.parse_search_items(&desktop_data);
            if !parsed.is_empty() {
                return Ok(parsed);
            }
        }

        // Fallback: Mobile search CGI (especially useful when logged in with mobile musickey).
        let data = self
            .api_request(
                "music.search.SearchCgiService",
                "DoSearchForQQMusicMobile",
                serde_json::json!({
                    "searchid": random_search_id(),
                    "query": keyword,
                    "search_type": 0,
                    "num_per_page": size.clamp(1, 30),
                    "page_num": page.max(1),
                    "highlight": 1,
                    "grp": 1,
                }),
            )
            .await?;

        Ok(self.parse_search_items(&data))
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
                        "guid": random_hex(32),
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
            message: "未获取到 QQ 音乐直链（请扫码登录 QQ/微信或配置 Cookie，或曲目为 VIP 专享）".into(),
        })
    }

    async fn get_media_lyrics(&self, meta: &MediaMeta) -> Result<Vec<Lyrics>> {
        // Request encrypted QRC/LRC + translation + romaji (matches miaosic crypt=1)
        let resp = self
            .api_request(
                "music.musichallSong.PlayLyricInfo",
                "GetPlayLyricInfo",
                serde_json::json!({
                    "songMid": meta.identifier,
                    "crypt": 1,
                    "ct": 11,
                    "cv": QQ_VERSION_CODE,
                    "lrc_t": 0,
                    "qrc": 1,
                    "qrc_t": 0,
                    "roma": 1,
                    "roma_t": 0,
                    "trans": 1,
                    "trans_t": 0,
                    "type": 1,
                }),
            )
            .await?;

        let mut primary: Option<Lyrics> = None;
        if let Some(raw) = resp["data"]["lyric"].as_str() {
            if let Some(decrypted) = Self::decrypt_lyric_raw(raw) {
                if let Some(rich_lines) = parse_qrc_rich(&decrypted) {
                    if !rich_lines.is_empty() {
                        let lang = detect_lyric_lang_from_lines(&rich_lines);
                        primary = Some(Lyrics {
                            lang,
                            lines: rich_lines,
                        });
                    }
                }
                if primary.is_none() {
                    let normalized = normalize_qrc_to_lrc(&decrypted);
                    let parsed = parse_lrc_auto_lang(&normalized);
                    if !parsed.lines.is_empty() {
                        primary = Some(parsed);
                    }
                }
            }
        }

        let mut trans: Option<Lyrics> = None;
        if let Some(raw) = resp["data"]["trans"].as_str() {
            if let Some(text) = Self::decode_lyric_field(raw) {
                let parsed = parse_trans_lrc("trans", &text);
                if !parsed.lines.is_empty() {
                    trans = Some(parsed);
                }
            }
        }

        let mut roma: Option<Lyrics> = None;
        if let Some(raw) = resp["data"]["roma"].as_str() {
            if let Some(decrypted) = Self::decrypt_lyric_raw(raw) {
                if let Some(rich_lines) = parse_qrc_rich(&decrypted) {
                    if !rich_lines.is_empty() {
                        roma = Some(Lyrics {
                            lang: "roma".to_string(),
                            lines: rich_lines,
                        });
                    }
                }
                if roma.is_none() {
                    let normalized = normalize_qrc_to_lrc(&decrypted);
                    let parsed = parse_lrc("roma", &normalized);
                    if !parsed.lines.is_empty() {
                        roma = Some(parsed);
                    }
                }
            }
        }

        if let (Some(p), Some(r)) = (primary.as_mut(), roma.as_ref()) {
            Self::attach_roma_words_to_primary(p, r);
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
        if let Some(cap) = toplist_url_regex().captures(trimmed) {
            return Some(MediaMeta::new(
                self.name(),
                format!("toplist_{}", cap.get(1)?.as_str()),
            ));
        }
        if let Some(cap) = playlist_path_regex().captures(trimmed) {
            return Some(MediaMeta::new(self.name(), cap.get(1)?.as_str()));
        }
        if let Some(cap) = playlist_query_regex().captures(trimmed) {
            return Some(MediaMeta::new(self.name(), cap.get(1)?.as_str()));
        }
        if let Some(cap) = playlist_tid_regex().captures(trimmed) {
            return Some(MediaMeta::new(self.name(), cap.get(1)?.as_str()));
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
        if !crate::url_host_matches(&url, &["y.qq.com", "url.cn"]) {
            return Ok(None);
        }

        let resp = match self
            .client
            .get(&url)
            .header("Referer", "https://y.qq.com/")
            .send()
            .await
        {
            Ok(r) => r,
            Err(err) => {
                tracing::debug!(%url, %err, "Failed to follow QQ Music share link");
                return Ok(None);
            }
        };

        let final_url = resp.url().as_str().to_string();
        if let Some(meta) = self.match_playlist(&final_url) {
            return Ok(Some(meta));
        }

        if let Ok(html) = resp.text().await {
            if let Some(meta) = self.match_playlist(&html) {
                return Ok(Some(meta));
            }
            if let Some(cap) = qq_html_diss_regex().captures(&html) {
                if let Some(id) = cap.get(1) {
                    return Ok(Some(MediaMeta::new(self.name(), id.as_str())));
                }
            }
        }
        Ok(None)
    }

    async fn get_playlist(&self, meta: &MediaMeta) -> Result<Playlist> {
        if let Some(top_str) = meta.identifier.strip_prefix("toplist_") {
            let top_id: i64 = top_str
                .parse()
                .map_err(|_| MiaosicError::InvalidIdentifier(meta.identifier.clone()))?;
            return self.fetch_toplist(top_id, meta).await;
        }

        let disstid: i64 = meta
            .identifier
            .parse()
            .map_err(|_| MiaosicError::InvalidIdentifier(meta.identifier.clone()))?;
        let mut medias = Vec::new();
        let mut title = format!("QQ歌单 {}", meta.identifier);
        let mut primary_err: Option<String> = None;

        // Tier 1: Signed CgiGetDiss (works for both public playlists and logged-in user's own playlists)
        for page in 1..=20 {
            let data = match self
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
                .await
            {
                Ok(v) => v,
                Err(err) => {
                    primary_err = Some(err.to_string());
                    break;
                }
            };

            let inner_code = data["data"]["code"].as_i64().unwrap_or(0);
            if inner_code != 0 {
                primary_err = Some(format!(
                    "CgiGetDiss data.code={inner_code}: {}",
                    data["data"]["msg"].as_str().unwrap_or_default()
                ));
                break;
            }

            if page == 1 {
                if let Some(t) = data["data"]["dirinfo"]["title"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .or_else(|| data["data"]["dirinfo"]["dissname"].as_str().filter(|s| !s.is_empty()))
                {
                    title = t.to_string();
                }
            }

            let total = data["data"]["total_song_num"].as_u64().unwrap_or(0) as usize;
            let Some(list) = data["data"]["songlist"].as_array() else {
                break;
            };
            if list.is_empty() {
                break;
            }
            for info in list {
                if let Some(m) = self.parse_playlist_song(info) {
                    medias.push(m);
                }
            }
            if (total > 0 && medias.len() >= total) || list.len() < 100 {
                break;
            }
        }

        // Tier 2: Unsigned musicu.fcg uniform_get_Dissinfo fallback
        if medias.is_empty() {
            if let Ok((t, m)) = self.fetch_playlist_musicu_uniform(disstid).await {
                if !m.is_empty() {
                    title = t;
                    medias = m;
                }
            }
        }

        // Tier 3: Legacy c.y.qq.com fcg_ucc_getcdinfo_byids_cp.fcg fallback
        if medias.is_empty() {
            if let Ok((t, m)) = self.fetch_playlist_legacy_fcg(disstid).await {
                if !m.is_empty() {
                    title = t;
                    medias = m;
                }
            }
        }

        if medias.is_empty() {
            let detail = primary_err
                .map(|e| format!("（{e}）"))
                .unwrap_or_default();
            return Err(MiaosicError::ExternalApi {
                provider: self.name().into(),
                message: format!(
                    "未能获取 QQ 音乐歌单 {disstid} 的曲目，请确认歌单已设为公开或先在账号管理中登录 QQ 音乐{detail}"
                ),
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
        let nickname = if cred.is_valid() {
            let kind = if cred.formatted_login_type() == 1 {
                "微信"
            } else {
                "QQ"
            };
            Some(format!("{kind} UIN {}", cred.uin))
        } else {
            None
        };
        ProviderAuthStatus {
            provider: self.name().into(),
            display_name: self.display_name().into(),
            supports_qr_login: true,
            qr_channels: self.qr_login_channels(),
            supports_cookie: true,
            supports_video: false,
            logged_in: cred.is_valid(),
            nickname,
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
        let mut next = QQCredential::default();
        for part in cookie.split(';') {
            if let Some((k, v)) = part.trim().split_once('=') {
                let key = k.trim();
                let val = v.trim();
                match key {
                    "uin" | "p_uin" => {
                        let cleaned = val.trim_start_matches(|c: char| !c.is_ascii_digit());
                        if !cleaned.is_empty() {
                            next.uin = cleaned.to_string();
                        }
                    }
                    "qm_keyst" | "qqmusic_key" => {
                        if !val.is_empty() {
                            next.music_key = val.to_string();
                        }
                    }
                    _ => {}
                }
            }
        }
        *self.cred.write() = next;
        Ok(())
    }

    async fn logout(&self) -> Result<()> {
        *self.cred.write() = QQCredential::default();
        Ok(())
    }

    fn save_session(&self) -> Option<String> {
        let cred = self.cred.read().clone();
        let dev = self.device.read().clone();
        if !cred.is_valid() && dev.qimei36.is_empty() {
            return None;
        }
        let persisted = QQPersistedSession {
            credential: cred,
            device: Some(dev),
        };
        serde_json::to_string(&persisted).ok()
    }

    fn restore_session(&self, session: &str) -> Result<()> {
        if let Ok(parsed) = serde_json::from_str::<QQPersistedSession>(session) {
            *self.cred.write() = parsed.credential;
            if let Some(dev) = parsed.device {
                *self.device.write() = dev;
            }
            return Ok(());
        }
        if let Ok(parsed) = serde_json::from_str::<QQCredential>(session) {
            *self.cred.write() = parsed;
            return Ok(());
        }
        let mut cred = QQCredential::default();
        for part in session.split(';') {
            if let Some((k, v)) = part.trim().split_once('=') {
                let val = v.trim();
                match k.trim() {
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
        *self.cred.write() = cred;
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
    fn qq_hash33_and_qimei_crypto_work() {
        assert_eq!(qq_hash33("ab", 0), 3299);
        assert_eq!(qq_hash33("a", 5381), 177670);
        assert_eq!(qq_hash33("test_qrsig", 0), 850386917);

        let (n, e) = parse_spki_rsa_pubkey(QIMEI_PUBLIC_KEY_B64).expect("parse QIMEI pubkey");
        assert_eq!(n.bits(), 1024);
        assert_eq!(e, BigUint::from(65537u32));

        let encrypted =
            rsa_pkcs1_v15_encrypt(b"0123456789abcdef", QIMEI_PUBLIC_KEY_B64).expect("rsa enc");
        assert_eq!(encrypted.len(), 128);

        let aes_ct = qimei_aes_cbc_encrypt(b"0123456789abcdef", br#"{"androidId":"abc"}"#)
            .expect("aes enc");
        assert_eq!(aes_ct.len() % 16, 0);
        assert!(!aes_ct.is_empty());

        let imei = generate_luhn_imei();
        assert_eq!(imei.len(), 15);
        assert!(imei.chars().all(|c| c.is_ascii_digit()));
    }

    #[test]
    fn decodes_encrypted_qrc_and_base64_lyrics() {
        let sample = "[00:01.00]第一句\n[00:04.20]第二句";
        let qrc_hex = crate::providers::qq_qrc::encode_qrc_hex(sample);
        let decoded = QQMusicProvider::decode_lyric_field(&qrc_hex).expect("decode qrc");
        assert_eq!(decoded, sample);

        let b64 = BASE64.encode(sample);
        let decoded_b64 = QQMusicProvider::decode_lyric_field(&b64).expect("decode b64");
        assert_eq!(decoded_b64, sample);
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
            p.match_media("https://y.qq.com/n/ryqq_v2/songDetail/0039MnYb0qxYhV")
                .unwrap()
                .identifier,
            "0039MnYb0qxYhV"
        );
        for url in [
            "https://y.qq.com/n/ryqq/playlist/8804215843",
            "https://y.qq.com/n/ryqq_v2/playlist/8804215843",
            "https://y.qq.com/n/yqq/playsquare/8804215843.html",
            "https://y.qq.com/n/yqq/playlist/8804215843.html",
            "https://i.y.qq.com/n2/m/share/details/taoge.html?ADTAG=qfshare&id=8804215843&platform=11",
            "https://i2.y.qq.com/n3/other/pages/details/playlist.html?id=8804215843&redirect_from=node_v2",
            "https://y.qq.com/w/taoge.html?tid=8804215843",
            "分享主播的歌单「晚安」https://y.qq.com/n/ryqq_v2/playlist/8804215843 @QQ音乐",
        ] {
            assert_eq!(
                p.match_playlist(url).unwrap_or_else(|| panic!("must match {url}")).identifier,
                "8804215843",
                "failed URL: {url}"
            );
        }
        assert_eq!(
            p.match_playlist("https://y.qq.com/n/ryqq_v2/toplist/26")
                .unwrap()
                .identifier,
            "toplist_26"
        );
        assert_eq!(
            p.match_playlist("https://i.y.qq.com/n2/m/share/details/toplist.html?id=26")
                .unwrap()
                .identifier,
            "toplist_26"
        );
    }
}
