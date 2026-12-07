use crate::config::{AudioBackendKind, LoudnessConfig};
use crate::decoder::SymphoniaSource;
use crate::loudness::{self, LoudnessAnalysis};
use crate::mpv::MpvIpcPlayer;
use anyhow::{anyhow, Result};
use firefly_audiocap::SpectrumHub;
use firefly_miaosic::MediaUrl;
use parking_lot::Mutex;
use rodio::cpal::traits::{DeviceTrait, HostTrait};
use rodio::{OutputStream, OutputStreamHandle, Sink, Source};
use serde::{Deserialize, Serialize};
use std::f32::consts::PI;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};
use tokio::sync::mpsc as tokio_mpsc;

#[derive(Debug, Clone, Copy)]
enum FadeRequest {
    None,
    FadeOut { duration_ms: u32 },
    FadeIn { duration_ms: u32 },
    SnapGain(f32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FadePhase {
    Steady,
    FadingOut,
    FadingIn,
}

/// Lock-free-on-hot-path shared envelope control between `audio_thread_loop` and `StageAudioTapSource`.
/// The audio callback checks a single `AtomicU64` sequence counter per audio frame and only touches
/// the mutex when a new fade command was issued.
pub(crate) struct FadeControl {
    req_seq: AtomicU64,
    req: Mutex<FadeRequest>,
    fade_out_completed: AtomicBool,
    current_gain_bits: AtomicU32,
}

impl FadeControl {
    pub(crate) fn new(initial_gain: f32) -> Self {
        let g = initial_gain.clamp(0.0, 1.0);
        Self {
            req_seq: AtomicU64::new(0),
            req: Mutex::new(FadeRequest::None),
            fade_out_completed: AtomicBool::new(false),
            current_gain_bits: AtomicU32::new(g.to_bits()),
        }
    }

    pub(crate) fn request_fade_out(&self, duration_ms: u32) {
        self.fade_out_completed.store(false, Ordering::Release);
        *self.req.lock() = FadeRequest::FadeOut { duration_ms };
        self.req_seq.fetch_add(1, Ordering::AcqRel);
    }

    pub(crate) fn request_fade_in(&self, duration_ms: u32) {
        self.fade_out_completed.store(false, Ordering::Release);
        *self.req.lock() = FadeRequest::FadeIn { duration_ms };
        self.req_seq.fetch_add(1, Ordering::AcqRel);
    }

    pub(crate) fn snap(&self, gain: f32) {
        let g = gain.clamp(0.0, 1.0);
        self.fade_out_completed.store(false, Ordering::Release);
        *self.req.lock() = FadeRequest::SnapGain(g);
        self.current_gain_bits.store(g.to_bits(), Ordering::Relaxed);
        self.req_seq.fetch_add(1, Ordering::AcqRel);
    }

    #[inline]
    pub(crate) fn is_fade_out_completed(&self) -> bool {
        self.fade_out_completed.load(Ordering::Acquire)
    }

    #[allow(dead_code)]
    #[inline]
    pub(crate) fn current_gain(&self) -> f32 {
        f32::from_bits(self.current_gain_bits.load(Ordering::Relaxed))
    }
}

/// Sample-accurate cosine fade-out / fade-in + channel-frame-aligned `SpectrumHub` tap `Source`.
///
/// - Applies a smooth raised-cosine envelope (`0.5 * (1 + cos(π·t))`) per audio frame so all
///   channels in a frame receive the exact same gain (zero stereo phase skew, zero clicks/pops).
/// - Feeds post-fade PCM to `SpectrumHub` in strictly frame-aligned chunks (`buf_cap % ch == 0`,
///   starting on channel 0) so OBS spectrum bars glide down smoothly in sync with the fading audio
///   and 5.1/stereo channels never misalign!
struct StageAudioTapSource<S> {
    inner: S,
    hub: Arc<SpectrumHub>,
    fade: Arc<FadeControl>,
    sample_rate: u32,
    channels: u16,
    ch_usize: usize,
    channel_idx: usize,
    buf: Vec<f32>,
    buf_cap: usize,
    seen_seq: u64,
    phase: FadePhase,
    gain: f32,
    start_gain: f32,
    elapsed_frames: u64,
    total_frames: u64,
}

impl<S: Source<Item = f32>> StageAudioTapSource<S> {
    fn new(inner: S, hub: Arc<SpectrumHub>, fade: Arc<FadeControl>) -> Self {
        let sample_rate = inner.sample_rate().max(1);
        let channels = inner.channels().max(1);
        let ch_usize = channels as usize;
        // Exact integer multiple of `channels` (~1024 samples) so 5.1 (6ch -> 1020) and stereo (1024) never drift.
        let buf_cap = (1024 / ch_usize).max(1) * ch_usize;
        let seen_seq = fade.req_seq.load(Ordering::Acquire);
        let initial_gain = fade.current_gain().clamp(0.0, 1.0);
        Self {
            inner,
            hub,
            fade,
            sample_rate,
            channels,
            ch_usize,
            channel_idx: 0,
            buf: Vec::with_capacity(buf_cap),
            buf_cap,
            seen_seq,
            phase: FadePhase::Steady,
            gain: initial_gain,
            start_gain: initial_gain,
            elapsed_frames: 0,
            total_frames: 0,
        }
    }

    #[inline]
    fn poll_fade_command(&mut self) {
        let seq = self.fade.req_seq.load(Ordering::Acquire);
        if seq == self.seen_seq {
            return;
        }
        self.seen_seq = seq;
        let req = *self.fade.req.lock();
        match req {
            FadeRequest::None => {}
            FadeRequest::SnapGain(g) => {
                self.gain = g.clamp(0.0, 1.0);
                self.start_gain = self.gain;
                self.phase = FadePhase::Steady;
                self.elapsed_frames = 0;
                self.total_frames = 0;
                self.fade
                    .current_gain_bits
                    .store(self.gain.to_bits(), Ordering::Relaxed);
            }
            FadeRequest::FadeOut { duration_ms } => {
                let frames = ((self.sample_rate as u64) * (duration_ms as u64)) / 1000;
                if frames == 0 || self.gain <= 1e-5 {
                    self.gain = 0.0;
                    self.start_gain = 0.0;
                    self.phase = FadePhase::Steady;
                    self.elapsed_frames = 0;
                    self.total_frames = 0;
                    self.fade
                        .current_gain_bits
                        .store(0.0_f32.to_bits(), Ordering::Relaxed);
                    self.fade.fade_out_completed.store(true, Ordering::Release);
                } else {
                    self.start_gain = self.gain;
                    self.elapsed_frames = 0;
                    self.total_frames = frames;
                    self.phase = FadePhase::FadingOut;
                }
            }
            FadeRequest::FadeIn { duration_ms } => {
                let frames = ((self.sample_rate as u64) * (duration_ms as u64)) / 1000;
                if frames == 0 || self.gain >= 0.9999 {
                    self.gain = 1.0;
                    self.start_gain = 1.0;
                    self.phase = FadePhase::Steady;
                    self.elapsed_frames = 0;
                    self.total_frames = 0;
                    self.fade
                        .current_gain_bits
                        .store(1.0_f32.to_bits(), Ordering::Relaxed);
                } else {
                    self.start_gain = self.gain;
                    self.elapsed_frames = 0;
                    self.total_frames = frames;
                    self.phase = FadePhase::FadingIn;
                }
            }
        }
    }

    #[inline]
    fn advance_frame_envelope(&mut self) {
        self.poll_fade_command();
        match self.phase {
            FadePhase::Steady => {}
            FadePhase::FadingOut => {
                self.elapsed_frames = self.elapsed_frames.saturating_add(1);
                if self.elapsed_frames >= self.total_frames {
                    self.gain = 0.0;
                    self.phase = FadePhase::Steady;
                    self.fade
                        .current_gain_bits
                        .store(0.0_f32.to_bits(), Ordering::Relaxed);
                    self.fade.fade_out_completed.store(true, Ordering::Release);
                } else {
                    let t = (self.elapsed_frames as f32) / (self.total_frames as f32);
                    // Smooth raised-cosine curve: 1.0 -> 0.0
                    let curve = 0.5 * (1.0 + (PI * t).cos());
                    self.gain = (self.start_gain * curve).clamp(0.0, 1.0);
                    self.fade
                        .current_gain_bits
                        .store(self.gain.to_bits(), Ordering::Relaxed);
                }
            }
            FadePhase::FadingIn => {
                self.elapsed_frames = self.elapsed_frames.saturating_add(1);
                if self.elapsed_frames >= self.total_frames {
                    self.gain = 1.0;
                    self.phase = FadePhase::Steady;
                    self.fade
                        .current_gain_bits
                        .store(1.0_f32.to_bits(), Ordering::Relaxed);
                } else {
                    let t = (self.elapsed_frames as f32) / (self.total_frames as f32);
                    // Smooth raised-cosine curve: start_gain -> 1.0
                    let curve = 0.5 * (1.0 - (PI * t).cos());
                    self.gain = (self.start_gain + (1.0 - self.start_gain) * curve).clamp(0.0, 1.0);
                    self.fade
                        .current_gain_bits
                        .store(self.gain.to_bits(), Ordering::Relaxed);
                }
            }
        }
    }
}

impl<S: Source<Item = f32>> Iterator for StageAudioTapSource<S> {
    type Item = f32;

    #[inline]
    fn next(&mut self) -> Option<Self::Item> {
        let raw = self.inner.next()?;
        let cur_ch = self.channel_idx;
        if cur_ch == 0 {
            self.advance_frame_envelope();
        }
        self.channel_idx = if cur_ch + 1 >= self.ch_usize {
            0
        } else {
            cur_ch + 1
        };

        let sample = raw * self.gain;

        if self.hub.has_subscribers() {
            // Only begin a new buffer chunk on channel 0 so L/R & 5.1 channels stay strictly aligned.
            if !self.buf.is_empty() || cur_ch == 0 {
                self.buf.push(sample);
                if self.buf.len() >= self.buf_cap {
                    self.hub
                        .push_pcm(self.sample_rate, self.channels, &self.buf);
                    self.buf.clear();
                }
            }
        } else if !self.buf.is_empty() {
            self.buf.clear();
        }
        Some(sample)
    }
}

impl<S: Source<Item = f32>> Source for StageAudioTapSource<S> {
    fn current_frame_len(&self) -> Option<usize> {
        self.inner.current_frame_len()
    }

    fn channels(&self) -> u16 {
        self.inner.channels()
    }

    fn sample_rate(&self) -> u32 {
        self.inner.sample_rate()
    }

    fn total_duration(&self) -> Option<Duration> {
        self.inner.total_duration()
    }

    fn try_seek(&mut self, pos: Duration) -> std::result::Result<(), rodio::source::SeekError> {
        self.buf.clear();
        self.channel_idx = 0;
        self.inner.try_seek(pos)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AudioDeviceInfo {
    pub name: String,
    pub is_default: bool,
}

/// Enumerate all available system audio output devices (including virtual cables like VB-Cable / BlackHole).
pub fn list_audio_output_devices() -> Vec<AudioDeviceInfo> {
    let host = rodio::cpal::default_host();
    let default_name = host
        .default_output_device()
        .and_then(|d| d.name().ok());

    let mut devices = Vec::new();
    if let Ok(iter) = host.output_devices() {
        for dev in iter {
            if let Ok(name) = dev.name() {
                if name.is_empty() || devices.iter().any(|d: &AudioDeviceInfo| d.name == name) {
                    continue;
                }
                let is_default = default_name.as_deref() == Some(name.as_str());
                devices.push(AudioDeviceInfo { name, is_default });
            }
        }
    }
    devices.sort_by(|a, b| b.is_default.cmp(&a.is_default).then_with(|| a.name.cmp(&b.name)));
    devices
}

fn open_output_stream(
    preferred_device: Option<&str>,
) -> (Option<OutputStream>, Option<OutputStreamHandle>, Option<String>) {
    if let Some(target_name) = preferred_device.filter(|s| !s.trim().is_empty()) {
        let host = rodio::cpal::default_host();
        if let Ok(iter) = host.output_devices() {
            for dev in iter {
                if dev.name().ok().as_deref() == Some(target_name) {
                    match OutputStream::try_from_device(&dev) {
                        Ok((stream, handle)) => {
                            tracing::info!(device = %target_name, "Opened selected audio output device");
                            return (Some(stream), Some(handle), Some(target_name.to_string()));
                        }
                        Err(err) => {
                            tracing::warn!(device = %target_name, %err, "Failed to open selected audio device, falling back to default");
                        }
                    }
                }
            }
        }
        tracing::warn!(device = %target_name, "Preferred audio output device not found, falling back to default");
    }

    match OutputStream::try_default() {
        Ok((s, h)) => (Some(s), Some(h), None),
        Err(err) => {
            tracing::warn!(%err, "No audio output device available; audio playback disabled");
            (None, None, None)
        }
    }
}

#[derive(Debug, Clone)]
pub enum PlayerBackendEvent {
    Started {
        track_id: String,
        duration_secs: Option<f64>,
        loudness: Option<LoudnessAnalysis>,
    },
    Position {
        track_id: String,
        position_secs: f64,
    },
    Finished {
        track_id: String,
    },
    Error {
        track_id: String,
        message: String,
    },
}

enum AudioCommand {
    PlayFile {
        track_id: String,
        path: PathBuf,
        volume: f32,
        loudness: LoudnessConfig,
        start_paused: bool,
    },
    Pause {
        fade_ms: u32,
    },
    Resume {
        fade_ms: u32,
    },
    Stop,
    SetVolume(f32),
    Seek(Duration),
    SetOutputDevice(Option<String>),
    UpdateLoudness(LoudnessConfig),
}

/// Pluggable, zero-dependency native Rust audio player powered by `rodio` + `symphonia` + EBU R128.
/// Runs on a dedicated OS thread because platform audio `OutputStream` is `!Send`.
pub struct NativeAudioPlayer {
    cmd_tx: mpsc::Sender<AudioCommand>,
    cache_dir: PathBuf,
    http: reqwest::Client,
}

impl NativeAudioPlayer {
    pub fn spawn(
        cache_dir: PathBuf,
        initial_device: Option<String>,
        spectrum_hub: Arc<SpectrumHub>,
        event_tx: tokio_mpsc::UnboundedSender<PlayerBackendEvent>,
    ) -> Self {
        let _ = std::fs::create_dir_all(&cache_dir);
        let (cmd_tx, cmd_rx) = mpsc::channel::<AudioCommand>();

        std::thread::Builder::new()
            .name("firefly-audio".into())
            .spawn(move || audio_thread_loop(cmd_rx, initial_device, spectrum_hub, event_tx))
            .expect("spawn firefly audio thread");

        let http = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(15))
            .read_timeout(Duration::from_secs(45))
            .tcp_keepalive(Duration::from_secs(30))
            .build()
            .expect("build audio downloader http client");

        Self {
            cmd_tx,
            cache_dir,
            http,
        }
    }

    /// Download remote media (with custom headers like Referer/Cookie) into local cache or use `file://`.
    /// Automatically handles CDNs (e.g. Bilibili DASH `upos` / `akamaized`) that require `Range` requests
    /// (open-ended `bytes=0-` or bounded chunked ranges) and reject plain full GETs with HTTP 403/567.
    pub async fn prepare_audio_file(&self, track_id: &str, media: &MediaUrl) -> Result<PathBuf> {
        if let Some(local_path) = media.url.strip_prefix("file://") {
            let p = PathBuf::from(local_path);
            if p.is_file() {
                return Ok(p);
            }
            return Err(anyhow!("本地音频文件不存在: {local_path}"));
        }

        let ext = guess_extension(media);
        let safe_id: String = track_id
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
            .collect();
        let target = self.cache_dir.join(format!("{safe_id}.{ext}"));

        let bytes = self.download_media_bytes(media).await?;
        if bytes.is_empty() {
            return Err(anyhow!("音频流为空"));
        }

        tokio::fs::write(&target, &bytes).await?;
        self.cleanup_old_cache();
        Ok(target)
    }

    async fn download_media_bytes(&self, media: &MediaUrl) -> Result<Vec<u8>> {
        let build_req = |range: Option<&str>| {
            let mut req = self.http.get(&media.url);
            for (k, v) in &media.headers {
                if range.is_some() && k.eq_ignore_ascii_case("range") {
                    continue;
                }
                req = req.header(k, v);
            }
            if let Some(r) = range {
                req = req.header(reqwest::header::RANGE, r);
            }
            req
        };

        // 1. Standard GET first
        let resp = build_req(None).send().await?;
        let status = resp.status();
        if status.is_success() {
            return Ok(resp.bytes().await?.to_vec());
        }

        // 2. If rejected with 403/567/416 (e.g. Bilibili DASH CDN requires Range header),
        // retry with open-ended `Range: bytes=0-`
        let code = status.as_u16();
        if code == 403 || code == 567 || code == 416 {
            let r_open = build_req(Some("bytes=0-")).send().await?;
            if r_open.status().is_success() {
                let total_len = parse_content_range_total(
                    r_open
                        .headers()
                        .get(reqwest::header::CONTENT_RANGE)
                        .and_then(|v| v.to_str().ok()),
                );
                let mut data = r_open.bytes().await?.to_vec();
                if let Some(total) = total_len {
                    if (data.len() as u64) < total {
                        self.fetch_remaining_chunks(&build_req, &mut data, total)
                            .await?;
                    }
                }
                return Ok(data);
            }

            // 3. Some Akamai edges reject open-ended `bytes=0-` too and require bounded Range chunks
            const CHUNK_SIZE: u64 = 2 * 1024 * 1024;
            let first_range = format!("bytes=0-{}", CHUNK_SIZE - 1);
            let r_chunk = build_req(Some(&first_range)).send().await?;
            if r_chunk.status().is_success() {
                let total_len = parse_content_range_total(
                    r_chunk
                        .headers()
                        .get(reqwest::header::CONTENT_RANGE)
                        .and_then(|v| v.to_str().ok()),
                );
                let mut data = r_chunk.bytes().await?.to_vec();
                if let Some(total) = total_len {
                    if (data.len() as u64) < total {
                        self.fetch_remaining_chunks(&build_req, &mut data, total)
                            .await?;
                    }
                }
                return Ok(data);
            }

            return Err(anyhow!("下载音频失败，HTTP 状态码 {}", r_chunk.status()));
        }

        Err(anyhow!("下载音频失败，HTTP 状态码 {}", status))
    }

    async fn fetch_remaining_chunks<F>(
        &self,
        build_req: &F,
        data: &mut Vec<u8>,
        total: u64,
    ) -> Result<()>
    where
        F: Fn(Option<&str>) -> reqwest::RequestBuilder,
    {
        const CHUNK_SIZE: u64 = 2 * 1024 * 1024;
        const MAX_AUDIO_BYTES: u64 = 128 * 1024 * 1024;
        let target_total = total.min(MAX_AUDIO_BYTES);

        while (data.len() as u64) < target_total {
            let start = data.len() as u64;
            let end = (start + CHUNK_SIZE - 1).min(target_total - 1);
            let range = format!("bytes={start}-{end}");
            let resp = build_req(Some(&range)).send().await?;
            if !resp.status().is_success() {
                return Err(anyhow!(
                    "分段下载音频失败 ({range})，HTTP 状态码 {}",
                    resp.status()
                ));
            }
            let chunk = resp.bytes().await?;
            if chunk.is_empty() {
                break;
            }
            data.extend_from_slice(&chunk);
        }
        Ok(())
    }

    fn cleanup_old_cache(&self) {
        if let Ok(entries) = std::fs::read_dir(&self.cache_dir) {
            let mut files: Vec<(PathBuf, std::time::SystemTime)> = entries
                .flatten()
                .filter_map(|e| {
                    let meta = e.metadata().ok()?;
                    let mtime = meta.modified().ok()?;
                    Some((e.path(), mtime))
                })
                .collect();
            if files.len() > 24 {
                files.sort_by_key(|(_, t)| *t);
                for (path, _) in files.iter().take(files.len() - 16) {
                    let _ = std::fs::remove_file(path);
                }
            }
        }
    }

    pub fn play_file(
        &self,
        track_id: String,
        path: PathBuf,
        volume: f32,
        loudness: LoudnessConfig,
        start_paused: bool,
    ) {
        let _ = self.cmd_tx.send(AudioCommand::PlayFile {
            track_id,
            path,
            volume,
            loudness,
            start_paused,
        });
    }

    pub fn pause(&self) {
        self.pause_with_fade(0);
    }

    pub fn pause_with_fade(&self, fade_ms: u32) {
        let _ = self.cmd_tx.send(AudioCommand::Pause {
            fade_ms: fade_ms.min(1500),
        });
    }

    pub fn resume(&self) {
        self.resume_with_fade(0);
    }

    pub fn resume_with_fade(&self, fade_ms: u32) {
        let _ = self.cmd_tx.send(AudioCommand::Resume {
            fade_ms: fade_ms.min(1500),
        });
    }

    pub fn stop(&self) {
        let _ = self.cmd_tx.send(AudioCommand::Stop);
    }

    pub fn set_volume(&self, volume: f32) {
        let _ = self.cmd_tx.send(AudioCommand::SetVolume(volume.clamp(0.0, 1.5)));
    }

    pub fn seek(&self, pos: Duration) {
        let _ = self.cmd_tx.send(AudioCommand::Seek(pos));
    }

    pub fn set_output_device(&self, device_name: Option<String>) {
        let _ = self.cmd_tx.send(AudioCommand::SetOutputDevice(device_name));
    }

    pub fn update_loudness(&self, loudness: LoudnessConfig) {
        let _ = self.cmd_tx.send(AudioCommand::UpdateLoudness(loudness));
    }
}

struct BackendSelection {
    kind: AudioBackendKind,
    mpv: Option<MpvIpcPlayer>,
    mpv_path: String,
    mpv_extra_args: String,
}

/// Unified audio controller coordinating zero-dep `NativeAudioPlayer` (rodio + EBU R128)
/// and optional external `MpvIpcPlayer` with live backend switching.
pub struct AudioController {
    native: NativeAudioPlayer,
    event_tx: tokio_mpsc::UnboundedSender<PlayerBackendEvent>,
    backend: Mutex<BackendSelection>,
}

impl AudioController {
    pub fn spawn(
        cache_dir: PathBuf,
        initial_device: Option<String>,
        initial_backend: AudioBackendKind,
        mpv_path: String,
        mpv_extra_args: String,
        initial_loudness: LoudnessConfig,
        spectrum_hub: Arc<SpectrumHub>,
        event_tx: tokio_mpsc::UnboundedSender<PlayerBackendEvent>,
    ) -> Self {
        let native = NativeAudioPlayer::spawn(
            cache_dir,
            initial_device.clone(),
            spectrum_hub,
            event_tx.clone(),
        );
        let (effective_kind, mpv_opt) = if initial_backend == AudioBackendKind::MpvIpc {
            match MpvIpcPlayer::spawn(
                mpv_path.clone(),
                mpv_extra_args.clone(),
                initial_device,
                initial_loudness,
                event_tx.clone(),
            ) {
                Ok(m) => (AudioBackendKind::MpvIpc, Some(m)),
                Err(err) => {
                    tracing::warn!(%err, "Failed to start mpv IPC backend on boot; falling back to NativeRodio");
                    (AudioBackendKind::NativeRodio, None)
                }
            }
        } else {
            (AudioBackendKind::NativeRodio, None)
        };

        Self {
            native,
            event_tx,
            backend: Mutex::new(BackendSelection {
                kind: effective_kind,
                mpv: mpv_opt,
                mpv_path,
                mpv_extra_args,
            }),
        }
    }

    pub fn active_backend(&self) -> AudioBackendKind {
        self.backend.lock().kind
    }

    pub async fn prepare_audio_file(&self, track_id: &str, media: &MediaUrl) -> Result<PathBuf> {
        self.native.prepare_audio_file(track_id, media).await
    }

    /// Hot-switch between `NativeRodio` and `MpvIpc` backends (or restart mpv if path/args changed).
    pub fn configure_backend(
        &self,
        desired: AudioBackendKind,
        mpv_path: String,
        mpv_extra_args: String,
        device: Option<String>,
        loudness: LoudnessConfig,
    ) -> Result<AudioBackendKind> {
        let mut guard = self.backend.lock();
        let needs_restart = desired == AudioBackendKind::MpvIpc
            && (guard.kind != AudioBackendKind::MpvIpc
                || guard.mpv.is_none()
                || guard.mpv_path != mpv_path
                || guard.mpv_extra_args != mpv_extra_args);

        if desired == AudioBackendKind::NativeRodio {
            if let Some(old) = guard.mpv.take() {
                old.shutdown();
            }
            guard.kind = AudioBackendKind::NativeRodio;
            guard.mpv_path = mpv_path;
            guard.mpv_extra_args = mpv_extra_args;
            return Ok(AudioBackendKind::NativeRodio);
        }

        if needs_restart {
            self.native.stop();
            if let Some(old) = guard.mpv.take() {
                old.shutdown();
            }
            match MpvIpcPlayer::spawn(
                mpv_path.clone(),
                mpv_extra_args.clone(),
                device,
                loudness,
                self.event_tx.clone(),
            ) {
                Ok(mpv) => {
                    guard.mpv = Some(mpv);
                    guard.kind = AudioBackendKind::MpvIpc;
                    guard.mpv_path = mpv_path;
                    guard.mpv_extra_args = mpv_extra_args;
                    return Ok(AudioBackendKind::MpvIpc);
                }
                Err(err) => {
                    guard.kind = AudioBackendKind::NativeRodio;
                    return Err(err);
                }
            }
        }
        Ok(guard.kind)
    }

    pub fn play_file(
        &self,
        track_id: String,
        path: PathBuf,
        volume: f32,
        loudness: LoudnessConfig,
        start_paused: bool,
    ) {
        let guard = self.backend.lock();
        if guard.kind == AudioBackendKind::MpvIpc {
            if let Some(mpv) = guard.mpv.as_ref() {
                self.native.stop();
                mpv.play_file(track_id, path, volume, loudness, start_paused);
                return;
            }
        }
        drop(guard);
        self.native
            .play_file(track_id, path, volume, loudness, start_paused);
    }

    pub fn pause(&self) {
        self.pause_with_fade(0);
    }

    pub fn pause_with_fade(&self, fade_ms: u32) {
        let guard = self.backend.lock();
        if guard.kind == AudioBackendKind::MpvIpc {
            if let Some(mpv) = guard.mpv.as_ref() {
                mpv.pause_with_fade(fade_ms);
                return;
            }
        }
        self.native.pause_with_fade(fade_ms);
    }

    pub fn resume(&self) {
        self.resume_with_fade(0);
    }

    pub fn resume_with_fade(&self, fade_ms: u32) {
        let guard = self.backend.lock();
        if guard.kind == AudioBackendKind::MpvIpc {
            if let Some(mpv) = guard.mpv.as_ref() {
                mpv.resume_with_fade(fade_ms);
                return;
            }
        }
        self.native.resume_with_fade(fade_ms);
    }

    pub fn stop(&self) {
        self.native.stop();
        let guard = self.backend.lock();
        if let Some(mpv) = guard.mpv.as_ref() {
            mpv.stop();
        }
    }

    /// Stop native audio and cleanly terminate any external mpv child process on app exit.
    pub fn shutdown(&self) {
        self.native.stop();
        let mut guard = self.backend.lock();
        if let Some(mpv) = guard.mpv.take() {
            mpv.shutdown();
        }
        guard.kind = AudioBackendKind::NativeRodio;
    }

    pub fn set_volume(&self, volume: f32) {
        self.native.set_volume(volume);
        let guard = self.backend.lock();
        if let Some(mpv) = guard.mpv.as_ref() {
            mpv.set_volume(volume);
        }
    }

    pub fn seek(&self, pos: Duration) {
        let guard = self.backend.lock();
        if guard.kind == AudioBackendKind::MpvIpc {
            if let Some(mpv) = guard.mpv.as_ref() {
                mpv.seek(pos);
                return;
            }
        }
        self.native.seek(pos);
    }

    pub fn set_output_device(&self, device_name: Option<String>) {
        self.native.set_output_device(device_name.clone());
        let guard = self.backend.lock();
        if let Some(mpv) = guard.mpv.as_ref() {
            mpv.set_output_device(device_name);
        }
    }

    pub fn update_loudness(&self, loudness: LoudnessConfig) {
        self.native.update_loudness(loudness);
        let guard = self.backend.lock();
        if let Some(mpv) = guard.mpv.as_ref() {
            mpv.update_loudness(loudness);
        }
    }
}

fn parse_content_range_total(header: Option<&str>) -> Option<u64> {
    let val = header?;
    let (_, total_str) = val.rsplit_once('/')?;
    total_str.trim().parse::<u64>().ok()
}

fn guess_extension(media: &MediaUrl) -> &'static str {
    if let Some(mime) = media.mime_type.as_deref() {
        if mime.contains("flac") {
            return "flac";
        }
        if mime.contains("mp4") || mime.contains("m4a") || mime.contains("aac") {
            return "m4a";
        }
        if mime.contains("ogg") || mime.contains("vorbis") {
            return "ogg";
        }
        if mime.contains("wav") {
            return "wav";
        }
    }
    let lower = media.url.to_lowercase();
    if lower.contains(".flac") {
        "flac"
    } else if lower.contains(".m4a") || lower.contains(".mp4") || lower.contains(".m4s") {
        "m4a"
    } else if lower.contains(".ogg") {
        "ogg"
    } else if lower.contains(".wav") {
        "wav"
    } else {
        "mp3"
    }
}

fn start_sink_on_handle(
    handle: &OutputStreamHandle,
    path: &PathBuf,
    effective_volume: f32,
    seek_to: Option<Duration>,
    start_paused: bool,
    spectrum_hub: &Arc<SpectrumHub>,
    fade_ctrl: &Arc<FadeControl>,
) -> std::result::Result<(Sink, Option<f64>), String> {
    let source = SymphoniaSource::open(path)?;
    let duration_secs = source.total_duration().map(|d| d.as_secs_f64());
    let new_sink = Sink::try_new(handle).map_err(|e| format!("创建音频播放 Sink 失败: {e}"))?;
    new_sink.set_volume(effective_volume.clamp(0.0, 2.5));
    // Pause BEFORE appending when `start_paused == true` so zero samples leak to the speaker!
    if start_paused {
        fade_ctrl.snap(0.0);
        new_sink.pause();
    } else {
        fade_ctrl.snap(1.0);
    }
    let tapped = StageAudioTapSource::new(source, Arc::clone(spectrum_hub), Arc::clone(fade_ctrl));
    new_sink.append(tapped);
    if let Some(pos) = seek_to {
        let _ = new_sink.try_seek(pos);
    }
    if !start_paused {
        new_sink.play();
    }
    Ok((new_sink, duration_secs))
}

fn audio_thread_loop(
    cmd_rx: mpsc::Receiver<AudioCommand>,
    initial_device: Option<String>,
    spectrum_hub: Arc<SpectrumHub>,
    event_tx: tokio_mpsc::UnboundedSender<PlayerBackendEvent>,
) {
    let (mut _stream_guard, mut stream_handle, _) = open_output_stream(initial_device.as_deref());

    let mut sink: Option<Sink> = None;
    let mut fade_ctrl: Arc<FadeControl> = Arc::new(FadeControl::new(1.0));
    let mut current_track_id: Option<String> = None;
    let mut current_path: Option<PathBuf> = None;
    let mut current_volume: f32 = 0.75;
    let mut current_loudness_cfg = LoudnessConfig::default();
    let mut current_analysis: Option<LoudnessAnalysis> = None;
    let mut paused = false;
    let mut fading_to_pause = false;
    let mut fade_deadline: Option<Instant> = None;
    let mut last_tick = Instant::now();

    let effective_vol = |base: f32, cfg: LoudnessConfig, analysis: Option<LoudnessAnalysis>| -> f32 {
        let safe_base = if base.is_finite() { base } else { 0.75 };
        if cfg.enabled {
            let gain = analysis.map(|a| a.linear_gain).unwrap_or(1.0);
            (safe_base * gain).clamp(0.0, 2.5)
        } else {
            safe_base.clamp(0.0, 1.5)
        }
    };

    loop {
        let poll_timeout = if fading_to_pause {
            Duration::from_millis(15)
        } else {
            Duration::from_millis(200)
        };
        match cmd_rx.recv_timeout(poll_timeout) {
            Ok(AudioCommand::PlayFile {
                mut track_id,
                mut path,
                mut volume,
                mut loudness,
                mut start_paused,
            }) => {
                // Coalesce any newer queued PlayFile/Stop/control commands BEFORE spending CPU
                // scanning EBU R128 loudness on a track that was already skipped!
                let mut aborted_by_stop = false;
                let mut pending_device: Option<Option<String>> = None;
                let mut pending_seek: Option<Duration> = None;
                while let Ok(next_cmd) = cmd_rx.try_recv() {
                    match next_cmd {
                        AudioCommand::PlayFile {
                            track_id: tid,
                            path: p,
                            volume: v,
                            loudness: l,
                            start_paused: sp,
                        } => {
                            track_id = tid;
                            path = p;
                            volume = v;
                            loudness = l;
                            start_paused = sp;
                            aborted_by_stop = false;
                            pending_seek = None;
                        }
                        AudioCommand::Stop => {
                            aborted_by_stop = true;
                        }
                        AudioCommand::Pause { .. } => {
                            start_paused = true;
                        }
                        AudioCommand::Resume { .. } => {
                            start_paused = false;
                        }
                        AudioCommand::SetVolume(v) => {
                            volume = v;
                        }
                        AudioCommand::UpdateLoudness(l) => {
                            loudness = l;
                        }
                        AudioCommand::SetOutputDevice(d) => {
                            pending_device = Some(d);
                        }
                        AudioCommand::Seek(pos) => {
                            pending_seek = Some(pos);
                        }
                    }
                }

                if let Some(old) = sink.take() {
                    old.stop();
                }
                current_track_id = None;
                current_path = None;
                current_volume = volume;
                current_loudness_cfg = loudness.sanitized();
                current_analysis = None;
                paused = start_paused;
                fading_to_pause = false;
                fade_deadline = None;

                if let Some(dev_opt) = pending_device {
                    let _ = _stream_guard.take();
                    let _ = stream_handle.take();
                    let (new_stream, new_handle, _) = open_output_stream(dev_opt.as_deref());
                    _stream_guard = new_stream;
                    stream_handle = new_handle;
                }

                if aborted_by_stop {
                    paused = false;
                    spectrum_hub.reset_silence();
                    continue;
                }

                let loud_cfg = current_loudness_cfg;

                let Some(handle) = stream_handle.as_ref() else {
                    let _ = event_tx.send(PlayerBackendEvent::Error {
                        track_id,
                        message: "系统未检测到可用音频输出设备".into(),
                    });
                    continue;
                };

                // Measure EBU R128 integrated loudness before playback (streaming up to 90s; panic-safe)
                let analysis = if loud_cfg.enabled {
                    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        loudness::analyze_audio_file(
                            &path,
                            loud_cfg.target_lufs,
                            loud_cfg.min_gain_db,
                            loud_cfg.max_gain_db,
                            90,
                        )
                    }))
                    .ok()
                    .flatten()
                } else {
                    None
                };
                if let Some(a) = analysis {
                    tracing::info!(
                        lufs = format!("{:.1}", a.integrated_lufs),
                        gain_db = format!("{:+.1}", a.applied_gain_db),
                        "EBU R128 loudness analyzed"
                    );
                }
                let eff_vol = effective_vol(volume, loud_cfg, analysis);
                let next_fade = Arc::new(FadeControl::new(if start_paused { 0.0 } else { 1.0 }));

                let open_res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    start_sink_on_handle(
                        handle,
                        &path,
                        eff_vol,
                        pending_seek,
                        start_paused,
                        &spectrum_hub,
                        &next_fade,
                    )
                }))
                .unwrap_or_else(|_| Err("音频解码器遇到异常流已安全拦截".into()));

                match open_res {
                    Ok((new_sink, duration_secs)) => {
                        sink = Some(new_sink);
                        fade_ctrl = next_fade;
                        current_track_id = Some(track_id.clone());
                        current_path = Some(path);
                        current_analysis = analysis;
                        last_tick = Instant::now();
                        if start_paused {
                            spectrum_hub.reset_silence();
                        }
                        let _ = event_tx.send(PlayerBackendEvent::Started {
                            track_id,
                            duration_secs,
                            loudness: analysis,
                        });
                    }
                    Err(msg) => {
                        let _ = event_tx.send(PlayerBackendEvent::Error {
                            track_id,
                            message: msg,
                        });
                    }
                }
            }
            Ok(AudioCommand::SetOutputDevice(device_name)) => {
                let resume_pos = sink.as_ref().map(|s| s.get_pos());
                let was_paused = paused || fading_to_pause;
                fading_to_pause = false;
                fade_deadline = None;
                paused = was_paused;
                if let Some(old) = sink.take() {
                    old.stop();
                }
                let _ = _stream_guard.take();
                let _ = stream_handle.take();
                let (new_stream, new_handle, _) = open_output_stream(device_name.as_deref());
                _stream_guard = new_stream;
                stream_handle = new_handle;

                if let (Some(path), Some(tid)) = (current_path.as_ref(), current_track_id.clone()) {
                    if let Some(handle) = stream_handle.as_ref() {
                        let eff_vol =
                            effective_vol(current_volume, current_loudness_cfg, current_analysis);
                        let next_fade =
                            Arc::new(FadeControl::new(if was_paused { 0.0 } else { 1.0 }));
                        let reopen_res =
                            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                                start_sink_on_handle(
                                    handle,
                                    path,
                                    eff_vol,
                                    resume_pos,
                                    was_paused,
                                    &spectrum_hub,
                                    &next_fade,
                                )
                            }))
                            .unwrap_or_else(|_| Err("切换输出设备时音频解码器异常".into()));
                        match reopen_res {
                            Ok((new_sink, _)) => {
                                sink = Some(new_sink);
                                fade_ctrl = next_fade;
                            }
                            Err(msg) => {
                                current_track_id = None;
                                current_path = None;
                                current_analysis = None;
                                paused = false;
                                spectrum_hub.reset_silence();
                                let _ = event_tx.send(PlayerBackendEvent::Error {
                                    track_id: tid,
                                    message: format!("切换音频输出设备失败：{msg}"),
                                });
                            }
                        }
                    } else {
                        current_track_id = None;
                        current_path = None;
                        current_analysis = None;
                        paused = false;
                        spectrum_hub.reset_silence();
                        let _ = event_tx.send(PlayerBackendEvent::Error {
                            track_id: tid,
                            message: "目标音频输出设备不可用，播放已中断".into(),
                        });
                    }
                }
            }
            Ok(AudioCommand::UpdateLoudness(cfg)) => {
                let safe_cfg = cfg.sanitized();
                current_loudness_cfg = safe_cfg;
                if let Some(a) = current_analysis {
                    if let Ok(recomputed) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(
                        || {
                            loudness::compute_safe_gain(
                                a.integrated_lufs,
                                a.sample_peak,
                                safe_cfg.target_lufs,
                                safe_cfg.min_gain_db,
                                safe_cfg.max_gain_db,
                            )
                        },
                    )) {
                        current_analysis = Some(recomputed);
                    }
                }
                if let Some(s) = sink.as_ref() {
                    s.set_volume(effective_vol(
                        current_volume,
                        current_loudness_cfg,
                        current_analysis,
                    ));
                }
            }
            Ok(AudioCommand::Pause { fade_ms }) => {
                if let Some(s) = sink.as_ref() {
                    if fade_ms == 0 || paused {
                        s.pause();
                        paused = true;
                        fading_to_pause = false;
                        fade_deadline = None;
                        fade_ctrl.snap(0.0);
                        spectrum_hub.reset_silence();
                    } else if !fading_to_pause {
                        fading_to_pause = true;
                        fade_deadline =
                            Some(Instant::now() + Duration::from_millis(fade_ms as u64 + 300));
                        fade_ctrl.request_fade_out(fade_ms);
                    }
                } else {
                    paused = true;
                    fading_to_pause = false;
                    fade_deadline = None;
                    spectrum_hub.reset_silence();
                }
            }
            Ok(AudioCommand::Resume { fade_ms }) => {
                if let Some(s) = sink.as_ref() {
                    let was_fading_out = fading_to_pause;
                    fading_to_pause = false;
                    fade_deadline = None;
                    paused = false;
                    if fade_ms > 0 {
                        // Seamlessly ramps from current mid-fade gain (or 0.0 if fully paused) -> 1.0!
                        fade_ctrl.request_fade_in(fade_ms);
                    } else {
                        fade_ctrl.snap(1.0);
                    }
                    if !was_fading_out {
                        s.play();
                    }
                } else {
                    paused = false;
                    fading_to_pause = false;
                    fade_deadline = None;
                }
            }
            Ok(AudioCommand::Stop) => {
                if let Some(old) = sink.take() {
                    old.stop();
                }
                current_track_id = None;
                current_path = None;
                current_analysis = None;
                paused = false;
                fading_to_pause = false;
                fade_deadline = None;
                fade_ctrl.snap(1.0);
                spectrum_hub.reset_silence();
            }
            Ok(AudioCommand::SetVolume(vol)) => {
                current_volume = vol;
                if let Some(s) = sink.as_ref() {
                    s.set_volume(effective_vol(
                        current_volume,
                        current_loudness_cfg,
                        current_analysis,
                    ));
                }
            }
            Ok(AudioCommand::Seek(pos)) => {
                if let Some(s) = sink.as_ref() {
                    let _ = s.try_seek(pos);
                    // Force immediate post-seek position emission on next poll iteration
                    last_tick = Instant::now() - Duration::from_millis(250);
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }

        // Complete graceful fade-out pause as soon as the audio thread finishes ramping gain to 0.0
        if fading_to_pause {
            let timed_out = fade_deadline.is_some_and(|dl| Instant::now() >= dl);
            if fade_ctrl.is_fade_out_completed() || timed_out {
                let final_pos = if let Some(s) = sink.as_ref() {
                    s.pause();
                    Some(s.get_pos().as_secs_f64())
                } else {
                    None
                };
                paused = true;
                fading_to_pause = false;
                fade_deadline = None;
                spectrum_hub.reset_silence();
                // Report exact resting position after fade-out so resume never lags by fade_ms!
                if let (Some(pos), Some(tid)) = (final_pos, current_track_id.clone()) {
                    let _ = event_tx.send(PlayerBackendEvent::Position {
                        track_id: tid,
                        position_secs: pos,
                    });
                }
            }
        }

        if let (Some(s), Some(tid)) = (sink.as_ref(), current_track_id.clone()) {
            if s.empty() {
                sink = None;
                current_track_id = None;
                current_path = None;
                current_analysis = None;
                paused = false;
                fading_to_pause = false;
                fade_deadline = None;
                spectrum_hub.reset_silence();
                let _ = event_tx.send(PlayerBackendEvent::Finished { track_id: tid });
            } else if !paused && !fading_to_pause && last_tick.elapsed() >= Duration::from_millis(250) {
                last_tick = Instant::now();
                let pos = s.get_pos().as_secs_f64();
                let _ = event_tx.send(PlayerBackendEvent::Position {
                    track_id: tid,
                    position_secs: pos,
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct DummySource {
        sample_rate: u32,
        channels: u16,
        remaining: usize,
        value: f32,
    }

    impl Iterator for DummySource {
        type Item = f32;
        fn next(&mut self) -> Option<f32> {
            if self.remaining == 0 {
                return None;
            }
            self.remaining -= 1;
            Some(self.value)
        }
    }

    impl Source for DummySource {
        fn current_frame_len(&self) -> Option<usize> {
            Some(self.remaining)
        }
        fn channels(&self) -> u16 {
            self.channels
        }
        fn sample_rate(&self) -> u32 {
            self.sample_rate
        }
        fn total_duration(&self) -> Option<Duration> {
            None
        }
    }

    #[test]
    fn stage_audio_tap_cosine_fade_out_and_mid_fade_reversal_are_click_free() {
        let hub = Arc::new(SpectrumHub::new());
        let fade = Arc::new(FadeControl::new(1.0));
        // 1000 Hz stereo -> 1 frame per ms; 100ms fade = 100 frames = 200 samples
        let src = DummySource {
            sample_rate: 1000,
            channels: 2,
            remaining: 1000,
            value: 1.0,
        };
        let mut tap = StageAudioTapSource::new(src, hub, Arc::clone(&fade));

        // 1. Steady playback outputs unity gain
        assert!((tap.next().unwrap() - 1.0).abs() < 1e-6);
        assert!((tap.next().unwrap() - 1.0).abs() < 1e-6);

        // 2. Request 100ms fade-out -> advance 50 frames (halfway -> gain ~0.5)
        fade.request_fade_out(100);
        let mut last_l = 1.0f32;
        for _ in 0..50 {
            let l = tap.next().unwrap();
            let r = tap.next().unwrap();
            assert!((l - r).abs() < 1e-6, "L and R channels in the same frame must share exact gain");
            assert!(l <= last_l + 1e-6, "fade-out envelope must be monotonically non-increasing");
            last_l = l;
        }
        assert!(
            (last_l - 0.5).abs() < 0.05,
            "cosine midpoint at 50% must be ~0.5, got {last_l}"
        );
        assert!(!fade.is_fade_out_completed());

        // 3. Reverse mid-fade with 50ms fade-in -> must start smoothly from ~0.5 without jumping to 0 or 1!
        fade.request_fade_in(50);
        let first_rev_l = tap.next().unwrap();
        let first_rev_r = tap.next().unwrap();
        assert!((first_rev_l - first_rev_r).abs() < 1e-6);
        assert!(
            (first_rev_l - last_l).abs() < 0.05,
            "mid-fade reversal must not click/jump (prev={last_l}, first={first_rev_l})"
        );
        let mut prev = first_rev_l;
        for _ in 1..50 {
            let l = tap.next().unwrap();
            let _r = tap.next().unwrap();
            assert!(l + 1e-6 >= prev, "fade-in must be monotonically non-decreasing");
            prev = l;
        }
        assert!((prev - 1.0).abs() < 1e-5, "fade-in must end at 1.0, got {prev}");

        // 4. Full fade-out reaches 0.0 and raises `fade_out_completed`
        fade.request_fade_out(40);
        for _ in 0..40 {
            let _ = tap.next().unwrap();
            let _ = tap.next().unwrap();
        }
        assert!(fade.is_fade_out_completed());
        assert!(tap.next().unwrap().abs() < 1e-6);
    }

    #[test]
    fn stage_audio_tap_aligns_5_1_channel_chunks_cleanly() {
        let hub = Arc::new(SpectrumHub::new());
        let _sub = hub.subscribe();
        let fade = Arc::new(FadeControl::new(1.0));
        let src = DummySource {
            sample_rate: 48_000,
            channels: 6,
            remaining: 6 * 300,
            value: 0.5,
        };
        let mut tap = StageAudioTapSource::new(src, hub, fade);
        // 1024 / 6 * 6 = 1020 (exact multiple of 6!)
        assert_eq!(tap.buf_cap, 1020);
        assert_eq!(tap.buf_cap % 6, 0);
        for _ in 0..(6 * 300) {
            assert!(tap.next().is_some());
        }
        assert_eq!(tap.buf.len() % 6, 0);
    }
}
