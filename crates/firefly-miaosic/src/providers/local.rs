use crate::error::{MiaosicError, Result};
use crate::lyric::{detect_lyric_lang_from_lines, parse_lrc_auto_lang, Lyrics};
use crate::providers::kugou::{decode_krc_bytes, parse_krc_lyrics};
use crate::providers::netease::parse_yrc_lyrics;
use crate::providers::qq_qrc::{decode_qrc_hex, normalize_qrc_to_lrc, parse_qrc_rich};
use crate::{
    MediaInfo, MediaKind, MediaMeta, MediaProvider, MediaUrl, Picture, Playlist, Quality,
};
use async_trait::async_trait;
use lofty::file::{AudioFile, TaggedFileExt};
use lofty::tag::{Accessor, ItemKey};
use parking_lot::RwLock;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use walkdir::WalkDir;

const AUDIO_EXTS: &[&str] = &["mp3", "flac", "wav", "ogg", "m4a", "aac", "opus"];

pub struct LocalProvider {
    dirs: RwLock<Vec<PathBuf>>,
    index: RwLock<Vec<MediaInfo>>,
}

impl LocalProvider {
    pub fn new(dirs: Vec<PathBuf>) -> Self {
        let p = Self {
            dirs: RwLock::new(dirs),
            index: RwLock::new(Vec::new()),
        };
        p.rescan();
        p
    }

    pub fn set_dirs(&self, dirs: Vec<PathBuf>) {
        *self.dirs.write() = dirs;
        self.rescan();
    }

    /// Reject Windows UNC/device network paths (`\\server\share`, `//server/share`, `\\?\UNC\...`)
    /// so untrusted input can NEVER trigger outbound SMB / NTLMv2 authentication or hang worker threads.
    fn is_forbidden_network_path(raw: &str) -> bool {
        let s = raw.trim();
        if s.starts_with(r"\\") || s.starts_with("//") {
            return true;
        }
        #[cfg(windows)]
        {
            use std::path::{Component, Prefix};
            if let Some(Component::Prefix(p)) = Path::new(s).components().next() {
                if matches!(
                    p.kind(),
                    Prefix::UNC(_, _) | Prefix::VerbatimUNC(_, _) | Prefix::DeviceNS(_)
                ) {
                    return true;
                }
            }
        }
        false
    }

    /// Validate that `raw` is a safe local path strictly inside at least one configured `self.dirs`.
    /// Fails closed when `self.dirs` is empty or the path escapes configured music directories.
    fn resolve_allowed_path(&self, raw: &str) -> Option<PathBuf> {
        let trimmed = raw.trim();
        if trimmed.is_empty() || Self::is_forbidden_network_path(trimmed) {
            return None;
        }
        let dirs = self.dirs.read();
        if dirs.is_empty() {
            return None;
        }
        let canon = std::fs::canonicalize(Path::new(trimmed)).ok()?;
        let allowed = dirs.iter().any(|root| {
            std::fs::canonicalize(root)
                .map(|croot| canon.starts_with(&croot))
                .unwrap_or(false)
        });
        allowed.then_some(canon)
    }

    pub fn rescan(&self) {
        let dirs = self.dirs.read().clone();
        let mut found = Vec::new();

        for dir in dirs {
            if !dir.exists() {
                continue;
            }
            for entry in WalkDir::new(&dir).into_iter().filter_map(|e| e.ok()) {
                let path = entry.path();
                if !path.is_file() {
                    continue;
                }
                if !is_supported_audio(path) {
                    continue;
                }
                found.push(read_local_media_info(path));
            }
        }
        *self.index.write() = found;
    }
}

fn is_supported_audio(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|ext| AUDIO_EXTS.contains(&ext.to_ascii_lowercase().as_str()))
        .unwrap_or(false)
}

fn parse_auto_embedded_lyrics(raw: &str) -> Vec<Lyrics> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    // Try KRC if `<offset,dur,0>` tags are present
    if trimmed.contains('<') && trimmed.contains(",0>") {
        let krc = parse_krc_lyrics(trimmed);
        if !krc.is_empty() {
            return krc;
        }
    }
    // Try QRC rich (text(start,dur)) or YRC ((start,dur,0)text)
    let yrc = parse_yrc_lyrics(trimmed);
    if yrc.iter().any(|l| !l.words.is_empty()) {
        let lang = detect_lyric_lang_from_lines(&yrc);
        return vec![Lyrics { lang, lines: yrc }];
    }
    if let Some(qrc) = parse_qrc_rich(trimmed) {
        if qrc.iter().any(|l| !l.words.is_empty() || !l.furigana.is_empty()) {
            let lang = detect_lyric_lang_from_lines(&qrc);
            return vec![Lyrics { lang, lines: qrc }];
        }
    }
    let lrc = parse_lrc_auto_lang(trimmed);
    if !lrc.lines.is_empty() {
        vec![lrc]
    } else {
        Vec::new()
    }
}

fn read_local_media_info(path: &Path) -> MediaInfo {
    let fallback_title = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Unknown")
        .to_string();

    let (mut title, mut artist, mut album, mut duration_secs) =
        (fallback_title.clone(), "本地曲库".to_string(), String::new(), None);

    if let Ok(tagged) = lofty::read_from_path(path) {
        duration_secs = Some(tagged.properties().duration().as_secs());
        if let Some(tag) = tagged.primary_tag().or_else(|| tagged.first_tag()) {
            if let Some(t) = tag.title() {
                if !t.is_empty() {
                    title = t.to_string();
                }
            }
            if let Some(a) = tag.artist() {
                if !a.is_empty() {
                    artist = a.to_string();
                }
            }
            if let Some(al) = tag.album() {
                album = al.to_string();
            }
        }
    }

    MediaInfo {
        title,
        artist: artist.clone(),
        artists: vec![artist],
        album,
        cover: Picture::default(),
        duration_secs,
        media_kind: MediaKind::Audio,
        meta: MediaMeta::new("local", path.to_string_lossy().to_string()),
    }
}

#[async_trait]
impl MediaProvider for LocalProvider {
    fn name(&self) -> &'static str {
        "local"
    }

    fn display_name(&self) -> &'static str {
        "本地曲库"
    }

    fn qualities(&self) -> Vec<Quality> {
        vec![Quality::Sq]
    }

    async fn search(&self, keyword: &str, page: usize, size: usize) -> Result<Vec<MediaInfo>> {
        let kw = keyword.trim().to_lowercase();
        let items = self.index.read();
        let matched: Vec<MediaInfo> = items
            .iter()
            .filter(|m| {
                kw.is_empty()
                    || m.title.to_lowercase().contains(&kw)
                    || m.artist.to_lowercase().contains(&kw)
                    || m.album.to_lowercase().contains(&kw)
            })
            .skip(page.saturating_sub(1).saturating_mul(size))
            .take(size)
            .cloned()
            .collect();
        Ok(matched)
    }

    fn match_media(&self, input: &str) -> Option<MediaMeta> {
        let canon = self.resolve_allowed_path(input)?;
        if canon.is_file() && is_supported_audio(&canon) {
            return Some(MediaMeta::new(self.name(), canon.to_string_lossy().to_string()));
        }
        None
    }

    async fn get_media_info(&self, meta: &MediaMeta) -> Result<MediaInfo> {
        let canon = self
            .resolve_allowed_path(&meta.identifier)
            .ok_or_else(|| MiaosicError::NotFound(meta.identifier.clone()))?;
        if !canon.is_file() || !is_supported_audio(&canon) {
            return Err(MiaosicError::NotFound(meta.identifier.clone()));
        }
        Ok(read_local_media_info(&canon))
    }

    async fn get_media_urls(
        &self,
        meta: &MediaMeta,
        _quality: Quality,
        _prefer_video: bool,
    ) -> Result<Vec<MediaUrl>> {
        let canon = self
            .resolve_allowed_path(&meta.identifier)
            .ok_or_else(|| MiaosicError::NotFound(meta.identifier.clone()))?;
        if !canon.is_file() || !is_supported_audio(&canon) {
            return Err(MiaosicError::NotFound(meta.identifier.clone()));
        }
        Ok(vec![MediaUrl {
            url: format!("file://{}", canon.to_string_lossy()),
            quality: Quality::Sq,
            stream_kind: MediaKind::Audio,
            headers: HashMap::new(),
            mime_type: None,
        }])
    }

    async fn get_media_lyrics(&self, meta: &MediaMeta) -> Result<Vec<Lyrics>> {
        let Some(canon) = self.resolve_allowed_path(&meta.identifier) else {
            return Ok(Vec::new());
        };
        let base = canon.as_path();

        // 1. Prefer word-level sidecar lyric files in priority order: .krc -> .qrc -> .yrc -> .lrc
        let krc_path = base.with_extension("krc");
        if krc_path.is_file() {
            if let Ok(bytes) = std::fs::read(&krc_path) {
                let text = decode_krc_bytes(&bytes)
                    .or_else(|| String::from_utf8(bytes).ok());
                if let Some(raw) = text {
                    let tracks = parse_krc_lyrics(&raw);
                    if !tracks.is_empty() {
                        return Ok(tracks);
                    }
                }
            }
        }

        let qrc_path = base.with_extension("qrc");
        if qrc_path.is_file() {
            if let Ok(bytes) = std::fs::read(&qrc_path) {
                let decoded_opt = crate::providers::qq_qrc::decode_qrc_bytes(&bytes)
                    .ok()
                    .or_else(|| {
                        String::from_utf8(bytes)
                            .ok()
                            .map(|raw| decode_qrc_hex(raw.trim()).unwrap_or(raw))
                    });
                if let Some(decoded) = decoded_opt {
                    if let Some(lines) = parse_qrc_rich(&decoded) {
                        if !lines.is_empty() {
                            let lang = detect_lyric_lang_from_lines(&lines);
                            return Ok(vec![Lyrics { lang, lines }]);
                        }
                    }
                    let fallback = parse_lrc_auto_lang(&normalize_qrc_to_lrc(&decoded));
                    if !fallback.lines.is_empty() {
                        return Ok(vec![fallback]);
                    }
                }
            }
        }

        let yrc_path = base.with_extension("yrc");
        if yrc_path.is_file() {
            if let Ok(raw) = std::fs::read_to_string(&yrc_path) {
                let lines = parse_yrc_lyrics(&raw);
                if lines.iter().any(|l| !l.text.trim().is_empty()) {
                    let lang = detect_lyric_lang_from_lines(&lines);
                    return Ok(vec![Lyrics { lang, lines }]);
                }
                let fallback = parse_lrc_auto_lang(&raw);
                if !fallback.lines.is_empty() {
                    return Ok(vec![fallback]);
                }
            }
        }

        let lrc_path = base.with_extension("lrc");
        if lrc_path.is_file() {
            if let Ok(raw) = std::fs::read_to_string(&lrc_path) {
                let parsed = parse_lrc_auto_lang(&raw);
                if !parsed.lines.is_empty() {
                    return Ok(vec![parsed]);
                }
            }
        }

        // 2. Fallback: read embedded lyrics from audio container tags (ID3 USLT, Vorbis LYRICS, MP4 ©lyr)
        // Iterate ALL ItemKey::Lyrics frames so an empty first USLT tag doesn't hide a real second tag!
        if let Ok(tagged) = lofty::read_from_path(base) {
            let mut embedded: Option<String> = None;
            'tags: for tag in tagged.primary_tag().into_iter().chain(tagged.tags().iter()) {
                for item in tag.items().filter(|i| *i.key() == ItemKey::Lyrics) {
                    if let Some(txt) = item.value().text() {
                        if !txt.trim().is_empty() {
                            embedded = Some(txt.to_string());
                            break 'tags;
                        }
                    }
                }
            }
            if let Some(raw) = embedded {
                let tracks = parse_auto_embedded_lyrics(&raw);
                if !tracks.is_empty() {
                    return Ok(tracks);
                }
            }
        }

        Ok(Vec::new())
    }

    fn match_playlist(&self, input: &str) -> Option<MediaMeta> {
        let cleaned = input.trim().trim_matches('"').trim_matches('\'').trim();
        let canon = self.resolve_allowed_path(cleaned)?;
        if canon.is_dir() {
            return Some(MediaMeta::new(self.name(), canon.to_string_lossy().to_string()));
        }
        None
    }

    async fn get_playlist(&self, meta: &MediaMeta) -> Result<Playlist> {
        let dir = self
            .resolve_allowed_path(&meta.identifier)
            .ok_or_else(|| MiaosicError::NotFound(meta.identifier.clone()))?;
        if !dir.is_dir() {
            return Err(MiaosicError::NotFound(meta.identifier.clone()));
        }
        let mut medias = Vec::new();
        for entry in WalkDir::new(&dir).into_iter().filter_map(|e| e.ok()) {
            let path = entry.path();
            if path.is_file() && is_supported_audio(path) {
                medias.push(read_local_media_info(path));
            }
        }
        let title = dir
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("本地歌单")
            .to_string();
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

    #[tokio::test]
    async fn local_provider_prefers_word_level_sidecars_over_plain_lrc() {
        let dir = std::env::temp_dir().join(format!(
            "firefly_local_lyric_test_{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let mp3 = dir.join("sample.mp3");
        std::fs::write(&mp3, b"dummy").unwrap();
        std::fs::write(dir.join("sample.lrc"), "[00:01.00]普通逐行歌词\n").unwrap();
        std::fs::write(
            dir.join("sample.yrc"),
            "[1000,1500](1000,500,0)逐(1500,500,0)字(2000,500,0)词\n",
        )
        .unwrap();

        let provider = LocalProvider::new(vec![dir.clone()]);
        let meta = MediaMeta::new("local", mp3.to_string_lossy().to_string());
        let tracks = provider.get_media_lyrics(&meta).await.unwrap();
        assert_eq!(tracks.len(), 1);
        assert_eq!(tracks[0].lines[0].text, "逐字词");
        assert_eq!(tracks[0].lines[0].words.len(), 3);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn local_provider_blocks_unc_paths_and_out_of_root_files() {
        let base = std::env::temp_dir().join(format!(
            "firefly_local_sec_test_{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let allowed_dir = base.join("allowed");
        let secret_dir = base.join("secret");
        std::fs::create_dir_all(&allowed_dir).unwrap();
        std::fs::create_dir_all(&secret_dir).unwrap();
        let ok_mp3 = allowed_dir.join("ok.mp3");
        let bad_mp3 = secret_dir.join("private.mp3");
        std::fs::write(&ok_mp3, b"dummy").unwrap();
        std::fs::write(&bad_mp3, b"dummy").unwrap();

        // Empty dirs -> fails closed for all paths
        let empty = LocalProvider::new(Vec::new());
        assert!(empty.match_media(&ok_mp3.to_string_lossy()).is_none());
        assert!(empty.match_media(r"\\192.0.2.1\share\evil.mp3").is_none());
        assert!(empty.match_media("//192.0.2.1/share/evil.mp3").is_none());

        // Configured dir -> allows in-root, rejects sibling directory & UNC paths
        let scoped = LocalProvider::new(vec![allowed_dir.clone()]);
        assert!(scoped.match_media(&ok_mp3.to_string_lossy()).is_some());
        assert!(scoped.match_media(&bad_mp3.to_string_lossy()).is_none());
        assert!(scoped.match_media(r"\\192.0.2.1\share\evil.mp3").is_none());
        assert!(scoped
            .get_media_urls(
                &MediaMeta::new("local", bad_mp3.to_string_lossy().to_string()),
                Quality::Sq,
                false
            )
            .await
            .is_err());

        let _ = std::fs::remove_dir_all(&base);
    }
}
