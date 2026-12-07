//! Strictly read-only real-time playback clock reader for NetEase CloudMusic PC (x64).
//!
//! NetEase CloudMusic's `winrt_utils.dll` SMTC bridge never populates `UpdateTimelineProperties`
//! (`Position = 0`, `EndTime = 0`), breaking seek/drag sync, mid-song attach, and duration-aware
//! lyric matching. This module reads the live playback clock directly from `cloudmusic.dll`'s
//! native `audio::AudioPlayer` static singleton using **zero DLL injection, zero hooking, zero
//! memory writes, and zero hardcoded offsets**:
//! - One-time dynamic PE64 RTTI + `.pdata` machine-code resolution (~50ms) cached per `(pid, base, size)`.
//! - Drops the DLL byte buffer immediately after resolution (< 1 KiB steady-state RAM).
//! - Steady-state polling performs only ~5 tiny read-only `ReadProcessMemory` calls (< 0.05ms/tick).
//! - Supports `DirectSound`, `WASAPI`, and `WaveOut` (via `media_last_pos_ms` fallback).
//! - Cleanly returns `None` on unsupported builds (e.g. legacy 32-bit v2.x) so `gsmtc.rs` falls
//!   back seamlessly to its local monotonic wall-clock anchor.

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NetEaseClockSample {
    pub duration_secs: f64,
    pub position_secs: f64,
    pub is_playing: bool,
}

#[cfg(target_os = "windows")]
mod imp {
    use super::NetEaseClockSample;
    use crate::pe::{resolve_netease_audio_clock_layout, NetEaseAudioClockLayout};
    use crate::winmem::{find_module, find_processes_by_names, ProcessMemory};
    use std::collections::HashMap;
    use std::time::{Duration, Instant, SystemTime};

    const MAX_DLL_FILE_BYTES: u64 = 128 * 1024 * 1024;
    const REPROBE_COOLDOWN: Duration = Duration::from_secs(2);
    const MAX_DURATION_SECS: f64 = 86_400.0;
    const MAX_MS: i64 = 86_400_000;
    const MAX_US: i64 = 86_400_000_000;

    struct ResolvedBinding {
        pid: u32,
        dll_base: usize,
        proc_mem: ProcessMemory,
        layout: NetEaseAudioClockLayout,
        ap_read_len: usize,
    }

    struct FailedKey {
        pid: u32,
        dll_base: usize,
        dll_size: usize,
    }

    enum SampleRead {
        Ready(NetEaseClockSample),
        IdleOrTransition,
        ProcessGone,
    }

    #[derive(Hash, PartialEq, Eq)]
    struct DiskLayoutKey {
        dll_path: String,
        file_size: u64,
        modified: Option<SystemTime>,
    }

    pub struct NetEaseClockReader {
        active: Option<ResolvedBinding>,
        failed: Vec<FailedKey>,
        layout_cache: HashMap<DiskLayoutKey, Option<NetEaseAudioClockLayout>>,
        last_probe_at: Option<Instant>,
    }

    impl Default for NetEaseClockReader {
        fn default() -> Self {
            Self::new()
        }
    }

    impl NetEaseClockReader {
        pub fn new() -> Self {
            Self {
                active: None,
                failed: Vec::new(),
                layout_cache: HashMap::new(),
                last_probe_at: None,
            }
        }

        /// Return the vtable-verified audio-owning `cloudmusic.exe` PID when attached.
        pub fn active_pid(&self) -> Option<u32> {
            self.active.as_ref().map(|b| b.pid)
        }

        /// Release any open process handle and cached layout (e.g. when NetEase exits).
        pub fn reset(&mut self) {
            self.active = None;
            self.failed.clear();
            self.last_probe_at = None;
        }

        /// Sample live `(duration_secs, position_secs, is_playing)` from NetEase CloudMusic x64.
        /// Returns `None` during transient stream switches, idle state, or unsupported builds.
        pub fn sample(&mut self, preferred_pid: Option<u32>) -> Option<NetEaseClockSample> {
            // Fast path: already bound to the vtable-verified audio-owning `cloudmusic.exe` process
            if let Some(binding) = self.active.as_ref() {
                match read_sample_from_binding(binding) {
                    SampleRead::Ready(s) => return Some(s),
                    SampleRead::IdleOrTransition => {
                        // Keep vtable-verified binding alive across brief song switches
                        return None;
                    }
                    SampleRead::ProcessGone => {
                        tracing::debug!(
                            pid = binding.pid,
                            "NetEase native audio clock process exited or reloaded; detaching"
                        );
                        self.active = None;
                    }
                }
            }

            // Throttle probing to avoid repeated Toolhelp/file reads on unsupported setups
            if self
                .last_probe_at
                .is_some_and(|t| t.elapsed() < REPROBE_COOLDOWN)
            {
                return None;
            }
            self.last_probe_at = Some(Instant::now());

            // Build ordered candidate PID list (preferred audio root PID first, then any sibling `cloudmusic.exe`)
            let mut candidate_pids: Vec<u32> = Vec::new();
            if let Some(pid) = preferred_pid {
                candidate_pids.push(pid);
            }
            for proc_entry in find_processes_by_names(&["cloudmusic.exe"]) {
                if !candidate_pids.contains(&proc_entry.pid) {
                    candidate_pids.push(proc_entry.pid);
                }
            }
            if candidate_pids.is_empty() {
                self.failed.clear();
                return None;
            }
            // Drop stale negative cache entries for exited PIDs
            self.failed.retain(|f| candidate_pids.contains(&f.pid));

            for pid in candidate_pids {
                let Ok(Some(module)) = find_module(pid, "cloudmusic.dll") else {
                    continue;
                };
                if module.exe_path.is_empty() || module.base_addr == 0 {
                    continue;
                }
                if self.failed.iter().any(|f| {
                    f.pid == pid && f.dll_base == module.base_addr && f.dll_size == module.size
                }) {
                    continue;
                }

                let proc_mem = match ProcessMemory::open_readonly(pid, "cloudmusic.exe") {
                    Ok(pm) => pm,
                    Err(perm) => {
                        tracing::debug!(
                            pid,
                            ?perm,
                            "Cannot open cloudmusic.exe read-only; falling back to GSMTC clock"
                        );
                        self.record_failed(pid, module.base_addr, module.size);
                        continue;
                    }
                };

                let layout_opt = self.resolve_layout_cached(&module.exe_path);
                let Some(layout) = layout_opt else {
                    tracing::info!(
                        pid,
                        dll = %module.exe_path,
                        "NetEase cloudmusic.dll layout not matched (e.g. legacy 32-bit or refactored build); using GSMTC fallback clock"
                    );
                    self.record_failed(pid, module.base_addr, module.size);
                    continue;
                };

                // Verify live `audio::AudioPlayer` static singleton vtable!
                // Renderer/GPU child processes also map `cloudmusic.dll` but leave the static singleton zeroed,
                // so this check uniquely identifies the real audio-owning process with 100% precision.
                let Some(ap_addr) = module.base_addr.checked_add(layout.singleton_rva as usize) else {
                    continue;
                };
                let expected_vt = (module.base_addr as u64)
                    .wrapping_add(layout.audio_player_vtable_rva as u64);
                let live_vt = proc_mem.read_u64(ap_addr).unwrap_or(0);
                if live_vt != expected_vt {
                    // Do NOT permanently fail: if NetEase hasn't played its first track since launch,
                    // `AudioPlayer` lazy static initializes on first Play.
                    continue;
                }

                let ap_read_len = compute_ap_read_len(&layout);
                let binding = ResolvedBinding {
                    pid,
                    dll_base: module.base_addr,
                    proc_mem,
                    layout,
                    ap_read_len,
                };
                tracing::info!(
                    pid = binding.pid,
                    singleton_rva = format_args!("0x{:X}", binding.layout.singleton_rva),
                    state_off = format_args!("0x{:X}", binding.layout.state_off),
                    duration_off = format_args!("0x{:X}", binding.layout.duration_off),
                    backends = binding.layout.device_clock_offsets.len(),
                    has_fallback_ms = binding.layout.media_last_pos_ms_off.is_some(),
                    "NetEase native read-only audio clock attached"
                );
                let first_sample = match read_sample_from_binding(&binding) {
                    SampleRead::Ready(s) => Some(s),
                    _ => None,
                };
                self.active = Some(binding);
                return first_sample;
            }

            None
        }

        fn resolve_layout_cached(&mut self, dll_path: &str) -> Option<NetEaseAudioClockLayout> {
            let meta = std::fs::metadata(dll_path).ok()?;
            if meta.len() < 0x1000 || meta.len() > MAX_DLL_FILE_BYTES {
                return None;
            }
            let key = DiskLayoutKey {
                dll_path: dll_path.to_string(),
                file_size: meta.len(),
                modified: meta.modified().ok(),
            };
            if let Some(cached) = self.layout_cache.get(&key) {
                return cached.clone();
            }
            if self.layout_cache.len() >= 8 {
                self.layout_cache.clear();
            }
            let resolved = std::fs::read(dll_path)
                .ok()
                .and_then(|bytes| resolve_netease_audio_clock_layout(&bytes, false, None));
            self.layout_cache.insert(key, resolved.clone());
            resolved
        }

        fn record_failed(&mut self, pid: u32, dll_base: usize, dll_size: usize) {
            if self.failed.len() >= 16 {
                self.failed.clear();
            }
            self.failed.push(FailedKey {
                pid,
                dll_base,
                dll_size,
            });
        }
    }

    fn compute_ap_read_len(layout: &NetEaseAudioClockLayout) -> usize {
        let max_end = [
            8usize,
            layout.state_off as usize + 4,
            layout.start_offset_off as usize + 8,
            layout.duration_off as usize + 8,
            layout.stream_ptr_off as usize + 8,
            layout.dev_glue_ptr_off as usize + 8,
        ]
        .into_iter()
        .max()
        .unwrap_or(0xC0);
        max_end.min(0x1000)
    }

    #[inline]
    fn le_i32(buf: &[u8], off: u32) -> Option<i32> {
        let o = off as usize;
        let b = buf.get(o..o + 4)?;
        Some(i32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    #[inline]
    fn le_u64(buf: &[u8], off: u32) -> Option<u64> {
        let o = off as usize;
        let b = buf.get(o..o + 8)?;
        Some(u64::from_le_bytes([
            b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7],
        ]))
    }

    #[inline]
    fn le_f64(buf: &[u8], off: u32) -> Option<f64> {
        let o = off as usize;
        let b = buf.get(o..o + 8)?;
        Some(f64::from_le_bytes([
            b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7],
        ]))
    }

    fn read_sample_from_binding(b: &ResolvedBinding) -> SampleRead {
        let Some(ap_addr) = b.dll_base.checked_add(b.layout.singleton_rva as usize) else {
            return SampleRead::ProcessGone;
        };
        let Some(ap_buf) = b.proc_mem.read_bytes(ap_addr, b.ap_read_len) else {
            return SampleRead::ProcessGone;
        };
        let expected_vt = (b.dll_base as u64).wrapping_add(b.layout.audio_player_vtable_rva as u64);
        let Some(live_vt) = le_u64(&ap_buf, 0) else {
            return SampleRead::ProcessGone;
        };
        if live_vt != expected_vt {
            return SampleRead::ProcessGone;
        }

        let Some(state) = le_i32(&ap_buf, b.layout.state_off) else {
            return SampleRead::IdleOrTransition;
        };
        let is_playing = match state {
            1 => true,
            2 => false,
            _ => return SampleRead::IdleOrTransition,
        };

        let Some(duration_secs) = le_f64(&ap_buf, b.layout.duration_off) else {
            return SampleRead::IdleOrTransition;
        };
        if !duration_secs.is_finite() || duration_secs <= 0.5 || duration_secs >= MAX_DURATION_SECS {
            return SampleRead::IdleOrTransition;
        }

        let start_offset = le_f64(&ap_buf, b.layout.start_offset_off)
            .filter(|v| v.is_finite() && *v >= 0.0 && *v < duration_secs)
            .unwrap_or(0.0);

        let stream_ptr = le_u64(&ap_buf, b.layout.stream_ptr_off).unwrap_or(0);
        if stream_ptr <= 0x10000 {
            return SampleRead::IdleOrTransition;
        }
        let Some(media_ptr) = b.proc_mem.read_u64(stream_ptr as usize) else {
            return SampleRead::IdleOrTransition;
        };
        if media_ptr <= 0x10000 {
            return SampleRead::IdleOrTransition;
        }

        // Primary clock: `seek_base_ms` + concrete hardware backend clock (`DirectSound` / `WASAPI`).
        // Keeps updating accurately even when NetEase is minimized to the system tray!
        let mut position_secs: Option<f64> = None;
        if let Some(seek_addr) = (media_ptr as usize).checked_add(b.layout.media_seek_ms_off as usize) {
            if let Some(seek_ms) = b.proc_mem.read_i64(seek_addr).filter(|&v| (0..=MAX_MS).contains(&v)) {
                let dev_glue_ptr = le_u64(&ap_buf, b.layout.dev_glue_ptr_off).unwrap_or(0);
                if dev_glue_ptr > 0x10000 {
                    if let Some(impl_slot) =
                        (dev_glue_ptr as usize).checked_add(b.layout.dev_impl_ptr_off as usize)
                    {
                        if let Some(dev_impl_ptr) =
                            b.proc_mem.read_u64(impl_slot).filter(|&p| p > 0x10000)
                        {
                            if let Some(dev_vt_va) = b.proc_mem.read_u64(dev_impl_ptr as usize) {
                                if let Some(dev_vt_rva) = dev_vt_va
                                    .checked_sub(b.dll_base as u64)
                                    .and_then(|d| u32::try_from(d).ok())
                                {
                                    if let Some(&(_, clock_off)) = b
                                        .layout
                                        .device_clock_offsets
                                        .iter()
                                        .find(|&&(vt, _)| vt == dev_vt_rva)
                                    {
                                        if let Some(clk_addr) = (dev_impl_ptr as usize)
                                            .checked_add(clock_off as usize)
                                        {
                                            if let Some(dev_us) = b
                                                .proc_mem
                                                .read_i64(clk_addr)
                                                .filter(|&v| (0..=MAX_US).contains(&v))
                                            {
                                                let raw_pos = ((seek_ms + dev_us / 1000) as f64)
                                                    / 1000.0
                                                    - start_offset;
                                                if raw_pos.is_finite()
                                                    && raw_pos >= -1.0
                                                    && raw_pos <= duration_secs + 5.0
                                                {
                                                    position_secs =
                                                        Some(raw_pos.clamp(0.0, duration_secs));
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }

        // Cross-driver fallback (e.g. WaveOut or unknown future audio backend): `media_last_pos_ms`
        if position_secs.is_none() {
            if let Some(last_off) = b.layout.media_last_pos_ms_off {
                if let Some(last_addr) = (media_ptr as usize).checked_add(last_off as usize) {
                    if let Some(last_ms) = b
                        .proc_mem
                        .read_i64(last_addr)
                        .filter(|&v| (0..=MAX_MS).contains(&v))
                    {
                        let raw_pos = (last_ms as f64) / 1000.0 - start_offset;
                        if raw_pos.is_finite()
                            && raw_pos >= -1.0
                            && raw_pos <= duration_secs + 5.0
                        {
                            position_secs = Some(raw_pos.clamp(0.0, duration_secs));
                        }
                    }
                }
            }
        }

        match position_secs {
            Some(pos) => SampleRead::Ready(NetEaseClockSample {
                duration_secs,
                position_secs: pos,
                is_playing,
            }),
            None => SampleRead::IdleOrTransition,
        }
    }
}

#[cfg(not(target_os = "windows"))]
mod imp {
    use super::NetEaseClockSample;

    #[derive(Default)]
    pub struct NetEaseClockReader;

    impl NetEaseClockReader {
        pub fn new() -> Self {
            Self
        }

        pub fn active_pid(&self) -> Option<u32> {
            None
        }

        pub fn reset(&mut self) {}

        pub fn sample(&mut self, _preferred_pid: Option<u32>) -> Option<NetEaseClockSample> {
            None
        }
    }
}

pub use imp::NetEaseClockReader;

#[cfg(all(test, target_os = "windows"))]
mod tests {
    use super::*;

    /// Live diagnostic smoke test against a running NetEase CloudMusic PC (x64) instance.
    /// Run manually with `cargo test -p firefly-capture netease_live_clock_smoke -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn netease_live_clock_smoke() {
        let mut reader = NetEaseClockReader::new();
        let pid = crate::winmem::find_root_pid_by_names(&["cloudmusic.exe"]);
        println!("cloudmusic root pid = {:?}", pid);
        let sample = reader.sample(pid);
        println!("live sample = {:?}", sample);
        assert!(sample.is_some(), "expected live NetEase audio clock sample");
        let s = sample.unwrap();
        assert!(s.duration_secs > 1.0 && s.duration_secs < 86_400.0);
        assert!(s.position_secs >= 0.0 && s.position_secs <= s.duration_secs);
    }
}
