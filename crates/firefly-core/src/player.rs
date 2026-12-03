use crate::config::{AudioBackendKind, LoudnessConfig};
use crate::loudness::{self, LoudnessAnalysis};
use crate::mpv::MpvIpcPlayer;
use anyhow::{anyhow, Result};
use firefly_miaosic::MediaUrl;
use parking_lot::Mutex;
use rodio::cpal::traits::{DeviceTrait, HostTrait};
use rodio::{Decoder, OutputStream, OutputStreamHandle, Sink, Source};
use serde::{Deserialize, Serialize};
use std::fs::File;
use std::io::BufReader;
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::{Duration, Instant};
use tokio::sync::mpsc as tokio_mpsc;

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
    },
    Pause,
    Resume,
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
        event_tx: tokio_mpsc::UnboundedSender<PlayerBackendEvent>,
    ) -> Self {
        let _ = std::fs::create_dir_all(&cache_dir);
        let (cmd_tx, cmd_rx) = mpsc::channel::<AudioCommand>();

        std::thread::Builder::new()
            .name("firefly-audio".into())
            .spawn(move || audio_thread_loop(cmd_rx, initial_device, event_tx))
            .expect("spawn firefly audio thread");

        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(30))
            .build()
            .expect("build audio downloader http client");

        Self {
            cmd_tx,
            cache_dir,
            http,
        }
    }

    /// Download remote media (with custom headers like Referer/Cookie) into local cache or use `file://`.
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

        let mut req = self.http.get(&media.url);
        for (k, v) in &media.headers {
            req = req.header(k, v);
        }

        let resp = req.send().await?;
        if !resp.status().is_success() {
            return Err(anyhow!("下载音频失败，HTTP 状态码 {}", resp.status()));
        }
        let bytes = resp.bytes().await?;
        if bytes.is_empty() {
            return Err(anyhow!("音频流为空"));
        }

        tokio::fs::write(&target, &bytes).await?;
        self.cleanup_old_cache();
        Ok(target)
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

    pub fn play_file(&self, track_id: String, path: PathBuf, volume: f32, loudness: LoudnessConfig) {
        let _ = self.cmd_tx.send(AudioCommand::PlayFile {
            track_id,
            path,
            volume,
            loudness,
        });
    }

    pub fn pause(&self) {
        let _ = self.cmd_tx.send(AudioCommand::Pause);
    }

    pub fn resume(&self) {
        let _ = self.cmd_tx.send(AudioCommand::Resume);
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
        event_tx: tokio_mpsc::UnboundedSender<PlayerBackendEvent>,
    ) -> Self {
        let native = NativeAudioPlayer::spawn(cache_dir, initial_device.clone(), event_tx.clone());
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

    pub fn play_file(&self, track_id: String, path: PathBuf, volume: f32, loudness: LoudnessConfig) {
        let guard = self.backend.lock();
        if guard.kind == AudioBackendKind::MpvIpc {
            if let Some(mpv) = guard.mpv.as_ref() {
                self.native.stop();
                mpv.play_file(track_id, path, volume, loudness);
                return;
            }
        }
        drop(guard);
        self.native.play_file(track_id, path, volume, loudness);
    }

    pub fn pause(&self) {
        let guard = self.backend.lock();
        if guard.kind == AudioBackendKind::MpvIpc {
            if let Some(mpv) = guard.mpv.as_ref() {
                mpv.pause();
                return;
            }
        }
        self.native.pause();
    }

    pub fn resume(&self) {
        let guard = self.backend.lock();
        if guard.kind == AudioBackendKind::MpvIpc {
            if let Some(mpv) = guard.mpv.as_ref() {
                mpv.resume();
                return;
            }
        }
        self.native.resume();
    }

    pub fn stop(&self) {
        self.native.stop();
        let guard = self.backend.lock();
        if let Some(mpv) = guard.mpv.as_ref() {
            mpv.stop();
        }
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
) -> std::result::Result<(Sink, Option<f64>), String> {
    let file = File::open(path).map_err(|e| format!("无法打开缓存音频文件: {e}"))?;
    let source = Decoder::new(BufReader::new(file)).map_err(|e| format!("音频解码失败: {e}"))?;
    let duration_secs = source.total_duration().map(|d| d.as_secs_f64());
    let new_sink = Sink::try_new(handle).map_err(|e| format!("创建音频播放 Sink 失败: {e}"))?;
    new_sink.set_volume(effective_volume.clamp(0.0, 2.5));
    new_sink.append(source);
    if let Some(pos) = seek_to {
        let _ = new_sink.try_seek(pos);
    }
    if start_paused {
        new_sink.pause();
    } else {
        new_sink.play();
    }
    Ok((new_sink, duration_secs))
}

fn audio_thread_loop(
    cmd_rx: mpsc::Receiver<AudioCommand>,
    initial_device: Option<String>,
    event_tx: tokio_mpsc::UnboundedSender<PlayerBackendEvent>,
) {
    let (mut _stream_guard, mut stream_handle, _) = open_output_stream(initial_device.as_deref());

    let mut sink: Option<Sink> = None;
    let mut current_track_id: Option<String> = None;
    let mut current_path: Option<PathBuf> = None;
    let mut current_volume: f32 = 0.75;
    let mut current_loudness_cfg = LoudnessConfig::default();
    let mut current_analysis: Option<LoudnessAnalysis> = None;
    let mut paused = false;
    let mut last_tick = Instant::now();

    let effective_vol = |base: f32, cfg: LoudnessConfig, analysis: Option<LoudnessAnalysis>| -> f32 {
        if cfg.enabled {
            let gain = analysis.map(|a| a.linear_gain).unwrap_or(1.0);
            (base * gain).clamp(0.0, 2.5)
        } else {
            base.clamp(0.0, 1.5)
        }
    };

    loop {
        match cmd_rx.recv_timeout(Duration::from_millis(200)) {
            Ok(AudioCommand::PlayFile {
                track_id,
                path,
                volume,
                loudness: loud_cfg,
            }) => {
                if let Some(old) = sink.take() {
                    old.stop();
                }
                current_track_id = None;
                current_path = None;
                current_volume = volume;
                current_loudness_cfg = loud_cfg;
                current_analysis = None;
                paused = false;

                let Some(handle) = stream_handle.as_ref() else {
                    let _ = event_tx.send(PlayerBackendEvent::Error {
                        track_id,
                        message: "系统未检测到可用音频输出设备".into(),
                    });
                    continue;
                };

                // Measure EBU R128 integrated loudness before playback (fast scan up to 90s)
                let analysis = if loud_cfg.enabled {
                    loudness::analyze_audio_file(
                        &path,
                        loud_cfg.target_lufs,
                        loud_cfg.min_gain_db,
                        loud_cfg.max_gain_db,
                        90,
                    )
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

                match start_sink_on_handle(handle, &path, eff_vol, None, false) {
                    Ok((new_sink, duration_secs)) => {
                        sink = Some(new_sink);
                        current_track_id = Some(track_id.clone());
                        current_path = Some(path);
                        current_analysis = analysis;
                        last_tick = Instant::now();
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
                if let Some(old) = sink.take() {
                    old.stop();
                }
                let _ = _stream_guard.take();
                let _ = stream_handle.take();
                let (new_stream, new_handle, _) = open_output_stream(device_name.as_deref());
                _stream_guard = new_stream;
                stream_handle = new_handle;

                if let (Some(handle), Some(path), Some(_tid)) = (
                    stream_handle.as_ref(),
                    current_path.as_ref(),
                    current_track_id.as_ref(),
                ) {
                    let eff_vol =
                        effective_vol(current_volume, current_loudness_cfg, current_analysis);
                    if let Ok((new_sink, _)) =
                        start_sink_on_handle(handle, path, eff_vol, resume_pos, paused)
                    {
                        sink = Some(new_sink);
                    }
                }
            }
            Ok(AudioCommand::UpdateLoudness(cfg)) => {
                current_loudness_cfg = cfg;
                if let Some(a) = current_analysis {
                    current_analysis = Some(loudness::compute_safe_gain(
                        a.integrated_lufs,
                        a.sample_peak,
                        cfg.target_lufs,
                        cfg.min_gain_db,
                        cfg.max_gain_db,
                    ));
                }
                if let Some(s) = sink.as_ref() {
                    s.set_volume(effective_vol(
                        current_volume,
                        current_loudness_cfg,
                        current_analysis,
                    ));
                }
            }
            Ok(AudioCommand::Pause) => {
                if let Some(s) = sink.as_ref() {
                    s.pause();
                    paused = true;
                }
            }
            Ok(AudioCommand::Resume) => {
                if let Some(s) = sink.as_ref() {
                    s.play();
                    paused = false;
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
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }

        if let (Some(s), Some(tid)) = (sink.as_ref(), current_track_id.clone()) {
            if s.empty() {
                sink = None;
                current_track_id = None;
                current_path = None;
                current_analysis = None;
                let _ = event_tx.send(PlayerBackendEvent::Finished { track_id: tid });
            } else if !paused && last_tick.elapsed() >= Duration::from_millis(250) {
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
