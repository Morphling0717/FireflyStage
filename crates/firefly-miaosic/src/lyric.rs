use regex::Regex;
use serde::{Deserialize, Serialize};
use std::sync::OnceLock;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct LyricLine {
    /// Timestamp in seconds
    pub time: f64,
    pub text: String,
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
        "和声",
        "合声",
        "录音",
        "监制",
        "出品",
        "统筹",
        "吉他",
        "贝斯",
        "鼓：",
        "鼓:",
        "弦乐",
        "键盘",
        "人声",
        "乐器",
        "制谱",
        "策划",
        "美工",
        "后期",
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
        "recording",
        "strings arrange",
        "keyboards",
        "lead & background",
        "drums :",
        "mixing :",
    ];
    for prefix in CREDIT_PREFIXES {
        if lower.starts_with(prefix) {
            return true;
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
        .map(|ms| -ms / 1000.0)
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
                    let val: f64 = s.parse().unwrap_or(0.0);
                    val / 10f64.powi(s.len() as i32)
                })
                .unwrap_or(0.0);

            let time = (mins * 60.0 + secs + frac + offset_secs).max(0.0);
            lines.push(LyricLine {
                time,
                text: lyric_text.clone(),
            });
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

pub fn parse_lrc_auto_lang(raw: &str) -> Lyrics {
    let parsed = parse_lrc("und", raw);
    // Detect language on non-credit lines first so Chinese credit headers (`作词 : ...`)
    // don't misclassify English songs as `zh`!
    let sung_only: String = parsed
        .lines
        .iter()
        .filter(|l| !is_metadata_credit_line(&l.text))
        .map(|l| l.text.as_str())
        .collect();
    let sample = if sung_only.trim().is_empty() {
        parsed.lines.iter().map(|l| l.text.as_str()).collect::<String>()
    } else {
        sung_only
    };
    let lang = detect_lyric_lang(&sample);
    Lyrics {
        lang,
        lines: parsed.lines,
    }
}

impl Lyrics {
    /// Find the active lyric index at `time_secs`.
    /// Returns `None` if playback has not yet reached the first timed lyric line (with 150ms lead-in),
    /// preventing the first line from being prematurely stuck during an instrumental intro.
    pub fn find_index(&self, time_secs: f64) -> Option<usize> {
        if self.lines.is_empty() {
            return None;
        }
        let pos = self.lines.partition_point(|line| line.time <= time_secs);
        if pos == 0 {
            if self.lines[0].time <= time_secs + 0.15 {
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

/// Normalize text lightly for duplicate-check between original and translation lines.
fn normalize_for_dedup(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_whitespace())
        .flat_map(|c| c.to_lowercase())
        .collect()
}

/// Synchronize primary lyrics and translated lyrics strictly by anchoring translation lookup
/// to the active primary line's timestamp within a tight non-overlapping window.
///
/// This eliminates ALL common bilingual subtitle bugs:
/// - First translated line stuck on screen during 0..20s intro credits
/// - Last translated line (e.g. parenthesized harmony/note) frozen across untranslated Chinese verses,
///   instrumental breaks, sparse `tlyric` tracks, or outro credits while main lyrics keep scrolling
/// - 10ms..300ms timestamp drift between QRC/KRC/LRC and translation tracks (QQ / NetEase / Migu)
/// - Platform placeholder spam (`//`, `/`, copyright headers)
pub fn align_active_lyrics(
    lyrics: &[Lyrics],
    position_secs: f64,
) -> (Option<LyricContext>, Option<LyricLine>) {
    let primary = lyrics
        .iter()
        .find(|l| l.lang != "trans" && l.lang != "roma" && !l.lines.is_empty())
        .or_else(|| lyrics.iter().find(|l| !l.lines.is_empty()));
    let trans = lyrics
        .iter()
        .find(|l| l.lang == "trans" && !l.lines.is_empty());

    let Some(primary) = primary else {
        return (None, None);
    };

    let Some(now_ctx) = primary.find_context(position_secs, 1, 2) else {
        return (None, None);
    };

    // Never show a translation during instrumental spacer lines or song credit lines
    if now_ctx.now.text.trim().is_empty() || is_metadata_credit_line(&now_ctx.now.text) {
        return (Some(now_ctx), None);
    }

    let Some(trans) = trans else {
        return (Some(now_ctx), None);
    };

    let now_time = now_ctx.now.time;

    // Compute strict non-bleeding window around `now_time` bounded by neighboring primary lines.
    // Max window is ±0.50s (plenty for QQ 10ms QRC/LRC drift and minor NetEase timing differences,
    // while strictly preventing a translation from ever sticking onto an untranslated neighboring line).
    const MAX_ALIGN_TOLERANCE_SECS: f64 = 0.50;

    let prev_tol = if now_ctx.index > 0 {
        let gap = (now_time - primary.lines[now_ctx.index - 1].time).max(0.0);
        (gap * 0.45).min(MAX_ALIGN_TOLERANCE_SECS)
    } else {
        MAX_ALIGN_TOLERANCE_SECS
    };
    let next_tol = if now_ctx.index + 1 < primary.lines.len() {
        let gap = (primary.lines[now_ctx.index + 1].time - now_time).max(0.0);
        (gap * 0.45).min(MAX_ALIGN_TOLERANCE_SECS)
    } else {
        MAX_ALIGN_TOLERANCE_SECS
    };

    let min_t = now_time - prev_tol;
    let max_t = now_time + next_tol;

    // Binary search into `trans.lines` around `min_t`
    let start_idx = trans.lines.partition_point(|l| l.time < min_t);
    let mut best: Option<(f64, &LyricLine)> = None;
    for candidate in &trans.lines[start_idx..] {
        if candidate.time > max_t {
            break;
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

    let trans_line = best.and_then(|(_, line)| {
        let cleaned = sanitize_translation_text(&line.text);
        if cleaned.is_empty() {
            return None;
        }
        // Skip verbatim duplicate of primary line (e.g. untranslated copy)
        if normalize_for_dedup(&cleaned) == normalize_for_dedup(&now_ctx.now.text) {
            return None;
        }
        Some(LyricLine {
            time: line.time,
            text: cleaned,
        })
    });

    (Some(now_ctx), trans_line)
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
}
