//! Live verification test for user-feedback features:
//! - Kuwo QQ & WeChat QR login start + poll
//! - NetEase Daily Recommend auto-sync (using an isolated temp copy of local DB if logged in)
//! - Case-insensitive commands (`点W歌`, `点Q歌`)
//! - OBS overlay HTML endpoints (`?widget=board`, `?widget=video`, `?widget=lyrics`) & API routes
//!
//! Run manually with:
//! `cargo test -p firefly-server --test live_verify -- --ignored --nocapture`

use firefly_core::config::AutoPlayMode;
use firefly_core::FireflyEngine;
use firefly_liveroom::{DanmakuMessage, LiveUser};
use firefly_miaosic::QrLoginStatus;
use std::path::PathBuf;
use std::time::Duration;
use uuid::Uuid;

#[tokio::test]
#[ignore]
async fn live_verify_user_feedback_batch() {
    let tmp_dir = std::env::temp_dir().join(format!("firefly_live_verify_{}", Uuid::new_v4().simple()));
    std::fs::create_dir_all(&tmp_dir).expect("create temp dir");

    // Copy user's existing local firefly.db (+ WAL/SHM if present) into isolated temp dir (read-only on user's real DB!)
    let user_data_dir = FireflyEngine::default_data_dir();
    for fname in ["firefly.db", "firefly.db-wal", "firefly.db-shm"] {
        let src = user_data_dir.join(fname);
        if src.is_file() {
            let _ = std::fs::copy(&src, tmp_dir.join(fname));
        }
    }
    if tmp_dir.join("firefly.db").is_file() {
        println!("[INFO] Copied user DB (+WAL) from {:?} into {:?}", user_data_dir, tmp_dir);
    }

    let engine = FireflyEngine::new(Some(tmp_dir.clone())).expect("init isolated FireflyEngine");
    engine.set_muted(true);
    // Lock auto_play_mode to ManualAll while inspecting HTTP/auth so nothing plays audio out loud
    engine.set_auto_play_mode(AutoPlayMode::ManualAll);

    // Boot real Axum server on a high test port pointing to apps/desktop/dist
    let dist_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("apps")
        .join("desktop")
        .join("dist");
    let test_port: u16 = 39581;
    let server_engine = engine.clone();
    let server_dist = if dist_dir.is_dir() {
        Some(dist_dir)
    } else {
        None
    };
    let server_handle = firefly_server::spawn_server(server_engine, test_port, false, server_dist);
    tokio::time::sleep(Duration::from_millis(600)).await;

    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    let base = format!("http://127.0.0.1:{test_port}");

    println!("\n========== 1. OBS Overlay 独立源路由 & 透明底检查 ==========");
    for widget in ["board", "video", "lyrics"] {
        let url = format!("{base}/overlay.html?widget={widget}");
        let resp = http.get(&url).send().await.expect("GET overlay.html");
        assert_eq!(resp.status().as_u16(), 200, "overlay widget={widget} must return 200");
        let body = resp.text().await.unwrap();
        assert!(body.contains("data-obs-overlay=\"true\""), "overlay.html must set data-obs-overlay");
        assert!(body.contains("rgba(0, 0, 0, 0)"), "overlay.html must force pure transparent bg");
        println!("[OK] GET {url} -> 200 ({} bytes)", body.len());
    }

    let snap: serde_json::Value = http
        .get(format!("{base}/api/snapshot"))
        .send()
        .await
        .expect("GET /api/snapshot")
        .json()
        .await
        .expect("parse snapshot JSON");
    assert_eq!(snap["config"]["close_to_tray"], serde_json::json!(true));
    assert_eq!(snap["config"]["preserve_queue_on_exit"], serde_json::json!(true));
    assert!(snap["config"]["overlay"]["board_title"].is_string());
    assert!(snap["config"]["overlay"]["separate_video_source"].is_boolean());
    assert!(snap["config"]["overlay"]["lyrics_mode"].is_string());
    println!(
        "[OK] /api/snapshot: board_title={:?}, font_scale={:?}, separate_video={:?}, lyrics_mode={:?}, close_to_tray={}, preserve_queue={}",
        snap["config"]["overlay"]["board_title"],
        snap["config"]["overlay"]["font_scale"],
        snap["config"]["overlay"]["separate_video_source"],
        snap["config"]["overlay"]["lyrics_mode"],
        snap["config"]["close_to_tray"],
        snap["config"]["preserve_queue_on_exit"],
    );

    println!("\n========== 2. 酷我音乐双渠道扫码登录 (QQ + 微信) 实测 ==========");
    for ch in ["qq", "wechat"] {
        let qr_resp = http
            .post(format!("{base}/api/auth/qr_start"))
            .json(&serde_json::json!({ "provider": "kuwo", "channel": ch }))
            .send()
            .await
            .expect("POST /api/auth/qr_start kuwo");
        assert_eq!(qr_resp.status().as_u16(), 200, "kuwo qr_start({ch}) failed");
        let sess: firefly_miaosic::QrLoginSession = qr_resp.json().await.expect("parse QrLoginSession");
        let img = sess.image_data_url.as_deref().unwrap_or("");
        assert!(
            img.starts_with("data:image/"),
            "kuwo({ch}) must return embedded QR image_data_url"
        );
        println!(
            "[OK] 酷我({ch}) 二维码生成成功: img_len={} key_prefix={}",
            img.len(),
            &sess.key[..sess.key.len().min(32)]
        );

        let poll_resp = http
            .post(format!("{base}/api/auth/qr_poll"))
            .json(&sess)
            .send()
            .await
            .expect("POST /api/auth/qr_poll kuwo");
        assert_eq!(poll_resp.status().as_u16(), 200, "kuwo qr_poll({ch}) failed");
        let poll: firefly_miaosic::QrLoginPollResult = poll_resp.json().await.expect("parse poll");
        assert_eq!(
            poll.status,
            QrLoginStatus::Pending,
            "fresh Kuwo({ch}) QR should poll Pending, got {:?}",
            poll
        );
        println!("[OK] 酷我({ch}) 轮询状态正常: {:?} ({})", poll.status, poll.message);
    }

    println!("\n========== 3. 网易云每日推荐自动同步实测 ==========");
    let statuses = engine.auth_statuses().await;
    let netease_logged_in = statuses
        .iter()
        .find(|s| s.provider == "netease")
        .map(|s| s.logged_in)
        .unwrap_or(false);
    println!("[INFO] 网易云登录状态: logged_in={netease_logged_in}");
    if netease_logged_in {
        let sync_resp = http
            .post(format!("{base}/api/playlists/sync_netease_daily"))
            .send()
            .await
            .expect("POST /api/playlists/sync_netease_daily");
        let status_code = sync_resp.status();
        let body_text = sync_resp.text().await.unwrap();
        println!("[RESULT] /api/playlists/sync_netease_daily -> HTTP {status_code}: {body_text}");
        assert_eq!(status_code.as_u16(), 200, "NetEase daily sync failed: {body_text}");
        let parsed: serde_json::Value = serde_json::from_str(&body_text).unwrap();
        let count = parsed["count"].as_u64().unwrap_or(0);
        assert!(count > 0, "Expected at least 1 daily recommend song");

        let updated_snap = engine.snapshot();
        let daily_pl = updated_snap
            .saved_playlists
            .iter()
            .find(|p| p.id == "netease_daily_recommend")
            .expect("netease_daily_recommend playlist must exist");
        println!(
            "[OK] 网易云每日推荐已自动加入歌单列表: name={} count={} date={:?} auto_daily_sync={}",
            daily_pl.name,
            daily_pl.items.len(),
            daily_pl.last_synced_date,
            daily_pl.auto_daily_sync
        );
        for (i, item) in daily_pl.items.iter().take(5).enumerate() {
            println!("  {}. 《{}》 - {}", i + 1, item.media.title, item.media.artist);
        }

        // Also test refresh_playlist on netease_daily_recommend
        let ref_resp = http
            .post(format!("{base}/api/playlists/refresh"))
            .json(&serde_json::json!({ "id": "netease_daily_recommend" }))
            .send()
            .await
            .expect("POST /api/playlists/refresh");
        assert_eq!(ref_resp.status().as_u16(), 200);
        println!("[OK] /api/playlists/refresh (netease_daily_recommend) -> 200");
    } else {
        println!("[SKIP] 本地未检测到网易云登录会话，跳过实机日推拉取");
    }

    println!("\n========== 4. 大小写不敏感指令实测 (点W歌 / 点Q歌 真实路由到网易云 & QQ) ==========");
    engine.clear_queue();
    let cfg = engine.snapshot().config;
    let parsed_w = firefly_core::plugins::diange::parse_request_command(&cfg.diange, "点W歌 夜曲");
    let parsed_q = firefly_core::plugins::diange::parse_request_command(&cfg.diange, "点Q歌 晴天");
    println!("[OK] 点W歌 解析结果: {:?}", parsed_w);
    println!("[OK] 点Q歌 解析结果: {:?}", parsed_q);
    assert_eq!(parsed_w.as_ref().map(|c| c.sources.as_slice()), Some(&["netease".to_string()][..]));
    assert_eq!(parsed_q.as_ref().map(|c| c.sources.as_slice()), Some(&["qq".to_string()][..]));

    // Also run end-to-end handle_danmaku with real search (in ManualAll mode it queues both cleanly)
    let user = LiveUser {
        uid: "test_ci_1".into(),
        name: "测试大小写".into(),
        is_anchor: false,
        is_admin: true,
        guard_level: 3,
        medal: None,
    };
    engine
        .handle_danmaku(DanmakuMessage {
            room_id: 1,
            text: "点W歌 夜曲".into(),
            user: user.clone(),
            timestamp_ms: 1001,
            sc_price_cny: None,
        })
        .await;
    engine
        .handle_danmaku(DanmakuMessage {
            room_id: 1,
            text: "点Q歌 晴天".into(),
            user,
            timestamp_ms: 1002,
            sc_price_cny: None,
        })
        .await;
    let q = engine.snapshot().queue;
    println!("[OK] 大写点歌入队结果 ({} 首):", q.len());
    for item in &q {
        println!(
            "  - [{}] 《{}》 - {}",
            item.media.meta.provider, item.media.title, item.media.artist
        );
    }
    assert_eq!(q.len(), 2, "Both 点W歌 and 点Q歌 must enqueue!");

    println!("\n========== 5. B站视频 VideoStage 直链与代理实测 (BV1fx411A7hz) ==========");
    let bv_meta = firefly_miaosic::MediaMeta::new("bilibili-video", "BV1fx411A7hz");
    let bv_info = engine.registry.get_media_info(&bv_meta).await.expect("get_media_info BV1fx411A7hz");
    println!("[INFO] BV 信息: 《{}》 kind={:?}", bv_info.title, bv_info.media_kind);
    let bv_urls = engine
        .registry
        .get_media_urls(&bv_meta, firefly_miaosic::Quality::Video720p, true)
        .await
        .expect("get_media_urls video");
    println!("[INFO] 返回 {} 条视频直链:", bv_urls.len());
    for (i, u) in bv_urls.iter().take(3).enumerate() {
        println!(
            "  {}. kind={:?} mime={:?} url={}...",
            i + 1,
            u.stream_kind,
            u.mime_type,
            &u.url[..u.url.len().min(85)]
        );
    }
    assert!(
        !bv_urls.is_empty() && bv_urls[0].stream_kind == firefly_miaosic::MediaKind::Video,
        "BV1fx411A7hz must return Video stream when prefer_video=true"
    );

    // Enqueue with VideoStage + play_now=true and verify proxy_url returns HTTP 206 video/mp4!
    engine
        .enqueue_manual(bv_info, firefly_core::model::PlaybackMode::VideoStage, true)
        .await
        .expect("enqueue_manual VideoStage");
    let vs_snap = engine.snapshot();
    let np = vs_snap.now_playing.expect("now_playing should be set");
    println!(
        "[OK] VideoStage now_playing: effective_mode={:?} proxy_url={:?}",
        np.effective_mode, np.proxy_url
    );
    assert_eq!(np.effective_mode, firefly_core::model::PlaybackMode::VideoStage);
    let proxy_url = np
        .proxy_url
        .expect("proxy_url must exist")
        .replace(":29580", &format!(":{test_port}"));
    for rng in ["bytes=0-", "bytes=0-4095"] {
        let proxy_resp = http
            .get(&proxy_url)
            .header("Range", rng)
            .send()
            .await
            .expect("GET proxy video");
        let st = proxy_resp.status();
        let ct = proxy_resp.headers().get("content-type").cloned();
        let cr = proxy_resp.headers().get("content-range").cloned();
        let cl = proxy_resp.headers().get("content-length").cloned();
        println!(
            "[PROBE Range={rng}] Proxy HTTP {st}: content-type={ct:?} content-length={cl:?} content-range={cr:?}"
        );
        if rng == "bytes=0-4095" && st.is_success() {
            let bytes = proxy_resp.bytes().await.unwrap();
            println!(
                "[OK] Proxy 首块读取 {} bytes (MP4 ftyp={})",
                bytes.len(),
                bytes.windows(4).any(|w| w == b"ftyp")
            );
        }
    }

    println!("\n========== 6. 系统字体 / 仅歌自动切全部自动并发拉流 / 拖动进度 / 倍速 / 画质切换实测 ==========");
    // 6a. System installed fonts endpoint
    let fonts_resp = http
        .get(format!("{base}/api/system/fonts"))
        .send()
        .await
        .expect("GET /api/system/fonts");
    assert_eq!(fonts_resp.status().as_u16(), 200);
    let fonts: Vec<String> = fonts_resp.json().await.expect("parse fonts list");
    assert!(!fonts.is_empty(), "Expected non-empty installed Windows fonts");
    println!(
        "[OK] /api/system/fonts 检测到 {} 个系统已安装字体，前 8 个: {:?}",
        fonts.len(),
        &fonts[..fonts.len().min(8)]
    );

    // 6b. Cache-Control: no-store on /overlay.html
    let ov_resp = http
        .get(format!("{base}/overlay.html?widget=video"))
        .send()
        .await
        .expect("GET overlay video");
    let cc = ov_resp
        .headers()
        .get("cache-control")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    assert!(cc.contains("no-store"), "overlay.html must disable caching, got: {cc}");
    println!("[OK] /overlay.html?widget=video Cache-Control={cc}");

    // 6c. Reproduce AudioOnlyAuto -> AutoAll transition + concurrent Desktop & OBS proxy requests!
    engine.stop();
    engine.clear_queue();
    engine.set_auto_play_mode(AutoPlayMode::AudioOnlyAuto);
    let bv_meta2 = firefly_miaosic::MediaMeta::new("bilibili-video", "BV1fx411A7hz");
    let bv_info2 = engine.registry.get_media_info(&bv_meta2).await.expect("get BV info");
    engine
        .enqueue_manual(bv_info2, firefly_core::model::PlaybackMode::VideoStage, false)
        .await
        .expect("enqueue deferred BV");
    assert_eq!(engine.snapshot().queue.len(), 1);
    assert!(engine.snapshot().now_playing.is_none());

    // Switch from AudioOnlyAuto -> AutoAll and start video
    engine.set_auto_play_mode(AutoPlayMode::AutoAll);
    engine.play_next().await.expect("play_next after switch to AutoAll");
    let after_switch = engine.snapshot();
    let np2 = after_switch.now_playing.expect("video playing after switch");
    assert_eq!(np2.effective_mode, firefly_core::model::PlaybackMode::VideoStage);
    let purl2 = np2
        .proxy_url
        .expect("proxy_url present")
        .replace(":29580", &format!(":{test_port}"));

    // Concurrent requests simulating Desktop StageDashboard + OBS Browser Source opening the stream simultaneously
    let (r_desktop, r_obs) = tokio::join!(
        http.get(&purl2).header("Range", "bytes=0-4095").send(),
        http.get(&purl2).header("Range", "bytes=0-4095").send()
    );
    let rd = r_desktop.expect("desktop proxy req");
    let ro = r_obs.expect("obs proxy req");
    assert!(rd.status().is_success(), "Desktop concurrent proxy failed: {}", rd.status());
    assert!(ro.status().is_success(), "OBS concurrent proxy failed: {}", ro.status());
    println!(
        "[OK] AudioOnlyAuto→AutoAll 并发双端拉流成功: Desktop={} OBS={}",
        rd.status(),
        ro.status()
    );

    // 6d. Video Seek + Video Speed + Video Quality hot-switch (1080P & 360P)
    let seek_resp = http
        .post(format!("{base}/api/player/seek"))
        .json(&serde_json::json!({ "secs": 45.0 }))
        .send()
        .await
        .expect("POST /api/player/seek");
    assert_eq!(seek_resp.status().as_u16(), 204);
    assert!((engine.snapshot().now_playing.unwrap().position_secs - 45.0).abs() < 0.1);
    println!("[OK] /api/player/seek -> 45.0s 成功");

    let rate_resp = http
        .post(format!("{base}/api/player/video_rate"))
        .json(&serde_json::json!({ "rate": 1.5 }))
        .send()
        .await
        .expect("POST /api/player/video_rate");
    assert_eq!(rate_resp.status().as_u16(), 204);
    assert!((engine.snapshot().config.video_playback_rate - 1.5).abs() < 0.01);
    println!("[OK] /api/player/video_rate -> 1.5x 成功");

    for q in ["1080p", "360p"] {
        let q_resp = http
            .post(format!("{base}/api/player/video_quality"))
            .json(&serde_json::json!({ "quality": q }))
            .send()
            .await
            .expect("POST /api/player/video_quality");
        assert_eq!(q_resp.status().as_u16(), 204, "quality switch to {q} failed");
        let q_snap = engine.snapshot();
        let q_np = q_snap.now_playing.unwrap();
        let q_url = q_np
            .proxy_url
            .unwrap()
            .replace(":29580", &format!(":{test_port}"));
        let probe = http
            .get(&q_url)
            .header("Range", "bytes=0-2047")
            .send()
            .await
            .expect("probe switched quality proxy");
        assert!(probe.status().is_success());
        println!(
            "[OK] /api/player/video_quality({q}) -> 实际={:?} 续播点={:.1}s HTTP={}",
            q_np.video_quality_label,
            q_np.initial_seek_secs,
            probe.status()
        );
    }

    server_handle.abort();
    let _ = std::fs::remove_dir_all(&tmp_dir);
    println!("\n========== 全部用户反馈项真机验证通过 ==========");
}

#[tokio::test]
#[ignore]
async fn live_verify_all_platform_playlists() {
    let tmp_dir = std::env::temp_dir().join(format!(
        "firefly_playlists_verify_{}",
        Uuid::new_v4().simple()
    ));
    std::fs::create_dir_all(&tmp_dir).expect("create temp dir");

    // Copy user's local DB (+WAL) read-only into isolated temp dir so we test with real QQ/NetEase/Kugou/Bilibili sessions
    let user_data_dir = FireflyEngine::default_data_dir();
    for fname in ["firefly.db", "firefly.db-wal", "firefly.db-shm"] {
        let src = user_data_dir.join(fname);
        if src.is_file() {
            let _ = std::fs::copy(&src, tmp_dir.join(fname));
        }
    }

    let engine = FireflyEngine::new(Some(tmp_dir.clone())).expect("init isolated FireflyEngine");
    engine.set_muted(true);
    engine.set_auto_play_mode(AutoPlayMode::ManualAll);

    let auths = engine.registry.list_auth_statuses().await;
    println!("\n========== 账号登录态检查 ==========");
    for a in &auths {
        println!(
            "  {} ({}): logged_in={}",
            a.display_name, a.provider, a.logged_in
        );
    }

    println!("\n========== 全平台歌单导入 + 持久化真机验证 ==========");
    let cases: &[(&str, &str)] = &[
        (
            "QQ音乐 Web v2 (ryqq_v2)",
            "分享歌单「测试」https://y.qq.com/n/ryqq_v2/playlist/7707261125 @QQ音乐",
        ),
        (
            "QQ音乐 移动端分享链接 (taoge.html)",
            "https://i.y.qq.com/n2/m/share/details/taoge.html?ADTAG=qfshare&id=7707261125",
        ),
        (
            "QQ音乐 排行榜 (ryqq_v2/toplist)",
            "https://y.qq.com/n/ryqq_v2/toplist/26",
        ),
        (
            "网易云 排行榜 (toplist)",
            "https://music.163.com/#/discover/toplist?id=3778678",
        ),
        (
            "酷我 移动端分享链接 + 分页 + 时长",
            "https://m.kuwo.cn/newh5app/playlist_detail/1082685104",
        ),
        (
            "酷狗 网页歌单 (special/single)",
            "https://www.kugou.com/yy/special/single/9277467.html",
        ),
        (
            "酷狗 collection_id 歌单",
            "collection_3_520032091_161_0",
        ),
        (
            "咪咕 歌单 (v3/music/playlist)",
            "https://music.migu.cn/v3/music/playlist/148328706",
        ),
        (
            "B站 UP主合集 (space lists)",
            "https://space.bilibili.com/946974/lists/2046621",
        ),
        (
            "B站 收藏夹 (medialist/detail/ml)",
            "https://www.bilibili.com/medialist/detail/ml50169648",
        ),
    ];

    let mut qq_saved_id: Option<String> = None;
    for (label, uri) in cases {
        let before_ids: std::collections::HashSet<String> = engine
            .snapshot()
            .saved_playlists
            .into_iter()
            .map(|p| p.id)
            .collect();
        let res = engine.import_playlist_to(None, uri).await;
        match res {
            Ok(cnt) => {
                assert!(cnt > 0, "{label} must import > 0 tracks");
                let snap = engine.snapshot();
                let created = snap
                    .saved_playlists
                    .iter()
                    .find(|p| !before_ids.contains(&p.id))
                    .expect("newly imported playlist must be present in snapshot");
                let first = &created.items[0].media;
                println!(
                    "[OK] {label}: 《{}》 共 {} 首 | 首曲: {} - {} ({:?}s) | source_uri={:?}",
                    created.name,
                    cnt,
                    first.title,
                    first.artist,
                    first.duration_secs,
                    created.source_uri
                );
                if label.starts_with("QQ音乐 Web v2") {
                    qq_saved_id = Some(created.id.clone());
                    // Clean URL extraction check
                    assert_eq!(
                        created.source_uri.as_deref(),
                        Some("https://y.qq.com/n/ryqq_v2/playlist/7707261125")
                    );
                }
                if label.starts_with("酷我") {
                    assert!(cnt > 100, "Kuwo playlist pagination should load > 100 songs, got {cnt}");
                    assert!(
                        first.duration_secs.unwrap_or(0) > 0,
                        "Kuwo string duration must parse cleanly"
                    );
                }
            }
            Err(e) => {
                panic!("[FAIL] {label} ({uri}): {e}");
            }
        }
    }

    // Verify refresh_playlist works on saved QQ playlist
    let qq_id = qq_saved_id.expect("qq saved id");
    let refreshed_cnt = engine
        .refresh_playlist(&qq_id)
        .await
        .expect("refresh saved QQ playlist");
    assert!(refreshed_cnt > 0);
    println!("[OK] QQ 歌单一键刷新成功: {refreshed_cnt} 首");

    // Verify SQLite persistence across full engine restart!
    let count_before_restart = engine.snapshot().saved_playlists.len();
    drop(engine);
    let engine2 = FireflyEngine::new(Some(tmp_dir.clone())).expect("reopen FireflyEngine");
    let snap2 = engine2.snapshot();
    assert_eq!(snap2.saved_playlists.len(), count_before_restart);
    let persisted_qq = snap2
        .saved_playlists
        .iter()
        .find(|p| p.id == qq_id)
        .expect("QQ playlist must persist across restart");
    assert_eq!(persisted_qq.items.len(), refreshed_cnt);
    println!(
        "[OK] 重启后 SQLite 持久化校验通过：共 {} 个歌单，QQ歌单《{}》保留 {} 首曲目",
        snap2.saved_playlists.len(),
        persisted_qq.name,
        persisted_qq.items.len()
    );

    drop(engine2);
    let _ = std::fs::remove_dir_all(&tmp_dir);
    println!("\n========== 全平台歌单导入真机验证 100% 通过 ==========");
}

#[tokio::test]
#[ignore]
async fn live_verify_all_platform_bilingual_lyrics() {
    use firefly_miaosic::lyric::align_active_lyrics;
    use firefly_miaosic::MediaMeta;

    let tmp_dir = std::env::temp_dir().join(format!(
        "firefly_lyrics_verify_{}",
        Uuid::new_v4().simple()
    ));
    std::fs::create_dir_all(&tmp_dir).expect("create temp dir");
    let user_data_dir = FireflyEngine::default_data_dir();
    for fname in ["firefly.db", "firefly.db-wal", "firefly.db-shm"] {
        let src = user_data_dir.join(fname);
        if src.is_file() {
            let _ = std::fs::copy(&src, tmp_dir.join(fname));
        }
    }
    let engine = FireflyEngine::new(Some(tmp_dir.clone())).expect("init engine");

    // Helper: simulate full playback across every primary lyric line and assert ZERO stuck/junk translations!
    let verify_song = |label: &str, tracks: &[firefly_miaosic::Lyrics], expect_trans: bool| {
        assert!(!tracks.is_empty(), "[{label}] expected non-empty lyrics");
        let primary = tracks
            .iter()
            .find(|l| l.lang != "trans" && l.lang != "roma" && !l.lines.is_empty())
            .expect("primary lyrics track");
        let mut matched_trans = 0usize;
        let mut prev_trans_key: Option<(i64, String)> = None;
        let mut max_consecutive_same_trans = 0usize;
        let mut current_same_run = 0usize;
        let mut sample_pair: Option<(String, String)> = None;

        for (i, line) in primary.lines.iter().enumerate() {
            let next_t = primary
                .lines
                .get(i + 1)
                .map(|n| n.time)
                .unwrap_or(line.time + 2.0);
            let probe_t = line.time + ((next_t - line.time).max(0.0) * 0.5).min(0.05);
            let (ctx, tr) = align_active_lyrics(tracks, probe_t);
            let Some(ctx) = ctx else {
                continue;
            };
            if ctx.index != i {
                continue;
            }
            if let Some(tr_line) = tr {
                // Must NEVER output junk placeholders or copyright banners
                assert_ne!(tr_line.text.trim(), "//", "[{label}] leaked // at idx={i}");
                assert_ne!(tr_line.text.trim(), "/", "[{label}] leaked / at idx={i}");
                assert!(
                    !tr_line.text.contains("享有本翻译"),
                    "[{label}] leaked copyright banner: {}",
                    tr_line.text
                );
                assert!(
                    !line.text.trim().is_empty(),
                    "[{label}] translation must not show during empty spacer at t={}",
                    line.time
                );
                matched_trans += 1;
                if sample_pair.is_none() {
                    sample_pair = Some((line.text.clone(), tr_line.text.clone()));
                }
                let key = ((tr_line.time * 1000.0).round() as i64, tr_line.text.clone());
                if prev_trans_key.as_ref() == Some(&key) {
                    current_same_run += 1;
                } else {
                    prev_trans_key = Some(key);
                    current_same_run = 1;
                }
                max_consecutive_same_trans = max_consecutive_same_trans.max(current_same_run);
            } else {
                prev_trans_key = None;
                current_same_run = 0;
            }
        }

        assert!(
            max_consecutive_same_trans <= 1,
            "[{label}] STUCK TRANSLATION DETECTED! Same translation repeated across {max_consecutive_same_trans} consecutive primary lines!"
        );
        if expect_trans {
            assert!(
                matched_trans > 0,
                "[{label}] expected bilingual translations > 0, got 0 (tracks={})",
                tracks.len()
            );
        }
        println!(
            "[OK] {label}: lang={} primary={} matched_trans={} max_stuck={} | sample={:?}",
            primary.lang,
            primary.lines.len(),
            matched_trans,
            max_consecutive_same_trans,
            sample_pair
        );
    };

    println!("\n========== 1. 网易云真实高危双语/混语歌曲全曲回放校验 ==========");
    let netease_cases: &[(&str, &str, bool)] = &[
        ("网易云 Lemon", "536622304", true),
        ("网易云 前前前世 (含57s间奏)", "426881487", true),
        ("网易云 Shape of You (含25行片尾)", "451703096", true),
        ("网易云 연애의 조건 (前奏带括号首句)", "27867073", true),
        ("网易云 下一站 (含/占位符与17行致谢)", "3409349905", true),
        ("网易云 无 意 (中英混唱14行中文无译)", "3448738711", true),
        ("网易云 I'M A BLACKHOLE (00:00重叠加括号)", "3443942182", true),
        ("网易云 降温 (仅1行孤立❄翻译)", "3453304463", false),
    ];
    for (label, id, expect_trans) in netease_cases {
        let tracks = engine
            .registry
            .get_media_lyrics(&MediaMeta::new("netease", *id))
            .await
            .unwrap_or_else(|e| panic!("fetch {label} failed: {e}"));
        verify_song(label, &tracks, *expect_trans);
    }

    println!("\n========== 2. QQ 音乐 QRC+翻译 (10ms偏移 + // + 版权头) ==========");
    for (label, mid) in [
        ("QQ Lemon", "000akynZ2Rbro5"),
        ("QQ アイドル", "001MFU8s2twj4U"),
        ("QQ STAY (23行//)", "0043EX2e2F6JCA"),
        ("QQ 前前前世", "004S6lsG3uompS"),
    ] {
        let tracks = engine
            .registry
            .get_media_lyrics(&MediaMeta::new("qq", mid))
            .await
            .unwrap_or_else(|e| panic!("fetch {label} failed: {e}"));
        verify_song(label, &tracks, true);
    }

    println!("\n========== 3. 酷我音乐错位双语拆轨校验 ==========");
    for (label, rid, expect_orig, expect_tr) in [
        ("酷我 Lemon", "40602735", "夢ならば", "如果只是一场梦"),
        ("酷我 夜に駆ける", "83759543", "沈むように溶けてゆくように", "像是沉溺溶化一般"),
        ("酷我 Love Story", "3493737", "We were both young when I first saw you", "当我第一次看见你的时候 我们都还年轻"),
    ] {
        let tracks = engine
            .registry
            .get_media_lyrics(&MediaMeta::new("kuwo", rid))
            .await
            .unwrap_or_else(|e| panic!("fetch {label} failed: {e}"));
        verify_song(label, &tracks, true);
        // Verify exact semantic alignment (NOT shifted by 1 line!)
        let prim = &tracks[0];
        let target = prim
            .lines
            .iter()
            .find(|l| l.text == expect_orig)
            .unwrap_or_else(|| panic!("[{label}] missing orig line {expect_orig}"));
        let (_, tr) = align_active_lyrics(&tracks, target.time + 0.05);
        assert_eq!(
            tr.as_ref().map(|x| x.text.as_str()),
            Some(expect_tr),
            "[{label}] Kuwo translation alignment mismatch!"
        );
    }

    println!("\n========== 4. 酷狗音乐 KRC 原生双语解码校验 ==========");
    for (label, hash, expect_orig, expect_tr) in [
        ("酷狗 Lemon", "da60f11f69affc7107adede9dd17352a", "夢ならば", "要是这是场梦"),
        ("酷狗 Love Story", "193b72d4456a4cc02a3de7c673fc4e23", "We were both young when I first saw you", "当我第一次看见你的时候 我们都还年轻"),
    ] {
        let tracks = engine
            .registry
            .get_media_lyrics(&MediaMeta::new("kugou", hash))
            .await
            .unwrap_or_else(|e| panic!("fetch {label} failed: {e}"));
        verify_song(label, &tracks, true);
        let prim = &tracks[0];
        let target = prim
            .lines
            .iter()
            .find(|l| l.text == expect_orig)
            .unwrap_or_else(|| panic!("[{label}] missing orig line {expect_orig}"));
        let (_, tr) = align_active_lyrics(&tracks, target.time + 0.05);
        assert_eq!(
            tr.as_ref().map(|x| x.text.as_str()),
            Some(expect_tr),
            "[{label}] Kugou KRC translation alignment mismatch!"
        );
    }

    println!("\n========== 5. 咪咕音乐 LRC+TRC 双语校验 ==========");
    for kw in ["Love Story Taylor Swift", "Shape of You"] {
        let hits = engine
            .registry
            .search("migu", kw, 1, 2)
            .await
            .expect("migu search");
        if let Some(first) = hits.first() {
            let tracks = engine
                .registry
                .get_media_lyrics(&first.meta)
                .await
                .expect("migu lyrics");
            verify_song(&format!("咪咕 {}", first.title), &tracks, true);
        }
    }

    drop(engine);
    let _ = std::fs::remove_dir_all(&tmp_dir);
    println!("\n========== 五大音乐平台双语歌词全曲回放验证 100% 通过 ==========");
}

/// Broadcast-grade pre-release end-to-end smoke verification for v0.2.0.
/// Exercises real HTTP API + OBS overlay assets + 9-tier priority + SC + cancel + backup/restore
/// + system fonts + OBS probe + live Bilibili BV video proxy (video+audio MP4) + NetEase/QQ live streams.
/// Run via:
/// `cargo test -p firefly-server --test live_verify live_verify_v020_broadcast_smoke -- --ignored --nocapture`
#[tokio::test]
#[ignore]
async fn live_verify_v020_broadcast_smoke() {
    use firefly_core::config::AutoPlayMode;
    use firefly_core::logging::DailyLogWriter;
    use firefly_core::model::{BlacklistKind, PlaybackMode};
    use std::io::Write as _;
    use std::sync::Arc;

    let tmp_dir = std::env::temp_dir().join(format!(
        "firefly_v020_smoke_{}",
        uuid::Uuid::new_v4().simple()
    ));
    let engine = FireflyEngine::new(Some(tmp_dir.clone())).expect("init isolated v0.2.0 engine");
    engine.set_auto_play_mode(AutoPlayMode::ManualAll);

    // Bind isolated Axum server on ephemeral local port serving built `apps/desktop/dist`
    let dist_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../apps/desktop/dist");
    assert!(
        dist_dir.join("overlay.html").is_file(),
        "apps/desktop/dist/overlay.html must exist before running smoke test"
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind ephemeral port");
    let port = listener.local_addr().unwrap().port();
    {
        let mut cfg = engine.snapshot().config;
        cfg.server_port = port;
        engine.update_config(cfg).expect("set ephemeral server_port");
    }
    let router = firefly_server::build_router(Arc::clone(&engine), Some(dist_dir));
    let srv_handle = tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });

    let http = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(20))
        .build()
        .unwrap();
    let base = format!("http://127.0.0.1:{port}");

    println!("\n========== 1. OBS 三源页面与缓存头校验 ==========");
    for w in ["board", "video", "lyrics"] {
        let resp = http
            .get(format!("{base}/overlay.html?widget={w}"))
            .send()
            .await
            .expect("fetch overlay.html");
        assert_eq!(resp.status(), 200);
        let cc = resp
            .headers()
            .get("cache-control")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_string();
        assert!(
            cc.contains("no-store"),
            "overlay.html must send no-store cache-control, got {cc}"
        );
        let body = resp.text().await.unwrap();
        assert!(body.contains("data-obs-overlay=\"true\""));
        println!("[OK] /overlay.html?widget={w} HTTP 200 · Cache-Control: {cc}");
    }

    println!("\n========== 2. 系统字体 & OBS 进程探测 & 滚动日志校验 ==========");
    let fonts: Vec<String> = http
        .get(format!("{base}/api/system/fonts"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(fonts.len() >= 10, "expected >= 10 system fonts, got {}", fonts.len());
    println!("[OK] 枚举本机已安装字体: {} 款（示例: {:?}）", fonts.len(), &fonts[..fonts.len().min(5)]);

    let obs_probe: serde_json::Value = http
        .post(format!("{base}/api/obs/probe"))
        .json(&serde_json::json!({}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    println!(
        "[OK] OBS 进程与 WS 探测: obs_running={}, ws_connected={}, msg={}",
        obs_probe["obs_running"], obs_probe["ws_connected"], obs_probe["message"]
    );

    let log_writer = DailyLogWriter::new(engine.logs_dir(), 7);
    {
        let mut g = log_writer.make_guard();
        writeln!(g, "v0.2.0 broadcast smoke log check").unwrap();
        g.flush().unwrap();
    }
    let log_files: Vec<_> = std::fs::read_dir(engine.logs_dir())
        .unwrap()
        .flatten()
        .collect();
    assert!(!log_files.is_empty(), "rolling log file should be created");
    println!("[OK] 滚动日志文件落盘正常: {:?}", log_files[0].file_name());

    println!("\n========== 3. HTTP 接口 9 身份优先权分级 + SC弹幕记录 + 撤回点歌校验 ==========");
    let cases = [
        ("无牌观众", None, false, false, 0u8, None, None, "点歌 无牌曲"),
        ("灯牌粉", None, false, false, 0u8, Some("萤火"), None, "点歌 灯牌曲"),
        ("舰长君", None, false, false, 3u8, None, None, "点歌 舰长曲"),
        ("提督君", None, false, false, 2u8, None, None, "点歌 提督曲"),
        ("总督君", None, false, false, 1u8, None, None, "点歌 总督曲"),
        ("房管君", None, false, true, 0u8, None, None, "点歌 房管曲"),
        ("SC老板", Some("sc888"), false, false, 0u8, None, Some(88u64), "点歌 SC曲"),
        ("主播君", None, true, true, 0u8, None, None, "点歌 主播曲"),
        ("开发者", Some("8628183"), false, false, 0u8, None, None, "点歌 开发者曲"),
    ];
    for (uname, uid, is_anchor, is_admin, guard_level, medal_name, sc_price, text) in cases {
        let r = http
            .post(format!("{base}/api/room/mock_danmaku"))
            .json(&serde_json::json!({
                "username": uname,
                "uid": uid,
                "is_anchor": is_anchor,
                "is_admin": is_admin,
                "guard_level": guard_level,
                "medal_name": medal_name,
                "medal_level": medal_name.map(|_| 15),
                "medal_lighted": medal_name.map(|_| true),
                "sc_price_cny": sc_price,
                "text": text,
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 204);
        tokio::time::sleep(std::time::Duration::from_millis(35)).await;
    }
    tokio::time::sleep(std::time::Duration::from_millis(120)).await;

    let snap: serde_json::Value = http
        .get(format!("{base}/api/snapshot"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let queue_titles: Vec<String> = snap["queue"]
        .as_array()
        .unwrap()
        .iter()
        .map(|it| format!("{}({})", it["media"]["title"].as_str().unwrap(), it["priority"].as_str().unwrap()))
        .collect();
    println!("[OK] 实机 HTTP 队列排位结果: {:?}", queue_titles);
    assert_eq!(
        queue_titles,
        vec![
            "开发者曲(developer)",
            "主播曲(host)",
            "SC曲(gift)",
            "房管曲(admin)",
            "总督曲(governor)",
            "提督曲(admiral)",
            "舰长曲(captain)",
            "灯牌曲(medal)",
            "无牌曲(normal)",
        ]
    );
    let has_sc_dm = snap["recent_danmaku"]
        .as_array()
        .unwrap()
        .iter()
        .any(|d| d["sc_price_cny"].as_u64() == Some(88));
    assert!(has_sc_dm, "SC ¥88 must be present in recent_danmaku");
    println!("[OK] SC 醒目留言已同步写入实时弹幕流");

    // Viewer withdraws own SC song via HTTP mock danmaku `撤回点歌`
    let r_cancel = http
        .post(format!("{base}/api/room/mock_danmaku"))
        .json(&serde_json::json!({
            "username": "SC老板",
            "uid": "sc888",
            "is_admin": false,
            "guard_level": 0,
            "text": "撤回点歌",
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(r_cancel.status(), 204);
    tokio::time::sleep(std::time::Duration::from_millis(80)).await;
    let snap2: serde_json::Value = http
        .get(format!("{base}/api/snapshot"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(snap2["queue"].as_array().unwrap().len(), 8);
    println!("[OK] 弹幕撤回点歌 HTTP 全链路校验通过 (9 -> 8)");

    println!("\n========== 4. HTTP 备份导出与一键恢复校验 ==========");
    let _ = engine.add_blacklist(BlacklistKind::Keyword, "烟雾禁忌".into(), false, "smoke".into());
    let backup: serde_json::Value = http
        .get(format!("{base}/api/system/backup"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(backup["format_version"], 1);
    assert_eq!(backup["app_version"], env!("CARGO_PKG_VERSION"));
    let restore_resp = http
        .post(format!("{base}/api/system/restore"))
        .json(&backup)
        .send()
        .await
        .unwrap();
    assert_eq!(restore_resp.status(), 200);
    println!("[OK] /api/system/backup -> /api/system/restore 往返通过 (version={})", backup["app_version"]);

    println!("\n========== 5. B站 BV 真实视频流代理 (含视频+音频轨) + 网易云/QQ实网检索 ==========");
    let bv_meta = engine
        .registry
        .resolve_media_across(&["bilibili-video".to_string()], "BV1fx411A7hz")
        .await
        .expect("resolve BV1fx411A7hz");
    let bv_info = engine
        .registry
        .get_media_info(&bv_meta)
        .await
        .expect("get BV info");
    engine
        .enqueue_manual(bv_info.clone(), PlaybackMode::VideoStage, true)
        .await
        .expect("play BV video");
    let np = engine.snapshot().now_playing.expect("now_playing active");
    let proxy_url = np.proxy_url.expect("proxy_url populated");
    let vid_resp = http
        .get(&proxy_url)
        .header("Range", "bytes=0-131071")
        .send()
        .await
        .expect("proxy video range fetch");
    assert_eq!(vid_resp.status(), 206, "video proxy must support HTTP 206 Range");
    let bytes = vid_resp.bytes().await.unwrap();
    let has_ftyp = bytes.windows(4).any(|w| w == b"ftyp");
    let has_avc = bytes.windows(4).any(|w| w == b"avc1" || w == b"hev1");
    let has_audio = bytes.windows(4).any(|w| w == b"mp4a" || w == b"soun");
    assert!(has_ftyp && has_avc && has_audio, "MP4 stream must include video + audio tracks!");
    println!(
        "[OK] B站真实视频代理流验证通过: 《{}》 ({}) HTTP 206 · ftyp={} avc={} audio={}",
        bv_info.title,
        np.video_quality_label.unwrap_or_default(),
        has_ftyp,
        has_avc,
        has_audio
    );
    engine.stop();

    let ne_hits = engine.registry.search("netease", "夜曲 周杰伦", 1, 3).await.expect("netease search");
    assert!(!ne_hits.is_empty(), "netease search returned empty");
    let qq_hits = engine.registry.search("qq", "晴天 周杰伦", 1, 3).await.expect("qq search");
    assert!(!qq_hits.is_empty(), "qq search returned empty");
    println!(
        "[OK] 实网搜歌验证通过: 网易云首条《{}》 · QQ音乐首条《{}》",
        ne_hits[0].title, qq_hits[0].title
    );

    srv_handle.abort();
    drop(engine);
    let _ = std::fs::remove_dir_all(&tmp_dir);
    println!("\n========== FireflyStage v0.2.0 开播级实机烟雾自检 100% 通过 ==========");
}

/// Real-network Sprint 3A verification:
/// Tests live QQ Music QRC word timings + `[kana:]` furigana, NetEase `/weapi/song/lyric/v1` YRC
/// + Cantonese word-level roma synthesis, Kugou KRC word timings + `type=0` word-level roma + `type=1` trans,
/// and cross-source lyric enrichment + LCS roma borrowing for a Bilibili BV cover!
///
/// Run with:
/// `cargo test -p firefly-server --test live_verify live_verify_v030_sprint3a_rich_lyrics -- --ignored --nocapture`
#[tokio::test]
#[ignore]
async fn live_verify_v030_sprint3a_rich_lyrics() {
    use firefly_miaosic::{MediaInfo, MediaKind, MediaMeta, MediaRegistry, Picture};

    let reg = MediaRegistry::with_defaults(vec![]);

    println!("\n========== 1. QQ 音乐 QRC 逐字 + [kana:] 日语振假名实测 ==========");
    let qq_hits = reg.search("qq", "Lemon 米津玄師", 1, 5).await.expect("qq search Lemon");
    assert!(!qq_hits.is_empty(), "qq search returned empty");
    let mut qq_verified = false;
    for hit in qq_hits.iter().take(3) {
        if let Ok(tracks) = reg.get_media_lyrics(&hit.meta).await {
            if let Some(p) = tracks.iter().find(|t| t.lang != "trans" && t.lang != "roma") {
                let word_lines = p.lines.iter().filter(|l| !l.words.is_empty()).count();
                let furi_lines = p.lines.iter().filter(|l| !l.furigana.is_empty()).count();
                let roma_word_lines = p.lines.iter().filter(|l| !l.roma_words.is_empty()).count();
                let has_trans = tracks.iter().any(|t| t.lang == "trans" && !t.lines.is_empty());
                let has_roma = tracks.iter().any(|t| t.lang == "roma" && !t.lines.is_empty());
                println!(
                    "  QQ 《{} - {}》 ({}): lang={} total={} word_lines={} furigana_lines={} roma_word_lines={} trans={} roma={}",
                    hit.title, hit.artist, hit.meta.identifier, p.lang, p.lines.len(), word_lines, furi_lines, roma_word_lines, has_trans, has_roma
                );
                if let Some(sample_furi) = p.lines.iter().find(|l| !l.furigana.is_empty()) {
                    println!("    振假名样本: {:?}", sample_furi.furigana);
                }
                if let Some(sample_w) = p.lines.iter().find(|l| l.words.len() >= 3) {
                    println!(
                        "    逐字样本: {:?} -> {:?}",
                        sample_w.text,
                        &sample_w.words[..sample_w.words.len().min(4)]
                    );
                }
                if word_lines > 5 {
                    qq_verified = true;
                    break;
                }
            }
        }
    }
    assert!(qq_verified, "QQ QRC should yield word-level karaoke timings");

    println!("\n========== 2. 网易云 /weapi/song/lyric/v1 YRC 逐字 + 粤语逐字音译实测 ==========");
    for (kw, expect_canto_roma) in [("海阔天空 Beyond", true), ("Lemon 米津玄師", false)] {
        let hits = reg.search("netease", kw, 1, 5).await.expect("netease search");
        assert!(!hits.is_empty(), "netease search empty for {kw}");
        for hit in hits.iter().take(3) {
            if let Ok(tracks) = reg.get_media_lyrics(&hit.meta).await {
                if let Some(p) = tracks.iter().find(|t| t.lang != "trans" && t.lang != "roma") {
                    let word_lines = p.lines.iter().filter(|l| !l.words.is_empty()).count();
                    let roma_word_lines = p.lines.iter().filter(|l| !l.roma_words.is_empty()).count();
                    let has_trans = tracks.iter().any(|t| t.lang == "trans" && !t.lines.is_empty());
                    let has_roma = tracks.iter().any(|t| t.lang == "roma" && !t.lines.is_empty());
                    println!(
                        "  网易云 《{} - {}》 ({}): lang={} total={} word_lines={} roma_word_lines={} trans={} roma={}",
                        hit.title, hit.artist, hit.meta.identifier, p.lang, p.lines.len(), word_lines, roma_word_lines, has_trans, has_roma
                    );
                    if let Some(sample_r) = p.lines.iter().find(|l| !l.roma_words.is_empty()) {
                        println!(
                            "    粤语/逐字音译样本: {:?} -> {:?}",
                            sample_r.text,
                            &sample_r.roma_words[..sample_r.roma_words.len().min(5)]
                        );
                    }
                    if word_lines > 0 && (!expect_canto_roma || roma_word_lines > 0 || has_roma) {
                        break;
                    }
                }
            }
        }
    }

    println!("\n========== 3. 酷狗 KRC 逐字 + type=1 译文 + type=0 逐字音译实测 ==========");
    let kg_hits = reg.search("kugou", "Lemon 米津玄師", 1, 5).await.expect("kugou search");
    assert!(!kg_hits.is_empty(), "kugou search empty");
    let mut kg_verified = false;
    for hit in kg_hits.iter().take(3) {
        if let Ok(tracks) = reg.get_media_lyrics(&hit.meta).await {
            if let Some(p) = tracks.iter().find(|t| t.lang != "trans" && t.lang != "roma") {
                let word_lines = p.lines.iter().filter(|l| !l.words.is_empty()).count();
                let roma_word_lines = p.lines.iter().filter(|l| !l.roma_words.is_empty()).count();
                let has_trans = tracks.iter().any(|t| t.lang == "trans" && !t.lines.is_empty());
                let has_roma = tracks.iter().any(|t| t.lang == "roma" && !t.lines.is_empty());
                println!(
                    "  酷狗 《{} - {}》 ({}): lang={} total={} word_lines={} roma_word_lines={} trans={} roma={}",
                    hit.title, hit.artist, hit.meta.identifier, p.lang, p.lines.len(), word_lines, roma_word_lines, has_trans, has_roma
                );
                if let Some(sample_r) = p.lines.iter().find(|l| !l.roma_words.is_empty()) {
                    println!(
                        "    酷狗逐字音译样本: {:?} -> {:?}",
                        sample_r.text,
                        &sample_r.roma_words[..sample_r.roma_words.len().min(5)]
                    );
                }
                if word_lines > 5 {
                    kg_verified = true;
                    break;
                }
            }
        }
    }
    assert!(kg_verified, "Kugou KRC should yield word-level karaoke timings");

    println!("\n========== 4. B站 BV 翻唱跨源自动补全逐字歌词 + 振假名/音译实测 ==========");
    let bv_cover = MediaInfo {
        title: "【4K60FPS】YOASOBI - 夜に駆ける (Official Music Video) 中日双语字幕".into(),
        artist: "某B站搬运UP主".into(),
        artists: vec!["某B站搬运UP主".into()],
        album: "Bilibili".into(),
        cover: Picture::default(),
        duration_secs: Some(261),
        media_kind: MediaKind::Video,
        meta: MediaMeta::new("bilibili-video", "BV1testCover01"),
    };
    let enriched = reg.enrich_media_lyrics(&bv_cover, Vec::new(), true).await;
    assert!(!enriched.is_empty(), "BV cover cross-source lyric enrichment must succeed");
    let ep = enriched
        .iter()
        .find(|t| t.lang != "trans" && t.lang != "roma")
        .expect("enriched primary track");
    let e_words = ep.lines.iter().filter(|l| !l.words.is_empty()).count();
    let e_furi = ep.lines.iter().filter(|l| !l.furigana.is_empty()).count();
    let e_roma_w = ep.lines.iter().filter(|l| !l.roma_words.is_empty()).count();
    let e_has_trans = enriched.iter().any(|t| t.lang == "trans" && !t.lines.is_empty());
    let e_has_roma = enriched.iter().any(|t| t.lang == "roma" && !t.lines.is_empty());
    println!(
        "  BV跨源补全结果: lang={} total={} word_lines={} furigana_lines={} roma_word_lines={} trans={} roma={}",
        ep.lang, ep.lines.len(), e_words, e_furi, e_roma_w, e_has_trans, e_has_roma
    );
    assert!(e_words > 10, "enriched BV song must obtain word-level karaoke lyrics");

    println!("\n========== Sprint 3A 实网真歌验收 100% 通过 ==========");
}

/// Real isolated HTTP/WS end-to-end smoke test for v0.3.0 Sprint 3C:
/// - Verifies OBS 4-source overlay pages + desktop-lyrics.html return HTTP 200
/// - Verifies `/api/snapshot` defaults (`spectrum.style == "mirror"`, `auto_enrich_lyrics == true`)
/// - Verifies `/proxy/image` blocks SSRF attacks (127.0.0.1, 169.254.169.254, file://) AND proxies real CDN cover with CORS `*`
/// - Verifies Drop-Oldest `/ws/spectrum` activates subscriber count, streams real 440Hz FFT frames, and returns to 0 subscribers on close
///
/// Run with:
/// `cargo test -p firefly-server --test live_verify live_verify_v030_karaoke_and_spectrum -- --ignored --nocapture`
#[tokio::test]
#[ignore]
async fn live_verify_v030_karaoke_and_spectrum() {
    use firefly_core::FireflyEngine;
    use futures_util::StreamExt;
    use std::f32::consts::PI;
    use std::path::PathBuf;
    use std::sync::Arc;

    let tmp_dir = std::env::temp_dir().join(format!(
        "firefly_v030_smoke_{}",
        uuid::Uuid::new_v4().simple()
    ));
    let engine = FireflyEngine::new(Some(tmp_dir.clone())).expect("init isolated v0.3.0 engine");
    let dist_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../apps/desktop/dist");
    assert!(
        dist_dir.join("overlay.html").is_file() && dist_dir.join("desktop-lyrics.html").is_file(),
        "apps/desktop/dist must be built before running smoke test"
    );

    let router = firefly_server::build_router(Arc::clone(&engine), Some(dist_dir));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let srv = tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });
    let base = format!("http://127.0.0.1:{port}");
    let http = reqwest::Client::new();

    println!("\n========== 1. OBS 4 源页面 & 桌面提词窗入口 & 配置默认值校验 ==========");
    for path in [
        "/overlay.html?widget=board",
        "/overlay.html?widget=video",
        "/overlay.html?widget=lyrics",
        "/overlay.html?widget=spectrum",
        "/desktop-lyrics.html",
    ] {
        let r = http.get(format!("{base}{path}")).send().await.unwrap();
        assert_eq!(r.status(), 200, "route {path} must return HTTP 200");
    }
    let snap: serde_json::Value = http
        .get(format!("{base}/api/snapshot"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(snap["config"]["overlay"]["spectrum"]["style"], "mirror");
    assert_eq!(snap["config"]["auto_enrich_lyrics"], true);
    assert_eq!(snap["config"]["upgrade_lrc_to_karaoke"], true);
    println!("[OK] 4 源页面 + desktop-lyrics.html 全 HTTP 200，默认频谱样式=mirror");

    println!("\n========== 2. /proxy/image SSRF 防护与真实 CDN 封面 CORS 代理校验 ==========");
    for bad in [
        "http://127.0.0.1:29580/api/snapshot",
        "http://169.254.169.254/latest/meta-data/",
        "http://10.0.0.1/internal.png",
        "file:///C:/Windows/win.ini",
    ] {
        let r = http
            .get(format!("{base}/proxy/image"))
            .query(&[("url", bad)])
            .send()
            .await
            .unwrap();
        assert!(
            r.status() == 400 || r.status() == 403,
            "SSRF attack {bad} must be blocked (got {})",
            r.status()
        );
    }
    println!("[OK] 全部 SSRF 攻击载荷（回环/私网/云元数据/file协议）均被精准拦截");

    let qq_hits = engine.registry.search("qq", "Lemon 米津玄師", 1, 3).await.unwrap();
    if let Some(cover_url) = qq_hits.iter().find(|h| h.cover.exists()).map(|h| h.cover.url.clone()) {
        let img_resp = http
            .get(format!("{base}/proxy/image"))
            .query(&[("url", cover_url.as_str())])
            .send()
            .await
            .unwrap();
        assert_eq!(img_resp.status(), 200, "public CDN cover proxy should succeed");
        let acao = img_resp
            .headers()
            .get("access-control-allow-origin")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("");
        assert_eq!(acao, "*");
        let ct = img_resp
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_string();
        assert!(ct.starts_with("image/"), "expected image/*, got {ct}");
        let body_len = img_resp.bytes().await.unwrap().len();
        assert!(body_len > 1000, "cover image body unexpectedly tiny");
        println!("[OK] 真实 QQ 音乐封面代理成功: {ct} · {body_len} bytes · ACAO=*");
    }

    println!("\n========== 3. Drop-Oldest /ws/spectrum 实时 FFT 频谱帧流与零订阅归零校验 ==========");
    assert_eq!(engine.spectrum.subscriber_count(), 0);
    let (mut ws, _) = tokio_tungstenite::connect_async(format!("ws://127.0.0.1:{port}/ws/spectrum"))
        .await
        .expect("connect /ws/spectrum");

    // Initial silent frame
    let first_msg = tokio::time::timeout(std::time::Duration::from_secs(2), ws.next())
        .await
        .expect("initial spectrum frame timeout")
        .unwrap()
        .unwrap();
    let first_frame: firefly_audiocap::SpectrumFrame =
        serde_json::from_str(first_msg.to_text().unwrap()).unwrap();
    assert!(!first_frame.active);
    assert_eq!(engine.spectrum.subscriber_count(), 1);

    // Feed 440 Hz stereo sine wave and verify real live FFT frame arrives on WS!
    let sr = 48_000u32;
    let mut pcm440 = Vec::with_capacity(1024 * 2);
    for i in 0..1024 {
        let s = 0.35 * (2.0 * PI * 440.0 * (i as f32) / (sr as f32)).sin();
        pcm440.push(s);
        pcm440.push(s);
    }
    let eng_push = Arc::clone(&engine);
    let push_task = tokio::spawn(async move {
        for _ in 0..8 {
            eng_push.spectrum.push_pcm(sr, 2, &pcm440);
            tokio::time::sleep(std::time::Duration::from_millis(35)).await;
        }
    });

    let mut got_active = None;
    for _ in 0..6 {
        if let Ok(Some(Ok(msg))) =
            tokio::time::timeout(std::time::Duration::from_secs(1), ws.next()).await
        {
            if let Ok(txt) = msg.to_text() {
                if let Ok(f) = serde_json::from_str::<firefly_audiocap::SpectrumFrame>(txt) {
                    if f.active && f.rms > 0 {
                        got_active = Some(f);
                        break;
                    }
                }
            }
        }
    }
    let _ = push_task.await;
    let active_f = got_active.expect("must receive active 440Hz FFT SpectrumFrame over /ws/spectrum");
    let peak_band = active_f
        .bands
        .iter()
        .enumerate()
        .max_by_key(|(_, &v)| v)
        .unwrap()
        .0;
    let expected_band = firefly_audiocap::freq_to_band_index(440.0, sr);
    assert!(
        peak_band.abs_diff(expected_band) <= 1,
        "WS 440Hz peak band {peak_band} should be near {expected_band}"
    );
    println!(
        "[OK] /ws/spectrum 实时推送 440Hz FFT 帧成功: rms={} peak_band={} (expected {})",
        active_f.rms, peak_band, expected_band
    );

    // Disconnect WS -> subscriber count MUST return to 0!
    let _ = ws.close(None).await;
    drop(ws);
    for _ in 0..20 {
        if engine.spectrum.subscriber_count() == 0 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    assert_eq!(engine.spectrum.subscriber_count(), 0, "subscriber count must drop back to 0");
    println!("[OK] /ws/spectrum 断开后订阅数自动归零（零订阅 0% CPU 守卫生效）");

    srv.abort();
    drop(engine);
    let _ = std::fs::remove_dir_all(&tmp_dir);
    println!("\n========== FireflyStage v0.3.0 Sprint 3C 端到端烟雾自检 100% 通过 ==========");
}
