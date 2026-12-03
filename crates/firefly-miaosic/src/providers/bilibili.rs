use crate::error::{MiaosicError, Result};
use crate::{MediaInfo, MediaKind, MediaMeta, MediaProvider, MediaUrl, Picture, Quality};
use async_trait::async_trait;
use regex::Regex;
use std::collections::HashMap;
use std::sync::OnceLock;
use std::time::Duration;

const BILI_AUDIO_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

pub struct BilibiliAudioProvider {
    client: reqwest::Client,
}

fn au_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)(?:bilibili\.com/audio/|^)au(\d+)").expect("valid au regex"))
}

impl Default for BilibiliAudioProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl BilibiliAudioProvider {
    pub fn new() -> Self {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(10))
            .user_agent(BILI_AUDIO_UA)
            .build()
            .expect("build bilibili audio client");
        Self { client }
    }

    fn map_quality_code(quality: Quality) -> &'static str {
        match quality {
            Quality::Standard | Quality::K128 => "0",
            Quality::K192 | Quality::K256 => "1",
            Quality::K320 | Quality::Hq => "2",
            Quality::Sq => "3",
            _ => "2",
        }
    }
}

#[async_trait]
impl MediaProvider for BilibiliAudioProvider {
    fn name(&self) -> &'static str {
        "bilibili"
    }

    fn display_name(&self) -> &'static str {
        "B站音频区 (au)"
    }

    fn qualities(&self) -> Vec<Quality> {
        vec![Quality::K128, Quality::K192, Quality::K320, Quality::Sq]
    }

    async fn search(&self, keyword: &str, page: usize, size: usize) -> Result<Vec<MediaInfo>> {
        let json: serde_json::Value = self
            .client
            .get("https://api.bilibili.com/audio/music-service-c/s")
            .query(&[
                ("search_type", "music"),
                ("keyword", keyword),
                ("page", &page.max(1).to_string()),
                ("pagesize", &size.clamp(1, 30).to_string()),
            ])
            .send()
            .await?
            .json()
            .await?;

        let mut out = Vec::new();
        if let Some(items) = json["data"]["result"].as_array() {
            for r in items {
                let id = r["id"]
                    .as_i64()
                    .map(|n| n.to_string())
                    .or_else(|| r["id"].as_str().map(|s| s.to_string()))
                    .unwrap_or_default();
                if id.is_empty() {
                    continue;
                }
                let author = r["author"].as_str().unwrap_or_default().to_string();
                out.push(MediaInfo {
                    title: r["title"].as_str().unwrap_or_default().to_string(),
                    artist: author.clone(),
                    artists: if author.is_empty() { vec![] } else { vec![author] },
                    album: "Bilibili 音频区".into(),
                    cover: Picture::from_url(r["cover"].as_str().unwrap_or_default()),
                    duration_secs: r["duration"].as_u64(),
                    media_kind: MediaKind::Audio,
                    meta: MediaMeta::new(self.name(), id),
                });
            }
        }
        Ok(out)
    }

    fn match_media(&self, input: &str) -> Option<MediaMeta> {
        let cap = au_regex().captures(input.trim())?;
        Some(MediaMeta::new(self.name(), cap.get(1)?.as_str()))
    }

    async fn get_media_info(&self, meta: &MediaMeta) -> Result<MediaInfo> {
        let json: serde_json::Value = self
            .client
            .get("https://www.bilibili.com/audio/music-service-c/web/song/info")
            .query(&[("sid", &meta.identifier)])
            .send()
            .await?
            .json()
            .await?;

        let title = json["data"]["title"].as_str().unwrap_or_default();
        if title.is_empty() {
            return Err(MiaosicError::NotFound(meta.id()));
        }
        let author = json["data"]["author"].as_str().unwrap_or_default().to_string();
        Ok(MediaInfo {
            title: title.to_string(),
            artist: author.clone(),
            artists: if author.is_empty() { vec![] } else { vec![author] },
            album: "Bilibili 音频区".into(),
            cover: Picture::from_url(json["data"]["cover"].as_str().unwrap_or_default()),
            duration_secs: json["data"]["duration"].as_u64(),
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
        let q_code = Self::map_quality_code(quality);
        // Prefer web audio URL endpoint (works reliably with desktop Referer + browser UA on upos CDN)
        let web_json = self
            .client
            .get("https://www.bilibili.com/audio/music-service-c/web/url")
            .header("Referer", format!("https://www.bilibili.com/audio/au{}", meta.identifier))
            .query(&[
                ("sid", meta.identifier.as_str()),
                ("privilege", "2"),
                ("quality", q_code),
            ])
            .send()
            .await
            .ok();

        let json: serde_json::Value = match web_json {
            Some(resp) => match resp.json::<serde_json::Value>().await {
                Ok(v) if v["data"]["cdns"].as_array().map(|a| !a.is_empty()).unwrap_or(false) => v,
                _ => {
                    self.client
                        .get("https://api.bilibili.com/audio/music-service-c/url")
                        .header("Referer", "https://www.bilibili.com/")
                        .query(&[
                            ("device", "phone"),
                            ("mid", "8047632"),
                            ("mobi_app", "iphone"),
                            ("platform", "ios"),
                            ("privilege", "2"),
                            ("songid", meta.identifier.as_str()),
                            ("quality", q_code),
                        ])
                        .send()
                        .await?
                        .json()
                        .await?
                }
            },
            None => {
                self.client
                    .get("https://api.bilibili.com/audio/music-service-c/url")
                    .header("Referer", "https://www.bilibili.com/")
                    .query(&[
                        ("device", "phone"),
                        ("mid", "8047632"),
                        ("mobi_app", "iphone"),
                        ("platform", "ios"),
                        ("privilege", "2"),
                        ("songid", meta.identifier.as_str()),
                        ("quality", q_code),
                    ])
                    .send()
                    .await?
                    .json()
                    .await?
            }
        };

        let mut urls = Vec::new();
        if let Some(cdns) = json["data"]["cdns"].as_array() {
            for cdn in cdns {
                if let Some(u) = cdn.as_str().filter(|s| !s.is_empty()) {
                    let mut headers = HashMap::new();
                    headers.insert("User-Agent".into(), BILI_AUDIO_UA.into());
                    headers.insert("Referer".into(), "https://www.bilibili.com/".into());
                    urls.push(MediaUrl {
                        url: u.to_string(),
                        quality,
                        stream_kind: MediaKind::Audio,
                        headers,
                        mime_type: Some("audio/mp4".into()),
                    });
                }
            }
        }
        if urls.is_empty() {
            return Err(MiaosicError::ExternalApi {
                provider: self.name().into(),
                message: "B站音频区未返回可用链接".into(),
            });
        }
        Ok(urls)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_bilibili_au_ids_and_urls() {
        let p = BilibiliAudioProvider::new();
        assert_eq!(p.match_media("au15664").unwrap().identifier, "15664");
        assert_eq!(
            p.match_media("https://www.bilibili.com/audio/au15664")
                .unwrap()
                .identifier,
            "15664"
        );
    }
}
