//! Pure-Rust WinRT GSMTC AUMID filter & real audio-owning process mapper.
//!
//! - Filters out FireflyStage's own SMTC publisher (preventing self-feedback loops).
//! - Filters out WeSing (handled with far higher fidelity by our native WeSing collector).
//! - Filters out web browsers by default when `ignore_browsers == true`.
//! - Maps Windows Store / Win32 AUMIDs to friendly player names and the TRUE audio-producing
//!   executable(s) for WASAPI Process Loopback (e.g., Apple Music -> `AMPLibraryAgent.exe`).

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MappedExternalPlayer {
    /// Stable source identifier (e.g. `"gsmtc:apple_music"`, `"gsmtc:qqmusic"`).
    pub source_id: String,
    /// Human-readable Chinese/brand label shown on OBS & desktop dashboard.
    pub label: String,
    /// Ordered candidate executable names for Process Loopback PID lookup (most specific first).
    pub audio_exes: Vec<String>,
    /// True when the AUMID belongs to a web browser (Chrome / Edge / Firefox / etc.).
    pub is_browser: bool,
}

use std::sync::OnceLock;

/// Cached lowercase stem of the currently running executable so self-loopback filtering works
/// even if a user renames the portable `.exe`.
fn current_exe_stem_lower() -> &'static str {
    static STEM: OnceLock<String> = OnceLock::new();
    STEM.get_or_init(|| {
        std::env::current_exe()
            .ok()
            .and_then(|p| p.file_stem().map(|s| s.to_string_lossy().to_ascii_lowercase()))
            .filter(|s| s.len() >= 4)
            .unwrap_or_default()
    })
}

/// Returns true if the AUMID belongs to FireflyStage itself (self-loopback protection).
pub fn is_self_aumid(aumid: &str) -> bool {
    let lower = aumid.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return false;
    }
    if lower.contains("fireflystage")
        || lower.contains("firefly-stage")
        || lower.contains("firefly_stage")
        || lower.contains("morphling0717.fireflystage")
    {
        return true;
    }
    let stem = current_exe_stem_lower();
    !stem.is_empty() && !stem.starts_with("firefly_capture") && lower.contains(stem)
}

/// Returns true if the AUMID belongs to WeSing (handled natively by `players/wesing.rs`).
pub fn is_wesing_aumid(aumid: &str) -> bool {
    let lower = aumid.trim().to_ascii_lowercase();
    lower.contains("wesing") || lower.contains("ksongs")
}

/// Returns true if the AUMID belongs to Bilibili PC desktop video client (`bilibili.exe`),
/// which plays non-music videos and should not trigger external music lyric enrichment.
pub fn is_bilibili_video_client_aumid(aumid: &str) -> bool {
    let lower = aumid.trim().to_ascii_lowercase();
    lower == "bilibili"
        || lower.contains("bilibili.exe")
        || lower.contains("com.bilibili")
        || lower.contains("bilibili-desktop")
        || lower.contains("bilibiliclient")
}

/// Returns true if the AUMID corresponds to a common web browser (including Mozilla/Gecko
/// 16-hex installation-hash AUMIDs used by Firefox / Zen / Floorp / LibreWolf and TheBrowserCompany Dia / Arc).
pub fn is_browser_aumid(aumid: &str) -> bool {
    let trimmed = aumid.trim();
    let lower = trimmed.to_ascii_lowercase();
    const BROWSER_MARKERS: &[&str] = &[
        "msedge",
        "microsoftedge",
        "chrome",
        "chromium",
        "firefox",
        "mozilla",
        "opera",
        "brave",
        "vivaldi",
        "360se",
        "360chrome",
        "qqbrowser",
        "quark",
        "thebrowsercompany",
        "privatebrowsing",
        "waterfox",
        "librewolf",
        "floorp",
        "zen.exe",
        "arc.exe",
        "dia.exe",
        "yandex",
        "sogouexplorer",
        "2345explorer",
        "centbrowser",
        "liebao",
        "whale",
        "thorium",
        "maxthon",
        "ucbrowser",
        "tor.exe",
        "browser",
    ];
    if BROWSER_MARKERS.iter().any(|m| lower.contains(m)) {
        return true;
    }
    // Mozilla/Gecko-based browsers (Firefox, Zen, LibreWolf, Floorp) register a bare 16-hex hash
    // AUMID (e.g. `F0DC299D809B9700`, `308046B0AF4A39CB`, optionally followed by `;PrivateBrowsingAUMID`).
    let base = trimmed.split(';').next().unwrap_or_default().trim();
    base.len() == 16 && base.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Secondary heuristic when `ignore_browsers == true`: detect unmapped browser webpage tabs
/// whose media title carries well-known video/live site suffixes (even when browsers populate
/// the uploader or site name in `Artist`).
pub fn is_web_page_title(title: &str, _artist: &str) -> bool {
    let lower = title.to_ascii_lowercase();
    const WEB_SUFFIXES: &[&str] = &[
        "哔哩哔哩直播",
        "_哔哩哔哩_bilibili",
        " - youtube",
        " - twitch",
        " - 抖音直播",
        " - 虎牙直播",
        " - 斗鱼",
    ];
    WEB_SUFFIXES.iter().any(|s| lower.contains(s))
}

/// Check if an AUMID should be skipped based on user ignore preferences.
pub fn should_ignore_aumid(
    aumid: &str,
    ignore_browsers: bool,
    ignored_apps: &[String],
) -> bool {
    if is_self_aumid(aumid)
        || is_wesing_aumid(aumid)
        || is_bilibili_video_client_aumid(aumid)
    {
        return true;
    }
    if ignore_browsers && is_browser_aumid(aumid) {
        return true;
    }
    let lower = aumid.trim().to_ascii_lowercase();
    for pat in ignored_apps {
        let p = pat.trim().to_ascii_lowercase();
        if !p.is_empty() && lower.contains(&p) {
            return true;
        }
    }
    false
}

/// Map a Windows GSMTC `SourceAppUserModelId` to a friendly player label and the real
/// audio-producing executable list used for WASAPI Process Loopback.
pub fn map_aumid_to_player(aumid: &str) -> MappedExternalPlayer {
    let trimmed = aumid.trim();
    let lower = trimmed.to_ascii_lowercase();

    if lower.contains("applemusic") || lower.contains("appleinc.applemusic") {
        return MappedExternalPlayer {
            source_id: "gsmtc:apple_music".into(),
            label: "Apple Music".into(),
            // Apple Music on Windows outputs audio via `AMPLibraryAgent.exe`, NOT `AppleMusic.exe`!
            audio_exes: vec!["AMPLibraryAgent.exe".into(), "AppleMusic.exe".into()],
            is_browser: false,
        };
    }
    if lower.contains("qqmusic") {
        return MappedExternalPlayer {
            source_id: "gsmtc:qqmusic".into(),
            label: "QQ音乐".into(),
            audio_exes: vec!["QQMusic.exe".into()],
            is_browser: false,
        };
    }
    if lower.contains("cloudmusic") || lower.contains("netease") {
        return MappedExternalPlayer {
            source_id: "gsmtc:netease".into(),
            label: "网易云音乐".into(),
            audio_exes: vec!["cloudmusic.exe".into()],
            is_browser: false,
        };
    }
    if lower.contains("kugou") {
        return MappedExternalPlayer {
            source_id: "gsmtc:kugou".into(),
            label: "酷狗音乐".into(),
            audio_exes: vec!["KuGou.exe".into()],
            is_browser: false,
        };
    }
    if lower.contains("kwmusic") || lower.contains("kuwo") {
        return MappedExternalPlayer {
            source_id: "gsmtc:kuwo".into(),
            label: "酷我音乐".into(),
            audio_exes: vec![
                "kwmusic.exe".into(),
                "KuwoMusic.exe".into(),
                "KwService.exe".into(),
            ],
            is_browser: false,
        };
    }
    if lower.contains("sodamusic") || lower.contains("qishui") || lower.contains("com.luna.music") {
        return MappedExternalPlayer {
            source_id: "gsmtc:soda".into(),
            label: "汽水音乐".into(),
            audio_exes: vec!["SodaMusic.exe".into(), "qishui.exe".into()],
            is_browser: false,
        };
    }
    if lower.contains("spotify") {
        return MappedExternalPlayer {
            source_id: "gsmtc:spotify".into(),
            label: "Spotify".into(),
            audio_exes: vec!["Spotify.exe".into()],
            is_browser: false,
        };
    }
    if lower.contains("foobar2000") {
        return MappedExternalPlayer {
            source_id: "gsmtc:foobar2000".into(),
            label: "foobar2000".into(),
            audio_exes: vec!["foobar2000.exe".into()],
            is_browser: false,
        };
    }
    if lower.contains("musicbee") {
        return MappedExternalPlayer {
            source_id: "gsmtc:musicbee".into(),
            label: "MusicBee".into(),
            audio_exes: vec!["MusicBee.exe".into()],
            is_browser: false,
        };
    }
    if lower.contains("potplayer") {
        return MappedExternalPlayer {
            source_id: "gsmtc:potplayer".into(),
            label: "PotPlayer".into(),
            audio_exes: vec![
                "PotPlayerMini64.exe".into(),
                "PotPlayerMini.exe".into(),
                "PotPlayer64.exe".into(),
                "PotPlayer.exe".into(),
            ],
            is_browser: false,
        };
    }
    if lower.contains("vlc") {
        return MappedExternalPlayer {
            source_id: "gsmtc:vlc".into(),
            label: "VLC".into(),
            audio_exes: vec!["vlc.exe".into()],
            is_browser: false,
        };
    }
    if lower.contains("zunemusic") || lower.contains("microsoft.media.player") {
        return MappedExternalPlayer {
            source_id: "gsmtc:windows_media".into(),
            label: "Windows 媒体播放器".into(),
            audio_exes: vec!["Microsoft.Media.Player.exe".into(), "Music.UI.exe".into()],
            is_browser: false,
        };
    }
    if lower.contains("zunevideo") {
        return MappedExternalPlayer {
            source_id: "gsmtc:windows_video".into(),
            label: "Windows 电影和电视".into(),
            audio_exes: vec!["Video.UI.exe".into()],
            is_browser: false,
        };
    }
    if lower.contains("msedge") || lower.contains("microsoftedge") {
        return MappedExternalPlayer {
            source_id: "gsmtc:msedge".into(),
            label: "Edge 浏览器".into(),
            audio_exes: vec!["msedge.exe".into()],
            is_browser: true,
        };
    }
    if lower.contains("360chrome") {
        return MappedExternalPlayer {
            source_id: "gsmtc:360chrome".into(),
            label: "360极速浏览器".into(),
            audio_exes: vec!["360chrome.exe".into()],
            is_browser: true,
        };
    }
    if lower.contains("360se") {
        return MappedExternalPlayer {
            source_id: "gsmtc:360se".into(),
            label: "360安全浏览器".into(),
            audio_exes: vec!["360se.exe".into()],
            is_browser: true,
        };
    }
    if lower.contains("qqbrowser") {
        return MappedExternalPlayer {
            source_id: "gsmtc:qqbrowser".into(),
            label: "QQ 浏览器".into(),
            audio_exes: vec!["QQBrowser.exe".into()],
            is_browser: true,
        };
    }
    if lower.contains("brave") {
        return MappedExternalPlayer {
            source_id: "gsmtc:brave".into(),
            label: "Brave 浏览器".into(),
            audio_exes: vec!["brave.exe".into()],
            is_browser: true,
        };
    }
    if lower.contains("opera") {
        return MappedExternalPlayer {
            source_id: "gsmtc:opera".into(),
            label: "Opera 浏览器".into(),
            audio_exes: vec!["opera.exe".into()],
            is_browser: true,
        };
    }
    if lower.contains("vivaldi") {
        return MappedExternalPlayer {
            source_id: "gsmtc:vivaldi".into(),
            label: "Vivaldi 浏览器".into(),
            audio_exes: vec!["vivaldi.exe".into()],
            is_browser: true,
        };
    }
    if lower.contains("thebrowsercompany.arc") || lower.contains("arc.exe") {
        return MappedExternalPlayer {
            source_id: "gsmtc:arc".into(),
            label: "Arc 浏览器".into(),
            audio_exes: vec!["Arc.exe".into()],
            is_browser: true,
        };
    }
    if lower.contains("chrome") {
        return MappedExternalPlayer {
            source_id: "gsmtc:chrome".into(),
            label: "Chrome 浏览器".into(),
            audio_exes: vec!["chrome.exe".into()],
            is_browser: true,
        };
    }
    if lower.contains("firefox") {
        return MappedExternalPlayer {
            source_id: "gsmtc:firefox".into(),
            label: "Firefox 浏览器".into(),
            audio_exes: vec!["firefox.exe".into()],
            is_browser: true,
        };
    }
    if lower.contains("thebrowsercompany.dia") {
        return MappedExternalPlayer {
            source_id: "gsmtc:dia".into(),
            label: "Dia 浏览器".into(),
            audio_exes: vec!["Dia.exe".into()],
            is_browser: true,
        };
    }
    let base_hex = trimmed.split(';').next().unwrap_or_default().trim();
    if base_hex.len() == 16 && base_hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return MappedExternalPlayer {
            source_id: format!("gsmtc:gecko_{}", base_hex.to_ascii_lowercase()),
            label: "Zen / Firefox 浏览器".into(),
            audio_exes: vec![
                "firefox.exe".into(),
                "zen.exe".into(),
                "librewolf.exe".into(),
                "floorp.exe".into(),
                "waterfox.exe".into(),
            ],
            is_browser: true,
        };
    }

    // Generic fallback: extract `.exe` stem if present in AUMID (lowercase BEFORE stripping `.exe`!)
    let extracted_exe = extract_exe_name(trimmed);
    let stem_lower = extracted_exe
        .as_deref()
        .unwrap_or(trimmed)
        .to_ascii_lowercase();
    let clean_slug: String = stem_lower
        .trim_end_matches(".exe")
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
        .take(32)
        .collect();
    let slug = if clean_slug.is_empty() {
        "external".to_string()
    } else {
        clean_slug
    };
    let label = extracted_exe
        .as_deref()
        .map(|e| e.trim_end_matches(".exe").trim_end_matches(".EXE").to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "外部播放器".into());
    let audio_exes = extracted_exe.into_iter().collect();

    MappedExternalPlayer {
        source_id: format!("gsmtc:{slug}"),
        label,
        audio_exes,
        is_browser: is_browser_aumid(trimmed),
    }
}

fn extract_exe_name(aumid: &str) -> Option<String> {
    let lower = aumid.to_ascii_lowercase();
    let idx = lower.find(".exe")?;
    let end = idx + 4;
    let start = aumid[..end]
        .rfind(['\\', '/', '!', ':'])
        .map(|i| i + 1)
        .unwrap_or(0);
    let candidate = aumid[start..end].trim();
    if candidate.len() > 4 {
        Some(candidate.to_string())
    } else {
        None
    }
}

/// Compute safe extrapolated playback position from GSMTC timeline properties.
/// Rejects bogus/stale `last_updated_unix_ms` (e.g., epoch 0 or > 6 hours old).
pub fn extrapolate_gsmtc_position(
    base_pos_secs: f64,
    duration_secs: f64,
    last_updated_unix_ms: Option<i64>,
    now_unix_ms: i64,
    is_playing: bool,
) -> f64 {
    let base = if base_pos_secs.is_finite() && base_pos_secs >= 0.0 {
        base_pos_secs
    } else {
        0.0
    };
    let max_pos = if duration_secs.is_finite() && duration_secs > 0.0 {
        duration_secs
    } else {
        86_400.0
    };
    if !is_playing {
        return base.clamp(0.0, max_pos);
    }
    if let Some(updated_ms) = last_updated_unix_ms {
        let delta_ms = now_unix_ms.saturating_sub(updated_ms);
        if (-5_000..=6 * 3600 * 1000).contains(&delta_ms) {
            let extrapolated = base + (delta_ms.max(0) as f64) / 1000.0;
            return extrapolated.clamp(0.0, max_pos);
        }
    }
    base.clamp(0.0, max_pos)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_self_wesing_and_browsers_accurately() {
        assert!(is_self_aumid("firefly-stage-desktop.exe"));
        assert!(is_self_aumid("io.github.morphling0717.fireflystage"));
        assert!(is_wesing_aumid("WeSing.exe"));
        assert!(should_ignore_aumid("bilibili.exe", false, &[]));
        assert!(should_ignore_aumid("com.bilibili.desktop", false, &[]));

        assert!(should_ignore_aumid("MSEdge", true, &[]));
        assert!(!should_ignore_aumid("MSEdge", false, &[]));
        assert!(should_ignore_aumid("F0DC299D809B9700", true, &[]));
        assert!(!should_ignore_aumid("F0DC299D809B9700", false, &[]));
        assert!(should_ignore_aumid("TheBrowserCompany.Dia_ttt1ap7aakyb4!Dia", true, &[]));
        assert!(is_web_page_title("【repo】舰长车车 - 丝瓜Uli - 哔哩哔哩直播", ""));
        assert!(!is_web_page_title("Lemon", "米津玄师"));
        assert!(should_ignore_aumid("Spotify.exe", true, &["spotify".into()]));
        assert!(!should_ignore_aumid("QQMusic.exe", true, &[]));
    }

    #[test]
    fn maps_apple_music_to_amplibraryagent_and_known_players() {
        let am = map_aumid_to_player("AppleInc.AppleMusicWin_nzyj5cx40ttqa!App");
        assert_eq!(am.source_id, "gsmtc:apple_music");
        assert_eq!(am.label, "Apple Music");
        assert_eq!(am.audio_exes[0], "AMPLibraryAgent.exe");

        let qq = map_aumid_to_player("C:\\Program Files (x86)\\Tencent\\QQMusic\\QQMusic.exe");
        assert_eq!(qq.source_id, "gsmtc:qqmusic");
        assert_eq!(qq.audio_exes, vec!["QQMusic.exe"]);

        let ne = map_aumid_to_player("cloudmusic.exe");
        assert_eq!(ne.label, "网易云音乐");
        assert_eq!(ne.audio_exes, vec!["cloudmusic.exe"]);

        let custom = map_aumid_to_player("D:\\Tools\\MyPlayer.EXE");
        assert_eq!(custom.source_id, "gsmtc:myplayer");
        assert_eq!(custom.audio_exes, vec!["MyPlayer.EXE"]);

        let soda = map_aumid_to_player("com.luna.music");
        assert_eq!(soda.source_id, "gsmtc:soda");
        assert_eq!(soda.label, "汽水音乐");

        let pot = map_aumid_to_player("PotPlayer64.exe");
        assert_eq!(pot.source_id, "gsmtc:potplayer");
        assert!(pot.audio_exes.contains(&"PotPlayer64.exe".to_string()));

        let b360 = map_aumid_to_player("360chrome.exe");
        assert_eq!(b360.source_id, "gsmtc:360chrome");
        assert!(b360.is_browser);
        assert_eq!(b360.audio_exes, vec!["360chrome.exe"]);

        let wmp = map_aumid_to_player("Microsoft.ZuneMusic_8wekyb3d8bbwe!Microsoft.ZuneMusic");
        assert_eq!(wmp.source_id, "gsmtc:windows_media");
        assert!(wmp.audio_exes.contains(&"Music.UI.exe".to_string()));
    }

    #[test]
    fn extrapolates_timeline_safely_only_when_playing_and_fresh() {
        assert!((extrapolate_gsmtc_position(10.0, 200.0, Some(100_000), 103_500, true) - 13.5).abs() < 1e-6);
        assert!((extrapolate_gsmtc_position(10.0, 200.0, Some(100_000), 103_500, false) - 10.0).abs() < 1e-6);
        // Stale > 6h timestamp ignored
        assert!((extrapolate_gsmtc_position(10.0, 200.0, Some(1_000), 100_000_000, true) - 10.0).abs() < 1e-6);
        // Clamped at duration
        assert!((extrapolate_gsmtc_position(199.0, 200.0, Some(100_000), 105_000, true) - 200.0).abs() < 1e-6);
    }
}
