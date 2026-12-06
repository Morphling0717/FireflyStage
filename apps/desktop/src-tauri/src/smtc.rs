//! Windows SMTC (System Media Transport Controls) & cross-platform OS media key integration.
//! Powers keyboard Play/Pause/Next/Stop multimedia keys and the Windows volume flyout HUD.

use firefly_core::event::EngineEvent;
use firefly_core::model::{NowPlaying, PlayerStatus};
use firefly_core::FireflyEngine;
use parking_lot::Mutex;
use souvlaki::{MediaControlEvent, MediaControls, MediaMetadata, MediaPlayback, MediaPosition, PlatformConfig};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub struct SmtcController {
    controls: Mutex<MediaControls>,
    last_track_id: Mutex<Option<String>>,
    last_progress_push: Mutex<Instant>,
}

// `souvlaki::MediaControls` interacts with WinRT agile SMTC / D-Bus / MPRIS / NowPlaying
// and is synchronized through an internal `Mutex` here.
unsafe impl Send for SmtcController {}
unsafe impl Sync for SmtcController {}

impl SmtcController {
    pub fn init(
        engine: Arc<FireflyEngine>,
        #[allow(unused_variables)] hwnd_raw: Option<*mut std::ffi::c_void>,
    ) -> Option<Arc<Self>> {
        #[cfg(target_os = "windows")]
        let hwnd = hwnd_raw;
        #[cfg(not(target_os = "windows"))]
        let hwnd = None;

        let config = PlatformConfig {
            dbus_name: "firefly_stage",
            display_name: "萤幕 FireflyStage",
            hwnd,
        };

        let mut controls = match MediaControls::new(config) {
            Ok(c) => c,
            Err(err) => {
                tracing::warn!(?err, "Failed to initialize OS SMTC / MediaControls");
                return None;
            }
        };

        let eng_for_cb = Arc::clone(&engine);
        if let Err(err) = controls.attach(move |ev: MediaControlEvent| {
            if !eng_for_cb.snapshot().config.smtc_enabled {
                return;
            }
            match ev {
                MediaControlEvent::Play => {
                    let st = eng_for_cb.snapshot().status;
                    if matches!(st, PlayerStatus::Idle | PlayerStatus::Error) {
                        let e = Arc::clone(&eng_for_cb);
                        tauri::async_runtime::spawn(async move {
                            let _ = e.play_next().await;
                        });
                    } else {
                        eng_for_cb.resume();
                    }
                }
                MediaControlEvent::Pause => eng_for_cb.pause(),
                MediaControlEvent::Toggle => {
                    let st = eng_for_cb.snapshot().status;
                    if matches!(st, PlayerStatus::Idle | PlayerStatus::Error) {
                        let e = Arc::clone(&eng_for_cb);
                        tauri::async_runtime::spawn(async move {
                            let _ = e.play_next().await;
                        });
                    } else {
                        eng_for_cb.toggle_pause();
                    }
                }
                MediaControlEvent::Next => {
                    let e = Arc::clone(&eng_for_cb);
                    tauri::async_runtime::spawn(async move {
                        let _ = e.play_next().await;
                    });
                }
                MediaControlEvent::Stop => eng_for_cb.stop(),
                MediaControlEvent::SetPosition(MediaPosition(dur)) => {
                    eng_for_cb.seek(dur.as_secs_f64());
                }
                MediaControlEvent::SetVolume(vol) => {
                    eng_for_cb.set_volume(vol as f32);
                }
                _ => {}
            }
        }) {
            tracing::warn!(?err, "Failed to attach SMTC media key handler");
            return None;
        }

        let ctrl = Arc::new(Self {
            controls: Mutex::new(controls),
            last_track_id: Mutex::new(None),
            last_progress_push: Mutex::new(Instant::now() - Duration::from_secs(10)),
        });

        // Push initial state & subscribe to EngineEvent updates
        let snap = engine.snapshot();
        ctrl.sync_state(snap.config.smtc_enabled, snap.status, snap.now_playing.as_ref(), true);

        let ctrl_for_loop = Arc::clone(&ctrl);
        let eng_for_loop = Arc::clone(&engine);
        let mut rx = engine.events.subscribe();
        tauri::async_runtime::spawn(async move {
            loop {
                match rx.recv().await {
                    Ok(EngineEvent::Snapshot(s)) => {
                        ctrl_for_loop.sync_state(
                            s.config.smtc_enabled,
                            s.status,
                            s.now_playing.as_ref(),
                            false,
                        );
                    }
                    Ok(EngineEvent::StatusChanged(status)) => {
                        let s = eng_for_loop.snapshot();
                        ctrl_for_loop.sync_state(
                            s.config.smtc_enabled,
                            status,
                            s.now_playing.as_ref(),
                            false,
                        );
                    }
                    Ok(EngineEvent::NowPlayingChanged(np)) => {
                        let s = eng_for_loop.snapshot();
                        ctrl_for_loop.sync_state(s.config.smtc_enabled, s.status, np.as_ref(), true);
                    }
                    Ok(EngineEvent::VideoSeek { position_secs, .. }) => {
                        let s = eng_for_loop.snapshot();
                        if s.config.smtc_enabled {
                            *ctrl_for_loop.last_progress_push.lock() = Instant::now();
                            ctrl_for_loop.push_playback_only(s.status, position_secs);
                        }
                    }
                    Ok(EngineEvent::ProgressTick { position_secs, .. }) => {
                        let should_push = {
                            let mut last = ctrl_for_loop.last_progress_push.lock();
                            if last.elapsed() >= Duration::from_millis(1500) {
                                *last = Instant::now();
                                true
                            } else {
                                false
                            }
                        };
                        if should_push {
                            let s = eng_for_loop.snapshot();
                            if s.config.smtc_enabled {
                                ctrl_for_loop.push_playback_only(s.status, position_secs);
                            }
                        }
                    }
                    Ok(EngineEvent::ConfigUpdated(cfg)) => {
                        let s = eng_for_loop.snapshot();
                        ctrl_for_loop.sync_state(
                            cfg.smtc_enabled,
                            s.status,
                            s.now_playing.as_ref(),
                            true,
                        );
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                        let s = eng_for_loop.snapshot();
                        ctrl_for_loop.sync_state(
                            s.config.smtc_enabled,
                            s.status,
                            s.now_playing.as_ref(),
                            false,
                        );
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                    _ => {}
                }
            }
        });

        tracing::info!("Windows SMTC / OS MediaControls initialized");
        Some(ctrl)
    }

    fn push_playback_only(&self, status: PlayerStatus, position_secs: f64) {
        let pos = Some(MediaPosition(Duration::from_secs_f64(position_secs.max(0.0))));
        let playback = match status {
            PlayerStatus::Playing | PlayerStatus::Loading => MediaPlayback::Playing { progress: pos },
            PlayerStatus::Paused => MediaPlayback::Paused { progress: pos },
            PlayerStatus::Idle | PlayerStatus::Error => MediaPlayback::Stopped,
        };
        let mut ctrl = self.controls.lock();
        let _ = ctrl.set_playback(playback);
    }

    fn sync_state(
        &self,
        enabled: bool,
        status: PlayerStatus,
        now_playing: Option<&NowPlaying>,
        force_meta: bool,
    ) {
        let mut ctrl = self.controls.lock();
        if !enabled {
            *self.last_track_id.lock() = None;
            let _ = ctrl.set_metadata(MediaMetadata::default());
            let _ = ctrl.set_playback(MediaPlayback::Stopped);
            return;
        }

        if let Some(np) = now_playing {
            let track_changed = {
                let mut prev = self.last_track_id.lock();
                if prev.as_deref() != Some(np.item.id.as_str()) {
                    *prev = Some(np.item.id.clone());
                    true
                } else {
                    false
                }
            };

            if track_changed || force_meta {
                let dur = if np.duration_secs > 0.0 {
                    Some(Duration::from_secs_f64(np.duration_secs))
                } else {
                    None
                };
                let cover = if np.item.media.cover.exists() {
                    Some(np.item.media.cover.url.as_str())
                } else {
                    None
                };
                let artist_line = if np.item.media.artist.is_empty() {
                    format!("点播：{}", np.item.requester.name)
                } else {
                    format!("{} · 点播：{}", np.item.media.artist, np.item.requester.name)
                };
                let album = if np.item.media.album.is_empty() {
                    "萤幕 FireflyStage"
                } else {
                    np.item.media.album.as_str()
                };
                let _ = ctrl.set_metadata(MediaMetadata {
                    title: Some(np.item.media.title.as_str()),
                    artist: Some(artist_line.as_str()),
                    album: Some(album),
                    cover_url: cover,
                    duration: dur,
                });
            }

            let pos = Some(MediaPosition(Duration::from_secs_f64(
                np.position_secs.max(0.0),
            )));
            let playback = match status {
                PlayerStatus::Playing | PlayerStatus::Loading => {
                    MediaPlayback::Playing { progress: pos }
                }
                PlayerStatus::Paused => MediaPlayback::Paused { progress: pos },
                PlayerStatus::Idle | PlayerStatus::Error => MediaPlayback::Stopped,
            };
            let _ = ctrl.set_playback(playback);
        } else {
            *self.last_track_id.lock() = None;
            let _ = ctrl.set_playback(MediaPlayback::Stopped);
        }
    }
}
