use crate::config::TextInfoConfig;
use crate::model::{NowPlaying, QueueItem};
use std::path::Path;

/// Single-pass template substitution so user-supplied values (e.g. a song titled `{user}`)
/// never get expanded again by subsequent placeholder replacements.
fn render_template(template: &str, vars: &[(&str, &str)]) -> String {
    let mut out = String::with_capacity(template.len() + 32);
    let bytes = template.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'{' {
            let mut matched = false;
            for &(token, val) in vars {
                if template[i..].starts_with(token) {
                    out.push_str(val);
                    i += token.len();
                    matched = true;
                    break;
                }
            }
            if matched {
                continue;
            }
        }
        let ch = template[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

/// Write UTF-8 text atomically via sibling `.tmp` + rename so OBS Text Source never reads
/// a half-truncated empty file mid-write.
fn write_text_atomic(path: &Path, content: &str) {
    let unique = uuid::Uuid::new_v4().simple();
    let tmp = path.with_extension(format!("txt.{unique}.tmp"));
    if std::fs::write(&tmp, content).is_ok() {
        if std::fs::rename(&tmp, path).is_ok() {
            return;
        }
        let _ = std::fs::remove_file(&tmp);
    }
    let _ = std::fs::write(path, content);
}

/// Write OBS legacy Text Source files (`current.txt` and `playlist.txt`) when enabled.
pub fn write_text_info(
    cfg: &TextInfoConfig,
    now_playing: Option<&NowPlaying>,
    queue: &[QueueItem],
) {
    if !cfg.enabled || cfg.output_dir.trim().is_empty() {
        return;
    }
    let dir = Path::new(&cfg.output_dir);
    if std::fs::create_dir_all(dir).is_err() {
        return;
    }

    let current_text = match now_playing {
        Some(np) => render_template(
            &cfg.current_template,
            &[
                ("{title}", np.item.media.title.as_str()),
                ("{artist}", np.item.media.artist.as_str()),
                ("{user}", np.item.requester.name.as_str()),
                ("{provider}", np.item.media.meta.provider.as_str()),
            ],
        ),
        None => "暂无播放".to_string(),
    };
    write_text_atomic(&dir.join("current.txt"), &current_text);

    let playlist_text: String = queue
        .iter()
        .enumerate()
        .map(|(i, item)| {
            let idx_str = (i + 1).to_string();
            render_template(
                &cfg.playlist_template,
                &[
                    ("{index}", idx_str.as_str()),
                    ("{title}", item.media.title.as_str()),
                    ("{artist}", item.media.artist.as_str()),
                    ("{user}", item.requester.name.as_str()),
                    ("{provider}", item.media.meta.provider.as_str()),
                ],
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    write_text_atomic(&dir.join("playlist.txt"), &playlist_text);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn template_substitution_is_single_pass_and_immune_to_placeholder_injection() {
        let out = render_template(
            "{title} - {user}",
            &[("{title}", "{user}"), ("{user}", "观众A")],
        );
        assert_eq!(out, "{user} - 观众A");
    }
}
