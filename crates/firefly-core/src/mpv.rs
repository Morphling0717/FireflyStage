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
    },
    Pause,
    Resume,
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

    pub fn play_file(&self, track_id: String, path: PathBuf, volume: f32, loudness: LoudnessConfig) {
        let _ = self.cmd_tx.send(MpvCommand::PlayFile {
            track_id,
            path,
            volume,
            loudness,
        });
    }

    pub fn pause(&self) {
        let _ = self.cmd_tx.send(MpvCommand::Pause);
    }

    pub fn resume(&self) {
        let _ = self.cmd_tx.send(MpvCommand::Resume);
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

async fn mpv_ipc_loop(
    ipc_addr: String,
    mut cmd_rx: tokio_mpsc::UnboundedReceiver<MpvCommand>,
    event_tx: tokio_mpsc::UnboundedSender<PlayerBackendEvent>,
    child: Arc<Mutex<Option<Child>>>,
) {
    let stream = match connect_ipc(&ipc_addr).await {
        Ok(s) => s,
        Err(err) => {
            tracing::error!(%err, "Failed to establish mpv IPC connection");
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

    loop {
        tokio::select! {
            cmd = cmd_rx.recv() => {
                match cmd {
                    Some(MpvCommand::PlayFile { track_id, path, volume, loudness }) => {
                        current_track_id = Some(track_id);
                        current_duration = None;
                        let af = if loudness.enabled {
                            build_mpv_loudnorm_filter(&loudness)
                        } else {
                            String::new()
                        };
                        let _ = send_ipc_json(&mut writer, serde_json::json!({
                            "command": ["set_property", "af", af]
                        })).await;
                        let _ = send_ipc_json(&mut writer, serde_json::json!({
                            "command": ["set_property", "volume", (volume * 100.0).clamp(0.0, 150.0)]
                        })).await;
                        let _ = send_ipc_json(&mut writer, serde_json::json!({
                            "command": ["set_property", "pause", false]
                        })).await;
                        let _ = send_ipc_json(&mut writer, serde_json::json!({
                            "command": ["loadfile", path.to_string_lossy(), "replace"]
                        })).await;
                    }
                    Some(MpvCommand::Pause) => {
                        let _ = send_ipc_json(&mut writer, serde_json::json!({
                            "command": ["set_property", "pause", true]
                        })).await;
                    }
                    Some(MpvCommand::Resume) => {
                        let _ = send_ipc_json(&mut writer, serde_json::json!({
                            "command": ["set_property", "pause", false]
                        })).await;
                    }
                    Some(MpvCommand::Stop) => {
                        current_track_id = None;
                        let _ = send_ipc_json(&mut writer, serde_json::json!({
                            "command": ["stop"]
                        })).await;
                    }
                    Some(MpvCommand::SetVolume(vol)) => {
                        let _ = send_ipc_json(&mut writer, serde_json::json!({
                            "command": ["set_property", "volume", (vol * 100.0).clamp(0.0, 150.0)]
                        })).await;
                    }
                    Some(MpvCommand::Seek(pos)) => {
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
                        let af = if loudness.enabled {
                            build_mpv_loudnorm_filter(&loudness)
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
                                "property-change" => {
                                    let name = json["name"].as_str().unwrap_or_default();
                                    if name == "duration" {
                                        if let Some(d) = json["data"].as_f64().filter(|&v| v > 0.0) {
                                            current_duration = Some(d);
                                            if let Some(tid) = current_track_id.clone() {
                                                let _ = event_tx.send(PlayerBackendEvent::Started {
                                                    track_id: tid,
                                                    duration_secs: Some(d),
                                                    loudness: None,
                                                });
                                            }
                                        }
                                    } else if name == "time-pos" {
                                        if let Some(pos) = json["data"].as_f64().filter(|&v| v >= 0.0) {
                                            if last_pos_emit.elapsed() >= Duration::from_millis(240) {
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
                                    if let Some(tid) = current_track_id.clone() {
                                        let _ = event_tx.send(PlayerBackendEvent::Started {
                                            track_id: tid,
                                            duration_secs: current_duration,
                                            loudness: None,
                                        });
                                    }
                                }
                                "end-file" => {
                                    let reason = json["reason"].as_str().unwrap_or_default();
                                    if let Some(tid) = current_track_id.clone() {
                                        if reason == "eof" {
                                            current_track_id = None;
                                            let _ = event_tx.send(PlayerBackendEvent::Finished { track_id: tid });
                                        } else if reason == "error" {
                                            current_track_id = None;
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
                    Ok(None) | Err(_) => break,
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
