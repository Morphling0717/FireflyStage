use crate::error::{MiaosicError, Result};
use md5::{Digest, Md5};
use parking_lot::RwLock;
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

const MIXIN_KEY_ENC_TAB: [usize; 64] = [
    46, 47, 18, 2, 53, 8, 23, 32, 15, 50, 10, 31, 58, 3, 45, 35, 27, 43, 5, 49, 33, 9, 42, 19,
    29, 28, 14, 39, 12, 38, 41, 13, 37, 48, 7, 16, 24, 55, 40, 61, 26, 17, 0, 1, 60, 51, 30, 4,
    22, 25, 54, 21, 56, 59, 6, 63, 57, 62, 11, 36, 20, 34, 44, 52,
];

#[derive(Debug, Clone)]
struct CachedKeys {
    img_key: String,
    sub_key: String,
    fetched_at: Instant,
}

/// Thread-safe Bilibili WBI signer with 10-minute key cache.
#[derive(Debug, Default)]
pub struct WbiSigner {
    cache: RwLock<Option<CachedKeys>>,
}

impl WbiSigner {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn get_mixin_key(orig: &str) -> String {
        let bytes = orig.as_bytes();
        let mut out = String::with_capacity(32);
        for &idx in &MIXIN_KEY_ENC_TAB {
            if idx < bytes.len() {
                out.push(bytes[idx] as char);
                if out.len() == 32 {
                    break;
                }
            }
        }
        out
    }

    pub fn sanitize_value(v: &str) -> String {
        v.chars()
            .filter(|c| !matches!(c, '!' | '\'' | '(' | ')' | '*'))
            .collect()
    }

    /// Encode query parameters using WBI signing (`wts` + `w_rid`).
    pub fn enc_wbi_with_timestamp(
        params: &BTreeMap<String, String>,
        img_key: &str,
        sub_key: &str,
        wts: i64,
    ) -> String {
        let mut combined = String::with_capacity(img_key.len() + sub_key.len());
        combined.push_str(img_key);
        combined.push_str(sub_key);
        let mixin_key = Self::get_mixin_key(&combined);

        let mut sorted = params.clone();
        sorted.insert("wts".to_string(), wts.to_string());

        let query = sorted
            .iter()
            .map(|(k, v)| {
                let clean = Self::sanitize_value(v);
                format!(
                    "{}={}",
                    urlencoding::encode(k),
                    urlencoding::encode(&clean)
                )
            })
            .collect::<Vec<_>>()
            .join("&");

        let mut hasher = Md5::new();
        hasher.update(query.as_bytes());
        hasher.update(mixin_key.as_bytes());
        let w_rid = hex::encode(hasher.finalize());

        format!("{query}&w_rid={w_rid}")
    }

    pub async fn get_keys(
        &self,
        client: &reqwest::Client,
        cookie: Option<&str>,
    ) -> Result<(String, String)> {
        {
            let guard = self.cache.read();
            if let Some(cached) = guard.as_ref() {
                if cached.fetched_at.elapsed() < Duration::from_secs(600) {
                    return Ok((cached.img_key.clone(), cached.sub_key.clone()));
                }
            }
        }

        let mut req = client
            .get("https://api.bilibili.com/x/web-interface/nav")
            .header(
                "User-Agent",
                "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36",
            )
            .header("Referer", "https://www.bilibili.com/");

        if let Some(c) = cookie {
            if !c.is_empty() {
                req = req.header("Cookie", c);
            }
        }

        let json: serde_json::Value = req.send().await?.json().await?;
        let img_url = json["data"]["wbi_img"]["img_url"]
            .as_str()
            .unwrap_or_default();
        let sub_url = json["data"]["wbi_img"]["sub_url"]
            .as_str()
            .unwrap_or_default();

        let extract_key = |u: &str| -> Option<String> {
            let file = u.rsplit('/').next()?;
            let stem = file.split('.').next()?;
            if stem.is_empty() {
                None
            } else {
                Some(stem.to_string())
            }
        };

        let (img_key, sub_key) = match (extract_key(img_url), extract_key(sub_url)) {
            (Some(i), Some(s)) => (i, s),
            _ => {
                return Err(MiaosicError::ExternalApi {
                    provider: "bilibili".into(),
                    message: "failed to extract WBI keys from /x/web-interface/nav".into(),
                })
            }
        };

        let mut guard = self.cache.write();
        *guard = Some(CachedKeys {
            img_key: img_key.clone(),
            sub_key: sub_key.clone(),
            fetched_at: Instant::now(),
        });

        Ok((img_key, sub_key))
    }

    pub async fn sign_params(
        &self,
        client: &reqwest::Client,
        cookie: Option<&str>,
        params: &BTreeMap<String, String>,
    ) -> Result<String> {
        let (img_key, sub_key) = self.get_keys(client, cookie).await?;
        let wts = chrono::Utc::now().timestamp();
        Ok(Self::enc_wbi_with_timestamp(params, &img_key, &sub_key, wts))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mixin_key_and_wbi_signing_match_spec() {
        let img = "7cd084941338484aae1ad9425b84077c";
        let sub = "4932caff0ff746eab6f01bf08b70ac45";
        let mixin = WbiSigner::get_mixin_key(&format!("{img}{sub}"));
        assert_eq!(mixin, "ea1db124af3c7062474693fa704f4ff8");

        let mut params = BTreeMap::new();
        params.insert("foo".into(), "114".into());
        params.insert("bar".into(), "514".into());
        params.insert("baz".into(), "1919810".into());

        let signed = WbiSigner::enc_wbi_with_timestamp(&params, img, sub, 1702204169);
        assert_eq!(
            signed,
            "bar=514&baz=1919810&foo=114&wts=1702204169&w_rid=6149fdadf571698ca7e6a567265cd0ee"
        );
        assert_eq!(WbiSigner::sanitize_value("a!b'c(d)e*f"), "abcdef");
    }
}
