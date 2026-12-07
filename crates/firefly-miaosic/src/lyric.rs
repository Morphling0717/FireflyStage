use regex::Regex;
use serde::{Deserialize, Serialize};
use std::sync::OnceLock;

/// Single word / syllable karaoke timing segment inside a lyric line.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct LyricWord {
    /// Absolute start time in seconds from track beginning.
    pub start: f64,
    /// Duration of this word/syllable in seconds.
    pub duration: f64,
    /// Word/character text (may carry spacing for multi-word languages).
    pub text: String,
}

/// Japanese furigana (`<ruby>`) segment.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct FuriganaSegment {
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ruby: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct LyricLine {
    /// Timestamp in seconds
    pub time: f64,
    /// Optional explicit line end timestamp in seconds (from QRC/YRC/KRC line durations)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_time: Option<f64>,
    pub text: String,
    /// Word-level karaoke timings (empty for standard line-by-line LRC)
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub words: Vec<LyricWord>,
    /// Word-level romanization / pronunciation timings
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub roma_words: Vec<LyricWord>,
    /// Japanese furigana (<ruby>) annotations parsed from QQ QRC `[kana:]`
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub furigana: Vec<FuriganaSegment>,
}

impl LyricLine {
    pub fn simple(time: f64, text: impl Into<String>) -> Self {
        Self {
            time,
            end_time: None,
            text: text.into(),
            words: Vec::new(),
            roma_words: Vec::new(),
            furigana: Vec::new(),
        }
    }

    /// Earliest timestamp at which this line should appear on screen.
    /// Prevents YRC/QRC pickup words that start slightly earlier than the line tag from being clipped.
    pub fn display_start(&self) -> f64 {
        self.words
            .first()
            .filter(|w| w.start.is_finite() && w.start >= 0.0)
            .map(|w| w.start.min(self.time))
            .unwrap_or(self.time)
    }

    pub fn has_word_timings(&self) -> bool {
        !self.words.is_empty()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Lyrics {
    /// Language code (e.g. "zh", "ja", "ko", "en", "trans", "roma")
    pub lang: String,
    pub lines: Vec<LyricLine>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct LyricContext {
    pub now: LyricLine,
    pub index: usize,
    pub total: usize,
    pub prev: Vec<LyricLine>,
    pub next: Vec<LyricLine>,
}

fn time_tag_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\[(\d+):(\d+)(?:[.:](\d+))?\]").expect("valid lrc regex"))
}

fn enhanced_word_tag_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"<\d+:\d+(?:[.:]\d+)?>").expect("valid enhanced lrc regex"))
}

fn meta_tag_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)\[(?:ar|ti|al|by|offset|id|hash|sign|qq|total|language|kana|re|ve):[^\]]*\]")
            .expect("valid lrc meta tag regex")
    })
}

fn offset_tag_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)\[offset\s*:\s*([+-]?\d+)\s*\]").expect("valid offset regex"))
}

fn decode_lyric_entities(raw: &str) -> String {
    raw.replace('\u{FEFF}', "")
        .replace("&apos;", "'")
        .replace("&#39;", "'")
        .replace("&quot;", "\"")
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&nbsp;", " ")
}

/// Detect whether a lyric line is a song credit / metadata header (e.g. `作词 : ...`, `Composed by：...`)
/// rather than actual sung lyrics.
pub fn is_metadata_credit_line(text: &str) -> bool {
    let t = text.trim();
    if t.is_empty() {
        return false;
    }
    let lower = t.to_ascii_lowercase();
    const CREDIT_PREFIXES: &[&str] = &[
        "作词",
        "作曲",
        "编曲",
        "制作人",
        "制作：",
        "制作:",
        "词：",
        "词:",
        "词 :",
        "曲：",
        "曲:",
        "曲 :",
        "混音",
        "母带",
        "监制",
        "统筹",
        "鼓：",
        "鼓:",
        "制谱",
        "美工",
        "歌曲名",
        "歌手名",
        "op：",
        "op:",
        "sp：",
        "sp:",
        "lyrics by",
        "composed by",
        "produced by",
        "arranged by",
        "written by",
        "mixed by",
        "mastered by",
        "executive produce",
        "produce：",
        "produce:",
        "sound produce",
        "strings arrange",
        "lead & background",
        "drums :",
        "mixing :",
    ];
    for prefix in CREDIT_PREFIXES {
        if lower.starts_with(prefix) {
            return true;
        }
    }
    // Generic instrument/role words must be followed by a colon (`:` or `：`) so real lyrics
    // like "吉他弹着旧时光" or "人声鼎沸" are never misclassified as metadata credit lines.
    const COLON_REQUIRED_PREFIXES: &[&str] = &[
        "吉他",
        "贝斯",
        "键盘",
        "人声",
        "乐器",
        "弦乐",
        "和声",
        "合声",
        "录音",
        "后期",
        "策划",
        "出品",
        "recording",
        "keyboards",
    ];
    for prefix in COLON_REQUIRED_PREFIXES {
        if let Some(rest) = lower.strip_prefix(prefix) {
            let trimmed_rest = rest.trim_start();
            if trimmed_rest.starts_with(':') || trimmed_rest.starts_with('：') {
                return true;
            }
        }
    }
    false
}

/// Sanitize a translation lyric line, stripping platform placeholder markers (`//`, `/`, `-`)
/// and translation copyright/credit banners that should never be displayed as bilingual subtitles.
pub fn sanitize_translation_text(text: &str) -> String {
    let t = text.trim();
    if t.is_empty() {
        return String::new();
    }
    // Strip pure spacer / untranslated placeholders (`//`, `/`, `-`, `——`, `~`, etc.)
    if t.chars().all(|c| {
        matches!(
            c,
            '/' | '\\' | '-' | '—' | '–' | '_' | '~' | '～' | '…' | '.' | '·' | '•' | '*' | ' ' | '\t' | '\u{3000}'
        )
    }) {
        return String::new();
    }

    let lower = t.to_ascii_lowercase();
    const BANNER_CONTAINS: &[&str] = &[
        "qq音乐享有本翻译",
        "tme享有本翻译",
        "以下歌词翻译由",
        "授权网易云音乐使用",
        "翻译水平有限",
        "本翻译作品的著作权",
    ];
    for needle in BANNER_CONTAINS {
        if lower.contains(needle) {
            return String::new();
        }
    }

    // Strip leading/trailing translator credit headers like `(翻译：xxx)` / `译者：xxx` / `歌曲名 xxx`
    let unwrapped = t
        .trim_start_matches(&['(', '（', '[', '【'][..])
        .trim_end_matches(&[')', '）', ']', '】'][..])
        .trim();
    let unwrapped_lower = unwrapped.to_ascii_lowercase();
    const TRANS_CREDIT_PREFIXES: &[&str] = &[
        "翻译：",
        "翻译:",
        "译者：",
        "译者:",
        "歌词翻译",
        "中文翻译",
        "译：",
        "译:",
        "translated by",
    ];
    for prefix in TRANS_CREDIT_PREFIXES {
        if unwrapped_lower.starts_with(prefix) {
            return String::new();
        }
    }

    if is_metadata_credit_line(t) {
        return String::new();
    }

    t.to_string()
}

/// Detect dominant language of lyrics text heuristically.
pub fn detect_lyric_lang(text: &str) -> String {
    let mut ja_kana = 0usize;
    let mut ko_hangul = 0usize;
    let mut cjk = 0usize;
    let mut latin = 0usize;

    for ch in text.chars() {
        match ch as u32 {
            0x3040..=0x30FF => ja_kana += 1,
            0xAC00..=0xD7AF => ko_hangul += 1,
            0x4E00..=0x9FFF => cjk += 1,
            0x0041..=0x007A => latin += 1,
            _ => {}
        }
    }

    if ja_kana >= 4 {
        "ja".to_string()
    } else if ko_hangul >= 4 {
        "ko".to_string()
    } else if cjk >= 4 {
        "zh".to_string()
    } else if latin > 0 {
        "en".to_string()
    } else {
        "und".to_string()
    }
}

fn parse_lrc_inner(lang: impl Into<String>, raw: &str, is_translation: bool) -> Lyrics {
    let re = time_tag_regex();
    let word_re = enhanced_word_tag_regex();
    let meta_re = meta_tag_regex();
    let cleaned_raw = decode_lyric_entities(raw);

    // Optional LRC [offset:±ms] header (positive offset shifts lyrics earlier per LRC spec)
    let offset_secs: f64 = offset_tag_regex()
        .captures(&cleaned_raw)
        .and_then(|c| c.get(1)?.as_str().parse::<f64>().ok())
        .filter(|ms| ms.is_finite())
        .map(|ms| (-ms / 1000.0).clamp(-3600.0, 3600.0))
        .unwrap_or(0.0);

    let mut lines = Vec::new();

    for raw_line in cleaned_raw.lines() {
        let trimmed = raw_line.trim_end_matches('\r');
        let without_ts = re.replace_all(trimmed, "");
        let without_word = word_re.replace_all(&without_ts, "");
        let without_meta = meta_re.replace_all(&without_word, "");
        let mut lyric_text = without_meta.trim().to_string();
        if is_translation {
            lyric_text = sanitize_translation_text(&lyric_text);
        }

        for cap in re.captures_iter(trimmed) {
            let mins: f64 = cap
                .get(1)
                .and_then(|m| m.as_str().parse().ok())
                .unwrap_or(0.0);
            let secs: f64 = cap
                .get(2)
                .and_then(|m| m.as_str().parse().ok())
                .unwrap_or(0.0);
            let frac: f64 = cap
                .get(3)
                .map(|m| {
                    let s = m.as_str();
                    // Clip to 9 digits (nanoseconds) so huge digit runs never overflow 10f64.powi -> Inf
                    let clipped = &s[..s.len().min(9)];
                    let val: f64 = clipped.parse().unwrap_or(0.0);
                    val / 10f64.powi(clipped.len() as i32)
                })
                .unwrap_or(0.0);

            if !mins.is_finite() || !secs.is_finite() || !frac.is_finite() {
                continue;
            }
            let raw_time = mins * 60.0 + secs + frac + offset_secs;
            if !raw_time.is_finite() {
                continue;
            }
            let time = raw_time.clamp(0.0, 864_000.0);
            lines.push(LyricLine::simple(time, lyric_text.clone()));
        }
    }

    lines.sort_by(|a, b| a.time.total_cmp(&b.time));

    // Deduplicate identical timestamps cleanly without smashing multiple [00:00.00] credit lines
    // into a single giant string or letting credits override a real lyric at the same timestamp.
    let mut deduped: Vec<LyricLine> = Vec::with_capacity(lines.len());
    for line in lines {
        if let Some(last) = deduped.last_mut() {
            if (last.time - line.time).abs() < 0.002 {
                if line.text.is_empty() {
                    continue;
                }
                if last.text.is_empty() {
                    last.text = line.text;
                    continue;
                }
                if last.text == line.text {
                    continue;
                }
                let last_is_credit = is_metadata_credit_line(&last.text);
                let cur_is_credit = is_metadata_credit_line(&line.text);
                match (last_is_credit, cur_is_credit) {
                    // Real lyric beats metadata credit at identical timestamp (e.g. [00:00.00])
                    (true, false) => last.text = line.text,
                    // Never concatenate 8 credits at [00:00.00] into one unreadable line
                    (true, true) | (false, true) => {}
                    // Two distinct real lines at exact same timestamp (e.g. duet)
                    (false, false) => {
                        if is_translation {
                            // Prefer the later/cleaner translation rather than doubling up
                            last.text = line.text;
                        } else {
                            last.text.push_str(" / ");
                            last.text.push_str(&line.text);
                        }
                    }
                }
                continue;
            }
        }
        deduped.push(line);
    }

    // For translation tracks, strip trailing/leading purely empty lines only if ALL lines are empty
    if is_translation && deduped.iter().all(|l| l.text.is_empty()) {
        deduped.clear();
    }

    Lyrics {
        lang: lang.into(),
        lines: deduped,
    }
}

/// Parse standard LRC format (including multiple timestamps per line and `[offset:ms]`).
pub fn parse_lrc(lang: impl Into<String>, raw: &str) -> Lyrics {
    parse_lrc_inner(lang, raw, false)
}

/// Parse a translation LRC track, automatically stripping `//`, `/`, copyright banners, and credit headers.
pub fn parse_trans_lrc(lang: impl Into<String>, raw: &str) -> Lyrics {
    parse_lrc_inner(lang, raw, true)
}

/// Detect dominant language of a slice of lyric lines, ignoring metadata credit headers
/// (so Chinese `作词 : ...` headers don't misclassify English/Japanese songs as `zh`).
pub fn detect_lyric_lang_from_lines(lines: &[LyricLine]) -> String {
    let sung_only: String = lines
        .iter()
        .filter(|l| !is_metadata_credit_line(&l.text))
        .map(|l| l.text.as_str())
        .collect();
    let sample = if sung_only.trim().is_empty() {
        lines.iter().map(|l| l.text.as_str()).collect::<String>()
    } else {
        sung_only
    };
    detect_lyric_lang(&sample)
}

pub fn parse_lrc_auto_lang(raw: &str) -> Lyrics {
    let parsed = parse_lrc("und", raw);
    let lang = detect_lyric_lang_from_lines(&parsed.lines);
    Lyrics {
        lang,
        lines: parsed.lines,
    }
}

impl Lyrics {
    pub fn has_word_timings(&self) -> bool {
        self.lines.iter().any(|l| !l.words.is_empty())
    }

    pub fn has_roma_words(&self) -> bool {
        self.lines.iter().any(|l| !l.roma_words.is_empty())
    }

    pub fn has_furigana(&self) -> bool {
        self.lines.iter().any(|l| !l.furigana.is_empty())
    }

    /// Find the active lyric index at `time_secs`.
    /// Uses `display_start()` so pickup syllables earlier than the line tag never get clipped.
    /// Returns `None` if playback has not yet reached the first timed lyric line (with 150ms lead-in),
    /// preventing the first line from being prematurely stuck during an instrumental intro.
    pub fn find_index(&self, time_secs: f64) -> Option<usize> {
        if self.lines.is_empty() || !time_secs.is_finite() {
            return None;
        }
        let pos = self
            .lines
            .partition_point(|line| line.display_start() <= time_secs);
        if pos == 0 {
            if self.lines[0].display_start() <= time_secs + 0.15 {
                Some(0)
            } else {
                None
            }
        } else {
            Some(pos - 1)
        }
    }

    /// Find active lyric line along with non-empty `prev` and `next` context lines.
    pub fn find_context(
        &self,
        time_secs: f64,
        prev_count: usize,
        next_count: usize,
    ) -> Option<LyricContext> {
        let idx = self.find_index(time_secs)?;

        let mut prev = Vec::with_capacity(prev_count);
        let mut p = idx;
        while p > 0 && prev.len() < prev_count {
            p -= 1;
            if !self.lines[p].text.trim().is_empty() {
                prev.push(self.lines[p].clone());
            }
        }
        prev.reverse();

        let mut next = Vec::with_capacity(next_count);
        let mut n = idx + 1;
        while n < self.lines.len() && next.len() < next_count {
            if !self.lines[n].text.trim().is_empty() {
                next.push(self.lines[n].clone());
            }
            n += 1;
        }

        Some(LyricContext {
            now: self.lines[idx].clone(),
            index: idx,
            total: self.lines.len(),
            prev,
            next,
        })
    }
}

/// Normalize lyric text for cross-source text comparison (strips whitespace & punctuation, lowercases).
pub fn normalize_lyric_text_for_match(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(|c| c.to_lowercase())
        .collect()
}

/// Normalize text lightly for duplicate-check between original and translation/roma lines.
fn normalize_for_dedup(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_whitespace())
        .flat_map(|c| c.to_lowercase())
        .collect()
}

fn is_pure_music_marker(text: &str) -> bool {
    let t = text.trim();
    if t.is_empty() {
        return false;
    }
    let lower = t.to_ascii_lowercase();
    const MARKERS: &[&str] = &[
        "纯音乐",
        "請欣賞",
        "请欣赏",
        "此歌曲为没有填词的纯音乐",
        "该歌曲为纯音乐",
        "没有填词",
        "无歌词",
        "no lyrics",
    ];
    if MARKERS.iter().any(|m| lower.contains(m)) {
        return true;
    }
    let unwrapped = lower
        .trim_matches(|c: char| matches!(c, '(' | ')' | '[' | ']' | '（' | '）' | '【' | '】' | '-' | ' '));
    matches!(unwrapped, "instrumental" | "inst" | "inst." | "pure music")
}

/// Strict shape-gated detection for instrumental placeholder tracks ("纯音乐，请欣赏").
/// Strips metadata credit headers first so tracks with composer/arranger credits + "纯音乐，请欣赏"
/// are still recognized as pure music and never polluted by cross-source vocal lyrics.
pub fn is_pure_music_lyrics(tracks: &[Lyrics]) -> bool {
    let primary = tracks
        .iter()
        .find(|l| l.lang != "trans" && l.lang != "roma" && !l.lines.is_empty())
        .or_else(|| tracks.iter().find(|l| !l.lines.is_empty()));
    let Some(primary) = primary else {
        return false;
    };
    let sung_lines: Vec<&LyricLine> = primary
        .lines
        .iter()
        .filter(|l| !l.text.trim().is_empty() && !is_metadata_credit_line(&l.text))
        .collect();
    match sung_lines.len() {
        1 => is_pure_music_marker(&sung_lines[0].text),
        2 => is_pure_music_marker(&sung_lines[0].text) || is_pure_music_marker(&sung_lines[1].text),
        _ => false,
    }
}

fn is_han_char(c: char) -> bool {
    let cp = c as u32;
    (0x4E00..=0x9FFF).contains(&cp) || (0x3400..=0x4DBF).contains(&cp)
}

fn is_kana_or_hangul(c: char) -> bool {
    let cp = c as u32;
    (0x3040..=0x30FF).contains(&cp)
        || (0x31F0..=0x31FF).contains(&cp)
        || (0xAC00..=0xD7AF).contains(&cp)
        || (0x1100..=0x11FF).contains(&cp)
}

fn is_valid_roma_syllable(s: &str) -> bool {
    let bytes = s.as_bytes();
    if bytes.is_empty() {
        return false;
    }
    let last_is_digit = bytes[bytes.len() - 1].is_ascii_digit();
    let alpha_end = if last_is_digit {
        bytes.len() - 1
    } else {
        bytes.len()
    };
    alpha_end > 0 && bytes[..alpha_end].iter().all(|b| b.is_ascii_alphabetic())
}

/// Split a romanization string into syllable units preserving trailing inter-word whitespace,
/// matching the original spacing when joined.
fn split_roma_units(roma_text: &str) -> Vec<String> {
    let mut rest = roma_text.trim();
    if rest.is_empty() {
        return Vec::new();
    }
    let syllables: Vec<&str> = rest.split_whitespace().collect();
    let mut units = Vec::with_capacity(syllables.len());
    for syl in syllables {
        if let Some(after) = rest.strip_prefix(syl) {
            let trimmed_after = after.trim_start();
            let gap_len = after.len() - trimmed_after.len();
            let mut u = String::with_capacity(syl.len() + gap_len);
            u.push_str(syl);
            u.push_str(&after[..gap_len]);
            units.push(u);
            rest = trimmed_after;
        } else {
            units.push(syl.to_string());
        }
    }
    units
}

/// Validate word-level roma timings (finite non-negative, non-decreasing starts, non-empty joined text).
pub fn validate_roma_words(words: Vec<LyricWord>) -> Vec<LyricWord> {
    let mut out = Vec::with_capacity(words.len());
    let mut prev_start = -1.0f64;
    for w in words {
        if !w.start.is_finite()
            || !w.duration.is_finite()
            || w.start < 0.0
            || w.duration < 0.0
            || w.start + 1e-4 < prev_start
        {
            return Vec::new();
        }
        prev_start = w.start;
        if !w.text.is_empty() {
            out.push(w);
        }
    }
    let joined: String = out.iter().map(|w| w.text.as_str()).collect();
    if joined.trim().is_empty() {
        return Vec::new();
    }
    out
}

/// Synthesize word-level Cantonese romanization (`roma_words`) for a single pure-Han lyric line
/// when every non-whitespace word unit is a single CJK ideograph and matches the exact count of
/// romanization syllables (`^[A-Za-z]+[0-9]?$`).
///
/// NOTE: Callers operating on a full song MUST first check that no timed line in the song contains
/// Hiragana/Katakana/Hangul (since Japanese kanji can expand into multiple syllables and falsely match).
pub fn synthesize_cantonese_roma_words(line: &mut LyricLine, roma_text: &str) -> bool {
    if !line.roma_words.is_empty() || line.words.is_empty() {
        return false;
    }
    let trimmed_roma = roma_text.trim();
    if trimmed_roma.is_empty() {
        return false;
    }

    let mut han_words: Vec<&LyricWord> = Vec::with_capacity(line.words.len());
    for w in &line.words {
        let t = w.text.trim();
        if t.is_empty() {
            continue;
        }
        let mut chars = t.chars();
        let Some(first) = chars.next() else {
            continue;
        };
        if chars.next().is_some() || !is_han_char(first) {
            return false;
        }
        han_words.push(w);
    }
    if han_words.is_empty() {
        return false;
    }

    let units = split_roma_units(trimmed_roma);
    if han_words.len() != units.len() {
        return false;
    }
    if !units.iter().all(|u| is_valid_roma_syllable(u.trim())) {
        return false;
    }

    let candidate: Vec<LyricWord> = han_words
        .into_iter()
        .zip(units)
        .map(|(w, text)| LyricWord {
            start: w.start,
            duration: w.duration,
            text,
        })
        .collect();

    let validated = validate_roma_words(candidate);
    if validated.is_empty() {
        return false;
    }
    line.roma_words = validated;
    true
}

/// Song-wide Cantonese 1-to-1 word-level romanization synthesis.
/// Refuses to synthesize if ANY word-timed line in the song contains Japanese kana or Korean hangul.
pub fn fill_cantonese_roma_words(primary_lines: &mut [LyricLine], roma_track: &Lyrics) {
    if primary_lines.is_empty() || roma_track.lines.is_empty() {
        return;
    }
    if primary_lines
        .iter()
        .any(|l| !l.words.is_empty() && l.text.chars().any(is_kana_or_hangul))
    {
        return;
    }

    const MAX_TOL: f64 = 0.50;
    let total = primary_lines.len();
    let times: Vec<f64> = primary_lines.iter().map(|l| l.time).collect();

    for (idx, line) in primary_lines.iter_mut().enumerate() {
        if line.words.is_empty() || !line.roma_words.is_empty() || is_metadata_credit_line(&line.text) {
            continue;
        }
        let now_t = times[idx];
        let prev_tol = if idx > 0 {
            ((now_t - times[idx - 1]).max(0.0) * 0.45).min(MAX_TOL)
        } else {
            MAX_TOL
        };
        let next_tol = if idx + 1 < total {
            ((times[idx + 1] - now_t).max(0.0) * 0.45).min(MAX_TOL)
        } else {
            MAX_TOL
        };
        let min_t = now_t - prev_tol;
        let max_t = now_t + next_tol;
        let start = roma_track
            .lines
            .partition_point(|l| l.display_start() < min_t)
            .saturating_sub(1);
        let mut best: Option<(f64, &LyricLine)> = None;
        for cand in &roma_track.lines[start..] {
            if cand.display_start() > max_t && cand.time > max_t {
                break;
            }
            if cand.time < min_t || cand.time > max_t {
                continue;
            }
            let cleaned = sanitize_translation_text(&cand.text);
            if cleaned.is_empty() {
                continue;
            }
            let dist = (cand.time - now_t).abs();
            if best.map(|(bd, _)| dist < bd).unwrap_or(true) {
                best = Some((dist, cand));
            }
        }
        if let Some((_, roma_line)) = best {
            synthesize_cantonese_roma_words(line, &roma_line.text);
        }
    }
}

fn find_aligned_aux_line<'a>(
    aux: &'a Lyrics,
    primary: &Lyrics,
    now_idx: usize,
    primary_text: &str,
) -> Option<LyricLine> {
    let now_time = primary.lines[now_idx].time;

    // Compute strict non-bleeding window around `now_time` bounded by neighboring primary lines.
    // Max window is ±0.50s (plenty for QQ 10ms QRC/LRC drift and minor NetEase timing differences,
    // while strictly preventing a translation/roma from ever sticking onto an untranslated neighboring line).
    const MAX_ALIGN_TOLERANCE_SECS: f64 = 0.50;

    let prev_tol = if now_idx > 0 {
        let gap = (now_time - primary.lines[now_idx - 1].time).max(0.0);
        (gap * 0.45).min(MAX_ALIGN_TOLERANCE_SECS)
    } else {
        MAX_ALIGN_TOLERANCE_SECS
    };
    let next_tol = if now_idx + 1 < primary.lines.len() {
        let gap = (primary.lines[now_idx + 1].time - now_time).max(0.0);
        (gap * 0.45).min(MAX_ALIGN_TOLERANCE_SECS)
    } else {
        MAX_ALIGN_TOLERANCE_SECS
    };

    let min_t = now_time - prev_tol;
    let max_t = now_time + next_tol;

    let start_idx = aux
        .lines
        .partition_point(|l| l.display_start() < min_t)
        .saturating_sub(1);
    let mut best: Option<(f64, &LyricLine)> = None;
    for candidate in &aux.lines[start_idx..] {
        if candidate.display_start() > max_t && candidate.time > max_t {
            break;
        }
        if candidate.time < min_t || candidate.time > max_t {
            continue;
        }
        let cleaned = sanitize_translation_text(&candidate.text);
        if cleaned.is_empty() {
            continue;
        }
        let dist = (candidate.time - now_time).abs();
        if best.map(|(bd, _)| dist < bd).unwrap_or(true) {
            best = Some((dist, candidate));
        }
    }

    best.and_then(|(_, line)| {
        let cleaned = sanitize_translation_text(&line.text);
        if cleaned.is_empty() {
            return None;
        }
        if normalize_for_dedup(&cleaned) == normalize_for_dedup(primary_text) {
            return None;
        }
        Some(LyricLine {
            time: line.time,
            end_time: line.end_time,
            text: cleaned,
            words: line.words.clone(),
            roma_words: line.roma_words.clone(),
            furigana: Vec::new(),
        })
    })
}

/// Synchronize primary lyrics, translated lyrics, and romanization strictly by anchoring auxiliary
/// tracks to the active primary line's timestamp within a tight non-overlapping window.
///
/// If the active primary line already carries inline `roma_words` (from Kugou KRC type=0,
/// QQ roma QRC, NetEase Cantonese synthesis, or LCS-borrowed Kugou roma), `lyric_roma` is
/// constructed directly with word-level timings preserved.
pub fn align_active_lyrics_rich(
    lyrics: &[Lyrics],
    position_secs: f64,
) -> (Option<LyricContext>, Option<LyricLine>, Option<LyricLine>) {
    if is_pure_music_lyrics(lyrics) {
        return (None, None, None);
    }

    let primary = lyrics
        .iter()
        .find(|l| l.lang != "trans" && l.lang != "roma" && !l.lines.is_empty())
        .or_else(|| lyrics.iter().find(|l| !l.lines.is_empty()));
    let trans = lyrics
        .iter()
        .find(|l| l.lang == "trans" && !l.lines.is_empty());
    let roma = lyrics
        .iter()
        .find(|l| l.lang == "roma" && !l.lines.is_empty());

    let Some(primary) = primary else {
        return (None, None, None);
    };

    let Some(now_ctx) = primary.find_context(position_secs, 1, 2) else {
        return (None, None, None);
    };

    // Never show translation or romanization during instrumental spacer lines or song credit lines
    if now_ctx.now.text.trim().is_empty() || is_metadata_credit_line(&now_ctx.now.text) {
        return (Some(now_ctx), None, None);
    }

    let trans_line = trans.and_then(|t| find_aligned_aux_line(t, primary, now_ctx.index, &now_ctx.now.text));

    let roma_line = if !now_ctx.now.roma_words.is_empty() {
        let joined: String = now_ctx
            .now
            .roma_words
            .iter()
            .map(|w| w.text.as_str())
            .collect();
        let trimmed = joined.trim();
        if !trimmed.is_empty() && normalize_for_dedup(trimmed) != normalize_for_dedup(&now_ctx.now.text) {
            Some(LyricLine {
                time: now_ctx.now.time,
                end_time: now_ctx.now.end_time,
                text: trimmed.to_string(),
                words: now_ctx.now.roma_words.clone(),
                roma_words: now_ctx.now.roma_words.clone(),
                furigana: Vec::new(),
            })
        } else {
            roma.and_then(|r| find_aligned_aux_line(r, primary, now_ctx.index, &now_ctx.now.text))
        }
    } else {
        roma.and_then(|r| find_aligned_aux_line(r, primary, now_ctx.index, &now_ctx.now.text))
    };

    (Some(now_ctx), trans_line, roma_line)
}

/// Synchronize primary lyrics and translated lyrics strictly by anchoring translation lookup
/// to the active primary line's timestamp within a tight non-overlapping window.
pub fn align_active_lyrics(
    lyrics: &[Lyrics],
    position_secs: f64,
) -> (Option<LyricContext>, Option<LyricLine>) {
    let (ctx, trans, _roma) = align_active_lyrics_rich(lyrics, position_secs);
    (ctx, trans)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_multi_tag_lrc_and_finds_context() {
        let raw = "\
[00:01.00]第一句歌词
[00:05.50][00:15.250]重复副歌
[00:10.00]中间过渡";

        let lrc = parse_lrc_auto_lang(raw);
        assert_eq!(lrc.lang, "zh");
        assert_eq!(lrc.lines.len(), 4);
        assert_eq!(lrc.lines[0].text, "第一句歌词");
        assert!((lrc.lines[1].time - 5.5).abs() < 1e-6);
        assert_eq!(lrc.lines[2].text, "中间过渡");
        assert!((lrc.lines[3].time - 15.25).abs() < 1e-6);

        let ctx = lrc.find_context(10.5, 1, 1).unwrap();
        assert_eq!(ctx.now.text, "中间过渡");
        assert_eq!(ctx.prev.len(), 1);
        assert_eq!(ctx.prev[0].text, "重复副歌");
        assert_eq!(ctx.next.len(), 1);
        assert_eq!(ctx.next[0].text, "重复副歌");

        // Before the first lyric starts (e.g. 0.0s vs first line 1.0s), return None
        assert!(lrc.find_index(0.0).is_none());
        assert_eq!(lrc.find_index(0.90), Some(0));
    }

    #[test]
    fn detects_japanese_and_english_lyrics() {
        assert_eq!(detect_lyric_lang("きらきら光る夜空の星"), "ja");
        assert_eq!(detect_lyric_lang("Fireflies light up the midnight stage"), "en");
    }

    #[test]
    fn bilingual_alignment_never_sticks_translation_on_intro_gaps_or_untranslated_verses() {
        // Reproduces real NetEase issues:
        // 1) Intro credits 0..17s before first translated line `(这个)他的个子有点矮` @ 17.88s
        // 2) Parenthesized translation line at 25.00s followed by untranslated Chinese lines (30s..50s)
        // 3) Instrumental empty spacer at 55.00s
        // 4) QQ-style 10ms timestamp drift (60.00 vs 59.99) + `//` + copyright banner
        let orig = parse_lrc_auto_lang(
            "\
[00:00.00]作词 : Test
[00:01.00]作曲 : Test
[00:17.88]그 애는 너무 키가 작고
[00:25.00](Yeah, don't let go)
[00:30.00]这里开始是纯中文副歌第一句
[00:35.00]纯中文副歌第二句
[00:40.00]纯中文副歌第三句
[00:55.00]
[01:00.00]夢ならばどれほどよかったでしょう
[01:05.00]Outro Credit",
        );
        let trans = parse_trans_lrc(
            "trans",
            "\
[00:00.00]QQ音乐享有本翻译作品的著作权
[00:01.00]//
[00:17.88]（这个）他的个子有点矮
[00:25.00]（别放手）
[00:59.99]如果这一切都是梦境该有多好",
        );
        let tracks = vec![orig, trans];

        // Intro credits: NO stuck translation!
        let (ctx0, tr0) = align_active_lyrics(&tracks, 0.5);
        assert_eq!(ctx0.unwrap().now.text, "作词 : Test");
        assert!(tr0.is_none(), "credit line must not show translation");

        let (ctx1, tr1) = align_active_lyrics(&tracks, 10.0);
        assert_eq!(ctx1.unwrap().now.text, "作曲 : Test");
        assert!(tr1.is_none(), "must not pre-stick first translation line during intro");

        // Exact match on translated Korean line
        let (ctx2, tr2) = align_active_lyrics(&tracks, 18.0);
        assert_eq!(ctx2.unwrap().now.text, "그 애는 너무 키가 작고");
        assert_eq!(tr2.unwrap().text, "（这个）他的个子有点矮");

        // Exact match on parenthesized backing vocal
        let (_, tr3) = align_active_lyrics(&tracks, 25.5);
        assert_eq!(tr3.unwrap().text, "（别放手）");

        // Untranslated Chinese verses: parenthesized translation MUST clear immediately!
        for t in [30.5, 35.5, 40.5] {
            let (ctx_cn, tr_cn) = align_active_lyrics(&tracks, t);
            let txt = ctx_cn.unwrap().now.text;
            assert!(txt.starts_with("纯中文") || txt.starts_with("这里"));
            assert!(tr_cn.is_none(), "parenthesized trans must NOT stick at t={t}");
        }

        // Instrumental break: translation MUST be None
        let (ctx_gap, tr_gap) = align_active_lyrics(&tracks, 56.0);
        assert_eq!(ctx_gap.unwrap().now.text, "");
        assert!(tr_gap.is_none());

        // QQ-style 10ms drift (60.00 vs 59.99): MUST align cleanly!
        let (ctx_qq, tr_qq) = align_active_lyrics(&tracks, 60.5);
        assert_eq!(ctx_qq.unwrap().now.text, "夢ならばどれほどよかったでしょう");
        assert_eq!(tr_qq.unwrap().text, "如果这一切都是梦境该有多好");

        // Outro without translation: MUST clear immediately!
        let (_, tr_out) = align_active_lyrics(&tracks, 66.0);
        assert!(tr_out.is_none());
    }

    #[test]
    fn dedup_prefers_real_lyric_over_credits_at_zero_timestamp() {
        let raw = "\
[00:00.000] 作词 : Odetari
[00:00.000] 作曲 : Odetari
[00:00.000](I'm a st-t-t-t-tar)
[00:03.015]I ain't even tryin'";
        let parsed = parse_lrc_auto_lang(raw);
        assert_eq!(parsed.lang, "en");
        assert_eq!(parsed.lines[0].text, "(I'm a st-t-t-t-tar)");
        assert_eq!(parsed.lines[1].text, "I ain't even tryin'");
    }

    #[test]
    fn display_start_handles_pickup_word_before_line_tag() {
        let lines = vec![
            LyricLine::simple(1.0, "第一句"),
            LyricLine {
                time: 10.0,
                end_time: Some(14.0),
                text: "第二句".into(),
                words: vec![
                    LyricWord {
                        start: 9.5,
                        duration: 0.6,
                        text: "第".into(),
                    },
                    LyricWord {
                        start: 10.1,
                        duration: 0.6,
                        text: "二句".into(),
                    },
                ],
                roma_words: Vec::new(),
                furigana: Vec::new(),
            },
        ];
        let lyrics = Lyrics {
            lang: "zh".into(),
            lines,
        };
        assert!((lyrics.lines[1].display_start() - 9.5).abs() < 1e-6);
        assert_eq!(lyrics.find_index(9.6), Some(1));
    }

    #[test]
    fn pure_music_shape_gate_only_matches_one_or_two_line_markers() {
        let one_line = vec![parse_lrc_auto_lang("[00:00.00]纯音乐，请欣赏")];
        assert!(is_pure_music_lyrics(&one_line));
        assert_eq!(align_active_lyrics_rich(&one_line, 5.0), (None, None, None));

        let two_line = vec![parse_lrc_auto_lang(
            "[00:00.00]River Flows in You - Yiruma\n[00:01.00]此歌曲为没有填词的纯音乐，请您欣赏",
        )];
        assert!(is_pure_music_lyrics(&two_line));

        // Normal song mentioning "纯音乐" in a real verse MUST NOT be misclassified!
        let normal_song = vec![parse_lrc_auto_lang(
            "[00:01.00]这首歌不是纯音乐\n[00:04.00]我们继续唱下一句\n[00:08.00]副歌响起啦",
        )];
        assert!(!is_pure_music_lyrics(&normal_song));
        assert!(align_active_lyrics_rich(&normal_song, 1.5).0.is_some());
    }

    #[test]
    fn cantonese_roma_words_synthesized_only_for_pure_han_and_blocked_on_japanese() {
        let mut canto_lines = vec![LyricLine {
            time: 10.0,
            end_time: Some(11.5),
            text: "今天我".into(),
            words: vec![
                LyricWord { start: 10.0, duration: 0.4, text: "今".into() },
                LyricWord { start: 10.4, duration: 0.4, text: "天".into() },
                LyricWord { start: 10.8, duration: 0.5, text: "我".into() },
            ],
            roma_words: Vec::new(),
            furigana: Vec::new(),
        }];
        let roma = Lyrics {
            lang: "roma".into(),
            lines: vec![LyricLine::simple(10.01, "gam1 tin1 ngo5")],
        };
        fill_cantonese_roma_words(&mut canto_lines, &roma);
        assert_eq!(canto_lines[0].roma_words.len(), 3);
        assert_eq!(canto_lines[0].roma_words[0].text, "gam1 ");
        assert_eq!(canto_lines[0].roma_words[1].text, "tin1 ");
        assert_eq!(canto_lines[0].roma_words[2].text, "ngo5");
        assert!((canto_lines[0].roma_words[2].start - 10.8).abs() < 1e-6);

        // Rich alignment surfaces inline roma_words directly as lyric_roma with word timings
        let tracks = vec![Lyrics { lang: "zh".into(), lines: canto_lines }];
        let (ctx, tr, rm) = align_active_lyrics_rich(&tracks, 10.5);
        assert_eq!(ctx.unwrap().now.text, "今天我");
        assert!(tr.is_none());
        let rm = rm.expect("inline roma_words should surface as lyric_roma");
        assert_eq!(rm.text, "gam1 tin1 ngo5");
        assert_eq!(rm.words.len(), 3);

        // Japanese song with kana in another line MUST block Cantonese synthesis!
        let mut jp_lines = vec![
            LyricLine {
                time: 5.0,
                end_time: Some(6.0),
                text: "夢".into(),
                words: vec![LyricWord { start: 5.0, duration: 0.8, text: "夢".into() }],
                roma_words: Vec::new(),
                furigana: Vec::new(),
            },
            LyricLine {
                time: 7.0,
                end_time: Some(8.0),
                text: "ならば".into(),
                words: vec![LyricWord { start: 7.0, duration: 0.8, text: "ならば".into() }],
                roma_words: Vec::new(),
                furigana: Vec::new(),
            },
        ];
        let jp_roma = Lyrics {
            lang: "roma".into(),
            lines: vec![LyricLine::simple(5.0, "yume")],
        };
        fill_cantonese_roma_words(&mut jp_lines, &jp_roma);
        assert!(jp_lines[0].roma_words.is_empty(), "Japanese songs must not synthesize Cantonese 1-to-1 roma_words");
    }

    #[test]
    fn legacy_v020_lyric_line_json_deserializes_cleanly() {
        let legacy_json = r#"{"time":12.5,"text":"故事的小黄花"}"#;
        let line: LyricLine = serde_json::from_str(legacy_json).expect("v0.2.0 LyricLine compat");
        assert!((line.time - 12.5).abs() < 1e-6);
        assert_eq!(line.text, "故事的小黄花");
        assert!(line.end_time.is_none());
        assert!(line.words.is_empty());
        assert!(line.roma_words.is_empty());
        assert!(line.furigana.is_empty());
    }

    #[test]
    fn extreme_lrc_fractional_digits_and_ssrf_host_guards_are_safe() {
        let huge_frac = format!("[00:12.{}]超长小数位不溢出", "5".repeat(400));
        let parsed = parse_lrc("zh", &huge_frac);
        assert_eq!(parsed.lines.len(), 1);
        assert!(parsed.lines[0].time.is_finite());
        assert!((parsed.lines[0].time - 12.555_555_555).abs() < 1e-4);

        assert!(crate::url_host_matches(
            "https://c6.y.qq.com/base/fcgi-bin/u?__=abc",
            &["y.qq.com", "url.cn"]
        ));
        assert!(!crate::url_host_matches(
            "https://evil.com/y.qq.com/fake",
            &["y.qq.com", "url.cn"]
        ));
        assert!(!crate::url_host_matches(
            "https://y.qq.com.evil.com/fake",
            &["y.qq.com", "url.cn"]
        ));
        assert!(!crate::url_host_matches(
            "https://user:pass@y.qq.com/playlist",
            &["y.qq.com"]
        ));

        // Pure music preceded by multiple credit lines must still be recognized as pure music
        let pure_with_credits = vec![parse_lrc(
            "zh",
            "[00:00.00]作曲 : 久石让\n[00:01.00]编曲 : 久石让\n[00:02.00]制作人 : 久石让\n[00:03.00]纯音乐，请欣赏\n",
        )];
        assert!(is_pure_music_lyrics(&pure_with_credits));

        // Generic words without colon must NOT be misclassified as metadata credit lines
        assert!(!is_metadata_credit_line("吉他弹着旧时光"));
        assert!(!is_metadata_credit_line("人声鼎沸的夜晚"));
        assert!(is_metadata_credit_line("吉他 : 张三"));
        assert!(is_metadata_credit_line("人声：李四"));
    }
}
