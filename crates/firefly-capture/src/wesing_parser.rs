//! Pure-Rust WeSing parsing, path anti-bleed guards, `songMID` extraction, and PCM clock monitor.
//!
//! 100% platform-independent so every edge case is unit-tested on Linux CI as well as Windows.

use firefly_miaosic::{LyricLine, LyricWord, Lyrics};

/// Default WeSing accompaniment PCM byte rate: 44,100 Hz * 16-bit (2B) * 2 channels = 176,400 B/s.
pub const WESING_PCM_BYTES_PER_SEC_44K: f64 = 176_400.0;
/// Alternate 48 kHz accompaniment PCM byte rate (detected automatically by dual 5s rate self-check).
pub const WESING_PCM_BYTES_PER_SEC_48K: f64 = 192_000.0;

/// Normalize a Windows/POSIX file path for case-insensitive equality comparison.
fn normalize_path_for_compare(path: &str) -> String {
    path.trim()
        .replace('/', "\\")
        .to_ascii_lowercase()
}

fn strip_lyric_extension(norm_path: &str) -> Option<&str> {
    norm_path
        .strip_suffix(".qrc")
        .or_else(|| norm_path.strip_suffix(".lrc"))
}

/// Anti-bleed guard for WeSing Track 2 (`_Roma.qrc` / `_Roma.lrc` romanization track).
///
/// INVARIANT: Track 2's file path MUST equal Track 0's stem plus `_roma.qrc` or `_roma.lrc`
/// (case-insensitive). If WeSing switched to a new song without romanization, Track 2 in memory
/// may still retain the previous song's `_Roma.qrc` — rejecting mismatches guarantees zero
/// cross-song romanization bleed.
pub fn is_matching_roma_qrc_path(main_path: &str, roma_path: &str) -> bool {
    let main_norm = normalize_path_for_compare(main_path);
    let roma_norm = normalize_path_for_compare(roma_path);
    if main_norm.is_empty() || roma_norm.is_empty() {
        return false;
    }
    let Some(stem) = strip_lyric_extension(&main_norm) else {
        return false;
    };
    roma_norm == format!("{stem}_roma.qrc") || roma_norm == format!("{stem}_roma.lrc")
}

/// Anti-bleed guard for WeSing Track 1 (`_Trans.qrc` / `_trans.lrc` translation track).
pub fn is_matching_trans_qrc_path(main_path: &str, trans_path: &str) -> bool {
    let main_norm = normalize_path_for_compare(main_path);
    let trans_norm = normalize_path_for_compare(trans_path);
    if main_norm.is_empty() || trans_norm.is_empty() {
        return false;
    }
    let Some(stem) = strip_lyric_extension(&main_norm) else {
        return false;
    };
    trans_norm == format!("{stem}_trans.qrc")
        || trans_norm == format!("{stem}_trans.lrc")
        || trans_norm == format!("{stem}_ts.qrc")
        || trans_norm == format!("{stem}_ts.lrc")
}

/// Repair GBK/GB18030 bytes stored verbatim as Latin-1 codepoints inside a UTF-16 string
/// (a known WeSing PC quirk on certain cached tracks, e.g. `"Ã»È¡ÃûµÄ¸è"` -> `"没取名的歌"`).
///
/// Strictly guarded so genuine accented Western titles (`"Café"`, `"Beyoncé"`, `"Déjà Vu"`)
/// are NEVER modified: requires >= 2 consecutive non-ASCII Latin-1 bytes (`0x81..=0xFE`),
/// zero existing CJK characters, clean lossless GB18030 decoding, and >= 2 decoded CJK chars.
pub fn repair_latin1_gbk_mojibake(raw: &str) -> String {
    if raw.is_empty()
        || raw.chars().any(|c| ('\u{4E00}'..='\u{9FFF}').contains(&c))
        || !raw.chars().all(|c| (c as u32) <= 0xFF)
    {
        return raw.to_string();
    }
    let bytes: Vec<u8> = raw.chars().map(|c| c as u8).collect();
    let has_consecutive_high = bytes
        .windows(2)
        .any(|w| (0x81..=0xFE).contains(&w[0]) && (0x80..=0xFE).contains(&w[1]));
    if !has_consecutive_high {
        return raw.to_string();
    }
    let (decoded, had_errors) = encoding_rs::GB18030.decode_without_bom_handling(&bytes);
    if had_errors {
        return raw.to_string();
    }
    let cjk_count = decoded
        .chars()
        .filter(|c| ('\u{4E00}'..='\u{9FFF}').contains(c))
        .count();
    let has_bad_ctrl = decoded
        .chars()
        .any(|c| c.is_control() && c != '\t' && c != '\n' && c != '\r');
    if cjk_count >= 2 && !has_bad_ctrl {
        decoded.into_owned()
    } else {
        raw.to_string()
    }
}

/// Extract clean song title from WeSing main window caption (`"全民K歌 - <歌名>"`).
/// Returns `None` when WeSing is on home/lobby screen (plain `"全民K歌"` or empty).
pub fn parse_wesing_window_title(window_title: &str) -> Option<String> {
    let trimmed = window_title.trim();
    for sep in [" - ", " — ", " – ", "-"] {
        if let Some(rest) = trimmed.strip_prefix(&format!("全民K歌{sep}")) {
            let song = rest.trim();
            if !song.is_empty() {
                return Some(repair_latin1_gbk_mojibake(song));
            }
        }
    }
    None
}

/// Extract standard 14-character alphanumeric QQ/WeSing `songMID` from an accompaniment PCM path
/// such as `C:\...\0039MnYb0qxYhV\0039MnYb0qxYhV_accompany.pcm`.
pub fn extract_song_mid_from_pcm_path(pcm_path: &str) -> Option<String> {
    let lower = pcm_path.to_ascii_lowercase();
    if !lower.contains("_accompany.pcm") && !lower.ends_with(".pcm") {
        return None;
    }
    let file_name = pcm_path
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or_default();
    if let Some(prefix) = file_name
        .to_ascii_lowercase()
        .strip_suffix("_accompany.pcm")
        .map(|s| &file_name[..s.len()])
    {
        if is_valid_song_mid(prefix) {
            return Some(prefix.to_string());
        }
    }
    // Fallback: inspect parent directory segment
    let parent = pcm_path.rsplit(['\\', '/']).nth(1).unwrap_or_default();
    if is_valid_song_mid(parent) {
        return Some(parent.to_string());
    }
    None
}

/// Extract standard 14-character alphanumeric QQ/WeSing `songMID` from a main `.qrc`/`.lrc` path
/// such as `C:\...\002NsDhJ1n6mwG\002NsDhJ1n6mwG.qrc`.
pub fn extract_song_mid_from_qrc_path(qrc_path: &str) -> Option<String> {
    let file_name = qrc_path.rsplit(['\\', '/']).next().unwrap_or_default();
    let lower = file_name.to_ascii_lowercase();
    for suffix in [".qrc", ".lrc"] {
        if let Some(stem_len) = lower.strip_suffix(suffix).map(|s| s.len()) {
            let stem = &file_name[..stem_len];
            if is_valid_song_mid(stem) {
                return Some(stem.to_string());
            }
        }
    }
    let parent = qrc_path.rsplit(['\\', '/']).nth(1).unwrap_or_default();
    if is_valid_song_mid(parent) {
        return Some(parent.to_string());
    }
    None
}

fn is_valid_song_mid(candidate: &str) -> bool {
    candidate.len() == 14 && candidate.bytes().all(|b| b.is_ascii_alphanumeric())
}

/// Raw line captured from a WeSing `LyricTrack` in process memory.
#[derive(Debug, Clone)]
pub struct RawWeSingLine {
    pub start_secs: f64,
    pub duration_secs: f64,
    pub text: String,
    pub words: Vec<(f64, f64, String)>,
}

/// Convert captured WeSing main / translation / romanization tracks into `firefly-miaosic::Lyrics`
/// so they render seamlessly through `v0.3.0`'s 60fps `LyricStage` & desktop teleprompter.
pub fn assemble_wesing_lyrics(
    main_lines: Vec<RawWeSingLine>,
    trans_lines: Option<Vec<RawWeSingLine>>,
    roma_lines: Option<Vec<RawWeSingLine>>,
) -> Vec<Lyrics> {
    if main_lines.is_empty() {
        return Vec::new();
    }

    let mut primary_lines: Vec<LyricLine> = Vec::with_capacity(main_lines.len());
    for raw in main_lines {
        let words: Vec<LyricWord> = raw
            .words
            .into_iter()
            .filter(|(s, d, t)| s.is_finite() && d.is_finite() && *s >= 0.0 && !t.is_empty())
            .map(|(start, dur, text)| LyricWord {
                start,
                duration: dur.max(0.0),
                text,
            })
            .collect();
        let text = if !raw.text.trim().is_empty() {
            raw.text.trim().to_string()
        } else {
            words.iter().map(|w| w.text.as_str()).collect::<String>()
        };
        if text.trim().is_empty() {
            continue;
        }
        let start = if raw.start_secs.is_finite() && raw.start_secs >= 0.0 {
            raw.start_secs
        } else {
            words.first().map(|w| w.start).unwrap_or(0.0)
        };
        let end_time = if raw.duration_secs.is_finite() && raw.duration_secs > 0.0 {
            Some(start + raw.duration_secs)
        } else {
            words.last().map(|w| w.start + w.duration)
        };
        primary_lines.push(LyricLine {
            time: start,
            end_time,
            text,
            words,
            roma_words: Vec::new(),
            furigana: Vec::new(),
        });
    }

    // Attach track-2 word-level romanization directly onto matching primary lines AND emit a
    // dedicated `"roma"` track so both word-level karaoke and fallback line renderers work.
    let mut out = Vec::new();
    let mut roma_track_lines: Vec<LyricLine> = Vec::new();
    if let Some(r_lines) = roma_lines {
        for raw in r_lines {
            let r_words: Vec<LyricWord> = raw
                .words
                .into_iter()
                .filter(|(s, d, t)| s.is_finite() && d.is_finite() && *s >= 0.0 && !t.is_empty())
                .map(|(start, dur, text)| LyricWord {
                    start,
                    duration: dur.max(0.0),
                    text,
                })
                .collect();
            let text = if !raw.text.trim().is_empty() {
                raw.text.trim().to_string()
            } else {
                r_words.iter().map(|w| w.text.as_str()).collect::<String>()
            };
            if text.trim().is_empty() {
                continue;
            }
            let start = if raw.start_secs.is_finite() && raw.start_secs >= 0.0 {
                raw.start_secs
            } else {
                r_words.first().map(|w| w.start).unwrap_or(0.0)
            };
            let end_time = if raw.duration_secs.is_finite() && raw.duration_secs > 0.0 {
                Some(start + raw.duration_secs)
            } else {
                r_words.last().map(|w| w.start + w.duration)
            };
            // Bind `roma_words` onto the closest UNBOUND primary line within ±0.35s so overlapping
            // duet lines never drop the second line's romanization.
            if !r_words.is_empty() {
                if let Some(target) = primary_lines
                    .iter_mut()
                    .filter(|l| l.roma_words.is_empty() && (l.time - start).abs() <= 0.35)
                    .min_by(|a, b| (a.time - start).abs().total_cmp(&(b.time - start).abs()))
                {
                    target.roma_words = r_words.clone();
                }
            }
            roma_track_lines.push(LyricLine {
                time: start,
                end_time,
                text,
                words: r_words,
                roma_words: Vec::new(),
                furigana: Vec::new(),
            });
        }
    }

    primary_lines.sort_by(|a, b| a.time.total_cmp(&b.time));
    out.push(Lyrics {
        lang: "orig".into(),
        lines: primary_lines,
    });

    if let Some(t_lines) = trans_lines {
        let mut trans_out: Vec<LyricLine> = t_lines
            .into_iter()
            .filter_map(|raw| {
                let text = if !raw.text.trim().is_empty() {
                    raw.text.trim().to_string()
                } else {
                    raw.words
                        .iter()
                        .map(|(_, _, t)| t.as_str())
                        .collect::<String>()
                        .trim()
                        .to_string()
                };
                if text.is_empty() || !raw.start_secs.is_finite() || raw.start_secs < 0.0 {
                    return None;
                }
                Some(LyricLine {
                    time: raw.start_secs,
                    end_time: (raw.duration_secs > 0.0 && raw.duration_secs.is_finite())
                        .then_some(raw.start_secs + raw.duration_secs),
                    text,
                    words: Vec::new(),
                    roma_words: Vec::new(),
                    furigana: Vec::new(),
                })
            })
            .collect();
        if !trans_out.is_empty() {
            trans_out.sort_by(|a, b| a.time.total_cmp(&b.time));
            out.push(Lyrics {
                lang: "trans".into(),
                lines: trans_out,
            });
        }
    }

    if !roma_track_lines.is_empty() {
        roma_track_lines.sort_by(|a, b| a.time.total_cmp(&b.time));
        out.push(Lyrics {
            lang: "roma".into(),
            lines: roma_track_lines,
        });
    }

    out
}

/// Output of one tick of `PcmClockMonitor`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PcmClockSample {
    pub position_secs: f64,
    pub duration_secs: f64,
    pub is_paused: bool,
    pub using_fallback_rate: bool,
}

/// Dual 5-second rate self-check & pause-debounce monitor for `CAudioDecodeForPCM`.
///
/// - Converts `decoded_bytes / bytes_per_sec` (default `176_400.0` = 44.1kHz stereo s16le).
/// - Tracks consecutive 5s windows of `Δpos / Δwall`. If 2 consecutive windows fall outside
///   `[0.95, 1.05]` (e.g., rare 48kHz accompaniment at `~1.088x`), auto-calibrates to 48kHz
///   or switches to wall-clock fallback for the remainder of the current track.
/// - Applies a `450ms` stall threshold before reporting `Paused`, suppressed during window
///   move/resize (`GUI_INMOVESIZE` + 1.0s grace).
#[derive(Debug, Clone)]
pub struct PcmClockMonitor {
    bytes_per_sec: f64,
    last_decoded_bytes: u32,
    last_advance_wall_ms: i64,
    window_start_wall_ms: i64,
    window_start_bytes: u32,
    consecutive_bad_windows: u8,
    using_fallback_rate: bool,
    fallback_anchor_pos: f64,
    fallback_anchor_wall_ms: i64,
    is_paused: bool,
    move_resize_freeze_until_ms: i64,
}

impl Default for PcmClockMonitor {
    fn default() -> Self {
        Self::new()
    }
}

impl PcmClockMonitor {
    pub fn new() -> Self {
        Self {
            bytes_per_sec: WESING_PCM_BYTES_PER_SEC_44K,
            last_decoded_bytes: 0,
            last_advance_wall_ms: 0,
            window_start_wall_ms: 0,
            window_start_bytes: 0,
            consecutive_bad_windows: 0,
            using_fallback_rate: false,
            fallback_anchor_pos: 0.0,
            fallback_anchor_wall_ms: 0,
            // Start paused until `decoded_bytes` actually advances at least once, preventing a
            // 450ms false `Playing` preemption / BGM duck when attaching to an already-paused WeSing.
            is_paused: true,
            move_resize_freeze_until_ms: 0,
        }
    }

    pub fn reset_for_new_track(&mut self, _now_ms: i64) {
        self.bytes_per_sec = WESING_PCM_BYTES_PER_SEC_44K;
        self.last_decoded_bytes = 0;
        // Zero signals unanchored state so the first observed `decoded_bytes` (even if pre-buffered
        // > 0 while paused/counting-in) anchors cleanly without falsely reporting `Playing`!
        self.last_advance_wall_ms = 0;
        self.window_start_wall_ms = 0;
        self.window_start_bytes = 0;
        self.consecutive_bad_windows = 0;
        self.using_fallback_rate = false;
        self.fallback_anchor_pos = 0.0;
        self.fallback_anchor_wall_ms = 0;
        self.is_paused = true;
    }

    /// Wall-clock timestamp (`ms`) when `decoded_bytes` last actually moved.
    /// Used as `sampled_at_ms` during active playback so sub-chunk rAF interpolation flows
    /// continuously without 4Hz backward snaps between PCM decode bursts.
    pub fn last_advance_wall_ms(&self) -> i64 {
        self.last_advance_wall_ms
    }

    /// Record that the target window is currently being moved/resized (`GUI_INMOVESIZE`),
    /// freezing pause detection for `1000ms` to avoid false pause flicker.
    pub fn notify_move_resize(&mut self, now_ms: i64) {
        self.move_resize_freeze_until_ms = now_ms + 1000;
    }

    pub fn update(
        &mut self,
        total_bytes: u32,
        decoded_bytes: u32,
        now_ms: i64,
        in_move_resize: bool,
    ) -> PcmClockSample {
        if in_move_resize {
            self.notify_move_resize(now_ms);
        }
        if self.last_advance_wall_ms == 0 {
            self.last_advance_wall_ms = now_ms;
            self.window_start_wall_ms = now_ms;
            self.last_decoded_bytes = decoded_bytes;
            self.window_start_bytes = decoded_bytes;
            self.fallback_anchor_wall_ms = now_ms;
            self.fallback_anchor_pos = (decoded_bytes as f64) / self.bytes_per_sec;
        }

        let moved_forward = decoded_bytes > self.last_decoded_bytes;
        let seeked_backward = decoded_bytes < self.last_decoded_bytes;

        if moved_forward || seeked_backward {
            let dt_wall = (now_ms.saturating_sub(self.last_advance_wall_ms) as f64) / 1000.0;
            let seeked_forward = moved_forward
                && !self.is_paused
                && ((decoded_bytes - self.last_decoded_bytes) as f64) / self.bytes_per_sec
                    > dt_wall.max(0.0) + 1.5;

            if seeked_backward || seeked_forward {
                // User restarted or seeked forward/backward: re-anchor rate check & fallback cleanly
                self.window_start_wall_ms = now_ms;
                self.window_start_bytes = decoded_bytes;
                self.consecutive_bad_windows = 0;
                self.fallback_anchor_pos = (decoded_bytes as f64) / self.bytes_per_sec;
                self.fallback_anchor_wall_ms = now_ms;
            }
            self.last_decoded_bytes = decoded_bytes;
            self.last_advance_wall_ms = now_ms;
            // Only unpause on genuine forward playback progress (never flip to Playing on a
            // backward seek / zero reset while already paused!).
            if self.is_paused && moved_forward {
                let decoded_pos = (decoded_bytes as f64) / self.bytes_per_sec;
                let paused_seeked_forward = (decoded_pos - self.fallback_anchor_pos).abs() > 1.5;
                self.is_paused = false;
                self.window_start_wall_ms = now_ms;
                self.window_start_bytes = decoded_bytes;
                // In fallback-rate mode, preserve the accurately frozen wall-clock anchor unless
                // the user actually seeked forward while paused!
                if !self.using_fallback_rate || seeked_forward || paused_seeked_forward {
                    self.fallback_anchor_pos = decoded_pos;
                }
                self.fallback_anchor_wall_ms = now_ms;
            }
        } else {
            // `decoded_bytes` unchanged: check pause threshold unless frozen by window drag
            let frozen = now_ms <= self.move_resize_freeze_until_ms;
            let stalled_ms = now_ms.saturating_sub(self.last_advance_wall_ms);
            if !frozen && stalled_ms >= 450 {
                if !self.is_paused {
                    // Freeze fallback clock at the last real advance timestamp (avoiding +450ms drift per pause!)
                    let freeze_ts = self.last_advance_wall_ms.max(self.fallback_anchor_wall_ms);
                    self.fallback_anchor_pos = self.current_position_raw(decoded_bytes, freeze_ts);
                    self.fallback_anchor_wall_ms = freeze_ts;
                    self.is_paused = true;
                }
                self.window_start_wall_ms = now_ms;
                self.window_start_bytes = decoded_bytes;
            }
        }

        // Dual 5-second rate self-check while continuously playing forward
        if !self.is_paused && !self.using_fallback_rate && decoded_bytes >= self.window_start_bytes {
            let wall_ms = now_ms.saturating_sub(self.window_start_wall_ms);
            if wall_ms >= 5000 {
                let d_wall = (wall_ms as f64) / 1000.0;
                let d_bytes = (decoded_bytes - self.window_start_bytes) as f64;
                let d_pos = d_bytes / self.bytes_per_sec;
                let ratio = d_pos / d_wall;
                if (0.95..=1.05).contains(&ratio) {
                    self.consecutive_bad_windows = 0;
                } else {
                    self.consecutive_bad_windows = self.consecutive_bad_windows.saturating_add(1);
                    if self.consecutive_bad_windows >= 2 {
                        // First check if 48kHz PCM matches cleanly (`d_bytes / d_wall ≈ 192,000`)
                        let ratio_48k = (d_bytes / WESING_PCM_BYTES_PER_SEC_48K) / d_wall;
                        if (0.95..=1.05).contains(&ratio_48k) {
                            self.bytes_per_sec = WESING_PCM_BYTES_PER_SEC_48K;
                            self.consecutive_bad_windows = 0;
                        } else {
                            self.using_fallback_rate = true;
                            self.fallback_anchor_pos =
                                ((decoded_bytes as f64) / self.bytes_per_sec).max(0.0);
                            self.fallback_anchor_wall_ms = now_ms;
                        }
                    }
                }
                self.window_start_wall_ms = now_ms;
                self.window_start_bytes = decoded_bytes;
            }
        }

        let duration_secs = (total_bytes as f64) / self.bytes_per_sec;
        let position_secs = self
            .current_position_raw(decoded_bytes, now_ms)
            .clamp(0.0, if duration_secs > 0.0 { duration_secs } else { 86_400.0 });

        PcmClockSample {
            position_secs,
            duration_secs,
            is_paused: self.is_paused,
            using_fallback_rate: self.using_fallback_rate,
        }
    }

    fn current_position_raw(&self, decoded_bytes: u32, now_ms: i64) -> f64 {
        if self.using_fallback_rate {
            if self.is_paused {
                self.fallback_anchor_pos
            } else {
                let elapsed = (now_ms.saturating_sub(self.fallback_anchor_wall_ms) as f64) / 1000.0;
                (self.fallback_anchor_pos + elapsed.max(0.0)).max(0.0)
            }
        } else {
            (decoded_bytes as f64) / self.bytes_per_sec
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roma_qrc_path_anti_bleed_guard_is_strict() {
        assert!(is_matching_roma_qrc_path(
            r"C:\WeSingCache\001Abc\song.qrc",
            r"C:\WeSingCache\001Abc\song_Roma.qrc"
        ));
        assert!(is_matching_roma_qrc_path(
            r"C:/WeSingCache/001Abc/Song.QRC",
            r"C:\WeSingCache\001Abc\song_roma.qrc"
        ));
        // Previous song's leftover `_Roma.qrc` MUST be rejected!
        assert!(!is_matching_roma_qrc_path(
            r"C:\WeSingCache\002New\new_song.qrc",
            r"C:\WeSingCache\001Old\old_song_Roma.qrc"
        ));
        assert!(!is_matching_roma_qrc_path(
            r"C:\WeSingCache\002New\new_song.qrc",
            ""
        ));
        // `.lrc` main tracks also match `_trans.lrc` and `_roma.lrc`
        assert!(is_matching_trans_qrc_path(
            r"C:\WeSingCache\003\song.lrc",
            r"C:\WeSingCache\003\song_Trans.lrc"
        ));
        assert!(is_matching_roma_qrc_path(
            r"C:\WeSingCache\003\song.lrc",
            r"C:\WeSingCache\003\song_Roma.lrc"
        ));
    }

    #[test]
    fn extracts_14_char_song_mid_and_window_title() {
        assert_eq!(
            extract_song_mid_from_pcm_path(
                r"C:\Users\ASUS\AppData\Roaming\WeSing\0039MnYb0qxYhV\0039MnYb0qxYhV_accompany.pcm"
            ),
            Some("0039MnYb0qxYhV".to_string())
        );
        assert_eq!(extract_song_mid_from_pcm_path(r"C:\temp\short.pcm"), None);

        assert_eq!(
            parse_wesing_window_title("全民K歌 - Lemon"),
            Some("Lemon".to_string())
        );
        assert_eq!(parse_wesing_window_title("全民K歌"), None);
    }

    #[test]
    fn pcm_clock_self_check_handles_44k_48k_pause_and_drag_freeze() {
        let mut clk = PcmClockMonitor::new();
        let total_44k = (176_400.0 * 240.0) as u32;
        // Stationary initial sample starts paused (no false preemption on already-paused WeSing)
        let s0 = clk.update(total_44k, 0, 1000, false);
        assert!(s0.is_paused);

        // First forward byte advance immediately flips to playing
        let s_play = clk.update(total_44k, 17_640, 1100, false);
        assert!(!s_play.is_paused);

        // Normal 44.1kHz playback over 10 seconds -> stays accurate & non-fallback
        let s1 = clk.update(total_44k, 176_400 * 5, 6000, false);
        assert!((s1.position_secs - 5.0).abs() < 0.01);
        assert!(!s1.using_fallback_rate);
        let s2 = clk.update(total_44k, 176_400 * 10, 11000, false);
        assert!((s2.position_secs - 10.0).abs() < 0.01);
        assert!(!s2.using_fallback_rate);

        // Window drag freezes pause detection for 1.0s even if bytes temporarily stall
        let s_drag = clk.update(total_44k, 176_400 * 10, 11600, true);
        assert!(!s_drag.is_paused, "dragging window must not falsely trigger pause");

        // After freeze expires and stall continues >= 450ms -> paused
        let s_pause = clk.update(total_44k, 176_400 * 10, 12700, false);
        assert!(s_pause.is_paused);

        // Dual 5s 48kHz accompaniment -> auto-calibrates to 192,000 B/s without falling back
        clk.reset_for_new_track(20_000);
        let total_48k = 192_000 * 180;
        // Pre-buffered bytes on first sample MUST stay paused (no false Playing preemption!)
        let s_prebuf = clk.update(total_48k, 192_000, 20_000, false);
        assert!(s_prebuf.is_paused, "pre-buffered initial sample must stay paused until advancing");
        let _ = clk.update(total_48k, 192_000 + 19_200, 20_100, false); // starts playing at +100ms
        let _ = clk.update(total_48k, 192_000 * 6 + 19_200, 25_100, false);
        let s_48 = clk.update(total_48k, 192_000 * 11 + 19_200, 30_100, false);
        assert!(!s_48.using_fallback_rate);
        assert!(
            (s_48.position_secs - 11.1).abs() < 0.05,
            "expected auto-calibrated 48kHz position ~11.1s, got {}",
            s_48.position_secs
        );

        // Forward seeks (e.g. skipping intro twice) MUST re-anchor cleanly without falsely tripping fallback!
        let _ = clk.update(total_48k, 192_000 * 35, 30_200, false);
        let _ = clk.update(total_48k, 192_000 * 40, 35_200, false);
        let _ = clk.update(total_48k, 192_000 * 70, 35_300, false);
        let s_seek = clk.update(total_48k, 192_000 * 75, 40_300, false);
        assert!(!s_seek.using_fallback_rate, "forward seeks must re-anchor without entering fallback");
        assert!((s_seek.position_secs - 75.0).abs() < 0.05);
    }

    #[test]
    fn overlapping_duet_lines_each_bind_their_own_roma_words() {
        let main = vec![
            RawWeSingLine {
                start_secs: 10.0,
                duration_secs: 2.0,
                text: "第一声部".into(),
                words: vec![(10.0, 2.0, "第一声部".into())],
            },
            RawWeSingLine {
                start_secs: 10.1,
                duration_secs: 2.0,
                text: "第二声部".into(),
                words: vec![(10.1, 2.0, "第二声部".into())],
            },
        ];
        let roma = vec![
            RawWeSingLine {
                start_secs: 10.0,
                duration_secs: 2.0,
                text: "part1".into(),
                words: vec![(10.0, 2.0, "part1".into())],
            },
            RawWeSingLine {
                start_secs: 10.05,
                duration_secs: 2.0,
                text: "part2".into(),
                words: vec![(10.05, 2.0, "part2".into())],
            },
        ];
        let tracks = assemble_wesing_lyrics(main, None, Some(roma));
        assert_eq!(tracks[0].lines[0].roma_words.len(), 1);
        assert_eq!(tracks[0].lines[1].roma_words.len(), 1);
        assert_eq!(tracks[0].lines[0].roma_words[0].text, "part1");
        assert_eq!(tracks[0].lines[1].roma_words[0].text, "part2");
    }

    #[test]
    fn assembles_main_and_roma_word_level_tracks() {
        let main = vec![RawWeSingLine {
            start_secs: 1.0,
            duration_secs: 2.0,
            text: "夢ならば".into(),
            words: vec![
                (1.0, 0.5, "夢".into()),
                (1.5, 0.5, "な".into()),
                (2.0, 0.5, "ら".into()),
                (2.5, 0.5, "ば".into()),
            ],
        }];
        let roma = vec![RawWeSingLine {
            start_secs: 1.0,
            duration_secs: 2.0,
            text: "yume na ra ba".into(),
            words: vec![
                (1.0, 0.5, "yume ".into()),
                (1.5, 0.5, "na ".into()),
                (2.0, 0.5, "ra ".into()),
                (2.5, 0.5, "ba".into()),
            ],
        }];
        let tracks = assemble_wesing_lyrics(main, None, Some(roma));
        assert_eq!(tracks.len(), 2);
        assert_eq!(tracks[0].lang, "orig");
        assert_eq!(tracks[0].lines[0].words.len(), 4);
        assert_eq!(tracks[0].lines[0].roma_words.len(), 4);
        assert_eq!(tracks[1].lang, "roma");
    }

    #[test]
    fn pcm_clock_does_not_unpause_on_backward_seek_while_paused() {
        let mut mon = PcmClockMonitor::new();
        let total = 176_400 * 60;
        let _ = mon.update(total, 176_400 * 10, 1_000, false);
        // Pause after >450ms stall
        let paused = mon.update(total, 176_400 * 10, 1_600, false);
        assert!(paused.is_paused);
        // Backward seek while paused MUST remain paused (never flicker to Playing!)
        let rewound = mon.update(total, 176_400 * 2, 1_800, false);
        assert!(rewound.is_paused);
        assert!((rewound.position_secs - 2.0).abs() < 0.05);
    }

    #[test]
    fn repairs_wesing_latin1_gbk_mojibake_without_corrupting_western_titles() {
        assert_eq!(
            parse_wesing_window_title("全民K歌 - Ã»È¡ÃûµÄ¸è"),
            Some("没取名的歌".into())
        );
        assert_eq!(
            parse_wesing_window_title("全民K歌 - Café Déjà Vu"),
            Some("Café Déjà Vu".into())
        );
        assert_eq!(
            parse_wesing_window_title("全民K歌 - Beyoncé - Halo"),
            Some("Beyoncé - Halo".into())
        );
        assert_eq!(
            parse_wesing_window_title("全民K歌 - 晴天"),
            Some("晴天".into())
        );
    }
}
