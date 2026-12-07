//! WinRT Global System Media Transport Controls (GSMTC) universal external player collector.
//!
//! Captures all active Windows media players (Apple Music, QQ Music, NetEase, Kugou, SodaMusic,
//! Spotify, foobar2000, PotPlayer, VLC, optional browsers) with:
//! - Independent multi-session reporting into `StageRouter` (preventing cross-player hijacks on pause!)
//! - Automatic self-loopback & WeSing filtering
//! - Real audio-owning process tree PID resolution (e.g. Apple Music -> `AMPLibraryAgent.exe`),
//!   cached 2s per player to avoid redundant `Toolhelp32` process snapshots
//! - Asynchronous album art retry (up to 6 attempts over 3s) & send-once thumbnail delivery
//! - Local monotonic wall-clock anchor fallback when `LastUpdatedTime` is missing/zero/stale
//! - Empty-title transition debounce (~750ms) & automatic `SessionManager` recovery on RPC disconnect

use crate::model::{
    CaptureEvent, CapturePermissionState, CapturePhase, CaptureRuntimeSettings,
    CaptureSourceKind, CaptureSourceStatus,
};
use parking_lot::RwLock;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use tokio::sync::mpsc;

pub const GSMTC_STATUS_ID: &str = "gsmtc";
pub const GSMTC_STATUS_LABEL: &str = "外部播放器 (GSMTC)";

#[cfg(target_os = "windows")]
mod imp {
    use super::*;
    use crate::gsmtc_mapper::{
        extrapolate_gsmtc_position, is_web_page_title, map_aumid_to_player, should_ignore_aumid,
        MappedExternalPlayer,
    };
    use crate::model::{fnv1a_64, CapturedMediaFrame};
    use crate::players::kuwo_fallback::KuwoFallbackReader;
    use crate::players::netease_clock::NetEaseClockReader;
    use crate::winmem::find_root_pid_by_names;
    use std::collections::{HashMap, HashSet};
    use std::sync::atomic::Ordering;
    use std::time::{Duration, Instant};
    use windows::Media::Control::{
        GlobalSystemMediaTransportControlsSession,
        GlobalSystemMediaTransportControlsSessionManager,
        GlobalSystemMediaTransportControlsSessionMediaProperties,
        GlobalSystemMediaTransportControlsSessionPlaybackStatus,
    };
    use windows::Storage::Streams::{Buffer, DataReader, InputStreamOptions};
    use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};

    /// Windows FILETIME epoch (`1601-01-01`) to Unix epoch (`1970-01-01`) offset in 100ns ticks.
    const FILETIME_UNIX_DIFF_100NS: i64 = 116_444_736_000_000_000;
    const MAX_THUMBNAIL_BYTES: usize = 1024 * 1024;
    const MAX_THUMB_RETRIES: u8 = 6;
    const EMPTY_TITLE_DEBOUNCE_TICKS: u8 = 3;

    struct TrackedGsmtcSession {
        label: String,
        cached_pid: Option<u32>,
        pid_checked_at: Option<Instant>,
        thumb_key: String,
        thumb_sent: bool,
        thumb_retries: u8,
        prev_track_thumb_hash: u64,
        last_sent_thumb_hash: u64,
        // Local monotonic timeline anchor when `LastUpdatedTime` is zero/missing/stale or not updated on pause/resume
        anchor_track_key: String,
        last_raw_pos: f64,
        last_tl_updated_ms: Option<i64>,
        tl_frozen_by_pause: bool,
        local_anchor_pos: f64,
        local_anchor_ms: i64,
        was_playing: bool,
        empty_title_streak: u8,
        last_phase: CapturePhase,
        last_active_at: Option<Instant>,
        last_title: String,
        last_artist: String,
    }

    struct StatusPick {
        is_playing: bool,
        is_os_current: bool,
        last_active_at: Option<Instant>,
        sid: String,
        label: String,
        phase: CapturePhase,
        title: String,
        artist: String,
        audio_pid: Option<u32>,
    }

    struct CandidateSession {
        session: GlobalSystemMediaTransportControlsSession,
        mapped: MappedExternalPlayer,
        phase: CapturePhase,
        is_os_current: bool,
        media_props: Option<GlobalSystemMediaTransportControlsSessionMediaProperties>,
        title: String,
        artist: String,
        album: String,
    }

    pub fn spawn_gsmtc_collector(
        tx: mpsc::UnboundedSender<CaptureEvent>,
        settings: Arc<RwLock<CaptureRuntimeSettings>>,
        shutdown: Arc<AtomicBool>,
    ) -> std::thread::JoinHandle<()> {
        std::thread::Builder::new()
            .name("firefly-capture-gsmtc".into())
            .spawn(move || collector_loop(tx, settings, shutdown))
            .expect("spawn firefly-capture-gsmtc thread")
    }

    fn clear_all_tracked(
        tx: &mpsc::UnboundedSender<CaptureEvent>,
        tracked: &mut HashMap<String, TrackedGsmtcSession>,
    ) {
        for (sid, st) in tracked.drain() {
            let _ = tx.send(CaptureEvent::Frame(CapturedMediaFrame::idle(
                CaptureSourceKind::Gsmtc,
                sid,
                st.label,
            )));
        }
    }

    fn collector_loop(
        tx: mpsc::UnboundedSender<CaptureEvent>,
        settings: Arc<RwLock<CaptureRuntimeSettings>>,
        shutdown: Arc<AtomicBool>,
    ) {
        let com_inited = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).is_ok() };

        let mut last_status: Option<CaptureSourceStatus> = None;
        let mut tracked: HashMap<String, TrackedGsmtcSession> = HashMap::new();
        let mut manager: Option<GlobalSystemMediaTransportControlsSessionManager> = None;
        let mut netease_clock = NetEaseClockReader::new();
        let mut kuwo_fallback = KuwoFallbackReader::new();

        while !shutdown.load(Ordering::Acquire) {
            let cfg = settings.read().clone();
            if !cfg.enabled || !cfg.gsmtc_enabled {
                clear_all_tracked(&tx, &mut tracked);
                netease_clock.reset();
                kuwo_fallback.reset();
                emit_status_if_changed(
                    &tx,
                    &mut last_status,
                    CaptureSourceStatus {
                        kind: CaptureSourceKind::Gsmtc,
                        id: GSMTC_STATUS_ID.into(),
                        label: GSMTC_STATUS_LABEL.into(),
                        enabled: false,
                        phase: CapturePhase::Idle,
                        permission: CapturePermissionState::Ok,
                        active_title: None,
                        active_artist: None,
                        audio_pid: None,
                        message: Some("已关闭外部播放器采集".into()),
                    },
                );
                std::thread::sleep(Duration::from_millis(700));
                continue;
            }

            if manager.is_none() {
                match GlobalSystemMediaTransportControlsSessionManager::RequestAsync()
                    .and_then(|op| op.get())
                {
                    Ok(m) => manager = Some(m),
                    Err(err) => {
                        tracing::debug!(?err, "Waiting for WinRT GSMTC SessionManager");
                        emit_status_if_changed(
                            &tx,
                            &mut last_status,
                            CaptureSourceStatus {
                                kind: CaptureSourceKind::Gsmtc,
                                id: GSMTC_STATUS_ID.into(),
                                label: GSMTC_STATUS_LABEL.into(),
                                enabled: true,
                                phase: CapturePhase::Idle,
                                permission: CapturePermissionState::Ok,
                                active_title: None,
                                active_artist: None,
                                audio_pid: None,
                                message: Some("等待 Windows 媒体会话服务就绪".into()),
                            },
                        );
                        std::thread::sleep(Duration::from_millis(1500));
                        continue;
                    }
                }
            }

            let Some(mgr) = manager.as_ref() else {
                std::thread::sleep(Duration::from_millis(1000));
                continue;
            };

            let sessions = match mgr.GetSessions() {
                Ok(s) => s,
                Err(err) => {
                    // Explorer / Windows Audio service restarted -> invalidate manager and re-acquire!
                    tracing::warn!(?err, "GSMTC GetSessions RPC failed; resetting SessionManager");
                    manager = None;
                    clear_all_tracked(&tx, &mut tracked);
                    netease_clock.reset();
                    std::thread::sleep(Duration::from_millis(1000));
                    continue;
                }
            };

            let current_aumid = mgr
                .GetCurrentSession()
                .ok()
                .and_then(|s| s.SourceAppUserModelId().ok())
                .map(|s| s.to_string());

            let count = sessions.Size().unwrap_or(0);
            let now_ms = chrono::Utc::now().timestamp_millis();
            let now_inst = Instant::now();
            let mut seen_ids: HashSet<String> = HashSet::new();

            // Deduplicate colliding GSMTC sessions sharing the same `source_id` (e.g. dual VLC/
            // PotPlayer windows or multi-profile browsers) BEFORE tracking/emitting, preferring
            // `(is_playing, is_os_current, !title.is_empty())` so they never thrash or spam 8 req/s!
            let mut deduped: HashMap<String, CandidateSession> = HashMap::new();
            for i in 0..count {
                let Ok(session) = sessions.GetAt(i) else {
                    continue;
                };
                let aumid = session
                    .SourceAppUserModelId()
                    .map(|s| s.to_string())
                    .unwrap_or_default();
                if aumid.is_empty()
                    || should_ignore_aumid(&aumid, cfg.gsmtc_ignore_browsers, &cfg.gsmtc_ignored_apps)
                {
                    continue;
                }

                let playback_status = session
                    .GetPlaybackInfo()
                    .ok()
                    .and_then(|pi| pi.PlaybackStatus().ok());
                let phase = match playback_status {
                    Some(GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing) => {
                        CapturePhase::Playing
                    }
                    Some(GlobalSystemMediaTransportControlsSessionPlaybackStatus::Paused) => {
                        CapturePhase::Paused
                    }
                    _ => continue,
                };

                let mapped = map_aumid_to_player(&aumid);
                let sid = mapped.source_id.clone();

                let media_props = session
                    .TryGetMediaPropertiesAsync()
                    .ok()
                    .and_then(|op| op.get().ok());
                let (title, artist, album) = match media_props.as_ref() {
                    Some(props) => (
                        props
                            .Title()
                            .map(|s| s.to_string())
                            .unwrap_or_default()
                            .trim()
                            .to_string(),
                        props
                            .Artist()
                            .map(|s| s.to_string())
                            .unwrap_or_default()
                            .trim()
                            .to_string(),
                        props
                            .AlbumTitle()
                            .map(|s| s.to_string())
                            .unwrap_or_default()
                            .trim()
                            .to_string(),
                    ),
                    None => (String::new(), String::new(), String::new()),
                };

                // Only apply webpage title heuristics to browsers or unmapped apps (never filter
                // local files named `*_bilibili.mp4` played in PotPlayer/VLC!).
                if cfg.gsmtc_ignore_browsers
                    && (mapped.is_browser || mapped.audio_exes.is_empty())
                    && is_web_page_title(&title, &artist)
                {
                    continue;
                }

                let is_os_current = current_aumid
                    .as_deref()
                    .is_some_and(|c| c.eq_ignore_ascii_case(&aumid));
                let cand_rank = (
                    phase == CapturePhase::Playing,
                    is_os_current,
                    !title.is_empty(),
                );
                let replace = deduped.get(&sid).is_none_or(|prev| {
                    let prev_rank = (
                        prev.phase == CapturePhase::Playing,
                        prev.is_os_current,
                        !prev.title.is_empty(),
                    );
                    cand_rank > prev_rank
                });
                if replace {
                    deduped.insert(
                        sid,
                        CandidateSession {
                            session,
                            mapped,
                            phase,
                            is_os_current,
                            media_props,
                            title,
                            artist,
                            album,
                        },
                    );
                }
            }

            // Best session for the concise GSMTC collector status badge in dashboard
            let mut status_pick: Option<StatusPick> = None;

            for (sid, cand) in deduped {
                let CandidateSession {
                    session,
                    mapped,
                    phase,
                    is_os_current,
                    media_props,
                    title,
                    artist,
                    album,
                } = cand;

                if title.is_empty() {
                    // Debounce transient empty titles during song transitions (~750ms)
                    if let Some(existing) = tracked.get_mut(&sid) {
                        existing.empty_title_streak = existing.empty_title_streak.saturating_add(1);
                        if existing.empty_title_streak < EMPTY_TITLE_DEBOUNCE_TICKS {
                            seen_ids.insert(sid);
                        }
                    }
                    continue;
                }

                seen_ids.insert(sid.clone());
                let entry = tracked.entry(sid.clone()).or_insert_with(|| TrackedGsmtcSession {
                    label: mapped.label.clone(),
                    cached_pid: None,
                    pid_checked_at: None,
                    thumb_key: String::new(),
                    thumb_sent: false,
                    thumb_retries: 0,
                    prev_track_thumb_hash: 0,
                    last_sent_thumb_hash: 0,
                    anchor_track_key: String::new(),
                    last_raw_pos: 0.0,
                    last_tl_updated_ms: None,
                    tl_frozen_by_pause: false,
                    local_anchor_pos: 0.0,
                    local_anchor_ms: now_ms,
                    was_playing: false,
                    empty_title_streak: 0,
                    last_phase: phase,
                    last_active_at: (phase == CapturePhase::Playing).then_some(now_inst),
                    last_title: String::new(),
                    last_artist: String::new(),
                });
                entry.label = mapped.label.clone();
                entry.empty_title_streak = 0;
                if phase == CapturePhase::Playing {
                    entry.last_active_at = Some(now_inst);
                }

                // Cache audio root PID per player and refresh strictly every 2s (even when `None`,
                // preventing 4Hz Toolhelp32 snapshot spam for unmapped/Win10 Store players!)
                if entry
                    .pid_checked_at
                    .is_none_or(|t| t.elapsed() >= Duration::from_secs(2))
                {
                    let exe_refs: Vec<&str> = mapped.audio_exes.iter().map(|s| s.as_str()).collect();
                    entry.cached_pid = find_root_pid_by_names(&exe_refs);
                    entry.pid_checked_at = Some(now_inst);
                }
                let mut audio_pid = entry.cached_pid;

                // Retry thumbnail load on async album-art delay & detect stale previous-song covers
                // (Spotify / Apple Music / NetEase often update Title 200-500ms before swapping Thumbnail!)
                let thumb_key = format!("{sid}|{title}|{artist}");
                if entry.thumb_key != thumb_key {
                    entry.thumb_key = thumb_key;
                    entry.prev_track_thumb_hash = entry.last_sent_thumb_hash;
                    entry.last_sent_thumb_hash = 0;
                    entry.thumb_sent = false;
                    entry.thumb_retries = 0;
                }
                let mut outgoing_thumb: Option<(String, Vec<u8>)> = None;
                if !entry.thumb_sent && entry.thumb_retries < MAX_THUMB_RETRIES {
                    entry.thumb_retries = entry.thumb_retries.saturating_add(1);
                    if let Some((mime, bytes)) = media_props
                        .and_then(|props| props.Thumbnail().ok())
                        .and_then(read_thumbnail_bytes)
                    {
                        let h = fnv1a_64(&bytes);
                        let matches_prev_track =
                            entry.prev_track_thumb_hash != 0 && h == entry.prev_track_thumb_hash;
                        if matches_prev_track {
                            // Emit once (so same-album tracks aren't blank), but keep polling up to
                            // MAX_THUMB_RETRIES in case the player swaps to the real new cover!
                            if entry.last_sent_thumb_hash != h {
                                entry.last_sent_thumb_hash = h;
                                outgoing_thumb = Some((mime, bytes));
                            }
                        } else {
                            entry.last_sent_thumb_hash = h;
                            entry.thumb_sent = true;
                            outgoing_thumb = Some((mime, bytes));
                        }
                    }
                }

                // Re-sample wall clock AFTER blocking WinRT/thumbnail/PID I/O so blocking I/O
                // duration is never converted into phantom forward lyric drift!
                let mut sample_ms = chrono::Utc::now().timestamp_millis();
                let mut effective_phase = phase;

                // Read TimelineProperties with StartTime offset + local monotonic anchor fallback!
                let (duration_secs, position_secs) = match session.GetTimelineProperties() {
                    Ok(tl) => {
                        let start_ticks = tl.StartTime().map(|t| t.Duration).unwrap_or(0).max(0);
                        let end_ticks = tl.EndTime().map(|t| t.Duration).unwrap_or(0).max(0);
                        let pos_ticks = tl.Position().map(|t| t.Duration).unwrap_or(0).max(0);
                        let dur = (end_ticks.saturating_sub(start_ticks).max(0) as f64) / 10_000_000.0;
                        let raw_pos = (pos_ticks.saturating_sub(start_ticks).max(0) as f64) / 10_000_000.0;

                        let track_sig = format!("{title}|{artist}");
                        let mut is_playing = phase == CapturePhase::Playing;

                        let has_real_timeline = dur > 0.0 || raw_pos > 0.0;
                        let netease_sample = if !has_real_timeline && sid == "gsmtc:netease" {
                            netease_clock.sample(audio_pid)
                        } else {
                            None
                        };
                        if sid == "gsmtc:netease" {
                            if let Some(verified_pid) = netease_clock.active_pid() {
                                audio_pid = Some(verified_pid);
                            }
                        }
                        // Re-sample again after potential `netease_clock` PE64 / ReadProcessMemory work
                        sample_ms = chrono::Utc::now().timestamp_millis();

                        let updated_unix_ms = has_real_timeline
                            .then(|| {
                                tl.LastUpdatedTime().ok().and_then(|dt| {
                                    let diff = dt.UniversalTime.checked_sub(FILETIME_UNIX_DIFF_100NS)?;
                                    let ms = diff / 10_000;
                                    let delta = sample_ms.saturating_sub(ms);
                                    (-5_000..=6 * 3600 * 1000).contains(&delta).then_some(ms)
                                })
                            })
                            .flatten();

                        if let Some(nc) = netease_sample {
                            is_playing = nc.is_playing;
                            effective_phase = if nc.is_playing {
                                CapturePhase::Playing
                            } else {
                                CapturePhase::Paused
                            };
                            // Keep `last_raw_pos = raw_pos` (0.0) so any transient 1-tick stream
                            // rebuild doesn't trip `raw_moved` and snap `local_anchor_pos` back to 0!
                            entry.anchor_track_key = track_sig;
                            entry.last_raw_pos = raw_pos;
                            entry.last_tl_updated_ms = None;
                            entry.tl_frozen_by_pause = false;
                            entry.local_anchor_pos = nc.position_secs;
                            entry.local_anchor_ms = sample_ms;
                            entry.was_playing = is_playing;
                            (nc.duration_secs, nc.position_secs)
                        } else {
                            let max_d = if dur > 0.0 && dur.is_finite() { dur } else { 86_400.0 };
                            let track_changed = entry.anchor_track_key != track_sig;
                            let raw_moved = (raw_pos - entry.last_raw_pos).abs() > 0.05;
                            let tl_time_changed = updated_unix_ms != entry.last_tl_updated_ms;
                            let tl_refreshed = track_changed || raw_moved || tl_time_changed;

                            if track_changed {
                                entry.tl_frozen_by_pause = false;
                            }
                            if let Some(upd_ms) = updated_unix_ms {
                                // Many players (QQMusic / Kugou / Kuwo / Soda / Spotify) either do NOT
                                // refresh `TimelineProperties` on Pause/Resume, OR update `LastUpdatedTime`
                                // on Pause but NOT on Resume. Always freeze `tl_frozen_by_pause = true`
                                // whenever paused so resuming without a fresh timeline update can NEVER
                                // add the entire pause duration onto `raw_pos`!
                                if !is_playing {
                                    if tl_refreshed {
                                        entry.local_anchor_pos = raw_pos.clamp(0.0, max_d);
                                        entry.local_anchor_ms = sample_ms;
                                    } else if entry.was_playing {
                                        let elapsed = (sample_ms
                                            .saturating_sub(entry.local_anchor_ms)
                                            .max(0) as f64)
                                            / 1000.0;
                                        entry.local_anchor_pos =
                                            (entry.local_anchor_pos + elapsed).clamp(0.0, max_d);
                                        entry.local_anchor_ms = sample_ms;
                                    }
                                    entry.tl_frozen_by_pause = true;
                                } else if tl_refreshed {
                                    entry.tl_frozen_by_pause = false;
                                } else if !entry.was_playing && entry.tl_frozen_by_pause {
                                    entry.local_anchor_ms = sample_ms;
                                }

                                entry.anchor_track_key = track_sig;
                                entry.last_raw_pos = raw_pos;
                                entry.last_tl_updated_ms = Some(upd_ms);
                                entry.was_playing = is_playing;

                                if !entry.tl_frozen_by_pause {
                                    let ext = extrapolate_gsmtc_position(
                                        raw_pos,
                                        dur,
                                        Some(upd_ms),
                                        sample_ms,
                                        is_playing,
                                    );
                                    entry.local_anchor_pos = ext;
                                    entry.local_anchor_ms = sample_ms;
                                    (dur, ext)
                                } else if is_playing {
                                    let elapsed = (sample_ms
                                        .saturating_sub(entry.local_anchor_ms)
                                        .max(0) as f64)
                                        / 1000.0;
                                    (dur, (entry.local_anchor_pos + elapsed).clamp(0.0, max_d))
                                } else {
                                    (dur, entry.local_anchor_pos.clamp(0.0, max_d))
                                }
                            } else {
                                // Player left LastUpdatedTime=0/stale -> maintain local monotonic wall clock!
                                entry.last_tl_updated_ms = None;
                                entry.tl_frozen_by_pause = false;
                                if track_changed || raw_moved {
                                    entry.anchor_track_key = track_sig;
                                    entry.last_raw_pos = raw_pos;
                                    entry.local_anchor_pos = raw_pos.clamp(0.0, max_d);
                                    entry.local_anchor_ms = sample_ms;
                                } else if !is_playing && entry.was_playing {
                                    // Freeze local anchor at the exact moment playback paused
                                    let elapsed = (sample_ms
                                        .saturating_sub(entry.local_anchor_ms)
                                        .max(0) as f64)
                                        / 1000.0;
                                    entry.local_anchor_pos =
                                        (entry.local_anchor_pos + elapsed).clamp(0.0, max_d);
                                    entry.local_anchor_ms = sample_ms;
                                } else if is_playing && !entry.was_playing {
                                    // Resumed from pause -> keep frozen position and restart wall clock
                                    entry.local_anchor_ms = sample_ms;
                                }
                                entry.was_playing = is_playing;
                                let live_pos = if is_playing {
                                    let elapsed = (sample_ms
                                        .saturating_sub(entry.local_anchor_ms)
                                        .max(0) as f64)
                                        / 1000.0;
                                    (entry.local_anchor_pos + elapsed).clamp(0.0, max_d)
                                } else {
                                    entry.local_anchor_pos.clamp(0.0, max_d)
                                };
                                (dur, live_pos)
                            }
                        }
                    }
                    Err(_) => (0.0, 0.0),
                };

                entry.last_phase = effective_phase;
                if effective_phase == CapturePhase::Playing {
                    entry.last_active_at = Some(now_inst);
                }
                entry.last_title = title.clone();
                entry.last_artist = artist.clone();

                let _ = tx.send(CaptureEvent::Frame(CapturedMediaFrame {
                    source_kind: CaptureSourceKind::Gsmtc,
                    source_id: sid.clone(),
                    source_label: mapped.label.clone(),
                    phase: effective_phase,
                    title: title.clone(),
                    artist: artist.clone(),
                    album: if album.is_empty() {
                        mapped.label.clone()
                    } else {
                        album
                    },
                    song_mid: None,
                    cover_url: None,
                    thumbnail_bytes: outgoing_thumb,
                    duration_secs,
                    position_secs,
                    sampled_at_ms: sample_ms,
                    audio_pid,
                    lyrics: Vec::new(),
                    has_native_lyrics: false,
                }));

                // Select primary status summary deterministically:
                // Playing > OS current session > most recently played > lexical source_id
                let is_playing = effective_phase == CapturePhase::Playing;
                let last_active_at = entry.last_active_at;
                let replace_status = match status_pick.as_ref() {
                    None => true,
                    Some(prev) => {
                        (is_playing, is_os_current, last_active_at, sid.as_str())
                            > (
                                prev.is_playing,
                                prev.is_os_current,
                                prev.last_active_at,
                                prev.sid.as_str(),
                            )
                    }
                };
                if replace_status {
                    status_pick = Some(StatusPick {
                        is_playing,
                        is_os_current,
                        last_active_at,
                        sid,
                        label: mapped.label,
                        phase: effective_phase,
                        title,
                        artist,
                        audio_pid,
                    });
                }
            }

            // Kuwo Music PC (`kwmusic.exe`) does not publish WinRT GSMTC; when no WinRT session
            // exists for `gsmtc:kuwo` and Kuwo is not ignored by user settings, fall back to our
            // zero-injection Windows Core Audio + window-caption reader!
            if !seen_ids.contains("gsmtc:kuwo")
                && !should_ignore_aumid(
                    "kwmusic.exe",
                    cfg.gsmtc_ignore_browsers,
                    &cfg.gsmtc_ignored_apps,
                )
            {
                if let Some(kuwo) = kuwo_fallback.sample() {
                    let kuwo_sample_ms = chrono::Utc::now().timestamp_millis();
                    let sid = "gsmtc:kuwo".to_string();
                    let label = "酷我音乐".to_string();
                    seen_ids.insert(sid.clone());
                    let entry = tracked.entry(sid.clone()).or_insert_with(|| TrackedGsmtcSession {
                        label: label.clone(),
                        cached_pid: Some(kuwo.audio_pid),
                        pid_checked_at: Some(now_inst),
                        thumb_key: String::new(),
                        thumb_sent: false,
                        thumb_retries: 0,
                        prev_track_thumb_hash: 0,
                        last_sent_thumb_hash: 0,
                        anchor_track_key: String::new(),
                        last_raw_pos: 0.0,
                        last_tl_updated_ms: None,
                        tl_frozen_by_pause: false,
                        local_anchor_pos: 0.0,
                        local_anchor_ms: now_ms,
                        was_playing: false,
                        empty_title_streak: 0,
                        last_phase: kuwo.phase,
                        last_active_at: (kuwo.phase == CapturePhase::Playing).then_some(now_inst),
                        last_title: String::new(),
                        last_artist: String::new(),
                    });
                    if kuwo.phase == CapturePhase::Playing {
                        entry.last_active_at = Some(now_inst);
                    }
                    entry.last_phase = kuwo.phase;
                    entry.last_title = kuwo.title.clone();
                    entry.last_artist = kuwo.artist.clone();

                    let _ = tx.send(CaptureEvent::Frame(CapturedMediaFrame {
                        source_kind: CaptureSourceKind::Gsmtc,
                        source_id: sid.clone(),
                        source_label: label.clone(),
                        phase: kuwo.phase,
                        title: kuwo.title.clone(),
                        artist: kuwo.artist.clone(),
                        album: label.clone(),
                        song_mid: None,
                        cover_url: None,
                        thumbnail_bytes: None,
                        duration_secs: 0.0,
                        position_secs: kuwo.position_secs,
                        sampled_at_ms: kuwo_sample_ms,
                        audio_pid: Some(kuwo.audio_pid),
                        lyrics: Vec::new(),
                        has_native_lyrics: false,
                    }));

                    let is_playing = kuwo.phase == CapturePhase::Playing;
                    let last_active_at = entry.last_active_at;
                    let replace_status = match status_pick.as_ref() {
                        None => true,
                        Some(prev) => {
                            (is_playing, false, last_active_at, sid.as_str())
                                > (
                                    prev.is_playing,
                                    prev.is_os_current,
                                    prev.last_active_at,
                                    prev.sid.as_str(),
                                )
                        }
                    };
                    if replace_status {
                        status_pick = Some(StatusPick {
                            is_playing,
                            is_os_current: false,
                            last_active_at,
                            sid,
                            label,
                            phase: kuwo.phase,
                            title: kuwo.title,
                            artist: kuwo.artist,
                            audio_pid: Some(kuwo.audio_pid),
                        });
                    }
                }
            } else {
                kuwo_fallback.reset();
            }

            // Emit Idle ONLY for sessions that genuinely disappeared / closed / stopped
            let gone: Vec<(String, String)> = tracked
                .iter()
                .filter(|(sid, _)| !seen_ids.contains(*sid))
                .map(|(sid, st)| (sid.clone(), st.label.clone()))
                .collect();
            for (sid, label) in gone {
                if sid == "gsmtc:netease" {
                    netease_clock.reset();
                }
                tracked.remove(&sid);
                let _ = tx.send(CaptureEvent::Frame(CapturedMediaFrame::idle(
                    CaptureSourceKind::Gsmtc,
                    sid,
                    label,
                )));
            }

            if let Some(StatusPick {
                label,
                phase,
                title,
                artist,
                audio_pid,
                ..
            }) = status_pick
            {
                emit_status_if_changed(
                    &tx,
                    &mut last_status,
                    CaptureSourceStatus {
                        kind: CaptureSourceKind::Gsmtc,
                        id: GSMTC_STATUS_ID.into(),
                        label: label.clone(),
                        enabled: true,
                        phase,
                        permission: CapturePermissionState::Ok,
                        active_title: Some(title),
                        active_artist: (!artist.is_empty()).then_some(artist),
                        audio_pid,
                        message: Some(match phase {
                            CapturePhase::Playing => format!("{label} 播放中"),
                            CapturePhase::Paused => format!("{label} 已暂停"),
                            _ => "待机".into(),
                        }),
                    },
                );
                std::thread::sleep(Duration::from_millis(250));
            } else {
                emit_status_if_changed(
                    &tx,
                    &mut last_status,
                    CaptureSourceStatus {
                        kind: CaptureSourceKind::Gsmtc,
                        id: GSMTC_STATUS_ID.into(),
                        label: GSMTC_STATUS_LABEL.into(),
                        enabled: true,
                        phase: CapturePhase::Idle,
                        permission: CapturePermissionState::Ok,
                        active_title: None,
                        active_artist: None,
                        audio_pid: None,
                        message: Some(
                            "监听中（支持 Apple Music / 网易云 / QQ音乐 / 酷狗 / 汽水 / Spotify）"
                                .into(),
                        ),
                    },
                );
                std::thread::sleep(Duration::from_millis(550));
            }
        }

        clear_all_tracked(&tx, &mut tracked);
        netease_clock.reset();
        kuwo_fallback.reset();
        if com_inited {
            unsafe {
                CoUninitialize();
            }
        }
    }

    fn read_thumbnail_bytes(
        thumb_ref: windows::Storage::Streams::IRandomAccessStreamReference,
    ) -> Option<(String, Vec<u8>)> {
        let stream = thumb_ref.OpenReadAsync().ok()?.get().ok()?;
        let size = stream.Size().ok()? as usize;
        if size == 0 || size > MAX_THUMBNAIL_BYTES {
            return None;
        }
        let mime = stream
            .ContentType()
            .map(|s| s.to_string())
            .ok()
            .filter(|s| {
                let l = s.to_ascii_lowercase();
                l.starts_with("image/") && !l.contains("svg")
            })
            .unwrap_or_else(|| "image/jpeg".to_string());
        let buf = Buffer::Create(size as u32).ok()?;
        let filled = stream
            .ReadAsync(&buf, size as u32, InputStreamOptions::ReadAhead)
            .ok()?
            .get()
            .ok()?;
        let len = filled.Length().ok()? as usize;
        if len == 0 || len > MAX_THUMBNAIL_BYTES {
            return None;
        }
        let reader = DataReader::FromBuffer(&filled).ok()?;
        let mut bytes = vec![0u8; len];
        reader.ReadBytes(&mut bytes).ok()?;
        Some((mime, bytes))
    }

    fn emit_status_if_changed(
        tx: &mpsc::UnboundedSender<CaptureEvent>,
        last: &mut Option<CaptureSourceStatus>,
        next: CaptureSourceStatus,
    ) {
        if last.as_ref() != Some(&next) {
            *last = Some(next.clone());
            let _ = tx.send(CaptureEvent::Status(next));
        }
    }
}

#[cfg(not(target_os = "windows"))]
mod imp {
    use super::*;

    pub fn spawn_gsmtc_collector(
        tx: mpsc::UnboundedSender<CaptureEvent>,
        _settings: Arc<RwLock<CaptureRuntimeSettings>>,
        _shutdown: Arc<AtomicBool>,
    ) -> std::thread::JoinHandle<()> {
        let _ = tx.send(CaptureEvent::Status(CaptureSourceStatus {
            kind: CaptureSourceKind::Gsmtc,
            id: GSMTC_STATUS_ID.into(),
            label: GSMTC_STATUS_LABEL.into(),
            enabled: false,
            phase: CapturePhase::Idle,
            permission: CapturePermissionState::UnsupportedPlatform,
            active_title: None,
            active_artist: None,
            audio_pid: None,
            message: Some("WinRT GSMTC 采集仅支持 Windows 平台".into()),
        }));
        std::thread::spawn(|| {})
    }
}

pub use imp::spawn_gsmtc_collector;
