use crate::lyric::{
    is_metadata_credit_line, is_pure_music_lyrics, normalize_lyric_text_for_match,
    sanitize_translation_text, validate_roma_words, LyricLine, LyricWord, Lyrics,
};
use crate::{MediaInfo, MediaProvider, MediaRegistry};
use regex::Regex;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

/// Maximum normalized character count on each side of the O(N×M) LCS alignment table.
/// Protects against pathological/corrupt tracks allocating huge DP tables.
const MAX_ALIGN_RUNES: usize = 2000;

fn sq_bracket_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"【[^】]*】|\[[^\]]*\]").expect("valid square bracket regex"))
}

fn paren_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\([^)]*\)|（[^）]*）").expect("valid paren regex"))
}

fn noise_token_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r"(?i)\b(?:official\s+music\s+video|official\s+video|official\s+mv|music\s+video|lyric\s+video|lyrics|full\s+ver\.?|tv\s+size|hi-?res|4k\s*60\s*fps|4k|1080p|60fps|mv|pv|cover(?:\s+by\s+\S+)?|live)\b",
        )
        .expect("valid noise token regex")
    })
}

fn cjk_noise_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r"(?:中日双语|中日字幕|中文字幕|双语字幕|歌词版|纯享版|完整版|高清版|高清|无损|翻唱|弹唱|清唱|歌ってみた|现场版|原版伴奏|伴奏版|高音质)",
        )
        .expect("valid cjk noise regex")
    })
}

fn multi_space_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\s+").expect("valid whitespace regex"))
}

fn is_noise_paren_content(inner: &str) -> bool {
    let lower = inner.to_ascii_lowercase();
    const KEYWORDS: &[&str] = &[
        "official",
        "mv",
        "pv",
        "video",
        "audio",
        "lyric",
        "cover",
        "ver",
        "live",
        "4k",
        "1080p",
        "60fps",
        "hi-res",
        "hires",
        "flac",
        "feat",
        "ft.",
        "prod",
        "remix",
        "acoustic",
        "inst",
        "tv",
        "op",
        "ed",
        "ost",
        "翻唱",
        "字幕",
        "双语",
        "完整",
        "高清",
        "无损",
        "现场",
        "伴奏",
        "歌词",
        "纯享",
        "歌ってみた",
        "弹唱",
        "清唱",
    ];
    KEYWORDS.iter().any(|k| lower.contains(k))
}

/// Strip Bilibili / video / local filename decorations (`【4K】`, `[Official MV]`, `《》`, `Cover`, `翻唱`, etc.)
/// to produce a clean search title for cross-source lyric lookup.
pub fn clean_title_for_lyric_search(title: &str) -> String {
    let orig = title.trim();
    if orig.is_empty() {
        return String::new();
    }

    // 1. Strip `【...】` and `[...]` decoration tags
    let step1 = sq_bracket_regex().replace_all(orig, " ");

    // 2. Strip parenthesized decoration tags when they contain video/cover/version noise
    let step2 = paren_regex().replace_all(&step1, |caps: &regex::Captures| {
        let full = caps.get(0).map(|m| m.as_str()).unwrap_or_default();
        let inner = full
            .trim_start_matches(&['(', '（'][..])
            .trim_end_matches(&[')', '）'][..]);
        if is_noise_paren_content(inner) {
            " ".to_string()
        } else {
            full.to_string()
        }
    });

    // 3. Unwrap CJK book/quote brackets `《》` `「」` `『』` while keeping the song title inside
    let step3 = step2
        .replace(['《', '》', '「', '」', '『', '』', '〈', '〉', '【', '】'], " ");

    // 4. Strip ASCII & CJK video/cover noise words
    let step4 = noise_token_regex().replace_all(&step3, " ");
    let step5 = cjk_noise_regex().replace_all(&step4, " ");

    // 5. Normalize separators and whitespace
    let cleaned = multi_space_regex()
        .replace_all(step5.trim(), " ")
        .trim_matches(|c: char| matches!(c, '-' | '—' | '–' | '/' | '|' | '_' | ':' | '：' | ' '))
        .to_string();

    if cleaned.chars().filter(|c| c.is_alphanumeric()).count() >= 2 {
        cleaned
    } else {
        orig.to_string()
    }
}

fn is_placeholder_artist(artist: &str) -> bool {
    let lower = artist.trim().to_ascii_lowercase();
    lower.is_empty()
        || matches!(
            lower.as_str(),
            "本地曲库" | "未知歌手" | "未知" | "unknown" | "various artists" | "群星"
        )
}

/// Build `(clean_title, effective_artist, search_query)` for cross-source lyric lookup.
/// For Bilibili videos/audio, the uploader name is usually NOT the original singer, so we omit it
/// from the query and rely on the cleaned video title (which often carries `Singer - Title`).
pub fn build_lyric_search_query(info: &MediaInfo) -> (String, String, String) {
    let clean_title = clean_title_for_lyric_search(&info.title);
    let is_ugc = matches!(
        info.meta.provider.as_str(),
        "bilibili" | "bilibili-video" | "manual"
    );
    let clean_artist = if is_ugc || is_placeholder_artist(&info.artist) {
        String::new()
    } else {
        info.artist.trim().to_string()
    };

    let query = if clean_artist.is_empty() {
        clean_title
            .replace(" - ", " ")
            .replace(" / ", " ")
            .trim()
            .to_string()
    } else {
        let norm_t = normalize_lyric_text_for_match(&clean_title);
        let norm_a = normalize_lyric_text_for_match(&clean_artist);
        if !norm_a.is_empty() && norm_t.contains(&norm_a) {
            clean_title.clone()
        } else {
            format!("{clean_title} {clean_artist}")
        }
    };
    (clean_title, clean_artist, query)
}

/// Fold Japanese small kana (sutegana) to their full-size counterparts ONLY.
///
/// INVARIANT: Never fold dakuten/handakuten (voiced/semi-voiced consonants like `づ`/`ヅ`/`じ`/`ジ`/`ば`/`ぱ`),
/// because voiced kana have different pronunciations and folding them causes wrong romanization alignment.
pub fn fold_small_kana(c: char) -> char {
    match c {
        // Hiragana small -> large
        'ぁ' => 'あ',
        'ぃ' => 'い',
        'ぅ' => 'う',
        'ぇ' => 'え',
        'ぉ' => 'お',
        'っ' => 'つ',
        'ゃ' => 'や',
        'ゅ' => 'ゆ',
        'ょ' => 'よ',
        'ゎ' => 'わ',
        'ゕ' => 'か',
        'ゖ' => 'け',
        // Katakana small -> large
        'ァ' => 'ア',
        'ィ' => 'イ',
        'ゥ' => 'ウ',
        'ェ' => 'エ',
        'ォ' => 'オ',
        'ッ' => 'ツ',
        'ャ' => 'ヤ',
        'ュ' => 'ユ',
        'ョ' => 'ヨ',
        'ヮ' => 'ワ',
        'ヵ' => 'カ',
        'ヶ' => 'ケ',
        other => other,
    }
}

fn norm_lcs_char(c: char) -> Option<char> {
    let folded = fold_small_kana(c);
    if folded.is_alphanumeric() {
        folded.to_lowercase().next()
    } else {
        None
    }
}

#[derive(Debug, Clone, Copy)]
struct CharRef {
    ch: char,
    id: usize,
}

#[derive(Debug, Clone)]
struct RomaGroup {
    first_word: usize,
    last_word: usize,
    toks: Vec<usize>,
}

/// Compute Longest Common Subsequence index pairs between `x` and `y` using a flat O(N×M) DP table.
fn lcs_pairs(x: &[char], y: &[char]) -> Vec<(usize, usize)> {
    let n = x.len();
    let m = y.len();
    if n == 0 || m == 0 {
        return Vec::new();
    }
    let w = m + 1;
    let mut dp = vec![0u32; (n + 1) * w];
    for i in (0..n).rev() {
        let row = i * w;
        let next_row = (i + 1) * w;
        for j in (0..m).rev() {
            dp[row + j] = if x[i] == y[j] {
                dp[next_row + j + 1] + 1
            } else {
                dp[next_row + j].max(dp[row + j + 1])
            };
        }
    }

    let mut pairs = Vec::with_capacity(dp[0] as usize);
    let (mut i, mut j) = (0usize, 0usize);
    while i < n && j < m {
        if x[i] == y[j] {
            pairs.push((i, j));
            i += 1;
            j += 1;
        } else if dp[(i + 1) * w + j] >= dp[i * w + j + 1] {
            i += 1;
        } else {
            j += 1;
        }
    }
    pairs
}

/// Partition aligned runes into groups at common boundaries where BOTH target word index
/// AND donor token index change simultaneously.
fn group_roma_units(rune_word: &[usize], rune_tok: &[usize]) -> Vec<RomaGroup> {
    let mut groups: Vec<RomaGroup> = Vec::new();
    for (k, (&w, &tok)) in rune_word.iter().zip(rune_tok.iter()).enumerate() {
        if k == 0 || (w != rune_word[k - 1] && tok != rune_tok[k - 1]) {
            groups.push(RomaGroup {
                first_word: w,
                last_word: w,
                toks: vec![tok],
            });
            continue;
        }
        if let Some(g) = groups.last_mut() {
            g.last_word = w;
            if g.toks.last().copied() != Some(tok) {
                g.toks.push(tok);
            }
        }
    }
    groups
}

fn build_word_level_roma_for_line(
    line: &LyricLine,
    rune_toks: &[usize],
    token_roma: &[String],
) -> Vec<LyricWord> {
    if line.words.is_empty() {
        return Vec::new();
    }
    let text_chars: Vec<char> = line.text.chars().filter_map(norm_lcs_char).collect();
    let mut rune_word = Vec::with_capacity(text_chars.len());
    for (wi, w) in line.words.iter().enumerate() {
        for ch in w.text.chars() {
            let Some(nc) = norm_lcs_char(ch) else {
                continue;
            };
            if rune_word.len() >= text_chars.len() || text_chars[rune_word.len()] != nc {
                return Vec::new();
            }
            rune_word.push(wi);
        }
    }
    if rune_word.len() != text_chars.len() || rune_toks.len() != text_chars.len() {
        return Vec::new();
    }

    let groups = group_roma_units(&rune_word, rune_toks);
    let mut units = Vec::with_capacity(groups.len());
    for g in groups {
        let first = &line.words[g.first_word];
        let last = &line.words[g.last_word];
        let mut text = String::new();
        for &tok in &g.toks {
            text.push_str(&token_roma[tok]);
        }
        let duration = ((last.start - first.start) + last.duration).max(0.0);
        units.push(LyricWord {
            start: first.start,
            duration,
            text,
        });
    }
    validate_roma_words(units)
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct RomaBorrowStats {
    pub char_lines: usize,
    pub line_lines: usize,
    pub matched: usize,
}

/// Borrow word-level and line-level romanization from a donor track bundle (typically Kugou KRC `type=0`)
/// onto a target track bundle (e.g. QQ QRC, NetEase YRC, Local, Kuwo, Migu) using O(N×M) LCS character
/// alignment with small-kana folding and common-boundary grouping.
///
/// INVARIANTS:
/// - Target primary lyrics (`text`, `words`, `furigana`) and `"trans"` tracks are NEVER modified.
/// - Word-level `roma_words` ALWAYS use target's word timestamps, never donor's timestamps.
/// - Only full-coverage, non-straddling lines receive character-level roma; unmatched lines safely fall back
///   to normalized line-text matching or stay empty.
pub fn borrow_roma_words_via_lcs(
    target_tracks: &mut Vec<Lyrics>,
    donor_tracks: &[Lyrics],
) -> RomaBorrowStats {
    let mut stats = RomaBorrowStats::default();
    let Some(donor_primary) = donor_tracks
        .iter()
        .find(|l| l.lang != "trans" && l.lang != "roma" && !l.lines.is_empty())
    else {
        return stats;
    };
    let donor_roma_track = donor_tracks
        .iter()
        .find(|l| l.lang == "roma" && !l.lines.is_empty());

    let Some(target_idx) = target_tracks
        .iter()
        .position(|l| l.lang != "trans" && l.lang != "roma" && !l.lines.is_empty())
    else {
        return stats;
    };

    // Layer 1: Collect reliable donor word-level roma tokens (`words.len() == roma_words.len()`)
    let mut token_roma: Vec<String> = Vec::new();
    let mut token_rune_total: Vec<usize> = Vec::new();
    let mut donor_runes: Vec<CharRef> = Vec::new();
    for dl in &donor_primary.lines {
        if dl.words.is_empty() || dl.roma_words.len() != dl.words.len() {
            continue;
        }
        for (w, rw) in dl.words.iter().zip(dl.roma_words.iter()) {
            let tok_id = token_roma.len();
            token_roma.push(rw.text.clone());
            let mut tok_cnt = 0usize;
            for ch in w.text.chars() {
                if let Some(nc) = norm_lcs_char(ch) {
                    donor_runes.push(CharRef { ch: nc, id: tok_id });
                    tok_cnt += 1;
                }
            }
            token_rune_total.push(tok_cnt);
        }
    }

    // Build Layer 1 char-aligned map: target_line_idx -> (roma_text, roma_words)
    let mut char_aligned: HashMap<usize, (String, Vec<LyricWord>)> = HashMap::new();
    {
        let target_lines = &target_tracks[target_idx].lines;
        let mut target_runes: Vec<CharRef> = Vec::new();
        let mut line_rune_total = vec![0usize; target_lines.len()];
        for (li, tl) in target_lines.iter().enumerate() {
            if is_metadata_credit_line(&tl.text) {
                continue;
            }
            for ch in tl.text.chars() {
                if let Some(nc) = norm_lcs_char(ch) {
                    target_runes.push(CharRef { ch: nc, id: li });
                    line_rune_total[li] += 1;
                }
            }
        }

        if !donor_runes.is_empty()
            && !target_runes.is_empty()
            && target_runes.len() <= MAX_ALIGN_RUNES
            && donor_runes.len() <= MAX_ALIGN_RUNES
        {
            let x: Vec<char> = target_runes.iter().map(|r| r.ch).collect();
            let y: Vec<char> = donor_runes.iter().map(|r| r.ch).collect();
            let pairs = lcs_pairs(&x, &y);

            let mut token_lines: HashMap<usize, HashSet<usize>> = HashMap::new();
            let mut token_matched: Vec<usize> = vec![0usize; token_roma.len()];
            let mut line_aligned = vec![0usize; target_lines.len()];
            let mut line_tokens: Vec<Vec<usize>> = vec![Vec::new(); target_lines.len()];
            let mut line_rune_toks: Vec<Vec<usize>> = vec![Vec::new(); target_lines.len()];
            let mut line_donor_min = vec![usize::MAX; target_lines.len()];
            let mut line_donor_max = vec![0usize; target_lines.len()];

            for (a, b) in pairs {
                let li = target_runes[a].id;
                let tok = donor_runes[b].id;
                line_aligned[li] += 1;
                token_matched[tok] += 1;
                line_rune_toks[li].push(tok);
                token_lines.entry(tok).or_default().insert(li);
                if b < line_donor_min[li] {
                    line_donor_min[li] = b;
                }
                if b > line_donor_max[li] {
                    line_donor_max[li] = b;
                }
                let ts = &mut line_tokens[li];
                if ts.last().copied() != Some(tok) {
                    ts.push(tok);
                }
            }

            for li in 0..target_lines.len() {
                let total = line_rune_total[li];
                if total == 0 || line_aligned[li] != total {
                    continue;
                }
                // Reject lines whose matched donor runes are scattered across huge gaps (different song!)
                let donor_span = line_donor_max[li].saturating_sub(line_donor_min[li]) + 1;
                if donor_span > total.saturating_mul(3).max(total + 12) {
                    continue;
                }
                // Reject partial donor tokens (e.g. only 1 char of a 2-char kanji compound matched)
                // and tokens straddling multiple target lines.
                let invalid_tok = line_tokens[li].iter().any(|&tok| {
                    token_lines.get(&tok).map(|s| s.len() > 1).unwrap_or(false)
                        || token_matched[tok] != token_rune_total[tok]
                });
                if invalid_tok {
                    continue;
                }
                let mut roma_buf = String::new();
                for &tok in &line_tokens[li] {
                    roma_buf.push_str(&token_roma[tok]);
                }
                let roma_text = roma_buf.trim().to_string();
                if roma_text.is_empty() {
                    continue;
                }
                let roma_words = build_word_level_roma_for_line(
                    &target_lines[li],
                    &line_rune_toks[li],
                    &token_roma,
                );
                char_aligned.insert(li, (roma_text, roma_words));
            }
        }
    }

    // Layer 2: Line-level normalized-text fallback map from donor
    let mut roma_by_norm_text: HashMap<String, String> = HashMap::new();
    for dl in &donor_primary.lines {
        let key = normalize_lyric_text_for_match(&dl.text);
        if key.is_empty() {
            continue;
        }
        let roma_text = if !dl.roma_words.is_empty() {
            dl.roma_words
                .iter()
                .map(|w| w.text.as_str())
                .collect::<String>()
                .trim()
                .to_string()
        } else if let Some(rt) = donor_roma_track {
            rt.lines
                .iter()
                .find(|rl| (rl.time - dl.time).abs() <= 0.25 && !rl.text.trim().is_empty())
                .map(|rl| rl.text.trim().to_string())
                .unwrap_or_default()
        } else {
            String::new()
        };
        if !roma_text.is_empty() && !sanitize_translation_text(&roma_text).is_empty() {
            roma_by_norm_text.insert(key, roma_text);
        }
    }

    // Apply results onto target primary lines and synthesize `"roma"` track
    let mut roma_track_lines: Vec<LyricLine> = Vec::new();
    {
        let target_lines = &mut target_tracks[target_idx].lines;
        for (li, tl) in target_lines.iter_mut().enumerate() {
            if let Some((roma_text, roma_words)) = char_aligned.remove(&li) {
                if !roma_words.is_empty() {
                    tl.roma_words = roma_words.clone();
                }
                roma_track_lines.push(LyricLine {
                    time: tl.time,
                    end_time: tl.end_time,
                    text: roma_text,
                    words: roma_words.clone(),
                    roma_words,
                    furigana: Vec::new(),
                });
                stats.char_lines += 1;
                continue;
            }
            if is_metadata_credit_line(&tl.text) {
                continue;
            }
            let key = normalize_lyric_text_for_match(&tl.text);
            if key.is_empty() {
                continue;
            }
            if let Some(roma_text) = roma_by_norm_text.get(&key) {
                roma_track_lines.push(LyricLine {
                    time: tl.time,
                    end_time: tl.end_time,
                    text: roma_text.clone(),
                    words: Vec::new(),
                    roma_words: Vec::new(),
                    furigana: Vec::new(),
                });
                stats.line_lines += 1;
            }
        }
    }

    stats.matched = stats.char_lines + stats.line_lines;
    if !roma_track_lines.is_empty() {
        roma_track_lines.sort_by(|a, b| {
            a.display_start()
                .total_cmp(&b.display_start())
                .then_with(|| a.time.total_cmp(&b.time))
        });
        if let Some(existing_roma) = target_tracks.iter_mut().find(|t| t.lang == "roma") {
            existing_roma.lines = roma_track_lines;
        } else {
            target_tracks.push(Lyrics {
                lang: "roma".to_string(),
                lines: roma_track_lines,
            });
        }
    }

    stats
}

fn duration_within(target_secs: Option<u64>, cand_secs: Option<u64>, tolerance_secs: u64) -> bool {
    match (target_secs.filter(|&d| d > 0), cand_secs.filter(|&d| d > 0)) {
        (Some(t), Some(c)) => t.abs_diff(c) <= tolerance_secs,
        _ => true,
    }
}

fn char_bigrams(s: &str) -> HashSet<(char, char)> {
    let chars: Vec<char> = s.chars().filter_map(norm_lcs_char).collect();
    if chars.len() < 2 {
        return HashSet::new();
    }
    chars.windows(2).map(|w| (w[0], w[1])).collect()
}

/// Measure text overlap between two lyric tracks using symmetric Dice similarity guarded against
/// tiny 1-2 line snippets accidentally matching an unrelated full-length song.
pub fn lyric_text_overlap(existing: &Lyrics, candidate: &Lyrics) -> f64 {
    let a_str: String = existing
        .lines
        .iter()
        .filter(|l| !is_metadata_credit_line(&l.text))
        .map(|l| l.text.as_str())
        .collect();
    let b_str: String = candidate
        .lines
        .iter()
        .filter(|l| !is_metadata_credit_line(&l.text))
        .map(|l| l.text.as_str())
        .collect();

    let a_bg = char_bigrams(&a_str);
    let b_bg = char_bigrams(&b_str);
    if a_bg.is_empty() || b_bg.is_empty() {
        return 0.0;
    }
    let min_len = a_bg.len().min(b_bg.len());
    let max_len = a_bg.len().max(b_bg.len());
    // Guard against tiny 2-line snippets inflating containment against a full-length track
    if max_len > 16 && (min_len as f64 / max_len as f64) < 0.20 {
        return 0.0;
    }
    let inter = a_bg.intersection(&b_bg).count();
    (2.0 * inter as f64) / ((a_bg.len() + b_bg.len()) as f64)
}

fn candidate_metadata_score(
    clean_title: &str,
    clean_artist: &str,
    target_duration: Option<u64>,
    cand: &MediaInfo,
    tolerance_secs: u64,
) -> Option<f64> {
    if !duration_within(target_duration, cand.duration_secs, tolerance_secs) {
        return None;
    }

    let norm_qt = normalize_lyric_text_for_match(clean_title);
    let norm_ct = normalize_lyric_text_for_match(&clean_title_for_lyric_search(&cand.title));
    if norm_qt.is_empty() || norm_ct.is_empty() {
        return None;
    }

    let min_chars = norm_qt.chars().count().min(norm_ct.chars().count());
    let max_chars = norm_qt.chars().count().max(norm_ct.chars().count()).max(1);
    let mut score = 0.0f64;
    if norm_qt == norm_ct {
        score += 60.0;
    } else if min_chars >= 3 && (norm_qt.contains(&norm_ct) || norm_ct.contains(&norm_qt)) {
        let ratio = (min_chars as f64) / (max_chars as f64);
        score += 25.0 + 30.0 * ratio;
    } else {
        if min_chars <= 2 {
            return None;
        }
        let q_bg = char_bigrams(&norm_qt);
        let c_bg = char_bigrams(&norm_ct);
        if q_bg.is_empty() || c_bg.is_empty() {
            return None;
        }
        let overlap = q_bg.intersection(&c_bg).count() as f64 / q_bg.len().min(c_bg.len()) as f64;
        if overlap < 0.45 {
            return None;
        }
        score += overlap * 40.0;
    }

    // Artist alignment bonus
    let norm_ca = normalize_lyric_text_for_match(&cand.artist);
    if !clean_artist.is_empty() {
        let norm_qa = normalize_lyric_text_for_match(clean_artist);
        if !norm_qa.is_empty() && !norm_ca.is_empty() {
            if norm_qa == norm_ca || norm_qa.contains(&norm_ca) || norm_ca.contains(&norm_qa) {
                score += 25.0;
            }
        }
    } else if !norm_ca.is_empty() && norm_qt.contains(&norm_ca) {
        // Bilibili titles like "YOASOBI - 夜に駆ける" contain the artist inside `clean_title`!
        score += 20.0;
    }

    // Duration closeness bonus
    if let (Some(t), Some(c)) = (
        target_duration.filter(|&d| d > 0),
        cand.duration_secs.filter(|&d| d > 0),
    ) {
        let diff = t.abs_diff(c) as f64;
        score += (10.0 - diff).max(0.0);
    }

    // Penalize unwanted remix/DJ/instrumental/live versions unless the query explicitly asks for them
    let qt_lower = clean_title.to_ascii_lowercase();
    let ct_lower = cand.title.to_ascii_lowercase();
    for trap in ["dj版", "dj ", "remix", "伴奏", "纯音乐", "instrumental", "live", "翻唱"] {
        if ct_lower.contains(trap) && !qt_lower.contains(trap) {
            score -= 22.0;
        }
    }

    if score >= 20.0 {
        Some(score)
    } else {
        None
    }
}

fn lyrics_richness_score(tracks: &[Lyrics]) -> i32 {
    if tracks.is_empty() || is_pure_music_lyrics(tracks) {
        return 0;
    }
    let Some(primary) = tracks
        .iter()
        .find(|l| l.lang != "trans" && l.lang != "roma" && !l.lines.is_empty())
    else {
        return 0;
    };
    let sung_lines = primary
        .lines
        .iter()
        .filter(|l| !l.text.trim().is_empty() && !is_metadata_credit_line(&l.text))
        .count();
    if sung_lines < 2 {
        return 0;
    }

    let mut score = 10;
    if primary.has_word_timings() {
        score += 45;
    }
    if primary.has_furigana() {
        // Furigana is unique to QQ `[kana:]`, whereas Kugou roma can always be borrowed via LCS.
        score += 35;
    }
    if primary.has_roma_words() {
        score += 20;
    }
    if tracks.iter().any(|t| t.lang == "roma" && !t.lines.is_empty()) {
        score += 10;
    }
    if tracks.iter().any(|t| t.lang == "trans" && !t.lines.is_empty()) {
        score += 12;
    }
    score
}

async fn search_best_provider_lyrics(
    provider: Option<Arc<dyn MediaProvider>>,
    query: &str,
    clean_title: &str,
    clean_artist: &str,
    target_duration: Option<u64>,
    tolerance_secs: u64,
) -> Option<Vec<Lyrics>> {
    let provider = provider?;
    let search_res = tokio::time::timeout(
        Duration::from_secs(4),
        provider.search(query, 1, 6),
    )
    .await
    .ok()?
    .ok()?;

    let mut scored: Vec<(f64, MediaInfo)> = search_res
        .into_iter()
        .filter_map(|cand| {
            let sc = candidate_metadata_score(
                clean_title,
                clean_artist,
                target_duration,
                &cand,
                tolerance_secs,
            )?;
            Some((sc, cand))
        })
        .collect();
    scored.sort_by(|a, b| b.0.total_cmp(&a.0));

    // Probe top 2 metadata matches for actual lyrics (in case top result is instrumental / missing lyrics)
    for (_, cand) in scored.into_iter().take(2) {
        if let Ok(Ok(tracks)) = tokio::time::timeout(
            Duration::from_secs(4),
            provider.get_media_lyrics(&cand.meta),
        )
        .await
        {
            if lyrics_richness_score(&tracks) > 0 {
                return Some(tracks);
            }
        }
    }
    None
}

fn has_meaningful_primary(tracks: &[Lyrics]) -> bool {
    tracks
        .iter()
        .find(|l| l.lang != "trans" && l.lang != "roma")
        .map(|p| {
            p.lines
                .iter()
                .filter(|l| !l.text.trim().is_empty() && !is_metadata_credit_line(&l.text))
                .count()
                >= 2
        })
        .unwrap_or(false)
}

fn tracks_have_roma(tracks: &[Lyrics]) -> bool {
    tracks.iter().any(|t| {
        (t.lang == "roma" && !t.lines.is_empty()) || t.has_roma_words()
    })
}

/// Cross-source lyric enrichment & LCS romanization borrowing orchestrated across QQ, NetEase, and Kugou.
///
/// 1. If `existing` is explicitly a pure-music notice ("纯音乐，请欣赏"), returns empty immediately
///    (never pollutes instrumentals with vocal lyrics from another platform).
/// 2. If `existing` lacks primary lyrics (e.g. BV cover, local file without sidecar, missing lyrics):
///    concurrenly queries QQ, NetEase, and Kugou (`±6s` duration tolerance) and chooses the richest track bundle.
/// 3. If `existing` has plain LRC without word timings and `allow_upgrade_lrc == true`:
///    concurrently queries other karaoke-capable platforms (`±3s` strict duration tolerance + `>= 0.35`
///    lyric bigram overlap guard) and upgrades to word-level karaoke while preserving existing translations if needed.
/// 4. If the resulting track is Japanese or Korean (`ja`/`ko`) and still lacks romanization:
///    borrows word-level/line-level romanization from Kugou KRC via O(N×M) LCS alignment.
pub async fn enrich_media_lyrics_impl(
    registry: &MediaRegistry,
    info: &MediaInfo,
    mut existing: Vec<Lyrics>,
    allow_upgrade_lrc: bool,
) -> Vec<Lyrics> {
    if is_pure_music_lyrics(&existing) {
        return Vec::new();
    }

    let (clean_title, clean_artist, query) = build_lyric_search_query(info);
    if query.trim().is_empty() {
        return existing;
    }

    let has_primary = has_meaningful_primary(&existing);
    let has_words = existing
        .iter()
        .find(|l| l.lang != "trans" && l.lang != "roma")
        .map(|p| p.has_word_timings())
        .unwrap_or(false);

    let mut cached_kugou: Option<Vec<Lyrics>> = None;

    if !has_primary {
        // Missing lyrics -> parallel lookup across QQ, NetEase, Kugou (±6s duration gate)
        let qq_p = (info.meta.provider != "qq").then(|| registry.get("qq")).flatten();
        let ne_p = (info.meta.provider != "netease").then(|| registry.get("netease")).flatten();
        let kg_p = (info.meta.provider != "kugou").then(|| registry.get("kugou")).flatten();

        let (qq_res, ne_res, kg_res) = tokio::join!(
            search_best_provider_lyrics(qq_p, &query, &clean_title, &clean_artist, info.duration_secs, 6),
            search_best_provider_lyrics(ne_p, &query, &clean_title, &clean_artist, info.duration_secs, 6),
            search_best_provider_lyrics(kg_p, &query, &clean_title, &clean_artist, info.duration_secs, 6),
        );

        cached_kugou = kg_res.clone();

        let best = [qq_res, ne_res, kg_res]
            .into_iter()
            .flatten()
            .max_by_key(|tracks| lyrics_richness_score(tracks));

        if let Some(found) = best {
            existing = found;
        }
    } else if allow_upgrade_lrc && !has_words {
        // Plain LRC -> upgrade to word-level karaoke (±3s duration gate + >= 0.35 text bigram overlap)
        let qq_p = (info.meta.provider != "qq").then(|| registry.get("qq")).flatten();
        let ne_p = (info.meta.provider != "netease").then(|| registry.get("netease")).flatten();
        let kg_p = (info.meta.provider != "kugou").then(|| registry.get("kugou")).flatten();

        let (qq_res, ne_res, kg_res) = tokio::join!(
            search_best_provider_lyrics(qq_p, &query, &clean_title, &clean_artist, info.duration_secs, 3),
            search_best_provider_lyrics(ne_p, &query, &clean_title, &clean_artist, info.duration_secs, 3),
            search_best_provider_lyrics(kg_p, &query, &clean_title, &clean_artist, info.duration_secs, 3),
        );

        cached_kugou = kg_res.clone();

        let existing_primary = existing
            .iter()
            .find(|l| l.lang != "trans" && l.lang != "roma")
            .cloned();
        let existing_trans = existing.iter().find(|l| l.lang == "trans").cloned();
        let existing_roma = existing.iter().find(|l| l.lang == "roma").cloned();

        let best_karaoke = [qq_res, ne_res, kg_res]
            .into_iter()
            .flatten()
            .filter(|cand| {
                let Some(cp) = cand.iter().find(|l| l.lang != "trans" && l.lang != "roma") else {
                    return false;
                };
                if !cp.has_word_timings() {
                    return false;
                }
                if let Some(ep) = existing_primary.as_ref() {
                    lyric_text_overlap(ep, cp) >= 0.35
                } else {
                    true
                }
            })
            .max_by_key(|tracks| lyrics_richness_score(tracks));

        if let Some(mut upgraded) = best_karaoke {
            // Estimate median timestamp delta (`upgraded - existing`) so preserved secondary tracks
            // stay tightly synchronized even when platforms differ by an intro offset!
            let offset_delta = if let (Some(ep), Some(up)) = (
                existing_primary.as_ref(),
                upgraded.iter().find(|l| l.lang != "trans" && l.lang != "roma"),
            ) {
                estimate_lyric_time_offset(ep, up)
            } else {
                0.0
            };

            if !upgraded.iter().any(|t| t.lang == "trans" && !t.lines.is_empty()) {
                if let Some(mut tr) = existing_trans {
                    shift_lyrics_timestamps(&mut tr, offset_delta);
                    upgraded.push(tr);
                }
            }
            if !tracks_have_roma(&upgraded) {
                if let Some(mut rm) = existing_roma {
                    shift_lyrics_timestamps(&mut rm, offset_delta);
                    upgraded.push(rm);
                }
            }
            existing = upgraded;
        }
    }

    // Final pass: if foreign (`ja` or `ko`) and still missing romanization, borrow from Kugou KRC via LCS!
    let primary_lang = existing
        .iter()
        .find(|l| l.lang != "trans" && l.lang != "roma")
        .map(|l| l.lang.as_str())
        .unwrap_or("");
    if matches!(primary_lang, "ja" | "ko") && !tracks_have_roma(&existing) {
        let donor = if let Some(kg) = cached_kugou {
            Some(kg)
        } else if info.meta.provider != "kugou" {
            let kg_p = registry.get("kugou");
            search_best_provider_lyrics(kg_p, &query, &clean_title, &clean_artist, info.duration_secs, 5)
                .await
        } else {
            None
        };
        if let Some(donor_tracks) = donor {
            // Guard: verify target & donor actually represent the same lyrics before LCS roma borrowing!
            let overlap_ok = match (
                existing.iter().find(|l| l.lang != "trans" && l.lang != "roma"),
                donor_tracks.iter().find(|l| l.lang != "trans" && l.lang != "roma"),
            ) {
                (Some(tp), Some(dp)) => lyric_text_overlap(tp, dp) >= 0.30,
                _ => false,
            };
            if overlap_ok {
                let stats = borrow_roma_words_via_lcs(&mut existing, &donor_tracks);
                if stats.matched > 0 {
                    tracing::debug!(
                        title = %info.title,
                        char_lines = stats.char_lines,
                        line_lines = stats.line_lines,
                        "Borrowed romanization from Kugou via LCS"
                    );
                }
            }
        }
    }

    existing
}

fn estimate_lyric_time_offset(from: &Lyrics, to: &Lyrics) -> f64 {
    let mut map: HashMap<String, Vec<f64>> = HashMap::new();
    for l in &to.lines {
        if is_metadata_credit_line(&l.text) {
            continue;
        }
        let k = normalize_lyric_text_for_match(&l.text);
        if k.chars().count() >= 4 {
            map.entry(k).or_default().push(l.time);
        }
    }
    let mut deltas = Vec::new();
    for l in &from.lines {
        if is_metadata_credit_line(&l.text) {
            continue;
        }
        let k = normalize_lyric_text_for_match(&l.text);
        if let Some(targets) = map.get(&k) {
            if let Some(&closest) = targets
                .iter()
                .min_by(|a, b| (*a - l.time).abs().total_cmp(&(*b - l.time).abs()))
            {
                let d = closest - l.time;
                if d.is_finite() && d.abs() <= 15.0 {
                    deltas.push(d);
                }
            }
        }
    }
    if deltas.len() < 2 {
        return 0.0;
    }
    deltas.sort_by(|a, b| a.total_cmp(b));
    deltas[deltas.len() / 2]
}

fn shift_lyrics_timestamps(track: &mut Lyrics, delta: f64) {
    if !delta.is_finite() || delta.abs() < 0.05 {
        return;
    }
    for l in &mut track.lines {
        l.time = (l.time + delta).max(0.0);
        if let Some(end) = l.end_time.as_mut() {
            *end = (*end + delta).max(l.time);
        }
        for w in &mut l.words {
            w.start = (w.start + delta).max(0.0);
        }
        for rw in &mut l.roma_words {
            rw.start = (rw.start + delta).max(0.0);
        }
    }
    track.lines.sort_by(|a, b| {
        a.display_start()
            .total_cmp(&b.display_start())
            .then_with(|| a.time.total_cmp(&b.time))
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cleans_bilibili_and_mv_titles_accurately() {
        assert_eq!(
            clean_title_for_lyric_search("【4K60FPS】米津玄師 - Lemon (Official Music Video) 中日字幕"),
            "米津玄師 - Lemon"
        );
        assert_eq!(
            clean_title_for_lyric_search("【翻唱】《晴天》周杰伦 Cover by 小明 [Hi-Res无损]"),
            "晴天 周杰伦"
        );
        assert_eq!(
            clean_title_for_lyric_search("YOASOBI「夜に駆ける」Official Music Video"),
            "YOASOBI 夜に駆ける"
        );
    }

    #[test]
    fn lcs_roma_borrowing_handles_mn_breaks_small_kana_and_forbids_dakuten_folding() {
        // 1. Small kana folding (`サィレンス` vs `サイレンス`) + M:N split (2 target lines vs 1 donor line)
        //    + common-boundary grouping (`[君][だけ][を]` vs donor `[君][だ][け][を]`)
        let mut target = vec![Lyrics {
            lang: "ja".into(),
            lines: vec![
                LyricLine {
                    time: 10.0,
                    end_time: Some(12.0),
                    text: "君だけを".into(),
                    words: vec![
                        LyricWord { start: 10.0, duration: 0.5, text: "君".into() },
                        LyricWord { start: 10.5, duration: 0.9, text: "だけ".into() },
                        LyricWord { start: 11.4, duration: 0.6, text: "を".into() },
                    ],
                    roma_words: Vec::new(),
                    furigana: Vec::new(),
                },
                LyricLine {
                    time: 12.5,
                    end_time: Some(14.5),
                    text: "サィレンス".into(), // small ィ
                    words: vec![
                        LyricWord { start: 12.5, duration: 0.4, text: "サ".into() },
                        LyricWord { start: 12.9, duration: 0.4, text: "ィ".into() },
                        LyricWord { start: 13.3, duration: 0.4, text: "レ".into() },
                        LyricWord { start: 13.7, duration: 0.4, text: "ン".into() },
                        LyricWord { start: 14.1, duration: 0.4, text: "ス".into() },
                    ],
                    roma_words: Vec::new(),
                    furigana: Vec::new(),
                },
                // Voicing mismatch: `並ふ` vs donor `並ぶ` -> MUST NOT fold `ふ` == `ぶ`!
                LyricLine {
                    time: 15.0,
                    end_time: Some(16.0),
                    text: "並ふ".into(),
                    words: vec![
                        LyricWord { start: 15.0, duration: 0.5, text: "並".into() },
                        LyricWord { start: 15.5, duration: 0.5, text: "ふ".into() },
                    ],
                    roma_words: Vec::new(),
                    furigana: Vec::new(),
                },
            ],
        }];

        // Donor (Kugou) merges lines 0+1 into ONE line with large `イ` and 1-char tokens, plus `並ぶ` on line 1
        let donor = vec![Lyrics {
            lang: "ja".into(),
            lines: vec![
                LyricLine {
                    time: 99.0, // deliberately different timestamp to prove donor times are NEVER used!
                    end_time: Some(105.0),
                    text: "君だけをサイレンス".into(),
                    words: vec![
                        LyricWord { start: 99.0, duration: 0.2, text: "君".into() },
                        LyricWord { start: 99.2, duration: 0.2, text: "だ".into() },
                        LyricWord { start: 99.4, duration: 0.2, text: "け".into() },
                        LyricWord { start: 99.6, duration: 0.2, text: "を".into() },
                        LyricWord { start: 99.8, duration: 0.2, text: "サ".into() },
                        LyricWord { start: 100.0, duration: 0.2, text: "イ".into() },
                        LyricWord { start: 100.2, duration: 0.2, text: "レ".into() },
                        LyricWord { start: 100.4, duration: 0.2, text: "ン".into() },
                        LyricWord { start: 100.6, duration: 0.2, text: "ス".into() },
                    ],
                    roma_words: vec![
                        LyricWord { start: 99.0, duration: 0.2, text: "kimi ".into() },
                        LyricWord { start: 99.2, duration: 0.2, text: "da".into() },
                        LyricWord { start: 99.4, duration: 0.2, text: "ke ".into() },
                        LyricWord { start: 99.6, duration: 0.2, text: "wo ".into() },
                        LyricWord { start: 99.8, duration: 0.2, text: "sa".into() },
                        LyricWord { start: 100.0, duration: 0.2, text: "i".into() },
                        LyricWord { start: 100.2, duration: 0.2, text: "re".into() },
                        LyricWord { start: 100.4, duration: 0.2, text: "n".into() },
                        LyricWord { start: 100.6, duration: 0.2, text: "su".into() },
                    ],
                    furigana: Vec::new(),
                },
                LyricLine {
                    time: 106.0,
                    end_time: Some(107.0),
                    text: "並ぶ".into(),
                    words: vec![
                        LyricWord { start: 106.0, duration: 0.5, text: "並".into() },
                        LyricWord { start: 106.5, duration: 0.5, text: "ぶ".into() },
                    ],
                    roma_words: vec![
                        LyricWord { start: 106.0, duration: 0.5, text: "nara".into() },
                        LyricWord { start: 106.5, duration: 0.5, text: "bu".into() },
                    ],
                    furigana: Vec::new(),
                },
            ],
        }];

        let stats = borrow_roma_words_via_lcs(&mut target, &donor);
        assert_eq!(stats.char_lines, 2, "lines 0 and 1 must match via LCS");
        assert_eq!(stats.line_lines, 0);

        // Line 0: common-boundary grouping merged `da`+`ke ` onto `だけ` with TARGET's 10.5s..11.4s timing!
        let l0_roma = &target[0].lines[0].roma_words;
        assert_eq!(l0_roma.len(), 3);
        assert_eq!(l0_roma[0].text, "kimi ");
        assert!((l0_roma[0].start - 10.0).abs() < 1e-4);
        assert_eq!(l0_roma[1].text, "dake ");
        assert!((l0_roma[1].start - 10.5).abs() < 1e-4);
        assert!((l0_roma[1].duration - 0.9).abs() < 1e-4);
        assert_eq!(l0_roma[2].text, "wo ");
        assert!((l0_roma[2].start - 11.4).abs() < 1e-4);

        // Line 1: small `ィ` folded to `イ`, received TARGET's 12.5s timing
        let l1_roma = &target[0].lines[1].roma_words;
        assert_eq!(l1_roma.len(), 5);
        assert!((l1_roma[0].start - 12.5).abs() < 1e-4);
        let l1_joined: String = l1_roma.iter().map(|w| w.text.as_str()).collect();
        assert_eq!(l1_joined, "sairensu");

        // Line 2: voicing mismatch (`ふ` != `ぶ`) MUST NOT receive misaligned roma!
        assert!(target[0].lines[2].roma_words.is_empty());
        assert_eq!(fold_small_kana('っ'), 'つ');
        assert_eq!(fold_small_kana('づ'), 'づ', "dakuten must NEVER be folded");
        assert_eq!(fold_small_kana('ヅ'), 'ヅ', "katakana dakuten must NEVER be folded");

        // Synthesized `roma` track added
        let roma_track = target.iter().find(|t| t.lang == "roma").expect("roma track created");
        assert_eq!(roma_track.lines.len(), 2);
        assert_eq!(roma_track.lines[0].text, "kimi dake wo");
        assert_eq!(roma_track.lines[1].text, "sairensu");

        // Short 1-2 char title must require exact match (never loose substring match!)
        let unrelated = MediaInfo {
            title: "爱在西元前".into(),
            artist: "周杰伦".into(),
            artists: vec!["周杰伦".into()],
            album: String::new(),
            cover: crate::Picture::default(),
            duration_secs: Some(230),
            media_kind: crate::MediaKind::Audio,
            meta: crate::MediaMeta::new("qq", "1"),
        };
        assert!(
            candidate_metadata_score("爱", "", Some(230), &unrelated, 5).is_none(),
            "1-char title '爱' must not match '爱在西元前'"
        );
    }
}
