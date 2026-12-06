pub mod error;
pub mod lyric;
pub mod lyric_matcher;
pub mod providers;
pub mod wbi;

use async_trait::async_trait;
use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Arc;

pub use error::{MiaosicError, Result};
pub use lyric::{
    align_active_lyrics, align_active_lyrics_rich, is_pure_music_lyrics, parse_lrc,
    parse_lrc_auto_lang, FuriganaSegment, LyricContext, LyricLine, LyricWord, Lyrics,
};
pub use lyric_matcher::{
    borrow_roma_words_via_lcs, clean_title_for_lyric_search, RomaBorrowStats,
};

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Picture {
    pub url: String,
}

impl Picture {
    pub fn from_url(url: impl Into<String>) -> Self {
        Self { url: url.into() }
    }

    pub fn exists(&self) -> bool {
        !self.url.is_empty()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Hash)]
pub struct MediaMeta {
    pub provider: String,
    pub identifier: String,
}

impl MediaMeta {
    pub fn new(provider: impl Into<String>, identifier: impl Into<String>) -> Self {
        Self {
            provider: provider.into(),
            identifier: identifier.into(),
        }
    }

    pub fn id(&self) -> String {
        format!("{}_{}", self.provider, self.identifier)
    }
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Quality {
    #[default]
    Any,
    Standard,
    K128,
    K192,
    K256,
    K320,
    Hq,
    Sq,
    Video360p,
    Video480p,
    Video720p,
    Video1080p,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum MediaKind {
    #[default]
    Audio,
    Video,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MediaUrl {
    pub url: String,
    pub quality: Quality,
    pub stream_kind: MediaKind,
    #[serde(default)]
    pub headers: HashMap<String, String>,
    #[serde(default)]
    pub mime_type: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MediaInfo {
    pub title: String,
    pub artist: String,
    #[serde(default)]
    pub artists: Vec<String>,
    #[serde(default)]
    pub album: String,
    #[serde(default)]
    pub cover: Picture,
    /// Duration in seconds when known from provider metadata
    #[serde(default)]
    pub duration_secs: Option<u64>,
    #[serde(default)]
    pub media_kind: MediaKind,
    pub meta: MediaMeta,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Playlist {
    pub title: String,
    pub medias: Vec<MediaInfo>,
    pub meta: MediaMeta,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct QrLoginSession {
    pub provider: String,
    pub url: String,
    pub key: String,
    #[serde(default)]
    pub channel: Option<String>,
    /// Optional inline QR PNG/JPEG data URI (e.g. QQ ptqrshow direct PNG)
    #[serde(default)]
    pub image_data_url: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QrLoginPollResult {
    pub status: QrLoginStatus,
    pub message: String,
    pub nickname: Option<String>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum QrLoginStatus {
    Pending,
    Scanned,
    Success,
    Expired,
    Error,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ProviderAuthStatus {
    pub provider: String,
    pub display_name: String,
    pub supports_qr_login: bool,
    /// Available QR login channels (e.g. `["qq", "wechat"]` for QQ Music)
    #[serde(default)]
    pub qr_channels: Vec<String>,
    pub supports_cookie: bool,
    pub supports_video: bool,
    pub logged_in: bool,
    pub nickname: Option<String>,
}

#[async_trait]
pub trait MediaProvider: Send + Sync {
    fn name(&self) -> &'static str;
    fn display_name(&self) -> &'static str;

    fn supports_video(&self) -> bool {
        false
    }

    fn qualities(&self) -> Vec<Quality> {
        vec![Quality::Standard, Quality::K128, Quality::K320]
    }

    async fn search(&self, keyword: &str, page: usize, size: usize) -> Result<Vec<MediaInfo>>;

    fn match_media(&self, input: &str) -> Option<MediaMeta>;

    /// Async matcher allowing providers (like Bilibili) to expand short links (b23.tv).
    async fn resolve_input(&self, input: &str) -> Result<Option<MediaMeta>> {
        Ok(self.match_media(input))
    }

    async fn get_media_info(&self, meta: &MediaMeta) -> Result<MediaInfo>;

    /// Resolve direct media streams. If `prefer_video` is true and the provider supports video,
    /// returns video streams first (e.g. Bilibili progressive MP4 for OBS Video Stage).
    async fn get_media_urls(
        &self,
        meta: &MediaMeta,
        quality: Quality,
        prefer_video: bool,
    ) -> Result<Vec<MediaUrl>>;

    async fn get_media_lyrics(&self, _meta: &MediaMeta) -> Result<Vec<Lyrics>> {
        Ok(Vec::new())
    }

    fn match_playlist(&self, _input: &str) -> Option<MediaMeta> {
        None
    }

    /// Async playlist matcher allowing providers to expand short share links
    /// (e.g. `c6.y.qq.com`, `163cn.tv`, `t1.kugou.com`, `b23.tv`, `c.migu.cn`).
    async fn resolve_playlist(&self, input: &str) -> Result<Option<MediaMeta>> {
        Ok(self.match_playlist(input))
    }

    async fn get_playlist(&self, _meta: &MediaMeta) -> Result<Playlist> {
        Err(MiaosicError::NotSupported(self.name().to_string()))
    }

    // ---- Optional authentication / session management ----

    fn supports_qr_login(&self) -> bool {
        false
    }

    fn qr_login_channels(&self) -> Vec<String> {
        if self.supports_qr_login() {
            vec!["default".into()]
        } else {
            Vec::new()
        }
    }

    fn supports_cookie(&self) -> bool {
        false
    }

    async fn auth_status(&self) -> ProviderAuthStatus {
        ProviderAuthStatus {
            provider: self.name().to_string(),
            display_name: self.display_name().to_string(),
            supports_qr_login: self.supports_qr_login(),
            qr_channels: self.qr_login_channels(),
            supports_cookie: self.supports_cookie(),
            supports_video: self.supports_video(),
            logged_in: false,
            nickname: None,
        }
    }

    async fn qr_login_start(&self) -> Result<QrLoginSession> {
        Err(MiaosicError::NotSupported(self.name().to_string()))
    }

    async fn qr_login_start_channel(&self, _channel: Option<&str>) -> Result<QrLoginSession> {
        self.qr_login_start().await
    }

    async fn qr_login_poll(&self, _session: &QrLoginSession) -> Result<QrLoginPollResult> {
        Err(MiaosicError::NotSupported(self.name().to_string()))
    }

    async fn set_cookie(&self, _cookie: &str) -> Result<()> {
        Err(MiaosicError::NotSupported(self.name().to_string()))
    }

    async fn logout(&self) -> Result<()> {
        Ok(())
    }

    fn save_session(&self) -> Option<String> {
        None
    }

    fn restore_session(&self, _session: &str) -> Result<()> {
        Ok(())
    }
}

/// Central registry for all registered media providers (NetEase, QQ, Bilibili, Local).
#[derive(Default)]
pub struct MediaRegistry {
    providers: RwLock<HashMap<String, Arc<dyn MediaProvider>>>,
    order: RwLock<Vec<String>>,
}

impl MediaRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Create registry pre-populated with all 9 built-in FireflyStage providers (100% miaosic parity).
    pub fn with_defaults(local_dirs: Vec<std::path::PathBuf>) -> Self {
        let reg = Self::new();
        let kugou = Arc::new(providers::kugou::KugouProvider::new(false));
        let kugou_instr = Arc::new(providers::kugou::KugouInstrumentalProvider::new(Arc::clone(&kugou)));
        let bilivideo = Arc::new(providers::bilivideo::BilibiliVideoProvider::new());
        let biliaudio = Arc::new(providers::bilibili::BilibiliAudioProvider::with_video_provider(Arc::clone(&bilivideo)));

        reg.register(Arc::new(providers::netease::NeteaseProvider::new()));
        reg.register(Arc::new(providers::qq::QQMusicProvider::new()));
        reg.register(Arc::new(providers::kuwo::KuwoProvider::new()));
        reg.register(kugou);
        reg.register(kugou_instr);
        reg.register(Arc::new(providers::migu::MiguProvider::new()));
        reg.register(bilivideo);
        reg.register(biliaudio);
        reg.register(Arc::new(providers::local::LocalProvider::new(local_dirs)));
        reg
    }

    pub fn register(&self, provider: Arc<dyn MediaProvider>) {
        let name = provider.name().to_string();
        let mut map = self.providers.write();
        let mut order = self.order.write();
        if !map.contains_key(&name) {
            order.push(name.clone());
        }
        map.insert(name, provider);
    }

    pub fn get(&self, name: &str) -> Option<Arc<dyn MediaProvider>> {
        self.providers.read().get(name).cloned()
    }

    pub fn list_names(&self) -> Vec<String> {
        self.order.read().clone()
    }

    pub async fn list_auth_statuses(&self) -> Vec<ProviderAuthStatus> {
        let providers: Vec<Arc<dyn MediaProvider>> = {
            let order = self.order.read();
            let map = self.providers.read();
            order.iter().filter_map(|k| map.get(k).cloned()).collect()
        };
        let mut out = Vec::with_capacity(providers.len());
        for p in providers {
            out.push(p.auth_status().await);
        }
        out
    }

    pub async fn search(
        &self,
        provider_name: &str,
        keyword: &str,
        page: usize,
        size: usize,
    ) -> Result<Vec<MediaInfo>> {
        let provider = self
            .get(provider_name)
            .ok_or_else(|| MiaosicError::ProviderNotFound(provider_name.to_string()))?;
        provider.search(keyword, page, size).await
    }

    /// Match an input (URL, BV ID, short link, song ID) across an ordered list of providers.
    pub async fn resolve_media_across(
        &self,
        provider_names: &[String],
        input: &str,
    ) -> Option<MediaMeta> {
        for name in provider_names {
            if let Some(p) = self.get(name) {
                if let Ok(Some(meta)) = p.resolve_input(input).await {
                    return Some(meta);
                }
            }
        }
        None
    }

    pub async fn get_media_info(&self, meta: &MediaMeta) -> Result<MediaInfo> {
        let provider = self
            .get(&meta.provider)
            .ok_or_else(|| MiaosicError::ProviderNotFound(meta.provider.clone()))?;
        provider.get_media_info(meta).await
    }

    pub async fn get_media_urls(
        &self,
        meta: &MediaMeta,
        quality: Quality,
        prefer_video: bool,
    ) -> Result<Vec<MediaUrl>> {
        let provider = self
            .get(&meta.provider)
            .ok_or_else(|| MiaosicError::ProviderNotFound(meta.provider.clone()))?;
        provider.get_media_urls(meta, quality, prefer_video).await
    }

    pub async fn get_media_lyrics(&self, meta: &MediaMeta) -> Result<Vec<Lyrics>> {
        let provider = self
            .get(&meta.provider)
            .ok_or_else(|| MiaosicError::ProviderNotFound(meta.provider.clone()))?;
        provider.get_media_lyrics(meta).await
    }

    /// Asynchronously enrich missing lyrics, optionally upgrade plain LRC to word-level karaoke,
    /// and borrow Kugou KRC word-level romanization via LCS for Japanese/Korean songs.
    pub async fn enrich_media_lyrics(
        &self,
        info: &MediaInfo,
        existing: Vec<Lyrics>,
        allow_upgrade_lrc: bool,
    ) -> Vec<Lyrics> {
        lyric_matcher::enrich_media_lyrics_impl(self, info, existing, allow_upgrade_lrc).await
    }

    pub async fn match_and_fetch_playlist(&self, uri: &str) -> Result<Playlist> {
        let trimmed = uri.trim();
        let names = self.list_names();

        // Pass 1: fast offline regex/path match across all providers
        for name in &names {
            if let Some(p) = self.get(name) {
                if let Some(meta) = p.match_playlist(trimmed) {
                    return p.get_playlist(&meta).await;
                }
            }
        }

        // Pass 2: async short-link expansion & share-page extraction
        for name in &names {
            if let Some(p) = self.get(name) {
                if let Ok(Some(meta)) = p.resolve_playlist(trimmed).await {
                    return p.get_playlist(&meta).await;
                }
            }
        }

        Err(MiaosicError::InvalidIdentifier(format!(
            "无法识别该歌单链接（支持网易云/日推、QQ音乐网页与短链、酷狗、酷我、咪咕、B站收藏夹/合集/视频列表、本地目录）: {trimmed}"
        )))
    }

    pub fn save_all_sessions(&self) -> HashMap<String, String> {
        let map = self.providers.read();
        let mut sessions = HashMap::new();
        for (name, p) in map.iter() {
            if let Some(sess) = p.save_session() {
                sessions.insert(name.clone(), sess);
            }
        }
        sessions
    }

    pub fn restore_all_sessions(&self, sessions: &HashMap<String, String>) {
        let map = self.providers.read();
        for (name, sess) in sessions {
            if let Some(p) = map.get(name) {
                if let Err(err) = p.restore_session(sess) {
                    tracing::warn!(provider = %name, %err, "Failed to restore provider session");
                }
            }
        }
    }
}

/// Extract the first `http://` or `https://` URL embedded in pasted share text,
/// stripping trailing quotes, brackets, or CJK punctuation that often stick to the end.
pub fn extract_first_http_url(input: &str) -> Option<String> {
    let idx = input
        .find("https://")
        .or_else(|| input.find("http://"))?;
    let slice = &input[idx..];
    let end = slice
        .find(|c: char| {
            c.is_whitespace()
                || matches!(
                    c,
                    '"' | '\'' | '<' | '>' | '「' | '」' | '《' | '》' | '【' | '】' | '（' | '）' | '，' | '。' | '；' | '！' | '？'
                )
        })
        .unwrap_or(slice.len());
    let cleaned = slice[..end].trim_end_matches(&['.', ',', ';', ')', ']', '}', '!'][..]);
    if cleaned.len() > "http://a.b".len() {
        Some(cleaned.to_string())
    } else {
        None
    }
}

/// Strictly validate that `raw_url` is an `http`/`https` URL without embedded credentials whose
/// parsed host exactly equals or is a subdomain of one of `allowed_domains` (anti-SSRF guard).
pub fn url_host_matches(raw_url: &str, allowed_domains: &[&str]) -> bool {
    let Ok(parsed) = url::Url::parse(raw_url.trim()) else {
        return false;
    };
    if !matches!(parsed.scheme(), "http" | "https") {
        return false;
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return false;
    }
    let Some(host) = parsed.host_str() else {
        return false;
    };
    let lower_host = host.trim_end_matches('.').to_ascii_lowercase();
    allowed_domains.iter().any(|dom| {
        let d = dom.trim_start_matches('.').to_ascii_lowercase();
        lower_host == d || lower_host.ends_with(&format!(".{d}"))
    })
}
