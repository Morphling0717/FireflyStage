//! Live verification tests against real installed WeSing PC binaries & live Windows GSMTC/WeSing sessions.
//! Run manually on Windows with:
//! `cargo test -p firefly-capture --test live_capture -- --ignored --nocapture`

#[cfg(target_os = "windows")]
#[test]
#[ignore = "Requires WeSing PC installed on Windows developer machine"]
fn live_verify_installed_wesing_dll_pe_and_rtti_resolvers() {
    use firefly_capture::pe::{
        find_msvc32_rtti_vtable_va, resolve_wesing_lyric_host_vtable_va, Pe32Info,
    };

    let lyric_dll = std::path::Path::new(r"C:\Program Files (x86)\Tencent\WeSing\KSongsLyric.dll");
    let avcap_dll =
        std::path::Path::new(r"C:\Program Files (x86)\Tencent\WeSing\KSongsAVCapture.dll");
    assert!(lyric_dll.exists(), "KSongsLyric.dll not found at {:?}", lyric_dll);
    assert!(avcap_dll.exists(), "KSongsAVCapture.dll not found at {:?}", avcap_dll);

    let lyric_bytes = std::fs::read(lyric_dll).expect("read KSongsLyric.dll");
    let lyric_pe = Pe32Info::parse(&lyric_bytes, false).expect("parse KSongsLyric.dll PE32");
    let lyric_vt = resolve_wesing_lyric_host_vtable_va(&lyric_bytes, lyric_pe.image_base, false)
        .expect("resolve CreateLyricHost -> ctor -> LyricHost vtable VA");
    let lyric_vt_rva = lyric_vt - lyric_pe.image_base;
    println!(
        "[LIVE] KSongsLyric.dll image_base=0x{:08X} resolved LyricHost vtable VA=0x{:08X} (RVA=0x{:X})",
        lyric_pe.image_base, lyric_vt, lyric_vt_rva
    );
    assert!(lyric_vt_rva > 0x1000 && lyric_vt_rva < lyric_pe.size_of_image);

    let avcap_bytes = std::fs::read(avcap_dll).expect("read KSongsAVCapture.dll");
    let avcap_pe = Pe32Info::parse(&avcap_bytes, false).expect("parse KSongsAVCapture.dll PE32");
    let pcm_vt = find_msvc32_rtti_vtable_va(
        &avcap_bytes,
        avcap_pe.image_base,
        false,
        b".?AVCAudioDecodeForPCM@@\0",
    )
    .expect("resolve CAudioDecodeForPCM vtable via MSVC 32-bit RTTI");
    let pcm_vt_rva = pcm_vt - avcap_pe.image_base;
    println!(
        "[LIVE] KSongsAVCapture.dll image_base=0x{:08X} resolved CAudioDecodeForPCM vtable VA=0x{:08X} (RVA=0x{:X})",
        avcap_pe.image_base, pcm_vt, pcm_vt_rva
    );
    assert!(pcm_vt_rva > 0x1000 && pcm_vt_rva < avcap_pe.size_of_image);
}

#[cfg(target_os = "windows")]
#[tokio::test]
#[ignore = "Live probe for currently running WeSing.exe & WinRT GSMTC sessions"]
async fn live_probe_running_wesing_and_gsmtc_sessions() {
    use firefly_capture::{CaptureEvent, CaptureManager, CaptureRuntimeSettings};
    use std::time::Duration;

    let (mgr, mut rx) = CaptureManager::spawn(CaptureRuntimeSettings {
        enabled: true,
        wesing_enabled: true,
        gsmtc_enabled: true,
        gsmtc_ignore_browsers: false,
        gsmtc_ignored_apps: Vec::new(),
    });

    let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    let mut saw_status = 0usize;
    let mut saw_frame = 0usize;
    while tokio::time::Instant::now() < deadline {
        match tokio::time::timeout(Duration::from_millis(400), rx.recv()).await {
            Ok(Some(CaptureEvent::Status(st))) => {
                saw_status += 1;
                println!(
                    "[LIVE STATUS] id={} label={} phase={:?} perm={:?} title={:?} pid={:?} msg={:?}",
                    st.id, st.label, st.phase, st.permission, st.active_title, st.audio_pid, st.message
                );
            }
            Ok(Some(CaptureEvent::Frame(fr))) => {
                saw_frame += 1;
                println!(
                    "[LIVE FRAME] id={} label={} phase={:?} title={} artist={} pos={:.2}/{:.2}s pid={:?} lyrics_tracks={} mid={:?}",
                    fr.source_id,
                    fr.source_label,
                    fr.phase,
                    fr.title,
                    fr.artist,
                    fr.position_secs,
                    fr.duration_secs,
                    fr.audio_pid,
                    fr.lyrics.len(),
                    fr.song_mid
                );
            }
            _ => {}
        }
    }
    mgr.shutdown();
    println!("[LIVE SUMMARY] statuses={saw_status}, frames={saw_frame}");
    assert!(saw_status >= 1, "collectors must emit at least one live status");
}

#[cfg(target_os = "windows")]
#[test]
#[ignore = "Deep live diagnostic for all raw WinRT GSMTC sessions & WeSing.exe live memory"]
fn live_diagnose_all_players_and_wesing_memory() {
    use firefly_capture::gsmtc_mapper::{is_browser_aumid, map_aumid_to_player};
    use firefly_capture::pe::{find_msvc32_rtti_vtable_va, resolve_wesing_lyric_host_vtable_va};
    use firefly_capture::winmem::{find_module, find_processes_by_names, ProcessMemory};
    use std::time::Duration;
    use windows::Media::Control::GlobalSystemMediaTransportControlsSessionManager;
    use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};

    // 1. Dump ALL raw WinRT GSMTC sessions (unfiltered)
    println!("=== RAW WINRT GSMTC SESSIONS ===");
    let com = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).is_ok() };
    match GlobalSystemMediaTransportControlsSessionManager::RequestAsync().and_then(|op| op.get()) {
        Ok(mgr) => {
            if let Ok(sessions) = mgr.GetSessions() {
                let n = sessions.Size().unwrap_or(0);
                println!("Total GSMTC sessions: {n}");
                for i in 0..n {
                    if let Ok(s) = sessions.GetAt(i) {
                        let aumid = s.SourceAppUserModelId().map(|x| x.to_string()).unwrap_or_default();
                        let st = s.GetPlaybackInfo().ok().and_then(|p| p.PlaybackStatus().ok());
                        let props = s.TryGetMediaPropertiesAsync().ok().and_then(|op| op.get().ok());
                        let title = props.as_ref().and_then(|p| p.Title().ok()).map(|x| x.to_string()).unwrap_or_default();
                        let artist = props.as_ref().and_then(|p| p.Artist().ok()).map(|x| x.to_string()).unwrap_or_default();
                        let tl = s.GetTimelineProperties().ok();
                        let pos = tl.as_ref().and_then(|t| t.Position().ok()).map(|d| d.Duration as f64 / 1e7).unwrap_or(-1.0);
                        let end = tl.as_ref().and_then(|t| t.EndTime().ok()).map(|d| d.Duration as f64 / 1e7).unwrap_or(-1.0);
                        let mapped = map_aumid_to_player(&aumid);
                        println!(
                            "  [{i}] aumid={aumid:?} status={st:?} is_browser={} mapped=({}, {}, {:?}) title={title:?} artist={artist:?} pos={pos:.2}/{end:.2}s",
                            is_browser_aumid(&aumid), mapped.source_id, mapped.label, mapped.audio_exes
                        );
                    }
                }
            }
        }
        Err(e) => println!("GSMTC RequestAsync error: {e:?}"),
    }
    if com {
        unsafe { CoUninitialize(); }
    }

    // 2. Verify audio PID resolution across all opened desktop players (priority order!)
    println!("=== OPENED PLAYER ROOT AUDIO PID RESOLUTION ===");
    for aumid in [
        "AppleInc.AppleMusicWin_nzyj5cx40ttqa!App",
        "QQMusic.exe",
        "cloudmusic.exe",
        "KuGou.exe",
        "kwmusic.exe",
        "SodaMusic.exe",
        "Spotify.exe",
    ] {
        let mapped = map_aumid_to_player(aumid);
        let refs: Vec<&str> = mapped.audio_exes.iter().map(|s| s.as_str()).collect();
        let pid = firefly_capture::winmem::find_root_pid_by_names(&refs);
        println!(
            "  {} -> source_id={} exes={:?} resolved_pid={:?}",
            mapped.label, mapped.source_id, mapped.audio_exes, pid
        );
    }

    // 3. Deep read-only inspect live WeSing.exe memory & verify full karaoke word decoding
    println!("=== LIVE WESING MEMORY DIAGNOSTIC ===");
    let procs = find_processes_by_names(&["WeSing.exe"]);
    println!("WeSing processes: {procs:?}");
    for p in procs {
        let pm = match ProcessMemory::open_readonly(p.pid, "WeSing.exe") {
            Ok(pm) => pm,
            Err(e) => {
                println!("  PID {} open_readonly err: {:?}", p.pid, e);
                continue;
            }
        };
        let lyric_mod = find_module(p.pid, "KSongsLyric.dll").ok().flatten();
        let av_mod = find_module(p.pid, "KSongsAVCapture.dll").ok().flatten();
        println!("  PID {} KSongsLyric={:?} KSongsAVCapture={:?}", p.pid, lyric_mod, av_mod);

        if let Some(lm) = lyric_mod {
            if let Some(img) = pm.read_module_image(lm.base_addr, lm.size) {
                let vt = resolve_wesing_lyric_host_vtable_va(&img, lm.base_addr as u32, true);
                println!("  Resolved live LyricHost vtable = {:?}", vt.map(|v| format!("0x{v:08X}")));
                if let Some(vt_va) = vt {
                    let mut count = 0usize;
                    let _ = pm.scan_private_rw_32bit_for_vtable::<(), _>(
                        vt_va,
                        Duration::from_millis(80),
                        |addr| {
                            count += 1;
                            let t0 = addr + 0x0C;
                            let t1 = addr + 0x7C;
                            let t2 = addr + 0xEC;
                            let p0 = pm.read_atl_cstring_w(t0 + 0x04, 512);
                            let p1 = pm.read_atl_cstring_w(t1 + 0x04, 512);
                            let p2 = pm.read_atl_cstring_w(t2 + 0x04, 512);
                            let f0 = pm.read_u32(t0 + 0x48).unwrap_or(0);
                            let l0 = pm.read_u32(t0 + 0x4C).unwrap_or(0);
                            let ar = pm.read_atl_cstring_w(t0 + 0x34, 128);
                            let ti = pm.read_atl_cstring_w(t0 + 0x38, 128);
                            let nlines = if l0 >= f0 { (l0 - f0) / 4 } else { 0 };
                            println!(
                                "    LyricHost#{count} @ 0x{addr:08X}: title={ti:?} artist={ar:?} lines={nlines} t0_path={p0:?} | t1={p1:?} | t2={p2:?}"
                            );
                            if nlines > 0 && nlines < 2000 && f0 >= 0x10000 {
                                let mut raw_lines = Vec::new();
                                for li in 0..nlines {
                                    if let Some(ep) = pm.read_u32((f0 as usize) + (li as usize) * 4) {
                                        let s = pm.read_f32(ep as usize).unwrap_or(0.0) as f64;
                                        let d = pm.read_f32(ep as usize + 4).unwrap_or(0.0) as f64;
                                        let wf = pm.read_u32(ep as usize + 8).unwrap_or(0);
                                        let wl = pm.read_u32(ep as usize + 12).unwrap_or(0);
                                        let txt = pm.read_atl_cstring_w(ep as usize + 0x18, 256).unwrap_or_default();
                                        let nw = if wl >= wf { (wl - wf) / 4 } else { 0 };
                                        let mut words = Vec::new();
                                        if nw > 0 && nw < 256 && wf >= 0x10000 {
                                            for wi in 0..nw {
                                                if let Some(wp) = pm.read_u32(wf as usize + (wi as usize) * 4) {
                                                    let wt = pm.read_atl_cstring_w(wp as usize, 64).unwrap_or_default();
                                                    let ws = pm.read_f32(wp as usize + 4).unwrap_or(0.0) as f64;
                                                    let wd = pm.read_f32(wp as usize + 8).unwrap_or(0.0) as f64;
                                                    if !wt.is_empty() {
                                                        words.push((ws, wd, wt));
                                                    }
                                                }
                                            }
                                        }
                                        raw_lines.push(firefly_capture::wesing_parser::RawWeSingLine {
                                            start_secs: s,
                                            duration_secs: d,
                                            text: txt,
                                            words,
                                        });
                                    }
                                }
                                let assembled = firefly_capture::wesing_parser::assemble_wesing_lyrics(raw_lines, None, None);
                                if let Some(orig) = assembled.first() {
                                    println!("      Assembled orig track: {} lines", orig.lines.len());
                                    for (idx, line) in orig.lines.iter().take(5).enumerate() {
                                        println!(
                                            "        [{idx:02}] {:.3}s..{:.3}s ({} words): {}",
                                            line.time,
                                            line.end_time.unwrap_or(line.time),
                                            line.words.len(),
                                            line.text
                                        );
                                    }
                                    assert!(!orig.lines.is_empty(), "must decode real WeSing karaoke lines");
                                    assert!(
                                        orig.lines.iter().any(|l| l.words.len() >= 3),
                                        "must decode word-level karaoke timings"
                                    );
                                }
                            }
                            None
                        },
                    );
                    println!("  Total LyricHost instances found: {count}");
                }
            }
        }

        if let Some(am) = av_mod {
            if let Some(img) = pm.read_module_image(am.base_addr, am.size) {
                let vt = find_msvc32_rtti_vtable_va(
                    &img,
                    am.base_addr as u32,
                    true,
                    b".?AVCAudioDecodeForPCM@@\0",
                );
                println!("  Resolved live CAudioDecodeForPCM vtable = {:?}", vt.map(|v| format!("0x{v:08X}")));
                if let Some(vt_va) = vt {
                    let mut count = 0usize;
                    let _ = pm.scan_private_rw_32bit_for_vtable::<(), _>(
                        vt_va,
                        Duration::from_millis(80),
                        |addr| {
                            count += 1;
                            let path = pm.read_atl_cstring_w(addr + 0x04, 512);
                            let total = pm.read_u32(addr + 0x0C).unwrap_or(0);
                            let decoded = pm.read_u32(addr + 0x10).unwrap_or(0);
                            println!(
                                "    PCMDecoder#{count} @ 0x{addr:08X}: path={path:?} decoded={decoded} total={total} ({:.2}s / {:.2}s)",
                                decoded as f64 / 176400.0,
                                total as f64 / 176400.0
                            );
                            None
                        },
                    );
                    println!("  Total CAudioDecodeForPCM instances found: {count}");
                }
            }
        }
    }
}
