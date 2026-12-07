//! Zero-injection Windows fallback collector for Kuwo Music (`kwmusic.exe` / `KuwoMusic.exe`).
//!
//! Kuwo Music PC (e.g. v9.6.x) does NOT publish a Windows WinRT GSMTC session, so it is invisible
//! to standard SMTC listeners. However, it exposes two completely read-only, official OS signals:
//! 1. Its main window caption transitions from `"酷我音乐"` (idle) to `"{title}-{artist}-酷我音乐 "`
//!    (even while minimized to taskbar or tray).
//! 2. Standard Windows Core Audio (`IAudioSessionManager2` + `IAudioMeterInformation`) reports in
//!    real time whether any `kwmusic.exe` audio session is actively streaming sound vs paused.
//!
//! Combining these two official OS APIs with a local monotonic clock gives Kuwo Music full stage
//! takeover, automatic 5D karaoke lyrics & album cover enrichment, isolated WASAPI Process
//! Loopback FFT spectrum, and seamless BGM auto-ducking / auto-resume.

/// Pure parser for Kuwo Music desktop main window titles such as
/// `"最最牵挂的人-艺凌-酷我音乐 "` or `"一生惦念的人(对唱版)-烟嗓船长&嘉禾望-酷我音乐"`.
///
/// Returns `Some((title, artist))` when a track is loaded, or `None` when idle (`"酷我音乐"`).
pub fn parse_kuwo_window_title(window_title: &str) -> Option<(String, String)> {
    let trimmed = window_title.trim();
    if trimmed.is_empty() || trimmed == "酷我音乐" {
        return None;
    }
    let body = [" - 酷我音乐", "-酷我音乐", " — 酷我音乐", "—酷我音乐", " – 酷我音乐"]
        .iter()
        .find_map(|suffix| trimmed.strip_suffix(suffix))
        .map(str::trim)
        .filter(|s| !s.is_empty())?;

    // Prefer `" - "` separator if present, otherwise split on the last `"-"` because Kuwo formats
    // song captions as `"{title}-{artist}-酷我音乐"` and song titles may themselves contain hyphens.
    if let Some((t, a)) = body.rsplit_once(" - ") {
        let title = t.trim();
        let artist = a.trim();
        if !title.is_empty() {
            return Some((title.to_string(), artist.to_string()));
        }
    }
    if let Some((t, a)) = body.rsplit_once('-') {
        let title = t.trim();
        let artist = a.trim();
        if !title.is_empty() {
            return Some((title.to_string(), artist.to_string()));
        }
    }
    Some((body.to_string(), String::new()))
}

#[cfg(target_os = "windows")]
mod imp {
    use super::parse_kuwo_window_title;
    use crate::model::CapturePhase;
    use crate::winmem::{enum_windows_for_pid, find_processes_by_names, find_root_pid_by_names};
    use std::collections::HashSet;
    use std::time::{Duration, Instant};
    use windows::core::Interface;
    use windows::Win32::Media::Audio::Endpoints::IAudioMeterInformation;
    use windows::Win32::Media::Audio::{
        eRender, AudioSessionStateActive, IAudioSessionControl2, IAudioSessionManager2,
        IMMDeviceEnumerator, MMDeviceEnumerator, DEVICE_STATE_ACTIVE,
    };
    use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_ALL};

    const KUWO_UI_EXES: &[&str] = &["kwmusic.exe", "KuwoMusic.exe"];
    /// Kuwo Music PC plays audio via its child `KwService.exe` process while `kwmusic.exe` owns the UI!
    const KUWO_AUDIO_EXES: &[&str] = &["kwmusic.exe", "KuwoMusic.exe", "KwService.exe"];
    /// Minimum audio peak threshold (0.0..=1.0) treated as active playback rather than digital silence.
    const AUDIO_PEAK_THRESHOLD: f32 = 0.00025;
    /// Hold `Playing` across brief quiet intros/interludes so lyrics & ducking never stutter.
    const ACTIVE_SILENCE_HOLD: Duration = Duration::from_millis(1600);
    /// Throttle process enumeration when Kuwo is not running at all.
    const ABSENT_RECHECK_INTERVAL: Duration = Duration::from_secs(2);

    #[derive(Debug, Clone)]
    pub struct KuwoFallbackSample {
        pub title: String,
        pub artist: String,
        pub phase: CapturePhase,
        pub position_secs: f64,
        pub audio_pid: u32,
    }

    pub struct KuwoFallbackReader {
        absent_checked_at: Option<Instant>,
        last_audio_peak_at: Option<Instant>,
        track_key: String,
        local_pos_secs: f64,
        last_tick: Option<Instant>,
        was_playing: bool,
    }

    impl Default for KuwoFallbackReader {
        fn default() -> Self {
            Self::new()
        }
    }

    impl KuwoFallbackReader {
        pub fn new() -> Self {
            Self {
                absent_checked_at: None,
                last_audio_peak_at: None,
                track_key: String::new(),
                local_pos_secs: 0.0,
                last_tick: None,
                was_playing: false,
            }
        }

        pub fn reset(&mut self) {
            self.absent_checked_at = None;
            self.last_audio_peak_at = None;
            self.track_key.clear();
            self.local_pos_secs = 0.0;
            self.last_tick = None;
            self.was_playing = false;
        }

        /// Poll running Kuwo Music process window title + Core Audio session activity.
        /// Assumes COM has already been initialized on the calling thread.
        pub fn sample(&mut self) -> Option<KuwoFallbackSample> {
            let now = Instant::now();
            if self
                .absent_checked_at
                .is_some_and(|t| now.duration_since(t) < ABSENT_RECHECK_INTERVAL)
            {
                return None;
            }

            let ui_procs = find_processes_by_names(KUWO_UI_EXES);
            if ui_procs.is_empty() {
                self.reset();
                self.absent_checked_at = Some(now);
                return None;
            }
            self.absent_checked_at = None;

            let audio_procs = find_processes_by_names(KUWO_AUDIO_EXES);
            let pid_set: HashSet<u32> = audio_procs.iter().map(|p| p.pid).collect();
            // Prefer `kwmusic.exe` root PID so WASAPI Process Loopback captures the entire process
            // tree (including its child `KwService.exe` even across audio worker restarts!).
            let root_pid = find_root_pid_by_names(KUWO_UI_EXES).unwrap_or(ui_procs[0].pid);

            // Inspect all top-level windows owned by Kuwo UI PIDs (works even when minimized!)
            let mut parsed_track: Option<(String, String)> = None;
            for proc_entry in &ui_procs {
                for w in enum_windows_for_pid(proc_entry.pid) {
                    if w.is_child || w.title.trim().is_empty() {
                        continue;
                    }
                    if let Some(pair) = parse_kuwo_window_title(&w.title) {
                        parsed_track = Some(pair);
                        break;
                    }
                }
                if parsed_track.is_some() {
                    break;
                }
            }

            let (title, artist) = match parsed_track {
                Some(pair) => pair,
                None => {
                    self.track_key.clear();
                    self.local_pos_secs = 0.0;
                    self.last_tick = None;
                    self.last_audio_peak_at = None;
                    self.was_playing = false;
                    return None;
                }
            };

            let peak_now = is_any_pid_streaming_audio(&pid_set);
            if peak_now {
                self.last_audio_peak_at = Some(now);
            }
            let is_playing = peak_now
                || self
                    .last_audio_peak_at
                    .is_some_and(|t| now.duration_since(t) < ACTIVE_SILENCE_HOLD);

            let key = format!("{title}|{artist}");
            if self.track_key != key {
                self.track_key = key;
                self.local_pos_secs = 0.0;
                self.last_tick = Some(now);
                self.was_playing = is_playing;
            } else {
                if is_playing && self.was_playing {
                    if let Some(prev) = self.last_tick {
                        let dt = now.duration_since(prev).as_secs_f64().clamp(0.0, 2.0);
                        self.local_pos_secs += dt;
                    }
                }
                self.last_tick = Some(now);
                self.was_playing = is_playing;
            }

            // Do not emit an idle/never-played leftover paused caption unless Kuwo has actually
            // streamed audio at least once or is actively playing right now.
            if !is_playing && self.last_audio_peak_at.is_none() {
                return None;
            }

            Some(KuwoFallbackSample {
                title,
                artist,
                phase: if is_playing {
                    CapturePhase::Playing
                } else {
                    CapturePhase::Paused
                },
                position_secs: self.local_pos_secs,
                audio_pid: root_pid,
            })
        }
    }

    fn is_any_pid_streaming_audio(pids: &HashSet<u32>) -> bool {
        unsafe {
            let Ok(enumerator): windows::core::Result<IMMDeviceEnumerator> =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
            else {
                return false;
            };
            // Enumerate ALL active render endpoints (essential for virtual multi-channel audio
            // mixers like SteelSeries Sonar Gaming/Media, VB-Cable, VoiceMeeter, etc.!).
            let Ok(collection) = enumerator.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE) else {
                return false;
            };
            let Ok(dev_count) = collection.GetCount() else {
                return false;
            };
            for d in 0..dev_count {
                let Ok(device) = collection.Item(d) else {
                    continue;
                };
                let Ok(mgr) = device.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) else {
                    continue;
                };
                let Ok(sessions) = mgr.GetSessionEnumerator() else {
                    continue;
                };
                let Ok(count) = sessions.GetCount() else {
                    continue;
                };
                for i in 0..count {
                    let Ok(ctrl) = sessions.GetSession(i) else {
                        continue;
                    };
                    let Ok(ctrl2) = ctrl.cast::<IAudioSessionControl2>() else {
                        continue;
                    };
                    let Ok(spid) = ctrl2.GetProcessId() else {
                        continue;
                    };
                    if !pids.contains(&spid) {
                        continue;
                    }
                    if ctrl.GetState().ok() != Some(AudioSessionStateActive) {
                        continue;
                    }
                    if let Ok(meter) = ctrl.cast::<IAudioMeterInformation>() {
                        if let Ok(peak) = meter.GetPeakValue() {
                            if peak > AUDIO_PEAK_THRESHOLD {
                                return true;
                            }
                        }
                    }
                }
            }
            false
        }
    }
}

#[cfg(target_os = "windows")]
pub use imp::KuwoFallbackReader;

#[cfg(test)]
mod tests {
    use super::parse_kuwo_window_title;

    #[test]
    fn parses_kuwo_window_titles_cleanly() {
        assert_eq!(parse_kuwo_window_title("酷我音乐"), None);
        assert_eq!(parse_kuwo_window_title("   "), None);
        assert_eq!(
            parse_kuwo_window_title("最最牵挂的人-艺凌-酷我音乐 "),
            Some(("最最牵挂的人".into(), "艺凌".into()))
        );
        assert_eq!(
            parse_kuwo_window_title("一生惦念的人(对唱版)-烟嗓船长&嘉禾望-酷我音乐"),
            Some(("一生惦念的人(对唱版)".into(), "烟嗓船长&嘉禾望".into()))
        );
        assert_eq!(
            parse_kuwo_window_title("A-B-C - Artist Name - 酷我音乐"),
            Some(("A-B-C".into(), "Artist Name".into()))
        );
        assert_eq!(
            parse_kuwo_window_title("纯音乐-酷我音乐"),
            Some(("纯音乐".into(), String::new()))
        );
    }
}
