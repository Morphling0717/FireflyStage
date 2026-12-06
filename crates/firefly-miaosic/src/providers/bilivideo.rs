use crate::error::{MiaosicError, Result};
use crate::wbi::WbiSigner;
use crate::{
    MediaInfo, MediaKind, MediaMeta, MediaProvider, MediaUrl, Picture, Playlist,
    ProviderAuthStatus, QrLoginPollResult, QrLoginSession, QrLoginStatus, Quality,
};
use async_trait::async_trait;
use parking_lot::RwLock;
use regex::Regex;
use std::collections::{BTreeMap, HashMap};
use std::sync::OnceLock;
use std::time::Duration;

const DEFAULT_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";
const DEFAULT_BUVID: &str = "buvid3=00000000-0000-0000-0000-000000000000infoc; buvid4=86D528BE-0AAA-CF7C-563F-48F8E3F133C140694-023050121-%2FNOyo2MbSyMEJ2aIs%2BzIdw%3D%3D";

pub struct BilibiliVideoProvider {
    client: reqwest::Client,
    no_redirect_client: reqwest::Client,
    wbi: WbiSigner,
    cookie: RwLock<String>,
}

fn bv_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)(BV[0-9A-Za-z]{10})(?:(?:(?:/?\?[^#\s]*?&|/?\?|&)p=|\s+p)(\d+))?")
            .expect("valid bv regex")
    })
}

fn av_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)\bav(\d+)(?:(?:(?:/?\?[^#\s]*?&|/?\?|&)p=|\s+p)(\d+))?")
            .expect("valid av regex")
    })
}

fn b23_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"https?://b23\.tv/[0-9A-Za-z]+").expect("valid b23 regex"))
}

fn em_tag_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"</?em[^>]*>").expect("valid em regex"))
}

fn coll_detail_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"space\.bilibili\.com/(\d+)/channel/collectiondetail[^#\s]*?[?&]sid=(\d+)")
            .expect("valid coll detail regex")
    })
}

fn series_detail_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"space\.bilibili\.com/(\d+)/channel/seriesdetail[^#\s]*?[?&]sid=(\d+)")
            .expect("valid series detail regex")
    })
}

fn space_lists_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"space\.bilibili\.com/(\d+)/lists/(\d+)").expect("valid space lists regex")
    })
}

fn fav_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r"(?:space\.bilibili\.com/\d+/favlist[^#\s]*?[?&]fid=(\d+)|bilibili\.com/(?:medialist/detail|list)/ml(\d+))",
        )
        .expect("valid fav regex")
    })
}

impl Default for BilibiliVideoProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl BilibiliVideoProvider {
    pub fn new() -> Self {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(10))
            .user_agent(DEFAULT_UA)
            .build()
            .expect("build bilibili reqwest client");
        let no_redirect_client = reqwest::Client::builder()
            .timeout(Duration::from_secs(8))
            .user_agent(DEFAULT_UA)
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .expect("build bilibili no-redirect client");

        Self {
            client,
            no_redirect_client,
            wbi: WbiSigner::new(),
            cookie: RwLock::new(String::new()),
        }
    }

    pub fn current_cookie(&self) -> String {
        let c = self.cookie.read();
        if c.is_empty() {
            DEFAULT_BUVID.to_string()
        } else {
            c.clone()
        }
    }

    pub fn is_authenticated_cookie(&self) -> bool {
        let c = self.cookie.read();
        c.contains("SESSDATA=")
    }

    /// Headers safe for third-party video/audio CDN mirrors (omits `SESSDATA` Cookie!).
    fn cdn_headers(&self, referer: &str) -> HashMap<String, String> {
        let mut h = HashMap::new();
        h.insert("User-Agent".into(), DEFAULT_UA.into());
        h.insert("Referer".into(), referer.into());
        h.insert("Origin".into(), "https://www.bilibili.com".into());
        h
    }

    fn parse_identifier(identifier: &str) -> (String, usize) {
        if let Some((base, p_str)) = identifier.split_once("?p=") {
            let page = p_str.parse::<usize>().unwrap_or(1).max(1);
            (base.to_string(), page)
        } else {
            (identifier.to_string(), 1)
        }
    }

    fn map_video_qn(quality: Quality) -> &'static str {
        match quality {
            Quality::Video1080p | Quality::Sq | Quality::Hq => "80",
            Quality::Video720p | Quality::K320 => "64",
            Quality::Video480p => "32",
            Quality::Video360p | Quality::Standard | Quality::K128 => "16",
            _ => "64",
        }
    }

    fn qn_to_quality(qn: i64) -> Quality {
        match qn {
            80..=i64::MAX => Quality::Video1080p,
            64..=79 => Quality::Video720p,
            32..=63 => Quality::Video480p,
            _ => Quality::Video360p,
        }
    }

    async fn fetch_view_json(&self, base_id: &str) -> Result<serde_json::Value> {
        let mut req = self
            .client
            .get("https://api.bilibili.com/x/web-interface/view")
            .header("Referer", "https://www.bilibili.com/")
            .header("Cookie", self.current_cookie());

        if let Some(aid) = base_id.strip_prefix("av") {
            req = req.query(&[("aid", aid)]);
        } else {
            req = req.query(&[("bvid", base_id)]);
        }

        let json: serde_json::Value = req.send().await?.json().await?;
        if json["code"].as_i64().unwrap_or(-1) != 0 {
            return Err(MiaosicError::ExternalApi {
                provider: self.name().into(),
                message: json["message"]
                    .as_str()
                    .unwrap_or("view API failed")
                    .to_string(),
            });
        }
        Ok(json["data"].clone())
    }

    async fn expand_b23_short_link(&self, short_url: &str) -> Result<Option<String>> {
        let mut current = short_url.to_string();
        let mut last_target: Option<String> = None;
        for _ in 0..5 {
            let resp = self.no_redirect_client.get(&current).send().await?;
            let Some(loc) = resp
                .headers()
                .get(reqwest::header::LOCATION)
                .and_then(|v| v.to_str().ok())
            else {
                break;
            };
            let next = url::Url::parse(&current)
                .ok()
                .and_then(|base| base.join(loc).ok())
                .map(|u| u.to_string())
                .unwrap_or_else(|| loc.to_string());
            last_target = Some(next.clone());
            if bv_regex().is_match(&next) || av_regex().is_match(&next) {
                return Ok(last_target);
            }
            if !crate::url_host_matches(&next, &["b23.tv", "bilibili.com", "bili2233.cn"]) {
                break;
            }
            current = next;
        }
        Ok(last_target)
    }

    async fn search_videos_internal(
        &self,
        keyword: &str,
        page: usize,
        size: usize,
        tids: Option<u32>,
    ) -> Result<Vec<MediaInfo>> {
        let cookie = self.current_cookie();
        let mut params = BTreeMap::new();
        params.insert("search_type".into(), "video".into());
        params.insert("keyword".into(), keyword.into());
        params.insert("page".into(), page.max(1).to_string());
        params.insert("page_size".into(), size.clamp(1, 30).to_string());
        if let Some(tid) = tids {
            params.insert("tids".into(), tid.to_string());
        }

        let signed = self
            .wbi
            .sign_params(&self.client, Some(&cookie), &params)
            .await
            .unwrap_or_else(|_| {
                let mut qs = format!(
                    "search_type=video&keyword={}&page={}&page_size={}",
                    urlencoding::encode(keyword),
                    page.max(1),
                    size.clamp(1, 30)
                );
                if let Some(tid) = tids {
                    qs.push_str(&format!("&tids={tid}"));
                }
                qs
            });

        let url = format!("https://api.bilibili.com/x/web-interface/wbi/search/type?{signed}");
        let json: serde_json::Value = self
            .client
            .get(&url)
            .header("Referer", "https://www.bilibili.com/")
            .header("Cookie", &cookie)
            .send()
            .await?
            .json()
            .await?;

        if json["code"].as_i64().unwrap_or(-1) != 0 {
            return Err(MiaosicError::ExternalApi {
                provider: self.name().into(),
                message: json["message"]
                    .as_str()
                    .unwrap_or("search API failed")
                    .to_string(),
            });
        }

        let mut results = Vec::new();
        if let Some(items) = json["data"]["result"].as_array() {
            for item in items {
                let raw_title = item["title"].as_str().unwrap_or_default();
                let title = em_tag_regex().replace_all(raw_title, "").to_string();
                let bvid = item["bvid"].as_str().unwrap_or_default().to_string();
                if bvid.is_empty() {
                    continue;
                }
                let author = item["author"].as_str().unwrap_or_default().to_string();
                let pic_raw = item["pic"].as_str().unwrap_or_default();
                let cover_url = if pic_raw.starts_with("//") {
                    format!("https:{pic_raw}")
                } else {
                    pic_raw.to_string()
                };
                let duration_secs = item["duration"].as_str().and_then(parse_mm_ss);

                results.push(MediaInfo {
                    title,
                    artist: author.clone(),
                    artists: if author.is_empty() {
                        vec![]
                    } else {
                        vec![author]
                    },
                    album: if tids == Some(3) {
                        "Bilibili 音乐区".into()
                    } else {
                        "Bilibili".into()
                    },
                    cover: Picture::from_url(cover_url),
                    duration_secs,
                    media_kind: MediaKind::Video,
                    meta: MediaMeta::new(self.name(), bvid),
                });
            }
        }
        Ok(results)
    }

    /// Search Bilibili Music Zone (`tids=3`, 音乐区) for audio-centric tracks.
    pub async fn search_music_zone(
        &self,
        keyword: &str,
        page: usize,
        size: usize,
    ) -> Result<Vec<MediaInfo>> {
        self.search_videos_internal(keyword, page, size, Some(3))
            .await
    }
}

#[async_trait]
impl MediaProvider for BilibiliVideoProvider {
    fn name(&self) -> &'static str {
        "bilibili-video"
    }

    fn display_name(&self) -> &'static str {
        "B站视频 / BV号"
    }

    fn supports_video(&self) -> bool {
        true
    }

    fn qualities(&self) -> Vec<Quality> {
        vec![
            Quality::Standard,
            Quality::K192,
            Quality::K320,
            Quality::Video720p,
            Quality::Video1080p,
        ]
    }

    async fn search(&self, keyword: &str, page: usize, size: usize) -> Result<Vec<MediaInfo>> {
        self.search_videos_internal(keyword, page, size, None).await
    }

    fn match_media(&self, input: &str) -> Option<MediaMeta> {
        let trimmed = input.trim();
        if let Some(cap) = bv_regex().captures(trimmed) {
            let bv = cap.get(1)?.as_str();
            let id = if let Some(p) = cap.get(2) {
                format!("{bv}?p={}", p.as_str())
            } else {
                bv.to_string()
            };
            return Some(MediaMeta::new(self.name(), id));
        }
        if let Some(cap) = av_regex().captures(trimmed) {
            let aid = cap.get(1)?.as_str();
            let id = if let Some(p) = cap.get(2) {
                format!("av{aid}?p={}", p.as_str())
            } else {
                format!("av{aid}")
            };
            return Some(MediaMeta::new(self.name(), id));
        }
        None
    }

    async fn resolve_input(&self, input: &str) -> Result<Option<MediaMeta>> {
        if let Some(meta) = self.match_media(input) {
            return Ok(Some(meta));
        }
        if let Some(m) = b23_regex().find(input) {
            if let Some(expanded) = self.expand_b23_short_link(m.as_str()).await? {
                return Ok(self.match_media(&expanded));
            }
        }
        Ok(None)
    }

    async fn get_media_info(&self, meta: &MediaMeta) -> Result<MediaInfo> {
        let (base_id, page) = Self::parse_identifier(&meta.identifier);
        let data = self.fetch_view_json(&base_id).await?;

        let bvid = data["bvid"].as_str().unwrap_or(&base_id).to_string();
        let main_title = data["title"].as_str().unwrap_or_default().to_string();
        let author = data["owner"]["name"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        let cover = data["pic"].as_str().unwrap_or_default().to_string();

        let (title, duration_secs) = if let Some(pages) =
            data["pages"].as_array().filter(|p| !p.is_empty())
        {
            let idx = page.saturating_sub(1).min(pages.len().saturating_sub(1));
            let part = pages
                .get(idx)
                .and_then(|p| p["part"].as_str())
                .unwrap_or_default();
            let dur = pages
                .get(idx)
                .and_then(|p| p["duration"].as_u64())
                .or_else(|| data["duration"].as_u64());
            let full_title = if pages.len() > 1 && !part.is_empty() && part != main_title {
                format!("{main_title} [P{page}: {part}]")
            } else {
                main_title
            };
            (full_title, dur)
        } else {
            (main_title, data["duration"].as_u64())
        };

        let normalized_id = if page > 1 {
            format!("{bvid}?p={page}")
        } else {
            bvid
        };

        Ok(MediaInfo {
            title,
            artist: author.clone(),
            artists: if author.is_empty() {
                vec![]
            } else {
                vec![author]
            },
            album: "Bilibili".into(),
            cover: Picture::from_url(cover),
            duration_secs,
            media_kind: MediaKind::Video,
            meta: MediaMeta::new(self.name(), normalized_id),
        })
    }

    async fn get_media_urls(
        &self,
        meta: &MediaMeta,
        quality: Quality,
        prefer_video: bool,
    ) -> Result<Vec<MediaUrl>> {
        let (base_id, page) = Self::parse_identifier(&meta.identifier);
        let data = self.fetch_view_json(&base_id).await?;
        let bvid = data["bvid"].as_str().unwrap_or(&base_id).to_string();
        let pages = data["pages"]
            .as_array()
            .ok_or_else(|| MiaosicError::NotFound(format!("No pages found for {bvid}")))?;
        let page_idx = page.saturating_sub(1);
        let cid = pages
            .get(page_idx)
            .and_then(|p| p["cid"].as_i64())
            .ok_or_else(|| {
                MiaosicError::NotFound(format!("Page {page} not found for {bvid}"))
            })?;

        let referer = format!("https://www.bilibili.com/video/{bvid}");
        let headers = self.cdn_headers(&referer);
        let cookie = self.current_cookie();

        let mut urls = Vec::new();

        // 1. Progressive MP4 stream (works seamlessly in OBS HTML5 <video> with muxed audio+video)
        if prefer_video {
            let target_qn = Self::map_video_qn(quality);
            let mut best_qn: i64 = 0;

            // Try html5+high_quality first (gives progressive MP4 even without login), and if the user
            // requested 1080P while logged in (`SESSDATA`) and html5 capped at <=720P, also try PC durl!
            let attempts: Vec<bool> = if quality == Quality::Video1080p {
                vec![true, false]
            } else {
                vec![true]
            };

            for use_html5 in attempts {
                let mut params = BTreeMap::new();
                params.insert("bvid".into(), bvid.clone());
                params.insert("cid".into(), cid.to_string());
                params.insert("qn".into(), target_qn.into());
                params.insert("fnval".into(), "1".into());
                if use_html5 {
                    params.insert("platform".into(), "html5".into());
                    params.insert("high_quality".into(), "1".into());
                } else {
                    params.insert("try_look".into(), "1".into());
                }

                let signed = self
                    .wbi
                    .sign_params(&self.client, Some(&cookie), &params)
                    .await
                    .unwrap_or_else(|_| {
                        if use_html5 {
                            format!(
                                "bvid={bvid}&cid={cid}&qn={target_qn}&fnval=1&platform=html5&high_quality=1"
                            )
                        } else {
                            format!("bvid={bvid}&cid={cid}&qn={target_qn}&fnval=1&try_look=1")
                        }
                    });

                let play_url = format!("https://api.bilibili.com/x/player/wbi/playurl?{signed}");
                let Ok(resp) = self
                    .client
                    .get(&play_url)
                    .header("Referer", &referer)
                    .header("Cookie", &cookie)
                    .send()
                    .await
                else {
                    continue;
                };
                let Ok(json) = resp.json::<serde_json::Value>().await else {
                    continue;
                };
                let actual_qn = json["data"]["quality"].as_i64().unwrap_or(64);
                let actual_quality = Self::qn_to_quality(actual_qn);
                // Only accept MP4 progressive containers (skip legacy FLV on PC fallback since HTML5 <video> can't play FLV)
                let fmt = json["data"]["format"].as_str().unwrap_or("");
                if !use_html5 && fmt.contains("flv") {
                    continue;
                }
                if let Some(durl) = json["data"]["durl"].as_array() {
                    if let Some(first) = durl.first() {
                        let mut raw_urls: Vec<String> = Vec::new();
                        if let Some(u) = first["url"].as_str().filter(|s| !s.is_empty()) {
                            raw_urls.push(u.to_string());
                        }
                        if let Some(backups) = first["backup_url"].as_array() {
                            for b in backups {
                                if let Some(u) = b.as_str().filter(|s| !s.is_empty()) {
                                    raw_urls.push(u.to_string());
                                }
                            }
                        }
                        if !raw_urls.is_empty() && (urls.is_empty() || actual_qn > best_qn) {
                            raw_urls.sort_by_key(|u| {
                                if u.contains("akamaized.net") {
                                    2u8
                                } else if u.contains("mcdn.bilivideo") {
                                    1u8
                                } else {
                                    0u8
                                }
                            });
                            let mut seen = std::collections::HashSet::new();
                            let mut next_urls = Vec::new();
                            for u in raw_urls {
                                if seen.insert(u.clone()) {
                                    next_urls.push(MediaUrl {
                                        url: u,
                                        quality: actual_quality,
                                        stream_kind: MediaKind::Video,
                                        headers: headers.clone(),
                                        mime_type: Some("video/mp4".into()),
                                    });
                                }
                            }
                            if !next_urls.is_empty() {
                                urls = next_urls;
                                best_qn = actual_qn;
                            }
                        }
                    }
                }
                if best_qn >= 80 {
                    break;
                }
            }
        }

        // 2. DASH audio stream (high bitrate clean audio for AudioOnly mode, or fallback)
        if !prefer_video || urls.is_empty() {
            let mut params = BTreeMap::new();
            params.insert("bvid".into(), bvid.clone());
            params.insert("cid".into(), cid.to_string());
            params.insert("fnval".into(), "16".into());
            params.insert("fourk".into(), "1".into());

            let signed = self
                .wbi
                .sign_params(&self.client, Some(&cookie), &params)
                .await
                .unwrap_or_else(|_| format!("bvid={bvid}&cid={cid}&fnval=16&fourk=1"));

            let play_url = format!("https://api.bilibili.com/x/player/wbi/playurl?{signed}");
            let json: serde_json::Value = self
                .client
                .get(&play_url)
                .header("Referer", &referer)
                .header("Cookie", &cookie)
                .send()
                .await?
                .json()
                .await?;

            if let Some(audios) = json["data"]["dash"]["audio"].as_array() {
                // Sort descending by bandwidth and collect primary + backup CDN mirrors.
                // Prefer `bilivideo.com`/`bilivideo.cn` mirrors before `akamaized.net` (which rejects
                // open-ended `Range: bytes=0-` with HTTP 403) while keeping every mirror as fallback.
                let mut sorted: Vec<&serde_json::Value> = audios.iter().collect();
                sorted.sort_by_key(|v| std::cmp::Reverse(v["bandwidth"].as_u64().unwrap_or(0)));
                let mut seen = std::collections::HashSet::new();
                for audio in sorted.into_iter().take(2) {
                    let mime = audio["mimeType"]
                        .as_str()
                        .or_else(|| audio["mime_type"].as_str())
                        .map(|s| s.to_string());
                    let mut raw_urls: Vec<String> = Vec::new();
                    if let Some(u) = audio["baseUrl"]
                        .as_str()
                        .or_else(|| audio["base_url"].as_str())
                        .filter(|s| !s.is_empty())
                    {
                        raw_urls.push(u.to_string());
                    }
                    if let Some(backups) = audio["backupUrl"]
                        .as_array()
                        .or_else(|| audio["backup_url"].as_array())
                    {
                        for b in backups {
                            if let Some(u) = b.as_str().filter(|s| !s.is_empty()) {
                                raw_urls.push(u.to_string());
                            }
                        }
                    }
                    raw_urls.sort_by_key(|u| {
                        if u.contains("akamaized.net") {
                            2u8
                        } else if u.contains("mcdn.bilivideo") {
                            1u8
                        } else {
                            0u8
                        }
                    });
                    for u in raw_urls {
                        if seen.insert(u.clone()) {
                            urls.push(MediaUrl {
                                url: u,
                                quality: Quality::K320,
                                stream_kind: MediaKind::Audio,
                                headers: headers.clone(),
                                mime_type: mime.clone(),
                            });
                        }
                    }
                }
            }

            // Final fallback: legacy durl progressive stream
            if urls.is_empty() {
                let fallback_url = format!(
                    "https://api.bilibili.com/x/player/playurl?bvid={bvid}&cid={cid}&qn=64&otype=json"
                );
                let json: serde_json::Value = self
                    .client
                    .get(&fallback_url)
                    .header("Referer", &referer)
                    .header("Cookie", &cookie)
                    .send()
                    .await?
                    .json()
                    .await?;
                if let Some(u) = json["data"]["durl"][0]["url"].as_str() {
                    if !u.is_empty() {
                        urls.push(MediaUrl {
                            url: u.to_string(),
                            quality: Quality::Standard,
                            stream_kind: if prefer_video {
                                MediaKind::Video
                            } else {
                                MediaKind::Audio
                            },
                            headers,
                            mime_type: Some("video/mp4".into()),
                        });
                    }
                }
            }
        }

        if urls.is_empty() {
            return Err(MiaosicError::ExternalApi {
                provider: self.name().into(),
                message: format!("No playable stream URL returned for {bvid}"),
            });
        }

        Ok(urls)
    }

    fn match_playlist(&self, input: &str) -> Option<MediaMeta> {
        if let Some(cap) = series_detail_regex().captures(input) {
            return Some(MediaMeta::new(
                self.name(),
                format!("series_{}_{}", cap.get(1)?.as_str(), cap.get(2)?.as_str()),
            ));
        }
        if let Some(cap) = coll_detail_regex().captures(input) {
            return Some(MediaMeta::new(
                self.name(),
                format!("coll_{}_{}", cap.get(1)?.as_str(), cap.get(2)?.as_str()),
            ));
        }
        if let Some(cap) = space_lists_regex().captures(input) {
            let mid = cap.get(1)?.as_str();
            let list_id = cap.get(2)?.as_str();
            let prefix = if input.to_ascii_lowercase().contains("type=series") {
                "series"
            } else {
                "coll"
            };
            return Some(MediaMeta::new(self.name(), format!("{prefix}_{mid}_{list_id}")));
        }
        if let Some(cap) = fav_regex().captures(input) {
            let fid = cap.get(1).or_else(|| cap.get(2))?.as_str();
            return Some(MediaMeta::new(self.name(), format!("fav_{fid}")));
        }
        None
    }

    async fn resolve_playlist(&self, input: &str) -> Result<Option<MediaMeta>> {
        if let Some(meta) = self.match_playlist(input) {
            return Ok(Some(meta));
        }
        let Some(m) = b23_regex().find(input) else {
            return Ok(None);
        };
        let resp = match self.no_redirect_client.get(m.as_str()).send().await {
            Ok(r) => r,
            Err(_) => return Ok(None),
        };
        if let Some(loc) = resp.headers().get(reqwest::header::LOCATION) {
            if let Ok(target) = loc.to_str() {
                return Ok(self.match_playlist(target));
            }
        }
        Ok(None)
    }

    async fn get_playlist(&self, meta: &MediaMeta) -> Result<Playlist> {
        let cookie = self.current_cookie();
        if let Some(rest) = meta.identifier.strip_prefix("coll_") {
            let (mid, season_id) = rest.split_once('_').unwrap_or(("0", rest));
            let mut medias = Vec::new();
            let mut title = format!("Bilibili 合集 {season_id}");
            for page in 1..=20 {
                let url = format!(
                    "https://api.bilibili.com/x/polymer/web-space/seasons_archives_list?mid={mid}&season_id={season_id}&sort_reverse=false&page_num={page}&page_size=30"
                );
                let json: serde_json::Value = self
                    .client
                    .get(&url)
                    .header("Referer", "https://www.bilibili.com/")
                    .header("Cookie", &cookie)
                    .send()
                    .await?
                    .json()
                    .await?;
                if json["code"].as_i64().unwrap_or(-1) != 0 {
                    break;
                }
                if let Some(name) = json["data"]["meta"]["name"].as_str() {
                    if !name.is_empty() {
                        title = name.to_string();
                    }
                }
                let archives = match json["data"]["archives"].as_array() {
                    Some(arr) if !arr.is_empty() => arr,
                    _ => break,
                };
                for item in archives {
                    let bvid = item["bvid"].as_str().unwrap_or_default().to_string();
                    if bvid.is_empty() {
                        continue;
                    }
                    medias.push(MediaInfo {
                        title: item["title"].as_str().unwrap_or_default().to_string(),
                        artist: "Bilibili".into(),
                        artists: vec![],
                        album: title.clone(),
                        cover: Picture::from_url(item["pic"].as_str().unwrap_or_default()),
                        duration_secs: item["duration"].as_u64(),
                        media_kind: MediaKind::Video,
                        meta: MediaMeta::new(self.name(), bvid),
                    });
                }
                if archives.len() < 30 {
                    break;
                }
            }

            // Fallback: `/lists/{id}` without `?type=series` may actually be a Bilibili video series
            if medias.is_empty() && mid != "0" {
                let series_meta = MediaMeta::new(self.name(), format!("series_{mid}_{season_id}"));
                if let Ok(pl) = self.get_playlist(&series_meta).await {
                    if !pl.medias.is_empty() {
                        return Ok(pl);
                    }
                }
            }

            if medias.is_empty() {
                return Err(MiaosicError::ExternalApi {
                    provider: self.name().into(),
                    message: format!("未获取到 B站合集({season_id})视频，请检查链接是否有效"),
                });
            }
            return Ok(Playlist {
                title,
                medias,
                meta: meta.clone(),
            });
        }

        if let Some(rest) = meta.identifier.strip_prefix("series_") {
            let (mid, series_id) = rest
                .split_once('_')
                .ok_or_else(|| MiaosicError::InvalidIdentifier(meta.identifier.clone()))?;
            let mut title = format!("Bilibili 视频列表 {series_id}");
            if let Ok(resp) = self
                .client
                .get(format!("https://api.bilibili.com/x/series/series?series_id={series_id}"))
                .header("Referer", "https://www.bilibili.com/")
                .header("Cookie", &cookie)
                .send()
                .await
            {
                if let Ok(json) = resp.json::<serde_json::Value>().await {
                    if let Some(name) = json["data"]["meta"]["name"].as_str().filter(|s| !s.is_empty()) {
                        title = name.to_string();
                    }
                }
            }
            let mut medias = Vec::new();
            for page in 1..=20 {
                let url = format!(
                    "https://api.bilibili.com/x/series/archives?mid={mid}&series_id={series_id}&only_normal=true&sort=desc&pn={page}&ps=30"
                );
                let json: serde_json::Value = self
                    .client
                    .get(&url)
                    .header("Referer", "https://www.bilibili.com/")
                    .header("Cookie", &cookie)
                    .send()
                    .await?
                    .json()
                    .await?;
                if json["code"].as_i64().unwrap_or(-1) != 0 {
                    break;
                }
                let archives = match json["data"]["archives"].as_array() {
                    Some(arr) if !arr.is_empty() => arr,
                    _ => break,
                };
                for item in archives {
                    let bvid = item["bvid"].as_str().unwrap_or_default().to_string();
                    if bvid.is_empty() {
                        continue;
                    }
                    medias.push(MediaInfo {
                        title: item["title"].as_str().unwrap_or_default().to_string(),
                        artist: "Bilibili".into(),
                        artists: vec![],
                        album: title.clone(),
                        cover: Picture::from_url(item["pic"].as_str().unwrap_or_default()),
                        duration_secs: item["duration"].as_u64(),
                        media_kind: MediaKind::Video,
                        meta: MediaMeta::new(self.name(), bvid),
                    });
                }
                if archives.len() < 30 {
                    break;
                }
            }
            if medias.is_empty() {
                return Err(MiaosicError::ExternalApi {
                    provider: self.name().into(),
                    message: format!("未获取到 B站视频列表({series_id})内容"),
                });
            }
            return Ok(Playlist {
                title,
                medias,
                meta: meta.clone(),
            });
        }

        if let Some(media_id) = meta.identifier.strip_prefix("fav_") {
            let mut medias = Vec::new();
            let mut title = format!("Bilibili 收藏夹 {media_id}");
            for page in 1..=25 {
                let url = format!(
                    "https://api.bilibili.com/x/v3/fav/resource/list?media_id={media_id}&pn={page}&ps=20&keyword=&order=mtime&type=0&tid=0&platform=web"
                );
                let json: serde_json::Value = self
                    .client
                    .get(&url)
                    .header("Referer", "https://www.bilibili.com/")
                    .header("Cookie", &cookie)
                    .send()
                    .await?
                    .json()
                    .await?;
                if json["code"].as_i64().unwrap_or(-1) != 0 {
                    break;
                }
                if let Some(name) = json["data"]["info"]["title"].as_str() {
                    if !name.is_empty() {
                        title = name.to_string();
                    }
                }
                let list = match json["data"]["medias"].as_array() {
                    Some(arr) if !arr.is_empty() => arr,
                    _ => break,
                };
                for item in list {
                    let t = item["title"].as_str().unwrap_or_default();
                    if t.is_empty() || t == "已失效视频" {
                        continue;
                    }
                    let bvid = item["bvid"].as_str().unwrap_or_default();
                    if bvid.is_empty() {
                        continue;
                    }
                    let upper = item["upper"]["name"].as_str().unwrap_or_default().to_string();
                    medias.push(MediaInfo {
                        title: t.to_string(),
                        artist: upper.clone(),
                        artists: if upper.is_empty() { vec![] } else { vec![upper] },
                        album: title.clone(),
                        cover: Picture::from_url(item["cover"].as_str().unwrap_or_default()),
                        duration_secs: item["duration"].as_u64(),
                        media_kind: MediaKind::Video,
                        meta: MediaMeta::new(self.name(), bvid),
                    });
                }
                if !json["data"]["has_more"].as_bool().unwrap_or(false) {
                    break;
                }
            }
            if medias.is_empty() {
                return Err(MiaosicError::ExternalApi {
                    provider: self.name().into(),
                    message: format!("未获取到 B站收藏夹({media_id})视频，请确认收藏夹已公开或先登录B站"),
                });
            }
            return Ok(Playlist {
                title,
                medias,
                meta: meta.clone(),
            });
        }

        Err(MiaosicError::InvalidIdentifier(meta.identifier.clone()))
    }

    fn supports_qr_login(&self) -> bool {
        true
    }

    fn supports_cookie(&self) -> bool {
        true
    }

    async fn auth_status(&self) -> ProviderAuthStatus {
        let mut status = ProviderAuthStatus {
            provider: self.name().into(),
            display_name: self.display_name().into(),
            supports_qr_login: true,
            qr_channels: vec!["default".into()],
            supports_cookie: true,
            supports_video: true,
            logged_in: false,
            nickname: None,
        };
        if !self.is_authenticated_cookie() {
            return status;
        }
        if let Ok(resp) = self
            .client
            .get("https://api.bilibili.com/x/web-interface/nav")
            .header("Referer", "https://www.bilibili.com/")
            .header("Cookie", self.current_cookie())
            .send()
            .await
        {
            if let Ok(json) = resp.json::<serde_json::Value>().await {
                if json["data"]["isLogin"].as_bool().unwrap_or(false) {
                    status.logged_in = true;
                    status.nickname = json["data"]["uname"].as_str().map(|s| s.to_string());
                }
            }
        }
        status
    }

    async fn qr_login_start(&self) -> Result<QrLoginSession> {
        let json: serde_json::Value = self
            .client
            .get("https://passport.bilibili.com/x/passport-login/web/qrcode/generate")
            .header("Referer", "https://www.bilibili.com/")
            .send()
            .await?
            .json()
            .await?;

        if json["code"].as_i64().unwrap_or(-1) != 0 {
            return Err(MiaosicError::ExternalApi {
                provider: self.name().into(),
                message: json["message"]
                    .as_str()
                    .unwrap_or("failed to generate QR")
                    .into(),
            });
        }

        Ok(QrLoginSession {
            provider: self.name().into(),
            url: json["data"]["url"].as_str().unwrap_or_default().into(),
            key: json["data"]["qrcode_key"]
                .as_str()
                .unwrap_or_default()
                .into(),
            channel: None,
            image_data_url: None,
        })
    }

    async fn qr_login_poll(&self, session: &QrLoginSession) -> Result<QrLoginPollResult> {
        let resp = self
            .client
            .get("https://passport.bilibili.com/x/passport-login/web/qrcode/poll")
            .query(&[("qrcode_key", &session.key)])
            .header("Referer", "https://www.bilibili.com/")
            .send()
            .await?;

        let set_cookies: Vec<String> = resp
            .headers()
            .get_all(reqwest::header::SET_COOKIE)
            .iter()
            .filter_map(|v| v.to_str().ok())
            .filter_map(|s| s.split(';').next())
            .map(|s| s.trim().to_string())
            .collect();

        let json: serde_json::Value = resp.json().await?;
        let code = json["data"]["code"].as_i64().unwrap_or(-1);
        let msg = json["data"]["message"]
            .as_str()
            .unwrap_or_default()
            .to_string();

        match code {
            0 => {
                if !set_cookies.is_empty() {
                    let mut all_cookies = set_cookies;
                    // Also fetch buvid3/buvid4 from finger/spi so saved Bilibili session works cleanly
                    // for WBI APIs and live danmaku WSS without triggering -352 or anonymous throttling.
                    if let Ok(spi_resp) = self
                        .client
                        .get("https://api.bilibili.com/x/frontend/finger/spi")
                        .header("Referer", "https://www.bilibili.com/")
                        .send()
                        .await
                    {
                        if let Ok(spi_json) = spi_resp.json::<serde_json::Value>().await {
                            if let Some(b3) = spi_json["data"]["b_3"].as_str().filter(|s| !s.is_empty()) {
                                if !all_cookies.iter().any(|c| c.starts_with("buvid3=")) {
                                    all_cookies.push(format!("buvid3={b3}"));
                                }
                            }
                            if let Some(b4) = spi_json["data"]["b_4"].as_str().filter(|s| !s.is_empty()) {
                                if !all_cookies.iter().any(|c| c.starts_with("buvid4=")) {
                                    all_cookies.push(format!("buvid4={b4}"));
                                }
                            }
                        }
                    }
                    let joined = all_cookies.join("; ");
                    *self.cookie.write() = joined;
                }
                let st = self.auth_status().await;
                Ok(QrLoginPollResult {
                    status: QrLoginStatus::Success,
                    message: "B站扫码登录成功".into(),
                    nickname: st.nickname,
                })
            }
            86101 => Ok(QrLoginPollResult {
                status: QrLoginStatus::Pending,
                message: "等待扫码".into(),
                nickname: None,
            }),
            86090 => Ok(QrLoginPollResult {
                status: QrLoginStatus::Scanned,
                message: "已扫码，请在手机端确认".into(),
                nickname: None,
            }),
            86038 => Ok(QrLoginPollResult {
                status: QrLoginStatus::Expired,
                message: "二维码已过期".into(),
                nickname: None,
            }),
            _ => Ok(QrLoginPollResult {
                status: QrLoginStatus::Error,
                message: msg,
                nickname: None,
            }),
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
        if c.is_empty() {
            None
        } else {
            Some(c.clone())
        }
    }

    fn restore_session(&self, session: &str) -> Result<()> {
        *self.cookie.write() = session.trim().to_string();
        Ok(())
    }
}

fn parse_mm_ss(s: &str) -> Option<u64> {
    let parts: Vec<&str> = s.split(':').collect();
    match parts.len() {
        2 => {
            let m: u64 = parts[0].parse().ok()?;
            let sec: u64 = parts[1].parse().ok()?;
            Some(m.saturating_mul(60).saturating_add(sec))
        }
        3 => {
            let h: u64 = parts[0].parse().ok()?;
            let m: u64 = parts[1].parse().ok()?;
            let sec: u64 = parts[2].parse().ok()?;
            Some(
                h.saturating_mul(3600)
                    .saturating_add(m.saturating_mul(60))
                    .saturating_add(sec),
            )
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_bv_av_and_multipage_inputs() {
        let p = BilibiliVideoProvider::new();
        assert_eq!(
            p.match_media("BV1GJ411x7h7").unwrap().identifier,
            "BV1GJ411x7h7"
        );
        assert_eq!(
            p.match_media("https://www.bilibili.com/video/BV1GJ411x7h7?p=3&vd_source=abc")
                .unwrap()
                .identifier,
            "BV1GJ411x7h7?p=3"
        );
        assert_eq!(
            p.match_media("BV1GJ411x7h7 p2").unwrap().identifier,
            "BV1GJ411x7h7?p=2"
        );
        assert_eq!(p.match_media("av170001").unwrap().identifier, "av170001");
        assert_eq!(
            p.match_playlist("https://space.bilibili.com/12345/favlist?fid=987654")
                .unwrap()
                .identifier,
            "fav_987654"
        );
        assert_eq!(
            p.match_playlist("https://space.bilibili.com/12345/favlist?ftype=create&fid=987654")
                .unwrap()
                .identifier,
            "fav_987654"
        );
        assert_eq!(
            p.match_playlist("https://www.bilibili.com/medialist/detail/ml987654")
                .unwrap()
                .identifier,
            "fav_987654"
        );
        assert_eq!(
            p.match_playlist("https://www.bilibili.com/list/ml987654")
                .unwrap()
                .identifier,
            "fav_987654"
        );
        assert_eq!(
            p.match_playlist("https://space.bilibili.com/12345/lists/555666")
                .unwrap()
                .identifier,
            "coll_12345_555666"
        );
        assert_eq!(
            p.match_playlist("https://space.bilibili.com/12345/lists/555666?type=series")
                .unwrap()
                .identifier,
            "series_12345_555666"
        );
        assert_eq!(
            p.match_playlist("https://space.bilibili.com/12345/channel/collectiondetail?sid=555666")
                .unwrap()
                .identifier,
            "coll_12345_555666"
        );
        // Trailing slash `/?p=3` and secondary query param `&p=4` must both preserve page index!
        assert_eq!(
            p.match_media("https://www.bilibili.com/video/BV1GJ411x7h7/?p=3&vd_source=abc")
                .unwrap()
                .identifier,
            "BV1GJ411x7h7?p=3"
        );
        assert_eq!(
            p.match_media("https://www.bilibili.com/video/BV1GJ411x7h7?spm_id_from=333&p=4")
                .unwrap()
                .identifier,
            "BV1GJ411x7h7?p=4"
        );
    }
}
