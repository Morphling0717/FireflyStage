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

/// Parse standard LRC format (including multiple timestamps per line).
pub fn parse_lrc(lang: impl Into<String>, raw: &str) -> Lyrics {
    let re = time_tag_regex();
    let mut lines = Vec::new();

    for raw_line in raw.lines() {
        let trimmed = raw_line.trim_end_matches('\r');
        let lyric_text = re.replace_all(trimmed, "").trim().to_string();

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

            let time = mins * 60.0 + secs + frac;
            lines.push(LyricLine {
                time,
                text: lyric_text.clone(),
            });
        }
    }

    lines.sort_by(|a, b| a.time.total_cmp(&b.time));
    // Deduplicate identical timestamps while keeping non-empty lines preferred
    let mut deduped: Vec<LyricLine> = Vec::with_capacity(lines.len());
    for line in lines {
        if let Some(last) = deduped.last_mut() {
            if (last.time - line.time).abs() < 0.001 {
                if !line.text.is_empty() {
                    if last.text.is_empty() {
                        last.text = line.text;
                    } else if last.text != line.text {
                        last.text.push(' ');
                        last.text.push_str(&line.text);
                    }
                }
                continue;
            }
        }
        deduped.push(line);
    }

    Lyrics {
        lang: lang.into(),
        lines: deduped,
    }
}

pub fn parse_lrc_auto_lang(raw: &str) -> Lyrics {
    let parsed = parse_lrc("und", raw);
    let combined: String = parsed.lines.iter().map(|l| l.text.as_str()).collect();
    let lang = detect_lyric_lang(&combined);
    Lyrics {
        lang,
        lines: parsed.lines,
    }
}

impl Lyrics {
    pub fn find_index(&self, time_secs: f64) -> Option<usize> {
        if self.lines.is_empty() {
            return None;
        }
        let pos = self.lines.partition_point(|line| line.time <= time_secs);
        if pos == 0 {
            Some(0)
        } else {
            Some(pos - 1)
        }
    }

    pub fn find_context(&self, time_secs: f64, prev_count: usize, next_count: usize) -> Option<LyricContext> {
        let idx = self.find_index(time_secs)?;
        let prev_start = idx.saturating_sub(prev_count);
        let next_end = (idx + 1 + next_count).min(self.lines.len());

        Some(LyricContext {
            now: self.lines[idx].clone(),
            index: idx,
            total: self.lines.len(),
            prev: self.lines[prev_start..idx].to_vec(),
            next: self.lines[idx + 1..next_end].to_vec(),
        })
    }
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
    }

    #[test]
    fn detects_japanese_and_english_lyrics() {
        assert_eq!(detect_lyric_lang("きらきら光る夜空の星"), "ja");
        assert_eq!(detect_lyric_lang("Fireflies light up the midnight stage"), "en");
    }
}
