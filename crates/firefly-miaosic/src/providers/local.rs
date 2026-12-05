use crate::error::{MiaosicError, Result};
use crate::lyric::{parse_lrc_auto_lang, Lyrics};
use crate::{
    MediaInfo, MediaKind, MediaMeta, MediaProvider, MediaUrl, Picture, Playlist, Quality,
};
use async_trait::async_trait;
use lofty::file::{AudioFile, TaggedFileExt};
use lofty::tag::Accessor;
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
            .skip(page.saturating_sub(1) * size)
            .take(size)
            .cloned()
            .collect();
        Ok(matched)
    }

    fn match_media(&self, input: &str) -> Option<MediaMeta> {
        let p = Path::new(input.trim());
        if p.is_file() && is_supported_audio(p) {
            return Some(MediaMeta::new(self.name(), p.to_string_lossy().to_string()));
        }
        None
    }

    async fn get_media_info(&self, meta: &MediaMeta) -> Result<MediaInfo> {
        let p = Path::new(&meta.identifier);
        if !p.is_file() {
            return Err(MiaosicError::NotFound(meta.identifier.clone()));
        }
        Ok(read_local_media_info(p))
    }

    async fn get_media_urls(
        &self,
        meta: &MediaMeta,
        _quality: Quality,
        _prefer_video: bool,
    ) -> Result<Vec<MediaUrl>> {
        let p = Path::new(&meta.identifier);
        if !p.is_file() {
            return Err(MiaosicError::NotFound(meta.identifier.clone()));
        }
        Ok(vec![MediaUrl {
            url: format!("file://{}", meta.identifier),
            quality: Quality::Sq,
            stream_kind: MediaKind::Audio,
            headers: HashMap::new(),
            mime_type: None,
        }])
    }

    async fn get_media_lyrics(&self, meta: &MediaMeta) -> Result<Vec<Lyrics>> {
        let lrc_path = Path::new(&meta.identifier).with_extension("lrc");
        if lrc_path.is_file() {
            if let Ok(raw) = std::fs::read_to_string(&lrc_path) {
                return Ok(vec![parse_lrc_auto_lang(&raw)]);
            }
        }
        Ok(Vec::new())
    }

    fn match_playlist(&self, input: &str) -> Option<MediaMeta> {
        let cleaned = input.trim().trim_matches('"').trim_matches('\'').trim();
        let p = Path::new(cleaned);
        if p.is_dir() {
            return Some(MediaMeta::new(self.name(), p.to_string_lossy().to_string()));
        }
        None
    }

    async fn get_playlist(&self, meta: &MediaMeta) -> Result<Playlist> {
        let dir = Path::new(&meta.identifier);
        if !dir.is_dir() {
            return Err(MiaosicError::NotFound(meta.identifier.clone()));
        }
        let mut medias = Vec::new();
        for entry in WalkDir::new(dir).into_iter().filter_map(|e| e.ok()) {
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
