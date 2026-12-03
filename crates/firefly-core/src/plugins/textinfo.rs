use crate::config::TextInfoConfig;
use crate::model::{NowPlaying, QueueItem};
use std::path::Path;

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
        Some(np) => cfg
            .current_template
            .replace("{title}", &np.item.media.title)
            .replace("{artist}", &np.item.media.artist)
            .replace("{user}", &np.item.requester.name)
            .replace("{provider}", &np.item.media.meta.provider),
        None => "暂无播放".to_string(),
    };
    let _ = std::fs::write(dir.join("current.txt"), current_text);

    let playlist_text: String = queue
        .iter()
        .enumerate()
        .map(|(i, item)| {
            cfg.playlist_template
                .replace("{index}", &(i + 1).to_string())
                .replace("{title}", &item.media.title)
                .replace("{artist}", &item.media.artist)
                .replace("{user}", &item.requester.name)
                .replace("{provider}", &item.media.meta.provider)
        })
        .collect::<Vec<_>>()
        .join("\n");
    let _ = std::fs::write(dir.join("playlist.txt"), playlist_text);
}
