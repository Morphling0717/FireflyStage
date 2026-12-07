//! Zero-hardcoded native read-only collector for WeSing PC (`WeSing.exe`, 32-bit WOW64).
//!
//! Verified empirically against live `WeSing v2.21.176.196` memory:
//! - `KSongsLyric.dll`: PE32 export `CreateLyricHost` -> `CALL` -> `C7 07 <vtable>` -> `LyricHost`:
//!   - Track 0 (`+0x0C`): main `.qrc` (`m_strFilePath` at `+0x04`, `artist` at `+0x34`, `title` at `+0x38`, `lines` vector at `+0x48/+0x4C`)
//!   - Track 1 (`+0x7C`): translation track (`_Trans.qrc`, guarded by strict path equality)
//!   - Track 2 (`+0xEC`): romanization track (`_Roma.qrc`, guarded by strict path equality)
//!   - `LyricEntry`: `start_secs` (`+0x00`), `duration_secs` (`+0x04`), `words` vector (`+0x08/+0x0C`), `text` (`+0x18`)
//!   - `CharElement`: `text` (`+0x00`, ATL `CStringW`), `start_secs` (`+0x04`, `f32`), `duration_secs` (`+0x08`, `f32`)
//! - `KSongsAVCapture.dll`: MSVC 32-bit RTTI `.?AVCAudioDecodeForPCM@@\0` -> `vtable`:
//!   - `file_path` (`+0x04`, ATL `CStringW` ending in `_accompany.pcm`), `total_bytes` (`+0x0C`), `decoded_bytes` (`+0x10`)

use crate::model::{
    CaptureEvent, CapturePermissionState, CapturePhase, CaptureRuntimeSettings,
    CaptureSourceKind, CaptureSourceStatus,
};
use parking_lot::RwLock;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use tokio::sync::mpsc;

pub const WESING_SOURCE_ID: &str = "wesing";
pub const WESING_SOURCE_LABEL: &str = "全民K歌";

#[cfg(target_os = "windows")]
mod imp {
    use super::*;
    use crate::model::CapturedMediaFrame;
    use crate::pe::{find_msvc32_rtti_vtable_va, resolve_wesing_lyric_host_vtable_va};
    use crate::wesing_parser::{
        assemble_wesing_lyrics, extract_song_mid_from_pcm_path, extract_song_mid_from_qrc_path,
        is_matching_roma_qrc_path, is_matching_trans_qrc_path, parse_wesing_window_title,
        PcmClockMonitor, RawWeSingLine,
    };
    use crate::winmem::{
        enum_windows_for_pid, find_module, find_processes_by_names, is_thread_in_move_size,
        ProcessMemory, WindowInfo,
    };
    use firefly_miaosic::Lyrics;
    use std::sync::atomic::Ordering;
    use std::time::{Duration, Instant};

    const TRACK_OFFSET_MAIN: usize = 0x0C;
    const TRACK_OFFSET_TRANS: usize = 0x7C;
    const TRACK_OFFSET_ROMA: usize = 0xEC;

    const TRACK_FILE_PATH_OFF: usize = 0x04;
    const TRACK_ARTIST_OFF: usize = 0x34;
    const TRACK_TITLE_OFF: usize = 0x38;
    const TRACK_LINES_FIRST_OFF: usize = 0x48;
    const TRACK_LINES_LAST_OFF: usize = 0x4C;

    const ENTRY_START_OFF: usize = 0x00;
    const ENTRY_DUR_OFF: usize = 0x04;
    const ENTRY_WORDS_FIRST_OFF: usize = 0x08;
    const ENTRY_WORDS_LAST_OFF: usize = 0x0C;
    const ENTRY_TEXT_OFF: usize = 0x18;

    const WORD_TEXT_OFF: usize = 0x00;
    const WORD_START_OFF: usize = 0x04;
    const WORD_DUR_OFF: usize = 0x08;

    const PCM_PATH_OFF: usize = 0x04;
    const PCM_TOTAL_BYTES_OFF: usize = 0x0C;
    const PCM_DECODED_BYTES_OFF: usize = 0x10;

    struct CachedWeSingState {
        pid: u32,
        proc_mem: ProcessMemory,
        lyric_vtable_va: Option<u32>,
        lyric_host_addr: Option<usize>,
        lyric_scan_cursor: usize,
        pcm_vtable_va: Option<u32>,
        pcm_decoder_addr: Option<usize>,
        pcm_scan_cursor: usize,
        last_vtable_attempt: Option<Instant>,
        last_scan_at: Option<Instant>,
        last_main_qrc_path: String,
        last_trans_qrc_path: String,
        last_roma_qrc_path: String,
        last_pcm_path: String,
        cached_lyrics: Vec<Lyrics>,
        lyrics_dirty: bool,
        last_sent_track_sig: Option<(Option<String>, String)>,
        last_position_secs: f64,
        last_duration_secs: f64,
        last_song_mid: Option<String>,
        cached_lyric_title: String,
        cached_lyric_artist: String,
        clock: PcmClockMonitor,
    }

    impl CachedWeSingState {
        fn clear_song_state(&mut self) {
            self.lyric_host_addr = None;
            self.pcm_decoder_addr = None;
            self.lyric_scan_cursor = 0x0001_0000;
            self.pcm_scan_cursor = 0x0001_0000;
            self.last_main_qrc_path.clear();
            self.last_trans_qrc_path.clear();
            self.last_roma_qrc_path.clear();
            self.last_pcm_path.clear();
            self.cached_lyrics.clear();
            self.lyrics_dirty = true;
            self.last_sent_track_sig = None;
            self.last_position_secs = 0.0;
            self.last_duration_secs = 0.0;
            self.last_song_mid = None;
            self.cached_lyric_title.clear();
            self.cached_lyric_artist.clear();
            self.clock = PcmClockMonitor::new();
        }
    }

    /// Match WeSing's layered singing-room lyric window (`CLyricRenderWnd` / `CLyricRenderWndForLiveShow`).
    /// Empirically verified against `KSongsUI.dll` (`WeSing v2.21.176.196`): ATL `CWindowImpl` leaves
    /// `CWndClassInfo.lpszClassName = NULL` (generating a runtime `ATL:<hex>` class) and passes
    /// `"CLyricRenderWnd"` as `szWindowName` (the Win32 window TITLE!), so we match BOTH title & class!
    fn is_lyric_render_wnd(w: &WindowInfo) -> bool {
        w.title.eq_ignore_ascii_case("CLyricRenderWnd")
            || w.title.eq_ignore_ascii_case("CLyricRenderWndForLiveShow")
            || w.class_name.eq_ignore_ascii_case("CLyricRenderWnd")
            || w.class_name.eq_ignore_ascii_case("CLyricRenderWndForLiveShow")
    }

    pub fn spawn_wesing_collector(
        tx: mpsc::UnboundedSender<CaptureEvent>,
        settings: Arc<RwLock<CaptureRuntimeSettings>>,
        shutdown: Arc<AtomicBool>,
    ) -> std::thread::JoinHandle<()> {
        std::thread::Builder::new()
            .name("firefly-capture-wesing".into())
            .spawn(move || collector_loop(tx, settings, shutdown))
            .expect("spawn firefly-capture-wesing thread")
    }

    fn collector_loop(
        tx: mpsc::UnboundedSender<CaptureEvent>,
        settings: Arc<RwLock<CaptureRuntimeSettings>>,
        shutdown: Arc<AtomicBool>,
    ) {
        let mut cached: Option<CachedWeSingState> = None;
        let mut last_status: Option<CaptureSourceStatus> = None;
        let mut last_was_active = false;

        while !shutdown.load(Ordering::Acquire) {
            let (enabled, wesing_enabled) = {
                let s = settings.read();
                (s.enabled, s.wesing_enabled)
            };

            if !enabled || !wesing_enabled {
                cached = None;
                if last_was_active {
                    last_was_active = false;
                    let _ = tx.send(CaptureEvent::Frame(CapturedMediaFrame::idle(
                        CaptureSourceKind::WeSing,
                        WESING_SOURCE_ID,
                        WESING_SOURCE_LABEL,
                    )));
                }
                emit_status_if_changed(
                    &tx,
                    &mut last_status,
                    CaptureSourceStatus {
                        kind: CaptureSourceKind::WeSing,
                        id: WESING_SOURCE_ID.into(),
                        label: WESING_SOURCE_LABEL.into(),
                        enabled: false,
                        phase: CapturePhase::Idle,
                        permission: CapturePermissionState::Ok,
                        active_title: None,
                        active_artist: None,
                        audio_pid: None,
                        message: Some("已关闭全民K歌采集".into()),
                    },
                );
                std::thread::sleep(Duration::from_millis(600));
                continue;
            }

            let procs = find_processes_by_names(&["WeSing.exe"]);
            if procs.is_empty() {
                cached = None;
                if last_was_active {
                    last_was_active = false;
                    let _ = tx.send(CaptureEvent::Frame(CapturedMediaFrame::idle(
                        CaptureSourceKind::WeSing,
                        WESING_SOURCE_ID,
                        WESING_SOURCE_LABEL,
                    )));
                }
                emit_status_if_changed(
                    &tx,
                    &mut last_status,
                    CaptureSourceStatus {
                        kind: CaptureSourceKind::WeSing,
                        id: WESING_SOURCE_ID.into(),
                        label: WESING_SOURCE_LABEL.into(),
                        enabled: true,
                        phase: CapturePhase::Idle,
                        permission: CapturePermissionState::Ok,
                        active_title: None,
                        active_artist: None,
                        audio_pid: None,
                        message: Some("等待全民K歌启动".into()),
                    },
                );
                std::thread::sleep(Duration::from_millis(1200));
                continue;
            }

            // Pick the WeSing.exe process that owns the singing window / main UI window (without
            // calling `enum_windows_for_pid` twice for the same process).
            let mut chosen_pid = procs[0].pid;
            let mut windows = Vec::new();
            let mut best_rank = 0u8;
            for p in &procs {
                let ws = enum_windows_for_pid(p.pid);
                let has_singing = ws.iter().any(|w| {
                    is_lyric_render_wnd(w)
                        || (!w.is_child && parse_wesing_window_title(&w.title).is_some())
                });
                let has_main_lobby = ws
                    .iter()
                    .any(|w| !w.is_child && w.title.trim().starts_with("全民K歌"));
                let is_root = !procs.iter().any(|other| other.pid == p.parent_pid);
                let rank = if has_singing {
                    4
                } else if has_main_lobby {
                    3
                } else if is_root {
                    2
                } else {
                    1
                };
                if rank > best_rank {
                    best_rank = rank;
                    chosen_pid = p.pid;
                    windows = ws;
                    if rank == 4 {
                        break;
                    }
                }
            }

            // 3-state window state machine (`CLyricRenderWnd` is a WS_POPUP with title="CLyricRenderWnd"!)
            let song_window = windows
                .iter()
                .find(|w| !w.is_child && parse_wesing_window_title(&w.title).is_some());
            // Do NOT require `w.visible` on lobby_window: if the user returns to the lobby (hiding
            // `CLyricRenderWnd`) and then minimizes WeSing to tray, it must remain Idle rather than
            // resurrecting the finished song!
            let lobby_window = windows
                .iter()
                .find(|w| !w.is_child && w.title.trim() == "全民K歌");
            let lyric_wnd = windows.iter().find(|w| is_lyric_render_wnd(w));
            let window_title_song = song_window
                .and_then(|w| parse_wesing_window_title(&w.title));

            // If WeSing returned to the plain `"全民K歌"` lobby and merely hid `CLyricRenderWnd`
            // (instead of destroying it), treat `CLyricRenderWnd` as inactive so we return cleanly to Idle!
            let has_lyric_wnd = match lyric_wnd {
                Some(lw) => !(window_title_song.is_none() && lobby_window.is_some() && !lw.visible),
                None => false,
            };
            let in_move_size = song_window
                .map(|w| is_thread_in_move_size(w.tid))
                .unwrap_or(false)
                || lyric_wnd
                    .map(|w| is_thread_in_move_size(w.tid))
                    .unwrap_or(false);

            // Attach or reuse read-only ProcessMemory
            let need_attach = cached.as_ref().map(|c| c.pid != chosen_pid).unwrap_or(true);
            if need_attach {
                match ProcessMemory::open_readonly(chosen_pid, "WeSing.exe") {
                    Ok(proc_mem) => {
                        cached = Some(CachedWeSingState {
                            pid: chosen_pid,
                            proc_mem,
                            lyric_vtable_va: None,
                            lyric_host_addr: None,
                            lyric_scan_cursor: 0x0001_0000,
                            pcm_vtable_va: None,
                            pcm_decoder_addr: None,
                            pcm_scan_cursor: 0x0001_0000,
                            last_vtable_attempt: None,
                            last_scan_at: None,
                            last_main_qrc_path: String::new(),
                            last_trans_qrc_path: String::new(),
                            last_roma_qrc_path: String::new(),
                            last_pcm_path: String::new(),
                            cached_lyrics: Vec::new(),
                            lyrics_dirty: true,
                            last_sent_track_sig: None,
                            last_position_secs: 0.0,
                            last_duration_secs: 0.0,
                            last_song_mid: None,
                            cached_lyric_title: String::new(),
                            cached_lyric_artist: String::new(),
                            clock: PcmClockMonitor::new(),
                        });
                    }
                    Err(CapturePermissionState::NeedsElevation { target_exe }) => {
                        cached = None;
                        if last_was_active {
                            last_was_active = false;
                            let _ = tx.send(CaptureEvent::Frame(CapturedMediaFrame::idle(
                                CaptureSourceKind::WeSing,
                                WESING_SOURCE_ID,
                                WESING_SOURCE_LABEL,
                            )));
                        }
                        emit_status_if_changed(
                            &tx,
                            &mut last_status,
                            CaptureSourceStatus {
                                kind: CaptureSourceKind::WeSing,
                                id: WESING_SOURCE_ID.into(),
                                label: WESING_SOURCE_LABEL.into(),
                                enabled: true,
                                phase: CapturePhase::Idle,
                                permission: CapturePermissionState::NeedsElevation { target_exe },
                                active_title: window_title_song.clone(),
                                active_artist: None,
                                audio_pid: Some(chosen_pid),
                                message: Some(
                                    "全民K歌运行在更高权限，请以管理员身份重启萤幕以只读采集".into(),
                                ),
                            },
                        );
                        std::thread::sleep(Duration::from_millis(1200));
                        continue;
                    }
                    Err(_) => {
                        cached = None;
                        if last_was_active {
                            last_was_active = false;
                            let _ = tx.send(CaptureEvent::Frame(CapturedMediaFrame::idle(
                                CaptureSourceKind::WeSing,
                                WESING_SOURCE_ID,
                                WESING_SOURCE_LABEL,
                            )));
                        }
                        std::thread::sleep(Duration::from_millis(800));
                        continue;
                    }
                }
            }

            let Some(st) = cached.as_mut() else {
                std::thread::sleep(Duration::from_millis(500));
                continue;
            };

            // If neither song title nor CLyricRenderWnd exists -> WeSing is on lobby/home screen (Idle)
            if window_title_song.is_none() && !has_lyric_wnd {
                st.clear_song_state();
                if last_was_active {
                    last_was_active = false;
                    let _ = tx.send(CaptureEvent::Frame(CapturedMediaFrame::idle(
                        CaptureSourceKind::WeSing,
                        WESING_SOURCE_ID,
                        WESING_SOURCE_LABEL,
                    )));
                }
                emit_status_if_changed(
                    &tx,
                    &mut last_status,
                    CaptureSourceStatus {
                        kind: CaptureSourceKind::WeSing,
                        id: WESING_SOURCE_ID.into(),
                        label: WESING_SOURCE_LABEL.into(),
                        enabled: true,
                        phase: CapturePhase::Idle,
                        permission: CapturePermissionState::Ok,
                        active_title: None,
                        active_artist: None,
                        audio_pid: Some(chosen_pid),
                        message: Some("全民K歌运行中（等待点歌开唱）".into()),
                    },
                );
                std::thread::sleep(Duration::from_millis(650));
                continue;
            }

            // Song window exists, but CLyricRenderWnd has NOT appeared yet -> Loading accompaniment!
            // MUST NOT preempt OBS during Loading; if switching away from a previously active song,
            // emit ONE transition `Paused` frame preserving Song 1's last `(pos, dur, mid)` so
            // StageRouter enters Holding smoothly without clobbering Holding with unloaded Song 2!
            if !has_lyric_wnd {
                if last_was_active {
                    last_was_active = false;
                    let prev_title = (!st.cached_lyric_title.trim().is_empty())
                        .then(|| st.cached_lyric_title.clone())
                        .or_else(|| window_title_song.clone())
                        .unwrap_or_else(|| "全民K歌".into());
                    let prev_mid = st
                        .last_song_mid
                        .clone()
                        .or_else(|| extract_song_mid_from_qrc_path(&st.last_main_qrc_path));
                    let _ = tx.send(CaptureEvent::Frame(CapturedMediaFrame {
                        source_kind: CaptureSourceKind::WeSing,
                        source_id: WESING_SOURCE_ID.into(),
                        source_label: WESING_SOURCE_LABEL.into(),
                        phase: CapturePhase::Paused,
                        title: prev_title,
                        artist: st.cached_lyric_artist.clone(),
                        album: WESING_SOURCE_LABEL.into(),
                        song_mid: prev_mid,
                        cover_url: None,
                        thumbnail_bytes: None,
                        duration_secs: st.last_duration_secs,
                        position_secs: st.last_position_secs,
                        sampled_at_ms: chrono::Utc::now().timestamp_millis(),
                        audio_pid: Some(chosen_pid),
                        lyrics: Vec::new(),
                        has_native_lyrics: !st.cached_lyrics.is_empty(),
                    }));
                }
                st.clear_song_state();
                emit_status_if_changed(
                    &tx,
                    &mut last_status,
                    CaptureSourceStatus {
                        kind: CaptureSourceKind::WeSing,
                        id: WESING_SOURCE_ID.into(),
                        label: WESING_SOURCE_LABEL.into(),
                        enabled: true,
                        phase: CapturePhase::Loading,
                        permission: CapturePermissionState::Ok,
                        active_title: window_title_song.clone(),
                        active_artist: None,
                        audio_pid: Some(chosen_pid),
                        message: Some("全民K歌伴奏加载中...".into()),
                    },
                );
                std::thread::sleep(Duration::from_millis(200));
                continue;
            }

            // Active singing window (`CLyricRenderWnd` exists): resolve vtables lazily (2s retry throttle)
            let perm_err = if (st.lyric_vtable_va.is_none() || st.pcm_vtable_va.is_none())
                && st
                    .last_vtable_attempt
                    .is_none_or(|t| t.elapsed() >= Duration::from_secs(2))
            {
                st.last_vtable_attempt = Some(Instant::now());
                ensure_vtables_resolved(st)
            } else {
                Ok(())
            };
            if let Err(CapturePermissionState::NeedsElevation { .. }) = perm_err {
                if last_was_active {
                    last_was_active = false;
                    let _ = tx.send(CaptureEvent::Frame(CapturedMediaFrame::idle(
                        CaptureSourceKind::WeSing,
                        WESING_SOURCE_ID,
                        WESING_SOURCE_LABEL,
                    )));
                }
                emit_status_if_changed(
                    &tx,
                    &mut last_status,
                    CaptureSourceStatus {
                        kind: CaptureSourceKind::WeSing,
                        id: WESING_SOURCE_ID.into(),
                        label: WESING_SOURCE_LABEL.into(),
                        enabled: true,
                        phase: CapturePhase::Idle,
                        permission: CapturePermissionState::NeedsElevation {
                            target_exe: "WeSing.exe".into(),
                        },
                        active_title: window_title_song.clone(),
                        active_artist: None,
                        audio_pid: Some(chosen_pid),
                        message: Some("需要管理员权限读取全民K歌模块信息".into()),
                    },
                );
                std::thread::sleep(Duration::from_millis(1200));
                continue;
            }

            // Poll or rediscover `LyricHost` & `CAudioDecodeForPCM`
            let mut need_rescan = false;
            if let Some(host_addr) = st.lyric_host_addr {
                if !is_valid_lyric_host(&st.proc_mem, host_addr, st.lyric_vtable_va) {
                    st.lyric_host_addr = None;
                    need_rescan = true;
                }
            } else {
                need_rescan = true;
            }

            let expected_mid = st.lyric_host_addr.and_then(|host_addr| {
                st.proc_mem
                    .read_atl_cstring_w(host_addr + TRACK_OFFSET_MAIN + TRACK_FILE_PATH_OFF, 512)
                    .and_then(|p| extract_song_mid_from_qrc_path(&p))
            });

            if let Some(pcm_addr) = st.pcm_decoder_addr {
                let valid = is_valid_pcm_decoder(&st.proc_mem, pcm_addr, st.pcm_vtable_va);
                let mid_matches = match expected_mid.as_deref() {
                    Some(exp) => st
                        .proc_mem
                        .read_atl_cstring_w(pcm_addr + PCM_PATH_OFF, 512)
                        .and_then(|p| extract_song_mid_from_pcm_path(&p))
                        .map(|m| m.eq_ignore_ascii_case(exp))
                        .unwrap_or(true),
                    None => true,
                };
                if !valid || !mid_matches {
                    st.pcm_decoder_addr = None;
                    need_rescan = true;
                }
            } else {
                need_rescan = true;
            }

            if need_rescan
                && st
                    .last_scan_at
                    .is_none_or(|t| t.elapsed() >= Duration::from_millis(500))
            {
                st.last_scan_at = Some(Instant::now());
                if st.lyric_host_addr.is_none() {
                    if let Some(vt) = st.lyric_vtable_va {
                        let pm = &st.proc_mem;
                        st.lyric_host_addr = pm.scan_private_rw_32bit_for_vtable_incremental(
                            vt,
                            Duration::from_millis(25),
                            &mut st.lyric_scan_cursor,
                            |addr| is_valid_lyric_host(pm, addr, Some(vt)).then_some(addr),
                        );
                    }
                }
                let scan_expected_mid = expected_mid.or_else(|| {
                    st.lyric_host_addr.and_then(|host_addr| {
                        st.proc_mem
                            .read_atl_cstring_w(
                                host_addr + TRACK_OFFSET_MAIN + TRACK_FILE_PATH_OFF,
                                512,
                            )
                            .and_then(|p| extract_song_mid_from_qrc_path(&p))
                    })
                });
                if st.pcm_decoder_addr.is_none() {
                    if let Some(vt) = st.pcm_vtable_va {
                        let pm = &st.proc_mem;
                        let mut secondary_pcm: Option<usize> = None;
                        let exact = pm.scan_private_rw_32bit_for_vtable_incremental(
                            vt,
                            Duration::from_millis(25),
                            &mut st.pcm_scan_cursor,
                            |addr| {
                                let is_accompany =
                                    classify_valid_pcm_decoder(pm, addr, Some(vt))?;
                                let pcm_mid = pm
                                    .read_atl_cstring_w(addr + PCM_PATH_OFF, 512)
                                    .and_then(|p| extract_song_mid_from_pcm_path(&p));
                                // Never accept a stale PCM decoder whose songMID explicitly
                                // conflicts with the currently loaded LyricHost songMID!
                                if let (Some(exp), Some(actual)) =
                                    (scan_expected_mid.as_deref(), pcm_mid.as_deref())
                                {
                                    if !actual.eq_ignore_ascii_case(exp) {
                                        return None;
                                    }
                                }
                                if is_accompany {
                                    Some(addr)
                                } else {
                                    if secondary_pcm.is_none() {
                                        secondary_pcm = Some(addr);
                                    }
                                    None
                                }
                            },
                        );
                        st.pcm_decoder_addr = exact.or(secondary_pcm);
                    }
                }
            }

            // Read multi-track lyrics whenever Track 0 (`.qrc`), Track 1 (`_Trans.qrc`), or
            // Track 2 (`_Roma.qrc`) changes (captures late-loaded translation/romanization tracks!)
            if let Some(host_addr) = st.lyric_host_addr {
                let main_track = host_addr + TRACK_OFFSET_MAIN;
                if let Some(main_path) = st
                    .proc_mem
                    .read_atl_cstring_w(main_track + TRACK_FILE_PATH_OFF, 512)
                {
                    if !main_path.is_empty() {
                        let trans_path = st
                            .proc_mem
                            .read_atl_cstring_w(
                                host_addr + TRACK_OFFSET_TRANS + TRACK_FILE_PATH_OFF,
                                512,
                            )
                            .unwrap_or_default();
                        let roma_path = st
                            .proc_mem
                            .read_atl_cstring_w(
                                host_addr + TRACK_OFFSET_ROMA + TRACK_FILE_PATH_OFF,
                                512,
                            )
                            .unwrap_or_default();
                        if main_path != st.last_main_qrc_path
                            || trans_path != st.last_trans_qrc_path
                            || roma_path != st.last_roma_qrc_path
                        {
                            if let Some((lyrics, l_title, l_artist, trans_loaded, roma_loaded)) =
                                read_all_tracks(&st.proc_mem, host_addr, &main_path)
                            {
                                st.last_main_qrc_path = main_path.clone();
                                // Only lock aux QRC path cache once its lines actually populated
                                // (or if the path doesn't belong to this song), so late-loaded
                                // `_Trans.qrc` / `_Roma.qrc` tracks are never permanently missed!
                                if trans_loaded || !is_matching_trans_qrc_path(&main_path, &trans_path) {
                                    st.last_trans_qrc_path = trans_path;
                                } else {
                                    st.last_trans_qrc_path.clear();
                                }
                                if roma_loaded || !is_matching_roma_qrc_path(&main_path, &roma_path) {
                                    st.last_roma_qrc_path = roma_path;
                                } else {
                                    st.last_roma_qrc_path.clear();
                                }
                                st.cached_lyrics = lyrics;
                                st.lyrics_dirty = true;
                                st.cached_lyric_title = l_title;
                                st.cached_lyric_artist = l_artist;
                            }
                        }
                    }
                }
            }

            // Read PCM primary clock (`CAudioDecodeForPCM`) using a fresh wall timestamp
            // captured AFTER any incremental heap scan / QRC disk load to prevent phantom drift.
            let pcm_now_ms = chrono::Utc::now().timestamp_millis();
            let mut song_mid = extract_song_mid_from_qrc_path(&st.last_main_qrc_path);
            let (position_secs, duration_secs, is_paused, sampled_at_ms) =
                if let Some(pcm_addr) = st.pcm_decoder_addr {
                    let pcm_path = st
                        .proc_mem
                        .read_atl_cstring_w(pcm_addr + PCM_PATH_OFF, 512)
                        .unwrap_or_default();
                    if !pcm_path.is_empty() && pcm_path != st.last_pcm_path {
                        st.last_pcm_path = pcm_path.clone();
                        st.clock.reset_for_new_track(pcm_now_ms);
                    }
                    if let Some(mid) = extract_song_mid_from_pcm_path(&pcm_path) {
                        song_mid = Some(mid);
                    }
                    let total_opt = st.proc_mem.read_u32(pcm_addr + PCM_TOTAL_BYTES_OFF);
                    let decoded_opt = st.proc_mem.read_u32(pcm_addr + PCM_DECODED_BYTES_OFF);
                    if let (Some(total_bytes), Some(decoded_bytes)) = (total_opt, decoded_opt) {
                        if total_bytes > 0 {
                            let sample =
                                st.clock
                                    .update(total_bytes, decoded_bytes, pcm_now_ms, in_move_size);
                            // Anchor `sampled_at_ms` to `last_advance_wall_ms` during active playback so
                            // sub-chunk rAF interpolation flows smoothly without 4Hz backward snaps!
                            let anchor_ms = if !sample.is_paused
                                && !sample.using_fallback_rate
                                && st.clock.last_advance_wall_ms() > 0
                            {
                                st.clock.last_advance_wall_ms()
                            } else {
                                pcm_now_ms
                            };
                            st.last_position_secs = sample.position_secs;
                            st.last_duration_secs = sample.duration_secs;
                            (
                                sample.position_secs,
                                sample.duration_secs,
                                sample.is_paused,
                                anchor_ms,
                            )
                        } else {
                            // Transient 0-byte read during decoder teardown -> hold last known values
                            (st.last_position_secs, st.last_duration_secs, true, pcm_now_ms)
                        }
                    } else {
                        // Transient ReadProcessMemory failure -> never feed (0, 0) into PcmClockMonitor!
                        (st.last_position_secs, st.last_duration_secs, true, pcm_now_ms)
                    }
                } else {
                    (0.0, 0.0, true, pcm_now_ms)
                };

            let title = window_title_song
                .filter(|t| !t.trim().is_empty())
                .or_else(|| {
                    (!st.cached_lyric_title.trim().is_empty()).then(|| st.cached_lyric_title.clone())
                })
                .unwrap_or_else(|| "全民K歌演唱中".into());
            let artist = st.cached_lyric_artist.clone();

            // Only promote to Playing once PCM clock has started advancing or lyrics are loaded
            let phase = if st.pcm_decoder_addr.is_none() && st.cached_lyrics.is_empty() {
                CapturePhase::Loading
            } else if is_paused {
                CapturePhase::Paused
            } else {
                CapturePhase::Playing
            };

            if matches!(phase, CapturePhase::Playing | CapturePhase::Paused) {
                last_was_active = true;
                st.last_song_mid = song_mid.clone();
                // Re-attach native karaoke lyrics whenever `song_mid` (or fallback title) shifts,
                // so `StageRouter` never wipes native lyrics when `CAudioDecodeForPCM` resolves later!
                let cur_sig = (
                    song_mid.clone(),
                    if song_mid.is_none() {
                        title.clone()
                    } else {
                        String::new()
                    },
                );
                if st.last_sent_track_sig.as_ref() != Some(&cur_sig) && !st.cached_lyrics.is_empty()
                {
                    st.lyrics_dirty = true;
                }
                st.last_sent_track_sig = Some(cur_sig);
                let frame_lyrics = if st.lyrics_dirty {
                    st.lyrics_dirty = false;
                    st.cached_lyrics.clone()
                } else {
                    Vec::new()
                };
                let _ = tx.send(CaptureEvent::Frame(CapturedMediaFrame {
                    source_kind: CaptureSourceKind::WeSing,
                    source_id: WESING_SOURCE_ID.into(),
                    source_label: WESING_SOURCE_LABEL.into(),
                    phase,
                    title: title.clone(),
                    artist: artist.clone(),
                    album: WESING_SOURCE_LABEL.into(),
                    song_mid,
                    cover_url: None, // Resolved asynchronously in FireflyEngine!
                    thumbnail_bytes: None,
                    duration_secs,
                    position_secs,
                    sampled_at_ms,
                    audio_pid: Some(chosen_pid),
                    lyrics: frame_lyrics,
                    has_native_lyrics: !st.cached_lyrics.is_empty(),
                }));
            }

            emit_status_if_changed(
                &tx,
                &mut last_status,
                CaptureSourceStatus {
                    kind: CaptureSourceKind::WeSing,
                    id: WESING_SOURCE_ID.into(),
                    label: WESING_SOURCE_LABEL.into(),
                    enabled: true,
                    phase,
                    permission: CapturePermissionState::Ok,
                    active_title: Some(title),
                    active_artist: (!artist.is_empty()).then_some(artist),
                    audio_pid: Some(chosen_pid),
                    message: Some(match phase {
                        CapturePhase::Playing => "全民K歌演唱中（PCM 毫秒级同步）".into(),
                        CapturePhase::Paused => "全民K歌已暂停".into(),
                        CapturePhase::Loading => "正在载入伴奏与双轨歌词...".into(),
                        CapturePhase::Idle => "待机".into(),
                    }),
                },
            );

            std::thread::sleep(Duration::from_millis(100));
        }

        if last_was_active {
            let _ = tx.send(CaptureEvent::Frame(CapturedMediaFrame::idle(
                CaptureSourceKind::WeSing,
                WESING_SOURCE_ID,
                WESING_SOURCE_LABEL,
            )));
        }
    }

    fn ensure_vtables_resolved(st: &mut CachedWeSingState) -> Result<(), CapturePermissionState> {
        if st.lyric_vtable_va.is_none() {
            if let Some(m) = find_module(st.pid, "KSongsLyric.dll")? {
                if let Some(img) = st.proc_mem.read_module_image(m.base_addr, m.size) {
                    st.lyric_vtable_va =
                        resolve_wesing_lyric_host_vtable_va(&img, m.base_addr as u32, true);
                    if let Some(vt) = st.lyric_vtable_va {
                        tracing::info!(
                            pid = st.pid,
                            vtable = format_args!("0x{vt:08X}"),
                            "Resolved KSongsLyric.dll LyricHost vtable dynamically"
                        );
                    }
                }
            }
        }
        if st.pcm_vtable_va.is_none() {
            if let Some(m) = find_module(st.pid, "KSongsAVCapture.dll")? {
                if let Some(img) = st.proc_mem.read_module_image(m.base_addr, m.size) {
                    st.pcm_vtable_va = find_msvc32_rtti_vtable_va(
                        &img,
                        m.base_addr as u32,
                        true,
                        b".?AVCAudioDecodeForPCM@@\0",
                    );
                    if let Some(vt) = st.pcm_vtable_va {
                        tracing::info!(
                            pid = st.pid,
                            vtable = format_args!("0x{vt:08X}"),
                            "Resolved KSongsAVCapture.dll CAudioDecodeForPCM vtable via MSVC RTTI"
                        );
                    }
                }
            }
        }
        Ok(())
    }

    fn is_valid_lyric_host(pm: &ProcessMemory, addr: usize, expected_vt: Option<u32>) -> bool {
        let Some(vt) = expected_vt else {
            return false;
        };
        if pm.read_u32(addr) != Some(vt) {
            return false;
        }
        let main_track = addr + TRACK_OFFSET_MAIN;
        let (Some(first), Some(last)) = (
            pm.read_u32(main_track + TRACK_LINES_FIRST_OFF),
            pm.read_u32(main_track + TRACK_LINES_LAST_OFF),
        ) else {
            return false;
        };
        if first < 0x10000 || last < first || !(last - first).is_multiple_of(4) {
            return false;
        }
        let line_count = (last - first) / 4;
        if line_count == 0 || line_count > 2000 {
            return false;
        }
        pm.read_atl_cstring_w(main_track + TRACK_FILE_PATH_OFF, 512)
            .map(|p| {
                let l = p.to_ascii_lowercase();
                l.ends_with(".qrc") || l.ends_with(".lrc")
            })
            .unwrap_or(false)
    }

    /// Returns `Some(true)` for primary `_accompany.pcm`, `Some(false)` for secondary
    /// `_kongsinger.pcm` fallback, or `None` if invalid.
    fn classify_valid_pcm_decoder(
        pm: &ProcessMemory,
        addr: usize,
        expected_vt: Option<u32>,
    ) -> Option<bool> {
        let vt = expected_vt?;
        if pm.read_u32(addr) != Some(vt) {
            return None;
        }
        let total = pm.read_u32(addr + PCM_TOTAL_BYTES_OFF).unwrap_or(0);
        let decoded = pm.read_u32(addr + PCM_DECODED_BYTES_OFF).unwrap_or(0);
        if total < 176_400 || decoded > total.saturating_add(176_400 * 10) {
            return None;
        }
        let path = pm.read_atl_cstring_w(addr + PCM_PATH_OFF, 512)?;
        let lower = path.to_ascii_lowercase();
        if lower.contains("_accompany.pcm") {
            Some(true)
        } else if lower.contains("_kongsinger.pcm") {
            Some(false)
        } else {
            None
        }
    }

    fn is_valid_pcm_decoder(pm: &ProcessMemory, addr: usize, expected_vt: Option<u32>) -> bool {
        classify_valid_pcm_decoder(pm, addr, expected_vt).is_some()
    }

    fn read_track_lines(pm: &ProcessMemory, track_addr: usize) -> Option<Vec<RawWeSingLine>> {
        let first = pm.read_u32(track_addr + TRACK_LINES_FIRST_OFF)? as usize;
        let last = pm.read_u32(track_addr + TRACK_LINES_LAST_OFF)? as usize;
        if first < 0x10000 || last < first || !(last - first).is_multiple_of(4) {
            return None;
        }
        let count = ((last - first) / 4).min(1500);
        if count == 0 {
            return None;
        }
        let ptr_bytes = pm.read_bytes(first, count * 4)?;
        let mut lines = Vec::with_capacity(count);
        for chunk in ptr_bytes.chunks_exact(4) {
            let entry_ptr = u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]) as usize;
            if entry_ptr < 0x10000 {
                continue;
            }
            let Some(entry_buf) = pm.read_bytes(entry_ptr, 0x20) else {
                continue;
            };
            let start_secs = f32::from_le_bytes([
                entry_buf[ENTRY_START_OFF],
                entry_buf[ENTRY_START_OFF + 1],
                entry_buf[ENTRY_START_OFF + 2],
                entry_buf[ENTRY_START_OFF + 3],
            ]) as f64;
            let dur_secs = f32::from_le_bytes([
                entry_buf[ENTRY_DUR_OFF],
                entry_buf[ENTRY_DUR_OFF + 1],
                entry_buf[ENTRY_DUR_OFF + 2],
                entry_buf[ENTRY_DUR_OFF + 3],
            ]) as f64;
            let w_first = u32::from_le_bytes([
                entry_buf[ENTRY_WORDS_FIRST_OFF],
                entry_buf[ENTRY_WORDS_FIRST_OFF + 1],
                entry_buf[ENTRY_WORDS_FIRST_OFF + 2],
                entry_buf[ENTRY_WORDS_FIRST_OFF + 3],
            ]) as usize;
            let w_last = u32::from_le_bytes([
                entry_buf[ENTRY_WORDS_LAST_OFF],
                entry_buf[ENTRY_WORDS_LAST_OFF + 1],
                entry_buf[ENTRY_WORDS_LAST_OFF + 2],
                entry_buf[ENTRY_WORDS_LAST_OFF + 3],
            ]) as usize;
            let line_text = pm
                .read_atl_cstring_w(entry_ptr + ENTRY_TEXT_OFF, 512)
                .unwrap_or_default();

            let mut words = Vec::new();
            if w_first >= 0x10000 && w_last >= w_first && (w_last - w_first).is_multiple_of(4) {
                let w_count = ((w_last - w_first) / 4).min(256);
                if w_count > 0 {
                    if let Some(w_ptrs) = pm.read_bytes(w_first, w_count * 4) {
                        for wc in w_ptrs.chunks_exact(4) {
                            let wp = u32::from_le_bytes([wc[0], wc[1], wc[2], wc[3]]) as usize;
                            if wp < 0x10000 {
                                continue;
                            }
                            let Some(wb) = pm.read_bytes(wp, 0x0C) else {
                                continue;
                            };
                            let ws = f32::from_le_bytes([
                                wb[WORD_START_OFF],
                                wb[WORD_START_OFF + 1],
                                wb[WORD_START_OFF + 2],
                                wb[WORD_START_OFF + 3],
                            ]) as f64;
                            let wd = f32::from_le_bytes([
                                wb[WORD_DUR_OFF],
                                wb[WORD_DUR_OFF + 1],
                                wb[WORD_DUR_OFF + 2],
                                wb[WORD_DUR_OFF + 3],
                            ]) as f64;
                            let wt = pm
                                .read_atl_cstring_w(wp + WORD_TEXT_OFF, 64)
                                .unwrap_or_default();
                            if !wt.is_empty() {
                                words.push((ws, wd, wt));
                            }
                        }
                    }
                }
            }
            lines.push(RawWeSingLine {
                start_secs,
                duration_secs: dur_secs,
                text: line_text,
                words,
            });
        }
        Some(lines)
    }

    fn read_all_tracks(
        pm: &ProcessMemory,
        host_addr: usize,
        main_path: &str,
    ) -> Option<(Vec<Lyrics>, String, String, bool, bool)> {
        let main_track = host_addr + TRACK_OFFSET_MAIN;
        let main_lines = read_track_lines(pm, main_track)?;
        let title = pm
            .read_atl_cstring_w(main_track + TRACK_TITLE_OFF, 256)
            .unwrap_or_default();
        let artist = pm
            .read_atl_cstring_w(main_track + TRACK_ARTIST_OFF, 256)
            .unwrap_or_default();

        // Track 1: translation (guarded by strict path equality!)
        let trans_track = host_addr + TRACK_OFFSET_TRANS;
        let trans_lines = pm
            .read_atl_cstring_w(trans_track + TRACK_FILE_PATH_OFF, 512)
            .filter(|tp| is_matching_trans_qrc_path(main_path, tp))
            .and_then(|_| read_track_lines(pm, trans_track));
        let trans_loaded = trans_lines.as_ref().is_some_and(|v| !v.is_empty());

        // Track 2: romanization (guarded by strict `_Roma.qrc` anti-bleed path equality!)
        let roma_track = host_addr + TRACK_OFFSET_ROMA;
        let roma_lines = pm
            .read_atl_cstring_w(roma_track + TRACK_FILE_PATH_OFF, 512)
            .filter(|rp| is_matching_roma_qrc_path(main_path, rp))
            .and_then(|_| read_track_lines(pm, roma_track));
        let roma_loaded = roma_lines.as_ref().is_some_and(|v| !v.is_empty());

        let assembled = assemble_wesing_lyrics(main_lines, trans_lines, roma_lines);
        Some((assembled, title, artist, trans_loaded, roma_loaded))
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

    pub fn spawn_wesing_collector(
        tx: mpsc::UnboundedSender<CaptureEvent>,
        _settings: Arc<RwLock<CaptureRuntimeSettings>>,
        _shutdown: Arc<AtomicBool>,
    ) -> std::thread::JoinHandle<()> {
        let _ = tx.send(CaptureEvent::Status(CaptureSourceStatus {
            kind: CaptureSourceKind::WeSing,
            id: WESING_SOURCE_ID.into(),
            label: WESING_SOURCE_LABEL.into(),
            enabled: false,
            phase: CapturePhase::Idle,
            permission: CapturePermissionState::UnsupportedPlatform,
            active_title: None,
            active_artist: None,
            audio_pid: None,
            message: Some("全民K歌采集仅支持 Windows 平台".into()),
        }));
        std::thread::spawn(|| {})
    }
}

pub use imp::spawn_wesing_collector;
