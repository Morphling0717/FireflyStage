//! Live online integration smoke test for Windows real-machine verification.
//! Run manually with: `cargo test -p firefly-core --test live_smoke -- --ignored --nocapture`

use firefly_core::decoder::SymphoniaSource;
use firefly_core::mpv::probe_mpv;
use firefly_core::player::list_audio_output_devices;
use firefly_core::updater::{check_github_release, DEFAULT_GITHUB_REPO};
use firefly_liveroom::{ConnectionState, LiveRoomEvent, LiveRoomManager};
use firefly_miaosic::providers::qq::QQMusicProvider;
use firefly_miaosic::{MediaProvider, MediaRegistry, Quality};
use rodio::Source;
use std::time::Duration;

#[tokio::test]
#[ignore]
async fn live_probe_all_providers_and_services() {
    println!("\n========== 1. 本地 Windows 音频设备 & mpv 探测 ==========");
    let devices = list_audio_output_devices();
    println!("检测到 {} 个音频输出设备:", devices.len());
    for d in &devices {
        println!("  - {} {}", d.name, if d.is_default { "[默认]" } else { "" });
    }
    let mpv = probe_mpv("mpv");
    println!("mpv 探测: available={} | {}", mpv.available, mpv.message);

    println!("\n========== 2. GitHub Release 更新检测 ==========");
    let upd = check_github_release(env!("CARGO_PKG_VERSION"), DEFAULT_GITHUB_REPO).await;
    println!(
        "current={} latest={:?} has_update={} | {}",
        upd.current_version, upd.latest_version, upd.has_update, upd.status_message
    );

    println!("\n========== 3. QQ 音乐动态 QIMEI & 双渠道扫码 ==========");
    let qq = QQMusicProvider::new();
    match qq.fetch_dynamic_qimei().await {
        Ok((q16, q36)) => println!("[OK] QIMEI 获取成功: q16={q16} q36={q36}"),
        Err(e) => println!("[WARN] QIMEI 获取失败: {e}"),
    }
    for ch in ["qq", "wechat"] {
        match qq.qr_login_start_channel(Some(ch)).await {
            Ok(sess) => println!(
                "[OK] QQ({ch}) QR 生成成功: key_len={} url_len={} img_len={}",
                sess.key.len(),
                sess.url.len(),
                sess.image_data_url.as_ref().map(|s| s.len()).unwrap_or(0)
            ),
            Err(e) => println!("[FAIL] QQ({ch}) QR 生成失败: {e}"),
        }
    }

    println!("\n========== 4. 全部 8 个在线音源搜索 / 直链 / 歌词实测 ==========");
    let reg = MediaRegistry::with_defaults(vec![]);
    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap();

    let test_cases = [
        ("netease", "海阔天空", false),
        ("qq", "晴天", false),
        ("kuwo", "晴天", false),
        ("kugou", "晴天", false),
        ("kugou-instr", "晴天", false),
        ("migu", "海阔天空", false),
        ("bilibili-video", "周杰伦 晴天", true),
        ("bilibili", "au15664", false),
    ];

    for (provider_id, query, test_video) in test_cases {
        println!("\n--- Provider: {provider_id} (query: {query}) ---");
        let Some(p) = reg.get(provider_id) else {
            println!("[FAIL] 未注册 provider");
            continue;
        };

        // 1) Resolve direct ID or search
        let media_res = if let Ok(Some(meta)) = p.resolve_input(query).await {
            p.get_media_info(&meta).await
        } else {
            match p.search(query, 1, 5).await {
                Ok(list) if !list.is_empty() => {
                    println!("  [OK] 搜索返回 {} 条，首条: 《{}》 - {} (id={})", list.len(), list[0].title, list[0].artist, list[0].meta.identifier);
                    Ok(list.into_iter().next().unwrap())
                }
                Ok(_) => Err(firefly_miaosic::MiaosicError::NotFound("搜索结果为空".into())),
                Err(e) => Err(e),
            }
        };

        let media = match media_res {
            Ok(m) => {
                println!("  [OK] 曲目信息: 《{}》 - {} | dur={:?}s | cover={}", m.title, m.artist, m.duration_secs, m.cover.exists());
                m
            }
            Err(e) => {
                println!("  [FAIL] 搜索/获取信息失败: {e}");
                continue;
            }
        };

        // 2) Resolve audio URL + test HTTP reachability (Range 0-1023)
        match p.get_media_urls(&media.meta, Quality::K320, false).await {
            Ok(urls) if !urls.is_empty() => {
                let u = &urls[0];
                let preview = if u.url.len() > 80 { &u.url[..80] } else { &u.url };
                println!("  [OK] 音频直链 ({:?}, {:?}): {}...", u.quality, u.mime_type, preview);
                let mut req = http.get(&u.url).header("Range", "bytes=0-1023");
                for (k, v) in &u.headers {
                    req = req.header(k, v);
                }
                match req.send().await {
                    Ok(r) => println!("  [HTTP] 音频拉流探测: status={} content-type={:?}", r.status(), r.headers().get("content-type")),
                    Err(e) => println!("  [HTTP FAIL] 音频拉流探测失败: {e}"),
                }
            }
            Ok(_) => println!("  [FAIL] 返回空音频直链"),
            Err(e) => println!("  [WARN] 获取音频直链失败: {e}"),
        }

        // 2b) Video URL for bilibili-video
        if test_video {
            match p.get_media_urls(&media.meta, Quality::Video720p, true).await {
                Ok(urls) if !urls.is_empty() => {
                    let u = &urls[0];
                    let preview = if u.url.len() > 80 { &u.url[..80] } else { &u.url };
                    println!("  [OK] 视频直链 ({:?}, {:?}): {}...", u.quality, u.mime_type, preview);
                    let mut req = http.get(&u.url).header("Range", "bytes=0-1023");
                    for (k, v) in &u.headers {
                        req = req.header(k, v);
                    }
                    match req.send().await {
                        Ok(r) => println!("  [HTTP] 视频拉流探测: status={} content-type={:?}", r.status(), r.headers().get("content-type")),
                        Err(e) => println!("  [HTTP FAIL] 视频拉流探测失败: {e}"),
                    }
                }
                Ok(_) => println!("  [FAIL] 返回空视频直链"),
                Err(e) => println!("  [FAIL] 获取视频直链失败: {e}"),
            }
        }

        // 3) Lyrics
        match p.get_media_lyrics(&media.meta).await {
            Ok(lrcs) => {
                let summary: Vec<String> = lrcs
                    .iter()
                    .map(|l| format!("{}({}行)", l.lang, l.lines.len()))
                    .collect();
                println!("  [OK] 歌词: {}", if summary.is_empty() { "无".into() } else { summary.join(", ") });
            }
            Err(e) => println!("  [WARN] 获取歌词失败: {e}"),
        }
    }

    println!("\n========== 5. 其他平台 QR 扫码接口探测 ==========");
    for pid in ["netease", "kugou", "bilibili-video"] {
        if let Some(p) = reg.get(pid) {
            match p.qr_login_start().await {
                Ok(s) => println!("[OK] {pid} QR 生成成功: key_len={} url_len={}", s.key.len(), s.url.len()),
                Err(e) => println!("[FAIL] {pid} QR 生成失败: {e}"),
            }
        }
    }

    println!("\n========== 6. B 站直播间 WSS 真实握手探测 (房间 6) ==========");
    let mut mgr = LiveRoomManager::new();
    let mut rx = mgr.subscribe();
    mgr.connect(6, None);
    let mut connected = false;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(8);
    while tokio::time::Instant::now() < deadline {
        match tokio::time::timeout(Duration::from_secs(2), rx.recv()).await {
            Ok(Ok(LiveRoomEvent::StatusChanged { room_id, state, message, .. })) => {
                println!("  [ROOM] room={room_id} state={state:?} msg={message:?}");
                if state == ConnectionState::Connected {
                    connected = true;
                    break;
                }
            }
            Ok(Ok(LiveRoomEvent::Danmaku(dm))) => {
                println!("  [DM] {}: {}", dm.user.name, dm.text);
                connected = true;
                break;
            }
            _ => {}
        }
    }
    mgr.disconnect();
    println!("直播间握手结论: connected={connected}");
}

/// Decode every single PCM sample from 0.0s to EOF across a JSON list of cached files
/// (`FIREFLY_AUDIT_LIST`) using `SymphoniaSource` to verify zero mid-stream truncation.
#[test]
#[ignore]
fn audit_cached_audio_full_decode() {
    let list_path = std::env::var("FIREFLY_AUDIT_LIST")
        .expect("set FIREFLY_AUDIT_LIST to cached_audit_list.json");
    let raw = std::fs::read_to_string(&list_path).expect("read audit list json");
    let entries: Vec<serde_json::Value> = serde_json::from_str(&raw).expect("parse audit list");

    let mut all_ok = true;
    for entry in &entries {
        let label = entry["label"].as_str().unwrap_or("?");
        let path_str = entry["path"].as_str().unwrap_or("");
        let meta_dur = entry["metaDur"].as_f64().unwrap_or(0.0);
        let p = std::path::Path::new(path_str);
        if !p.is_file() {
            println!("FAIL | {label} | file missing: {path_str}");
            all_ok = false;
            continue;
        }
        let src = SymphoniaSource::open(p).expect("open cached audio with SymphoniaSource");
        let sr = src.sample_rate() as f64;
        let ch = src.channels() as usize;
        let header_dur = src.total_duration().map(|d| d.as_secs_f64()).unwrap_or(0.0);

        let mut total_samples: u64 = 0;
        let mut non_zero_tail: u64 = 0;
        for s in src {
            total_samples += 1;
            if s.abs() > 1e-4 {
                non_zero_tail = total_samples;
            }
        }
        let actual_secs = (total_samples as f64) / (sr * ch as f64);
        let active_secs = (non_zero_tail as f64) / (sr * ch as f64);
        let diff = (actual_secs - meta_dur).abs();
        let ok = actual_secs >= (meta_dur - 3.0).max(30.0) && active_secs >= actual_secs * 0.75;
        if !ok {
            all_ok = false;
        }
        println!(
            "{} | {:<32} | sr={:.0}Hz ch={} | decoded={:.2}s (header={:.2}s, meta={:.0}s, diff={:.2}s) | lastAudio={:.1}s | samples={}",
            if ok { "PASS" } else { "FAIL" },
            label,
            sr,
            ch,
            actual_secs,
            header_dur,
            meta_dur,
            diff,
            active_secs,
            total_samples
        );
    }
    assert!(all_ok, "One or more cached tracks failed full sample-by-sample decode integrity check");
}
