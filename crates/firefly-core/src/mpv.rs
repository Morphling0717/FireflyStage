//! Optional external `mpv` JSON IPC audio player backend (Windows Named Pipe & Unix Socket).
//! Supports hardware-friendly decoding, custom HTTP headers, output device routing,
//! and FFmpeg `loudnorm` EBU R128 loudness normalization.

use crate::config::LoudnessConfig;
use crate::player::PlayerBackendEvent;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::mpsc as tokio_mpsc;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MpvProbeResult {
    pub available: bool,
    pub version: Option<String>,
    pub path: String,
    pub message: String,
}

/// Probe whether `mpv` is installed and executable at `mpv_path` (defaults to `"mpv"` in PATH).
pub fn probe_mpv(mpv_path: &str) -> MpvProbeResult {
    let bin = if mpv_path.trim().is_empty() {
        "mpv"
    } else {
        mpv_path.trim()
    };

    let mut cmd = Command::new(bin);
    cmd.arg("--version")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }

    match cmd.output() {
        Ok(out) if out.status.success() => {
            let stdout = String::from_utf8_lossy(&out.stdout);
            let first_line = stdout.lines().next().unwrap_or("mpv").trim().to_string();
            MpvProbeResult {
                available: true,
                version: Some(first_line.clone()),
                path: bin.to_string(),
                message: format!("已就绪：{first_line}"),
            }
        }
        Ok(out) => MpvProbeResult {
            available: false,
            version: None,
            path: bin.to_string(),
            message: format!("mpv 执行失败（退出码 {:?}）", out.status.code()),
        },
        Err(e) => MpvProbeResult {
            available: false,
            version: None,
            path: bin.to_string(),
            message: format!("未找到 mpv 可执行文件（{bin}）：{e}"),
        },
    }
}

enum MpvCommand {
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
    Shutdown,
}

pub struct MpvIpcPlayer {
    cmd_tx: tokio_mpsc::UnboundedSender<MpvCommand>,
    child: Arc<Mutex<Option<Child>>>,
}

impl MpvIpcPlayer {
    pub fn spawn(
        mpv_path: String,
        extra_args: String,
        initial_device: Option<String>,
        initial_loudness: LoudnessConfig,
        event_tx: tokio_mpsc::UnboundedSender<PlayerBackendEvent>,
    ) -> anyhow::Result<Self> {
        let bin = if mpv_path.trim().is_empty() {
            "mpv".to_string()
        } else {
            mpv_path.trim().to_string()
        };

        let ipc_addr = make_ipc_endpoint();
        let mut cmd = Command::new(&bin);
        cmd.args([
            "--idle=yes",
            "--no-video",
            "--no-terminal",
            "--force-window=no",
            "--keep-open=no",
            "--audio-display=no",
            &format!("--input-ipc-server={ipc_addr}"),
        ]);
        if let Some(dev) = initial_device.as_deref().filter(|s| !s.trim().is_empty()) {
            cmd.arg(format!("--audio-device={dev}"));
        }
        if initial_loudness.enabled {
            cmd.arg(format!("--af={}", build_mpv_loudnorm_filter(&initial_loudness)));
        }
        for arg in extra_args.split_whitespace() {
            cmd.arg(arg);
        }
        cmd.stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }

        let child_proc = cmd
            .spawn()
            .map_err(|e| anyhow::anyhow!("启动 mpv 进程失败 ({bin}): {e}"))?;
        let child = Arc::new(Mutex::new(Some(child_proc)));
        let child_for_task = Arc::clone(&child);

        let (cmd_tx, cmd_rx) = tokio_mpsc::unbounded_channel();
        tokio::spawn(async move {
            mpv_ipc_loop(ipc_addr, cmd_rx, event_tx, child_for_task).await;
        });

        Ok(Self { cmd_tx, child })
    }

    pub fn play_file(
        &self,
        track_id: String,
        path: PathBuf,
        volume: f32,
        loudness: LoudnessConfig,
        start_paused: bool,
    ) {
        let _ = self.cmd_tx.send(MpvCommand::PlayFile {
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
        let _ = self.cmd_tx.send(MpvCommand::Pause {
            fade_ms: fade_ms.min(1500),
        });
    }

    pub fn resume(&self) {
        self.resume_with_fade(0);
    }

    pub fn resume_with_fade(&self, fade_ms: u32) {
        let _ = self.cmd_tx.send(MpvCommand::Resume {
            fade_ms: fade_ms.min(1500),
        });
    }

    pub fn stop(&self) {
        let _ = self.cmd_tx.send(MpvCommand::Stop);
    }

    pub fn set_volume(&self, volume: f32) {
        let _ = self.cmd_tx.send(MpvCommand::SetVolume(volume.clamp(0.0, 1.5)));
    }

    pub fn seek(&self, pos: Duration) {
        let _ = self.cmd_tx.send(MpvCommand::Seek(pos));
    }

    pub fn set_output_device(&self, device_name: Option<String>) {
        let _ = self.cmd_tx.send(MpvCommand::SetOutputDevice(device_name));
    }

    pub fn update_loudness(&self, loudness: LoudnessConfig) {
        let _ = self.cmd_tx.send(MpvCommand::UpdateLoudness(loudness));
    }

    pub fn shutdown(&self) {
        let _ = self.cmd_tx.send(MpvCommand::Shutdown);
        if let Some(mut c) = self.child.lock().take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

impl Drop for MpvIpcPlayer {
    fn drop(&mut self) {
        self.shutdown();
    }
}

pub fn build_mpv_loudnorm_filter(cfg: &LoudnessConfig) -> String {
    let target = cfg.target_lufs.clamp(-24.0, -5.0);
    format!("lavfi=[loudnorm=I={target:.1}:TP=-1.5:LRA=11]")
}

fn make_ipc_endpoint() -> String {
    let suffix = uuid::Uuid::new_v4().simple().to_string();
    #[cfg(windows)]
    {
        format!(r"\\.\pipe\firefly-stage-mpv-{}", &suffix[..12])
    }
    #[cfg(not(windows))]
    {
        format!("/tmp/firefly-stage-mpv-{}.sock", &suffix[..12])
    }
}

async fn send_ipc_json<W: AsyncWriteExt + Unpin>(
    writer: &mut W,
    payload: serde_json::Value,
) -> std::io::Result<()> {
    let mut line = serde_json::to_string(&payload).unwrap_or_default();
    line.push('\n');
    writer.write_all(line.as_bytes()).await?;
    writer.flush().await
}

#[cfg(windows)]
async fn connect_ipc(
    endpoint: &str,
) -> anyhow::Result<tokio::net::windows::named_pipe::NamedPipeClient> {
    use tokio::net::windows::named_pipe::ClientOptions;
    let deadline = Instant::now() + Duration::from_secs(4);
    loop {
        match ClientOptions::new().open(endpoint) {
            Ok(client) => return Ok(client),
            Err(e) if Instant::now() < deadline => {
                let _ = e;
                tokio::time::sleep(Duration::from_millis(80)).await;
            }
            Err(e) => return Err(anyhow::anyhow!("连接 mpv Named Pipe 失败: {e}")),
        }
    }
}

#[cfg(unix)]
async fn connect_ipc(endpoint: &str) -> anyhow::Result<tokio::net::UnixStream> {
    let deadline = Instant::now() + Duration::from_secs(4);
    loop {
        match tokio::net::UnixStream::connect(endpoint).await {
            Ok(stream) => return Ok(stream),
            Err(_) if Instant::now() < deadline => {
                tokio::time::sleep(Duration::from_millis(80)).await;
            }
            Err(e) => return Err(anyhow::anyhow!("连接 mpv Unix Socket 失败: {e}")),
        }
    }
}

struct MpvFadeState {
    is_out: bool,
    start_vol_pct: f32,
    target_vol_pct: f32,
    started_at: Instant,
    duration: Duration,
}

async fn mpv_ipc_loop(
    ipc_addr: String,
    mut cmd_rx: tokio_mpsc::UnboundedReceiver<MpvCommand>,
    event_tx: tokio_mpsc::UnboundedSender<PlayerBackendEvent>,
    child: Arc<Mutex<Option<Child>>>,
) {
    let stream = match connect_ipc(&ipc_addr).await {
        Ok(s) => s,
        Err(err) => {
            tracing::error!(%err, "Failed to establish mpv IPC connection; terminating child process");
            if let Some(mut c) = child.lock().take() {
                let _ = c.kill();
                let _ = c.wait();
            }
            #[cfg(not(windows))]
            {
                let _ = std::fs::remove_file(&ipc_addr);
            }
            return;
        }
    };

    let (reader, mut writer) = tokio::io::split(stream);
    let mut lines = BufReader::new(reader).lines();

    // Observe `time-pos` (id 1) and `duration` (id 2)
    let _ = send_ipc_json(
        &mut writer,
        serde_json::json!({ "command": ["observe_property", 1, "time-pos"] }),
    )
    .await;
    let _ = send_ipc_json(
        &mut writer,
        serde_json::json!({ "command": ["observe_property", 2, "duration"] }),
    )
    .await;

    let mut current_track_id: Option<String> = None;
    let mut current_duration: Option<f64> = None;
    let mut last_pos_emit = Instant::now();
    let mut target_vol_pct: f32 = 75.0;
    let mut current_vol_pct: f32 = 75.0;
    let mut is_paused = false;
    let mut current_pos_secs: f64 = 0.0;
    let mut active_fade: Option<MpvFadeState> = None;
    let mut pending_loads: usize = 0;
    let mut fade_ticker = tokio::time::interval(Duration::from_millis(20));
    fade_ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

    loop {
        tokio::select! {
            _ = fade_ticker.tick(), if active_fade.is_some() => {
                if let Some(fade) = active_fade.as_ref() {
                    let frac = (fade.started_at.elapsed().as_secs_f32()
                        / fade.duration.as_secs_f32().max(0.001))
                    .clamp(0.0, 1.0);
                    let curve = if fade.is_out {
                        0.5 * (1.0 + (std::f32::consts::PI * frac).cos())
                    } else {
                        0.5 * (1.0 - (std::f32::consts::PI * frac).cos())
                    };
                    let next_pct = if fade.is_out {
                        (fade.start_vol_pct * curve).clamp(0.0, 150.0)
                    } else {
                        (fade.start_vol_pct + (fade.target_vol_pct - fade.start_vol_pct) * curve)
                            .clamp(0.0, 150.0)
                    };
                    current_vol_pct = next_pct;
                    let _ = send_ipc_json(&mut writer, serde_json::json!({
                        "command": ["set_property", "volume", next_pct]
                    })).await;

                    if frac >= 1.0 {
                        let finished_out = fade.is_out;
                        active_fade = None;
                        if finished_out {
                            current_vol_pct = 0.0;
                            is_paused = true;
                            let _ = send_ipc_json(&mut writer, serde_json::json!({
                                "command": ["set_property", "pause", true]
                            })).await;
                            // Emit exact resting position after fade-out completes so resume stays synced
                            if let Some(tid) = current_track_id.clone() {
                                let _ = event_tx.send(PlayerBackendEvent::Position {
                                    track_id: tid,
                                    position_secs: current_pos_secs,
                                });
                            }
                        } else {
                            current_vol_pct = target_vol_pct;
                        }
                    }
                }
            }
            cmd = cmd_rx.recv() => {
                match cmd {
                    Some(MpvCommand::PlayFile { track_id, path, volume, loudness, start_paused }) => {
                        active_fade = None;
                        current_track_id = Some(track_id);
                        current_duration = None;
                        current_pos_secs = 0.0;
                        pending_loads = pending_loads.saturating_add(1);
                        target_vol_pct = (volume * 100.0).clamp(0.0, 150.0);
                        current_vol_pct = if start_paused { 0.0 } else { target_vol_pct };
                        is_paused = start_paused;
                        let safe_loudness = loudness.sanitized();
                        let af = if safe_loudness.enabled {
                            build_mpv_loudnorm_filter(&safe_loudness)
                        } else {
                            String::new()
                        };
                        let _ = send_ipc_json(&mut writer, serde_json::json!({
                            "command": ["set_property", "af", af]
                        })).await;
                        let _ = send_ipc_json(&mut writer, serde_json::json!({
                            "command": ["set_property", "volume", current_vol_pct]
                        })).await;
                        let _ = send_ipc_json(&mut writer, serde_json::json!({
                            "command": ["set_property", "pause", start_paused]
                        })).await;
                        let _ = send_ipc_json(&mut writer, serde_json::json!({
                            "command": ["loadfile", path.to_string_lossy(), "replace"]
                        })).await;
                    }
                    Some(MpvCommand::Pause { fade_ms }) => {
                        if fade_ms == 0 || is_paused || current_vol_pct <= 0.1 {
                            active_fade = None;
                            is_paused = true;
                            current_vol_pct = 0.0;
                            let _ = send_ipc_json(&mut writer, serde_json::json!({
                                "command": ["set_property", "pause", true]
                            })).await;
                        } else {
                            active_fade = Some(MpvFadeState {
                                is_out: true,
                                start_vol_pct: current_vol_pct,
                                target_vol_pct: 0.0,
                                started_at: Instant::now(),
                                duration: Duration::from_millis(fade_ms as u64),
                            });
                        }
                    }
                    Some(MpvCommand::Resume { fade_ms }) => {
                        let was_paused = is_paused;
                        is_paused = false;
                        if fade_ms == 0 || target_vol_pct <= 0.1 {
                            active_fade = None;
                            current_vol_pct = target_vol_pct;
                            let _ = send_ipc_json(&mut writer, serde_json::json!({
                                "command": ["set_property", "volume", target_vol_pct]
                            })).await;
                            let _ = send_ipc_json(&mut writer, serde_json::json!({
                                "command": ["set_property", "pause", false]
                            })).await;
                        } else {
                            if was_paused {
                                current_vol_pct = 0.0;
                                let _ = send_ipc_json(&mut writer, serde_json::json!({
                                    "command": ["set_property", "volume", 0.0]
                                })).await;
                                let _ = send_ipc_json(&mut writer, serde_json::json!({
                                    "command": ["set_property", "pause", false]
                                })).await;
                            }
                            active_fade = Some(MpvFadeState {
                                is_out: false,
                                start_vol_pct: current_vol_pct,
                                target_vol_pct,
                                started_at: Instant::now(),
                                duration: Duration::from_millis(fade_ms as u64),
                            });
                        }
                    }
                    Some(MpvCommand::Stop) => {
                        active_fade = None;
                        current_track_id = None;
                        // Keep `pending_loads` intact: any in-flight `loadfile` still emits
                        // `start-file` on mpv's IPC pipeline and must be matched cleanly so a
                        // subsequent `PlayFile` never inherits stale events from the stopped load!
                        is_paused = false;
                        let _ = send_ipc_json(&mut writer, serde_json::json!({
                            "command": ["stop"]
                        })).await;
                    }
                    Some(MpvCommand::SetVolume(vol)) => {
                        target_vol_pct = (vol * 100.0).clamp(0.0, 150.0);
                        if let Some(fade) = active_fade.as_mut() {
                            if !fade.is_out {
                                fade.target_vol_pct = target_vol_pct;
                            }
                        } else if !is_paused {
                            current_vol_pct = target_vol_pct;
                            let _ = send_ipc_json(&mut writer, serde_json::json!({
                                "command": ["set_property", "volume", target_vol_pct]
                            })).await;
                        }
                    }
                    Some(MpvCommand::Seek(pos)) => {
                        current_pos_secs = pos.as_secs_f64();
                        last_pos_emit = Instant::now() - Duration::from_millis(250);
                        let _ = send_ipc_json(&mut writer, serde_json::json!({
                            "command": ["seek", pos.as_secs_f64(), "absolute"]
                        })).await;
                    }
                    Some(MpvCommand::SetOutputDevice(dev)) => {
                        let val = dev.unwrap_or_else(|| "auto".into());
                        let _ = send_ipc_json(&mut writer, serde_json::json!({
                            "command": ["set_property", "audio-device", val]
                        })).await;
                    }
                    Some(MpvCommand::UpdateLoudness(loudness)) => {
                        let safe_loudness = loudness.sanitized();
                        let af = if safe_loudness.enabled {
                            build_mpv_loudnorm_filter(&safe_loudness)
                        } else {
                            String::new()
                        };
                        let _ = send_ipc_json(&mut writer, serde_json::json!({
                            "command": ["set_property", "af", af]
                        })).await;
                    }
                    Some(MpvCommand::Shutdown) | None => {
                        let _ = send_ipc_json(&mut writer, serde_json::json!({
                            "command": ["quit"]
                        })).await;
                        break;
                    }
                }
            }
            line = lines.next_line() => {
                match line {
                    Ok(Some(raw)) => {
                        if let Ok(json) = serde_json::from_str::<serde_json::Value>(&raw) {
                            let ev = json["event"].as_str().unwrap_or_default();
                            match ev {
                                "start-file" => {
                                    pending_loads = pending_loads.saturating_sub(1);
                                }
                                "property-change" => {
                                    let name = json["name"].as_str().unwrap_or_default();
                                    if name == "duration" {
                                        if let Some(d) = json["data"].as_f64().filter(|&v| v > 0.0 && v.is_finite()) {
                                            current_duration = Some(d);
                                            if pending_loads == 0 {
                                                if let Some(tid) = current_track_id.clone() {
                                                    let _ = event_tx.send(PlayerBackendEvent::Started {
                                                        track_id: tid,
                                                        duration_secs: Some(d),
                                                        loudness: None,
                                                    });
                                                }
                                            }
                                        }
                                    } else if name == "time-pos" {
                                        if let Some(pos) = json["data"].as_f64().filter(|&v| v >= 0.0 && v.is_finite()) {
                                            if pending_loads == 0 {
                                                current_pos_secs = pos;
                                            }
                                            if pending_loads == 0
                                                && !is_paused
                                                && !active_fade.as_ref().is_some_and(|f| f.is_out)
                                                && last_pos_emit.elapsed() >= Duration::from_millis(240)
                                            {
                                                last_pos_emit = Instant::now();
                                                if let Some(tid) = current_track_id.clone() {
                                                    let _ = event_tx.send(PlayerBackendEvent::Position {
                                                        track_id: tid,
                                                        position_secs: pos,
                                                    });
                                                }
                                            }
                                        }
                                    }
                                }
                                "file-loaded" => {
                                    if pending_loads == 0 {
                                        if let Some(tid) = current_track_id.clone() {
                                            let _ = event_tx.send(PlayerBackendEvent::Started {
                                                track_id: tid,
                                                duration_secs: current_duration,
                                                loudness: None,
                                            });
                                        }
                                    }
                                }
                                "end-file" => {
                                    let reason = json["reason"].as_str().unwrap_or_default();
                                    // Ignore stale `end-file` events emitted while replacing with a newer track
                                    if pending_loads > 0 || reason == "stop" || reason == "redirect" {
                                        continue;
                                    }
                                    if let Some(tid) = current_track_id.clone() {
                                        if reason == "eof" {
                                            current_track_id = None;
                                            active_fade = None;
                                            let _ = event_tx.send(PlayerBackendEvent::Finished { track_id: tid });
                                        } else if reason == "error" {
                                            current_track_id = None;
                                            active_fade = None;
                                            let _ = event_tx.send(PlayerBackendEvent::Error {
                                                track_id: tid,
                                                message: "mpv 解码/播放此曲目出错".into(),
                                            });
                                        }
                                    }
                                }
                                _ => {}
                            }
                        }
                    }
                    Ok(None) | Err(_) => {
                        if let Some(tid) = current_track_id.take() {
                            let _ = event_tx.send(PlayerBackendEvent::Error {
                                track_id: tid,
                                message: "外部 mpv 进程异常退出，请检查 mpv 路径或参数".into(),
                            });
                        }
                        break;
                    }
                }
            }
        }
    }

    if let Some(mut c) = child.lock().take() {
        let _ = c.kill();
        let _ = c.wait();
    }
    #[cfg(not(windows))]
    {
        let _ = std::fs::remove_file(&ipc_addr);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_valid_mpv_loudnorm_filter() {
        let cfg = LoudnessConfig {
            enabled: true,
            target_lufs: -14.0,
            min_gain_db: -12.0,
            max_gain_db: 6.0,
        };
        assert_eq!(
            build_mpv_loudnorm_filter(&cfg),
            "lavfi=[loudnorm=I=-14.0:TP=-1.5:LRA=11]"
        );
    }
}
