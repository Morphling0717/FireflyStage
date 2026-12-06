use crate::error::{MiaosicError, Result};
use crate::lyric::{parse_lrc_auto_lang, Lyrics};
use crate::{
    MediaInfo, MediaKind, MediaMeta, MediaProvider, MediaUrl, Picture, Playlist,
    ProviderAuthStatus, Quality,
};
use async_trait::async_trait;
use parking_lot::RwLock;
use regex::Regex;
use std::collections::HashMap;
use std::sync::OnceLock;
use std::time::Duration;

const MIGU_UA: &str = "Mozilla/5.0 (iPhone; CPU iPhone OS 9_1 like Mac OS X) AppleWebKit/601.1.46 (KHTML, like Gecko) Version/9.0 Mobile/13B143 Safari/601.1";
const MIGU_REFERER: &str = "http://music.migu.cn/";
const MIGU_MAGIC_UID: &str = "15548614588710179085069";

pub struct MiguProvider {
    client: reqwest::Client,
    no_redirect_client: reqwest::Client,
    cookie: RwLock<String>,
}

fn migu_id_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^mg(\d+)$").expect("valid migu id regex"))
}

fn migu_song_url_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"music\.migu\.cn/(?:v3|v5)/music/song/(\d+)").expect("valid migu url regex")
    })
}

fn migu_playlist_url_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?:music\.migu\.cn/.*(?:playlist|songlist)/|(?:playlistId|musicListId)=)(\d+)")
            .expect("valid migu playlist regex")
    })
}

fn migu_trc_tag_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"<\d+(?:,\d+)*>").expect("valid migu trc tag regex"))
}

impl Default for MiguProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl MiguProvider {
    pub fn new() -> Self {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(10))
            .user_agent(MIGU_UA)
            .build()
            .expect("build migu client");
        let no_redirect_client = reqwest::Client::builder()
            .timeout(Duration::from_secs(10))
            .user_agent(MIGU_UA)
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .expect("build migu no-redirect client");
        Self {
            client,
            no_redirect_client,
            cookie: RwLock::new(String::new()),
        }
    }

    fn map_tone_flag(quality: Quality) -> &'static str {
        match quality {
            Quality::Standard | Quality::K128 => "PQ",
            Quality::Sq => "SQ",
            _ => "HQ",
        }
    }

    fn split_id(identifier: &str) -> (&str, &str, &str) {
        let parts: Vec<&str> = identifier.split('|').collect();
        (
            parts.first().copied().unwrap_or("").trim(),
            parts.get(1).copied().unwrap_or("").trim(),
            parts.get(2).copied().unwrap_or("").trim(),
        )
    }

    fn parse_item(&self, item: &serde_json::Value) -> Option<MediaInfo> {
        let content_id = item["contentId"]
            .as_str()
            .filter(|s| !s.is_empty())
            .or_else(|| item["copyrightId"].as_str().filter(|s| !s.is_empty()))
            .or_else(|| item["id"].as_str().filter(|s| !s.is_empty()))
            .or_else(|| item["songId"].as_str().filter(|s| !s.is_empty()))?;

        let formats = item["rateFormats"]
            .as_array()
            .filter(|a| !a.is_empty())
            .or_else(|| item["audioFormats"].as_array());

        let (res_type, fmt_type) = pick_best_format(formats, "HQ")
            .unwrap_or_else(|| ("2".to_string(), "PQ".to_string()));

        let title = item["name"]
            .as_str()
            .filter(|s| !s.is_empty())
            .or_else(|| item["songName"].as_str())
            .unwrap_or_default()
            .to_string();

        let mut artists = Vec::new();
        for key in ["singers", "singerList", "artists"] {
            if let Some(arr) = item[key].as_array() {
                for a in arr {
                    if let Some(n) = a["name"].as_str().map(str::trim).filter(|s| !s.is_empty()) {
                        if !artists.iter().any(|x| x == n) {
                            artists.push(n.to_string());
                        }
                    }
                }
            }
        }
        if artists.is_empty() {
            if let Some(s) = item["singer"].as_str() {
                for part in s.split('|').map(str::trim).filter(|p| !p.is_empty()) {
                    artists.push(part.to_string());
                }
            }
        }

        let album = item["albums"][0]["name"]
            .as_str()
            .filter(|s| !s.is_empty())
            .or_else(|| item["album"].as_str())
            .unwrap_or_default()
            .to_string();

        let cover_raw = item["imgItems"]
            .as_array()
            .and_then(|arr| arr.first())
            .and_then(|v| v["img"].as_str())
            .or_else(|| item["albumImgs"].as_array().and_then(|a| a.first()).and_then(|v| v["img"].as_str()))
            .or_else(|| item["img2"].as_str().filter(|s| !s.is_empty()))
            .or_else(|| item["img1"].as_str().filter(|s| !s.is_empty()))
            .unwrap_or_default();

        let cover = if cover_raw.starts_with("//") {
            Picture::from_url(format!("https:{cover_raw}"))
        } else if cover_raw.starts_with('/') {
            Picture::from_url(format!("https://d.musicapp.migu.cn{cover_raw}"))
        } else {
            Picture::from_url(cover_raw)
        };

        Some(MediaInfo {
            title,
            artist: artists.join(", "),
            artists,
            album,
            cover,
            duration_secs: item["duration"].as_u64(),
            media_kind: MediaKind::Audio,
            meta: MediaMeta::new(self.name(), format!("{content_id}|{res_type}|{fmt_type}")),
        })
    }

    async fn fetch_resource_info(&self, content_id: &str) -> Result<serde_json::Value> {
        let cookie = self.cookie.read().clone();
        let json: serde_json::Value = self
            .client
            .get("http://c.musicapp.migu.cn/MIGUM2.0/v1.0/content/resourceinfo.do")
            .header("Referer", MIGU_REFERER)
            .header("Cookie", cookie)
            .query(&[("resourceId", content_id), ("resourceType", "2")])
            .send()
            .await?
            .json()
            .await?;

        json["resource"]
            .as_array()
            .and_then(|a| a.first())
            .cloned()
            .ok_or_else(|| MiaosicError::NotFound(content_id.to_string()))
    }
}

fn format_rank(ft: &str) -> i32 {
    match ft.to_ascii_uppercase().as_str() {
        "SQ" => 4,
        "ZQ" => 3,
        "HQ" => 2,
        "PQ" => 1,
        "LQ" => 0,
        _ => -1,
    }
}

fn pick_best_format(
    formats: Option<&Vec<serde_json::Value>>,
    requested: &str,
) -> Option<(String, String)> {
    let arr = formats?;
    if arr.is_empty() {
        return None;
    }
    for f in arr {
        let ft = f["formatType"].as_str().unwrap_or_default();
        if ft.eq_ignore_ascii_case(requested) {
            let rt = f["resourceType"].as_str().unwrap_or("2");
            return Some((rt.to_string(), ft.to_string()));
        }
    }
    arr.iter()
        .max_by_key(|f| format_rank(f["formatType"].as_str().unwrap_or_default()))
        .map(|f| {
            (
                f["resourceType"].as_str().unwrap_or("2").to_string(),
                f["formatType"].as_str().unwrap_or("PQ").to_string(),
            )
        })
}

#[async_trait]
impl MediaProvider for MiguProvider {
    fn name(&self) -> &'static str {
        "migu"
    }

    fn display_name(&self) -> &'static str {
        "咪咕音乐"
    }

    fn qualities(&self) -> Vec<Quality> {
        vec![Quality::Standard, Quality::K320, Quality::Sq]
    }

    async fn search(&self, keyword: &str, page: usize, size: usize) -> Result<Vec<MediaInfo>> {
        let cookie = self.cookie.read().clone();
        let json: serde_json::Value = self
            .client
            .get("http://pd.musicapp.migu.cn/MIGUM2.0/v1.0/content/search_all.do")
            .header("Referer", MIGU_REFERER)
            .header("Cookie", cookie)
            .query(&[
                ("ua", "Android_migu"),
                ("version", "5.0.1"),
                ("text", keyword),
                ("pageNo", &page.max(1).to_string()),
                ("pageSize", &size.clamp(1, 20).to_string()),
                (
                    "searchSwitch",
                    r#"{"song":1,"album":0,"singer":0,"tagSong":0,"mvSong":0,"songlist":0,"bestShow":1}"#,
                ),
            ])
            .send()
            .await?
            .json()
            .await?;

        let mut out = Vec::new();
        if let Some(items) = json["songResultData"]["result"].as_array() {
            for item in items {
                if let Some(m) = self.parse_item(item) {
                    out.push(m);
                }
            }
        }
        Ok(out)
    }

    fn match_media(&self, input: &str) -> Option<MediaMeta> {
        let trimmed = input.trim();
        if let Some(cap) = migu_song_url_regex().captures(trimmed) {
            return Some(MediaMeta::new(self.name(), cap.get(1)?.as_str()));
        }
        if let Some(cap) = migu_id_regex().captures(trimmed) {
            return Some(MediaMeta::new(self.name(), cap.get(1)?.as_str()));
        }
        None
    }

    async fn get_media_info(&self, meta: &MediaMeta) -> Result<MediaInfo> {
        let (content_id, _, _) = Self::split_id(&meta.identifier);
        if content_id.is_empty() {
            return Err(MiaosicError::InvalidIdentifier(meta.identifier.clone()));
        }
        let item = self.fetch_resource_info(content_id).await?;
        self.parse_item(&item)
            .ok_or_else(|| MiaosicError::NotFound(meta.id()))
    }

    async fn get_media_urls(
        &self,
        meta: &MediaMeta,
        quality: Quality,
        _prefer_video: bool,
    ) -> Result<Vec<MediaUrl>> {
        let (content_id, rt_raw, ft_raw) = Self::split_id(&meta.identifier);
        if content_id.is_empty() {
            return Err(MiaosicError::InvalidIdentifier(meta.identifier.clone()));
        }

        let target_tone = Self::map_tone_flag(quality);
        let (resource_type, format_type) = if !rt_raw.is_empty()
            && !ft_raw.is_empty()
            && (quality == Quality::Any || ft_raw.eq_ignore_ascii_case(target_tone))
        {
            (rt_raw.to_string(), ft_raw.to_string())
        } else {
            let item = self.fetch_resource_info(content_id).await?;
            let formats = item["rateFormats"]
                .as_array()
                .filter(|a| !a.is_empty())
                .or_else(|| item["audioFormats"].as_array());
            pick_best_format(formats, target_tone)
                .unwrap_or_else(|| {
                    if !rt_raw.is_empty() && !ft_raw.is_empty() {
                        (rt_raw.to_string(), ft_raw.to_string())
                    } else {
                        ("2".into(), "PQ".into())
                    }
                })
        };

        let cookie = self.cookie.read().clone();
        let resp = self
            .no_redirect_client
            .get("http://app.pd.nf.migu.cn/MIGUM2.0/v1.0/content/sub/listenSong.do")
            .header("Referer", MIGU_REFERER)
            .header("Cookie", cookie)
            .query(&[
                ("toneFlag", format_type.as_str()),
                ("netType", "00"),
                ("userId", MIGU_MAGIC_UID),
                ("ua", "Android_migu"),
                ("version", "5.1"),
                ("copyrightId", "0"),
                ("contentId", content_id),
                ("resourceType", resource_type.as_str()),
                ("channel", "0"),
            ])
            .send()
            .await?;

        let mime = if format_type.eq_ignore_ascii_case("SQ")
            || format_type.eq_ignore_ascii_case("ZQ")
        {
            Some("audio/flac".into())
        } else {
            Some("audio/mpeg".into())
        };

        if let Some(loc) = resp.headers().get(reqwest::header::LOCATION) {
            if let Ok(u) = loc.to_str() {
                if !u.is_empty() {
                    return Ok(vec![MediaUrl {
                        url: u.to_string(),
                        quality,
                        stream_kind: MediaKind::Audio,
                        headers: HashMap::new(),
                        mime_type: mime,
                    }]);
                }
            }
        }

        let json: serde_json::Value = resp.json().await.unwrap_or_default();
        for candidate in [
            json["data"]["url"].as_str(),
            json["data"]["playUrl"].as_str(),
            json["data"]["song"]["url"].as_str(),
            json["url"].as_str(),
            json["playUrl"].as_str(),
        ] {
            if let Some(u) = candidate.filter(|s| !s.is_empty()) {
                return Ok(vec![MediaUrl {
                    url: u.to_string(),
                    quality,
                    stream_kind: MediaKind::Audio,
                    headers: HashMap::new(),
                    mime_type: mime,
                }]);
            }
        }

        Err(MiaosicError::ExternalApi {
            provider: self.name().into(),
            message: format!(
                "咪咕未返回可播链接: {}",
                json["info"].as_str().unwrap_or("unknown")
            ),
        })
    }

    async fn get_media_lyrics(&self, meta: &MediaMeta) -> Result<Vec<Lyrics>> {
        let (content_id, _, _) = Self::split_id(&meta.identifier);
        if content_id.is_empty() {
            return Ok(Vec::new());
        }
        let item = self.fetch_resource_info(content_id).await?;
        let lrc_url = item["lrcUrl"]
            .as_str()
            .filter(|s| !s.is_empty())
            .or_else(|| item["lyricUrl"].as_str().filter(|s| !s.is_empty()));
        let trc_url = item["trcUrl"].as_str().filter(|s| !s.is_empty());

        let mut out = Vec::new();
        if let Some(url) = lrc_url {
            if let Ok(resp) = self
                .client
                .get(url.replace("http://", "https://"))
                .header("Referer", "https://y.migu.cn/")
                .send()
                .await
            {
                if let Ok(raw) = resp.text().await {
                    if !raw.trim().is_empty() {
                        let parsed = parse_lrc_auto_lang(&raw);
                        if !parsed.lines.is_empty() {
                            out.push(parsed);
                        }
                    }
                }
            }
        }

        // Note: Migu `trcUrl` is word-timed karaoke markup (`<200>word`), NOT a translation track!
        // Only fall back to `trcUrl` (stripping `<digits>` tags) when `lrcUrl` produced no lyrics.
        if out.is_empty() {
            if let Some(url) = trc_url {
                if let Ok(resp) = self
                    .client
                    .get(url.replace("http://", "https://"))
                    .header("Referer", "https://y.migu.cn/")
                    .send()
                    .await
                {
                    if let Ok(raw) = resp.text().await {
                        if !raw.trim().is_empty() {
                            let stripped = migu_trc_tag_regex().replace_all(&raw, "");
                            let parsed = parse_lrc_auto_lang(&stripped);
                            if !parsed.lines.is_empty() {
                                out.push(parsed);
                            }
                        }
                    }
                }
            }
        }

        Ok(out)
    }

    fn match_playlist(&self, input: &str) -> Option<MediaMeta> {
        if let Some(cap) = migu_playlist_url_regex().captures(input.trim()) {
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
        if !crate::url_host_matches(&url, &["migu.cn"]) {
            return Ok(None);
        }
        let resp = match self
            .client
            .get(&url)
            .header("Referer", MIGU_REFERER)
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
        let cookie = self.cookie.read().clone();
        let mut title = format!("咪咕歌单 {}", meta.identifier);
        if let Ok(resp) = self
            .client
            .get("https://app.c.nf.migu.cn/MIGUM2.0/v1.0/content/resourceinfo.do")
            .header("Referer", MIGU_REFERER)
            .header("Cookie", &cookie)
            .query(&[
                ("needSimple", "00"),
                ("resourceType", "2021"),
                ("resourceId", meta.identifier.as_str()),
            ])
            .send()
            .await
        {
            if let Ok(json) = resp.json::<serde_json::Value>().await {
                if let Some(t) = json["resource"][0]["title"].as_str().filter(|s| !s.is_empty()) {
                    title = t.to_string();
                }
            }
        }

        let mut medias = Vec::new();
        for page_no in 1..=10usize {
            let json: serde_json::Value = self
                .client
                .get("https://app.c.nf.migu.cn/MIGUM3.0/resource/playlist/song/v2.0")
                .header("Referer", MIGU_REFERER)
                .header("Cookie", &cookie)
                .query(&[
                    ("pageNo", page_no.to_string().as_str()),
                    ("pageSize", "50"),
                    ("playlistId", meta.identifier.as_str()),
                ])
                .send()
                .await?
                .json()
                .await?;

            let Some(list) = json["data"]["songList"].as_array() else {
                break;
            };
            if list.is_empty() {
                break;
            }
            for item in list {
                if let Some(m) = self.parse_item(item) {
                    medias.push(m);
                }
            }
            let total = json["data"]["totalCount"]
                .as_u64()
                .or_else(|| json["data"]["totalCount"].as_str().and_then(|s| s.parse().ok()))
                .unwrap_or(0) as usize;
            if list.len() < 50 || (total > 0 && medias.len() >= total) {
                break;
            }
        }

        if medias.is_empty() {
            return Err(MiaosicError::ExternalApi {
                provider: self.name().into(),
                message: format!("未获取到咪咕歌单({})曲目，请检查链接是否正确", meta.identifier),
            });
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
        let logged_in = !self.cookie.read().is_empty();
        ProviderAuthStatus {
            provider: self.name().into(),
            display_name: self.display_name().into(),
            supports_qr_login: false,
            qr_channels: Vec::new(),
            supports_cookie: true,
            supports_video: false,
            logged_in,
            nickname: if logged_in {
                Some("已配置 Cookie".into())
            } else {
                None
            },
        }
    }

    async fn set_cookie(&self, cookie: &str) -> Result<()> {
        *self.cookie.write() = cookie.trim().to_string();
        Ok(())
    }

    async fn logout(&self) -> Result<()> {
        self.cookie.write().clear();
        Ok(())
    }

    fn save_session(&self) -> Option<String> {
        let c = self.cookie.read();
        if c.is_empty() { None } else { Some(c.clone()) }
    }

    fn restore_session(&self, session: &str) -> Result<()> {
        *self.cookie.write() = session.trim().to_string();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_migu_ids_and_urls() {
        let p = MiguProvider::new();
        assert_eq!(p.match_media("mg60054701934").unwrap().identifier, "60054701934");
        assert_eq!(
            p.match_media("https://music.migu.cn/v3/music/song/60054701934")
                .unwrap()
                .identifier,
            "60054701934"
        );
        assert_eq!(
            p.match_playlist("https://music.migu.cn/v3/music/playlist/123456789")
                .unwrap()
                .identifier,
            "123456789"
        );
    }
}
