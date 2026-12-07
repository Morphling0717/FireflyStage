//! Symmetric multi-source stage router (`StageRouter`) & unified external audio ducking state machine.
//!
//! Routing rules:
//! - **Prior group (`WeSing`)**: immediately preempts OBS stage output when `Playing`, triggers
//!   smooth fade-pause of internal BGM if `auto_pause_internal_on_prior` is enabled, enters a
//!   configurable `Holding` grace countdown (`0..=60s`, default `15s`) on pause so brief breaks or
//!   song switches never flicker OBS, and suppresses stale paused Normal sources on release to
//!   prevent "ghost revival".
//! - **Normal group (`Internal` + `GSMTC` external players)**: last-to-play (`last_active_at_ms`)
//!   wins seamlessly; when `auto_pause_internal_on_gsmtc` is enabled, external players also
//!   smoothly fade-pause internal BGM and fade-resume it after `gsmtc_resume_grace_secs` (default
//!   `3s`) once external playback pauses/finishes (preventing brief track-switch blips).

use crate::config::CaptureRouterConfig;
use crate::model::{
    CaptureOverview, NowPlaying, PlayerStatus, StageOutputView, StageRoutingState, StageSourceKind,
};
use firefly_capture::{
    fnv1a_64, CapturePhase, CaptureSourceKind, CaptureSourceStatus, CapturedMediaFrame,
};
use firefly_miaosic::{align_active_lyrics_rich, Lyrics};
use std::collections::HashMap;

pub const INTERNAL_SOURCE_ID: &str = "internal";
pub const INTERNAL_SOURCE_LABEL: &str = "萤幕点歌台";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DuckAction {
    None,
    PauseInternal { by_label: String, is_prior: bool },
    ResumeInternal { by_label: String, is_prior: bool },
}

#[derive(Debug, Clone)]
pub struct SourceTrackData {
    pub source: StageSourceKind,
    pub source_id: String,
    pub source_label: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub cover_url: String,
    pub requester_name: Option<String>,
    pub duration_secs: f64,
    pub position_secs: f64,
    pub position_at_ms: i64,
    pub playback_rate: f32,
    pub lyrics: Vec<Lyrics>,
    pub audio_pid: Option<u32>,
    pub track_key: String,
}

#[derive(Debug, Clone)]
struct RouterSlot {
    source: StageSourceKind,
    phase: CapturePhase,
    last_active_at_ms: i64,
    suppressed_until_playing: bool,
    data: Option<SourceTrackData>,
}

impl RouterSlot {
    fn new(source: StageSourceKind) -> Self {
        Self {
            source,
            phase: CapturePhase::Idle,
            last_active_at_ms: 0,
            suppressed_until_playing: false,
            data: None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct RouterDecision {
    pub auto_view: Option<StageOutputView>,
    pub wesing_view: Option<StageOutputView>,
    pub capture: CaptureOverview,
    pub active_source: StageSourceKind,
    pub desired_external_audio_pid: Option<u32>,
    pub duck_action: DuckAction,
    /// True when the selected source/track/routing state changed meaningfully (deduped via FNV-1a).
    pub view_changed: bool,
}

pub struct StageRouter {
    slots: HashMap<String, RouterSlot>,
    collector_statuses: HashMap<String, CaptureSourceStatus>,
    prior_was_active: bool,
    prior_holding_until_ms: Option<i64>,
    internal_ducked_by_prior: bool,
    manual_override_while_prior: bool,
    internal_ducked_by_gsmtc: bool,
    manual_override_while_gsmtc: bool,
    gsmtc_ducked_label: Option<String>,
    gsmtc_resume_at_ms: Option<i64>,
    last_emitted_fingerprint: u64,
}

impl Default for StageRouter {
    fn default() -> Self {
        Self::new()
    }
}

impl StageRouter {
    pub fn new() -> Self {
        let mut slots = HashMap::new();
        slots.insert(
            INTERNAL_SOURCE_ID.to_string(),
            RouterSlot::new(StageSourceKind::Internal),
        );
        Self {
            slots,
            collector_statuses: HashMap::new(),
            prior_was_active: false,
            prior_holding_until_ms: None,
            internal_ducked_by_prior: false,
            manual_override_while_prior: false,
            internal_ducked_by_gsmtc: false,
            manual_override_while_gsmtc: false,
            gsmtc_ducked_label: None,
            gsmtc_resume_at_ms: None,
            last_emitted_fingerprint: 0,
        }
    }

    pub fn update_collector_status(&mut self, status: CaptureSourceStatus) {
        self.collector_statuses.insert(status.id.clone(), status);
    }

    /// Clear ducking & suppression state when the host manually controls internal playback
    /// (Play, Pause, Next, Stop, PlayQueueItem, PlayPlaylistItem, etc.).
    pub fn notify_manual_internal_action(&mut self) {
        let wesing_actively_playing = self
            .slots
            .get("wesing")
            .is_some_and(|s| s.phase == CapturePhase::Playing);
        if wesing_actively_playing {
            // Host explicitly started internal playback while WeSing is live -> override ducking
            self.manual_override_while_prior = true;
        } else if self.prior_was_active {
            // WeSing is only in Holding/Paused -> release Holding immediately so OBS switches
            // cleanly to the manually resumed internal BGM instead of freezing for up to 60s!
            self.prior_was_active = false;
            self.prior_holding_until_ms = None;
            self.manual_override_while_prior = false;
        }
        if self.any_gsmtc_playing_raw() {
            self.manual_override_while_gsmtc = true;
        }
        self.internal_ducked_by_prior = false;
        self.internal_ducked_by_gsmtc = false;
        self.gsmtc_ducked_label = None;
        self.gsmtc_resume_at_ms = None;
        if let Some(slot) = self.slots.get_mut(INTERNAL_SOURCE_ID) {
            slot.suppressed_until_playing = false;
        }
    }

    fn any_gsmtc_playing_raw(&self) -> bool {
        self.slots
            .values()
            .any(|s| s.source == StageSourceKind::Gsmtc && s.phase == CapturePhase::Playing && s.data.is_some())
    }

    /// True when an external source (Prior WeSing or GSMTC player) currently owns audio ducking,
    /// so viewer danmaku song requests & error auto-recovery should queue cleanly instead of
    /// blasting internal audio over the singer / external player!
    pub fn is_external_ducking_active(&self, cfg: &CaptureRouterConfig) -> bool {
        if !cfg.enabled {
            return false;
        }
        let wesing_playing = self
            .slots
            .get("wesing")
            .is_some_and(|s| s.phase == CapturePhase::Playing);
        let prior_blocks = cfg.wesing_enabled
            && cfg.auto_pause_internal_on_prior
            && !self.manual_override_while_prior
            && (self.prior_was_active || wesing_playing);
        let gsmtc_blocks = cfg.gsmtc_enabled
            && cfg.auto_pause_internal_on_gsmtc
            && !self.manual_override_while_gsmtc
            && (self.internal_ducked_by_gsmtc || self.any_gsmtc_playing_raw());
        prior_blocks || gsmtc_blocks
    }

    /// True when Windows SMTC should yield media keys & focus to an active external player
    /// (preventing FireflyStage's own SMTC from stealing focus or un-ducking BGM via media keys).
    pub fn is_external_stage_active_or_ducked(&self, cfg: &CaptureRouterConfig) -> bool {
        if !cfg.enabled {
            return false;
        }
        let wesing_active = cfg.wesing_enabled
            && (self.prior_was_active
                || self
                    .slots
                    .get("wesing")
                    .is_some_and(|s| s.phase == CapturePhase::Playing));
        let gsmtc_active = cfg.gsmtc_enabled
            && (self.internal_ducked_by_gsmtc || self.any_gsmtc_playing_raw());
        self.internal_ducked_by_prior || wesing_active || gsmtc_active
    }

    /// Update the stored deduplication fingerprint after external side-effects (e.g. WASAPI helper
    /// start/stop or ducking re-evaluation) so the next tick doesn't emit a redundant WS event.
    pub fn sync_emitted_fingerprint(
        &mut self,
        auto_view: &Option<StageOutputView>,
        wesing_view: &Option<StageOutputView>,
        capture: &CaptureOverview,
    ) {
        self.last_emitted_fingerprint =
            compute_router_fingerprint(auto_view, wesing_view, capture);
    }

    /// Synchronize the `Internal` FireflyStage playback slot.
    pub fn update_internal(
        &mut self,
        status: PlayerStatus,
        now_playing: Option<&NowPlaying>,
        live_pos_secs: f64,
        playback_rate: f32,
        now_ms: i64,
    ) {
        let phase = match status {
            PlayerStatus::Playing => CapturePhase::Playing,
            PlayerStatus::Paused => CapturePhase::Paused,
            PlayerStatus::Loading => CapturePhase::Loading,
            PlayerStatus::Idle | PlayerStatus::Error => CapturePhase::Idle,
        };

        let slot = self
            .slots
            .entry(INTERNAL_SOURCE_ID.to_string())
            .or_insert_with(|| RouterSlot::new(StageSourceKind::Internal));

        let prev_phase = slot.phase;
        let prev_key = slot.data.as_ref().map(|d| d.track_key.clone());

        if let Some(np) = now_playing {
            let track_key = compute_track_key(
                INTERNAL_SOURCE_ID,
                &np.item.media.title,
                &np.item.media.artist,
                &np.item.id,
            );
            let track_changed = prev_key.as_deref() != Some(track_key.as_str());
            if phase == CapturePhase::Playing
                && (prev_phase != CapturePhase::Playing || track_changed)
            {
                slot.last_active_at_ms = now_ms;
                slot.suppressed_until_playing = false;
            }
            slot.phase = phase;
            slot.data = Some(SourceTrackData {
                source: StageSourceKind::Internal,
                source_id: INTERNAL_SOURCE_ID.to_string(),
                source_label: INTERNAL_SOURCE_LABEL.to_string(),
                title: np.item.media.title.clone(),
                artist: np.item.media.artist.clone(),
                album: np.item.media.album.clone(),
                cover_url: np.item.media.cover.url.clone(),
                requester_name: Some(np.item.requester.name.clone()),
                duration_secs: sanitize_non_neg(np.duration_secs),
                position_secs: sanitize_non_neg(live_pos_secs),
                position_at_ms: now_ms,
                playback_rate: if playback_rate.is_finite() && playback_rate > 0.0 {
                    playback_rate
                } else {
                    1.0
                },
                lyrics: np.lyrics.clone(),
                audio_pid: None,
                track_key,
            });
        } else {
            slot.phase = CapturePhase::Idle;
            slot.data = None;
            slot.suppressed_until_playing = false;
        }
    }

    /// Ingest a live frame from an external collector (`WeSing` or `GSMTC`).
    /// Returns `Some((source_id, track_key))` when a brand-new external track was observed
    /// (so `FireflyEngine` can trigger async cover/lyric enrichment once per song).
    pub fn update_external(
        &mut self,
        frame: &CapturedMediaFrame,
        resolved_cover_url: Option<String>,
        now_ms: i64,
    ) -> Option<(String, String)> {
        let source_kind = match frame.source_kind {
            CaptureSourceKind::WeSing => StageSourceKind::WeSing,
            CaptureSourceKind::Gsmtc => StageSourceKind::Gsmtc,
        };
        let slot = self
            .slots
            .entry(frame.source_id.clone())
            .or_insert_with(|| RouterSlot::new(source_kind));
        slot.source = source_kind;

        if frame.phase == CapturePhase::Idle {
            slot.phase = CapturePhase::Idle;
            slot.data = None;
            slot.suppressed_until_playing = false;
            return None;
        }

        // For WeSing, stabilize `track_key` on `song_mid` whenever present so late-arriving
        // `artist` metadata doesn't churn `track_key` and trigger duplicate cover lookups or flicker!
        let track_key = if source_kind == StageSourceKind::WeSing {
            if let Some(mid) = frame.song_mid.as_deref().filter(|m| !m.trim().is_empty()) {
                compute_track_key(&frame.source_id, mid, "", "")
            } else {
                compute_track_key(&frame.source_id, &frame.title, "", "")
            }
        } else {
            compute_track_key(
                &frame.source_id,
                &frame.title,
                &frame.artist,
                frame.song_mid.as_deref().unwrap_or(""),
            )
        };
        let prev_phase = slot.phase;
        let same_track = slot
            .data
            .as_ref()
            .is_some_and(|d| d.track_key == track_key);

        if frame.phase == CapturePhase::Playing
            && (prev_phase != CapturePhase::Playing || !same_track)
        {
            slot.last_active_at_ms = now_ms;
            slot.suppressed_until_playing = false;
        }
        slot.phase = frame.phase;

        // Preserve previously cached/enriched lyrics on steady-state heartbeat frames where
        // the collector omits re-cloning identical native lyrics (`has_native_lyrics && lyrics.is_empty()`).
        let preserved_lyrics = if !frame.lyrics.is_empty() {
            frame.lyrics.clone()
        } else if same_track {
            slot.data
                .as_ref()
                .map(|d| d.lyrics.clone())
                .unwrap_or_default()
        } else {
            Vec::new()
        };

        let preserved_cover = resolved_cover_url
            .or_else(|| frame.cover_url.clone())
            .or_else(|| {
                if same_track {
                    slot.data
                        .as_ref()
                        .map(|d| d.cover_url.clone())
                        .filter(|s| !s.is_empty())
                } else {
                    None
                }
            })
            .unwrap_or_default();

        // Keep previously discovered artist if a heartbeat frame temporarily had empty artist
        let artist = if !frame.artist.trim().is_empty() {
            frame.artist.clone()
        } else if same_track {
            slot.data
                .as_ref()
                .map(|d| d.artist.clone())
                .unwrap_or_default()
        } else {
            String::new()
        };

        // Preserve inferred/previously known duration when players like NetEase omit GSMTC EndTime
        let preserved_duration = if frame.duration_secs.is_finite() && frame.duration_secs > 0.0 {
            sanitize_non_neg(frame.duration_secs)
        } else if same_track {
            slot.data
                .as_ref()
                .map(|d| d.duration_secs)
                .unwrap_or(0.0)
        } else {
            0.0
        };

        slot.data = Some(SourceTrackData {
            source: source_kind,
            source_id: frame.source_id.clone(),
            source_label: frame.source_label.clone(),
            title: frame.title.clone(),
            artist,
            album: frame.album.clone(),
            cover_url: preserved_cover,
            requester_name: None,
            duration_secs: preserved_duration,
            position_secs: sanitize_non_neg(frame.position_secs),
            position_at_ms: frame.sampled_at_ms,
            playback_rate: 1.0,
            lyrics: preserved_lyrics,
            audio_pid: frame.audio_pid,
            track_key: track_key.clone(),
        });

        if !same_track {
            Some((frame.source_id.clone(), track_key))
        } else {
            None
        }
    }

    /// Write asynchronously enriched lyrics and/or HD cover back into an external slot ONLY if
    /// `track_key` still matches the currently loaded song (strict race/anti-bleed guard).
    pub fn apply_external_enrichment(
        &mut self,
        source_id: &str,
        expected_track_key: &str,
        lyrics: Option<Vec<Lyrics>>,
        cover_url: Option<String>,
    ) -> bool {
        let Some(slot) = self.slots.get_mut(source_id) else {
            return false;
        };
        let Some(data) = slot.data.as_mut() else {
            return false;
        };
        if data.track_key != expected_track_key {
            return false;
        }
        let mut updated = false;
        if let Some(ls) = lyrics {
            if !ls.is_empty() {
                if data.duration_secs <= 0.0 {
                    let inferred_end = ls
                        .iter()
                        .flat_map(|t| t.lines.iter())
                        .map(|l| l.end_time.unwrap_or(l.time))
                        .filter(|t| t.is_finite() && *t > 0.0)
                        .fold(0.0_f64, f64::max);
                    if inferred_end > 5.0 {
                        data.duration_secs = sanitize_non_neg(inferred_end + 4.0);
                    }
                }
                data.lyrics = ls;
                updated = true;
            }
        }
        if let Some(url) = cover_url {
            // Never overwrite an already-present genuine GSMTC embedded cover with a search-guessed fallback!
            if !url.trim().is_empty() && data.cover_url.trim().is_empty() {
                data.cover_url = url;
                updated = true;
            }
        }
        updated
    }

    /// Return current `(duration_secs, cover_empty)` if `source_id` is still on `expected_track_key`.
    pub fn current_external_track_meta(
        &self,
        source_id: &str,
        expected_track_key: &str,
    ) -> Option<(f64, bool)> {
        let data = self.slots.get(source_id)?.data.as_ref()?;
        if data.track_key != expected_track_key {
            return None;
        }
        Some((data.duration_secs, data.cover_url.trim().is_empty()))
    }

    /// Evaluate the symmetric routing & unified external ducking state machine, returning
    /// the current stage views, WASAPI target PID, and any pause/resume ducking action.
    pub fn evaluate(
        &mut self,
        now_ms: i64,
        cfg: &CaptureRouterConfig,
        lyric_offset_ms: i32,
        wasapi_status: (bool, Option<u32>),
    ) -> RouterDecision {
        let mut duck_action = DuckAction::None;

        // 1. Check Prior group (`WeSing`)
        let prior_phase = if cfg.enabled && cfg.wesing_enabled {
            self.slots
                .get("wesing")
                .map(|s| s.phase)
                .unwrap_or(CapturePhase::Idle)
        } else {
            CapturePhase::Idle
        };

        let internal_is_playing = self
            .slots
            .get(INTERNAL_SOURCE_ID)
            .is_some_and(|s| matches!(s.phase, CapturePhase::Playing | CapturePhase::Loading));
        let internal_is_paused = self
            .slots
            .get(INTERNAL_SOURCE_ID)
            .is_some_and(|s| s.phase == CapturePhase::Paused);

        // Find the most recently active Playing GSMTC player (if enabled)
        let active_playing_gsmtc: Option<(String, String)> = if cfg.enabled && cfg.gsmtc_enabled {
            self.slots
                .iter()
                .filter(|(_, s)| {
                    s.source == StageSourceKind::Gsmtc
                        && s.phase == CapturePhase::Playing
                        && s.data.is_some()
                })
                .max_by_key(|(_, s)| s.last_active_at_ms)
                .map(|(id, s)| {
                    let label = s
                        .data
                        .as_ref()
                        .map(|d| d.source_label.clone())
                        .unwrap_or_else(|| "外部播放器".into());
                    (id.clone(), label)
                })
        } else {
            None
        };

        let mut selected_prior: Option<StageRoutingState> = None;
        let mut released_prior = false;

        match prior_phase {
            CapturePhase::Playing => {
                self.prior_holding_until_ms = None;
                self.gsmtc_resume_at_ms = None;
                if !self.prior_was_active {
                    self.prior_was_active = true;
                    self.manual_override_while_prior = false;
                    if cfg.auto_pause_internal_on_prior {
                        if internal_is_playing {
                            self.internal_ducked_by_prior = true;
                            self.internal_ducked_by_gsmtc = false;
                            self.gsmtc_ducked_label = None;
                            duck_action = DuckAction::PauseInternal {
                                by_label: "全民K歌".into(),
                                is_prior: true,
                            };
                        } else if self.internal_ducked_by_gsmtc && internal_is_paused {
                            // Inherit ducking ownership smoothly from GSMTC -> WeSing!
                            self.internal_ducked_by_prior = true;
                            self.internal_ducked_by_gsmtc = false;
                            self.gsmtc_ducked_label = None;
                        }
                    }
                } else if cfg.auto_pause_internal_on_prior
                    && !self.internal_ducked_by_prior
                    && !self.manual_override_while_prior
                    && internal_is_playing
                {
                    // Covers toggling `auto_pause_internal_on_prior` ON mid-singing
                    self.internal_ducked_by_prior = true;
                    self.internal_ducked_by_gsmtc = false;
                    self.gsmtc_ducked_label = None;
                    duck_action = DuckAction::PauseInternal {
                        by_label: "全民K歌".into(),
                        is_prior: true,
                    };
                }
                selected_prior = Some(StageRoutingState::Active);
            }
            CapturePhase::Paused if self.prior_was_active => {
                let hold_ms = (cfg.prior_holding_secs.min(60) as i64) * 1000;
                if hold_ms <= 0 {
                    released_prior = true;
                } else {
                    let until = self
                        .prior_holding_until_ms
                        .get_or_insert(now_ms + hold_ms);
                    // Honor live reductions of `prior_holding_secs` immediately!
                    let capped = (*until).min(now_ms + hold_ms);
                    *until = capped;
                    if now_ms < capped {
                        selected_prior = Some(StageRoutingState::Holding {
                            remaining_ms: (capped - now_ms) as u64,
                        });
                    } else {
                        released_prior = true;
                    }
                }
            }
            _ => {
                if self.prior_was_active {
                    released_prior = true;
                }
            }
        }

        if released_prior {
            self.prior_was_active = false;
            self.prior_holding_until_ms = None;
            self.manual_override_while_prior = false;
            // Anti-Ghost-Revival: suppress all currently paused Normal sources so old paused
            // external players NEVER pop back onto OBS after WeSing finishes!
            for (id, slot) in self.slots.iter_mut() {
                if slot.source != StageSourceKind::WeSing && slot.phase == CapturePhase::Paused {
                    if id != INTERNAL_SOURCE_ID || !self.internal_ducked_by_prior {
                        slot.suppressed_until_playing = true;
                    }
                }
            }
            if self.internal_ducked_by_prior {
                self.internal_ducked_by_prior = false;
                if let Some((_, ref gsmtc_label)) = active_playing_gsmtc {
                    if cfg.auto_pause_internal_on_gsmtc && internal_is_paused {
                        // A GSMTC player is actively playing right now -> hand off ducking!
                        self.internal_ducked_by_gsmtc = true;
                        self.gsmtc_ducked_label = Some(gsmtc_label.clone());
                    }
                } else if cfg.auto_resume_internal_after_holding && internal_is_paused {
                    duck_action = DuckAction::ResumeInternal {
                        by_label: "全民K歌".into(),
                        is_prior: true,
                    };
                    if let Some(int_slot) = self.slots.get_mut(INTERNAL_SOURCE_ID) {
                        int_slot.suppressed_until_playing = false;
                    }
                }
            }
        }

        // 2. Unified external GSMTC player ducking & auto-resume (when Prior WeSing is NOT active)
        if selected_prior.is_none() && duck_action == DuckAction::None {
            if let Some((_, ref gsmtc_label)) = active_playing_gsmtc {
                self.gsmtc_resume_at_ms = None;
                if cfg.auto_pause_internal_on_gsmtc {
                    if internal_is_playing && !self.manual_override_while_gsmtc {
                        self.internal_ducked_by_gsmtc = true;
                        self.gsmtc_ducked_label = Some(gsmtc_label.clone());
                        duck_action = DuckAction::PauseInternal {
                            by_label: gsmtc_label.clone(),
                            is_prior: false,
                        };
                    } else if self.internal_ducked_by_gsmtc {
                        self.gsmtc_ducked_label = Some(gsmtc_label.clone());
                    }
                }
            } else {
                // No GSMTC player is actively playing right now
                self.manual_override_while_gsmtc = false;
                if self.internal_ducked_by_gsmtc {
                    if !cfg.enabled
                        || !cfg.gsmtc_enabled
                        || !cfg.auto_resume_internal_after_gsmtc
                        || !internal_is_paused
                    {
                        self.internal_ducked_by_gsmtc = false;
                        self.gsmtc_ducked_label = None;
                        self.gsmtc_resume_at_ms = None;
                    } else {
                        let grace_ms = (cfg.gsmtc_resume_grace_secs.min(30) as i64) * 1000;
                        let ready_to_resume = if grace_ms <= 0 {
                            true
                        } else {
                            let until = self
                                .gsmtc_resume_at_ms
                                .get_or_insert(now_ms + grace_ms);
                            let capped = (*until).min(now_ms + grace_ms);
                            *until = capped;
                            now_ms >= capped
                        };
                        if ready_to_resume {
                            let label = self
                                .gsmtc_ducked_label
                                .take()
                                .unwrap_or_else(|| "外部播放器".into());
                            self.internal_ducked_by_gsmtc = false;
                            self.gsmtc_resume_at_ms = None;
                            // Suppress paused external players so OBS cleanly returns to resumed BGM
                            for slot in self.slots.values_mut() {
                                if slot.source == StageSourceKind::Gsmtc
                                    && slot.phase == CapturePhase::Paused
                                {
                                    slot.suppressed_until_playing = true;
                                }
                            }
                            if let Some(int_slot) = self.slots.get_mut(INTERNAL_SOURCE_ID) {
                                int_slot.suppressed_until_playing = false;
                            }
                            duck_action = DuckAction::ResumeInternal {
                                by_label: label,
                                is_prior: false,
                            };
                        }
                    }
                }
            }
        }

        // 3. Build views + capture overview from current state
        let (auto_view, wesing_view, capture, active_source) =
            self.compute_views(now_ms, cfg, lyric_offset_ms, wasapi_status, selected_prior);

        // Determine desired external audio PID for Process Loopback
        let desired_external_audio_pid = if !cfg.enabled || !cfg.process_loopback_spectrum {
            None
        } else if let Some(ref v) = auto_view {
            if v.source != StageSourceKind::Internal && v.status == PlayerStatus::Playing {
                v.audio_pid
            } else {
                None
            }
        } else {
            wesing_view
                .as_ref()
                .filter(|v| v.status == PlayerStatus::Playing)
                .and_then(|v| v.audio_pid)
        };

        // Anti-flicker FNV-1a fingerprint of structural stage output (excluding smooth position tick)
        let fp = compute_router_fingerprint(&auto_view, &wesing_view, &capture);
        let view_changed = fp != self.last_emitted_fingerprint;
        if view_changed {
            self.last_emitted_fingerprint = fp;
        }

        RouterDecision {
            auto_view,
            wesing_view,
            capture,
            active_source,
            desired_external_audio_pid,
            duck_action,
            view_changed,
        }
    }

    /// Read-only snapshot view computation (NEVER mutates holding/ducking state or fingerprint,
    /// so `GET /api/snapshot` cannot silently swallow `DuckAction::ResumeInternal` or suppress WS).
    pub fn snapshot_views(
        &self,
        now_ms: i64,
        cfg: &CaptureRouterConfig,
        lyric_offset_ms: i32,
        wasapi_status: (bool, Option<u32>),
    ) -> (Option<StageOutputView>, Option<StageOutputView>, CaptureOverview) {
        let prior_phase = if cfg.enabled && cfg.wesing_enabled {
            self.slots
                .get("wesing")
                .map(|s| s.phase)
                .unwrap_or(CapturePhase::Idle)
        } else {
            CapturePhase::Idle
        };

        let selected_prior = match prior_phase {
            CapturePhase::Playing => Some(StageRoutingState::Active),
            CapturePhase::Paused if self.prior_was_active => {
                self.prior_holding_until_ms.and_then(|until| {
                    (now_ms < until).then_some(StageRoutingState::Holding {
                        remaining_ms: (until - now_ms) as u64,
                    })
                })
            }
            _ => None,
        };

        let (auto_view, wesing_view, capture, _) =
            self.compute_views(now_ms, cfg, lyric_offset_ms, wasapi_status, selected_prior);
        (auto_view, wesing_view, capture)
    }

    fn compute_views(
        &self,
        now_ms: i64,
        cfg: &CaptureRouterConfig,
        lyric_offset_ms: i32,
        wasapi_status: (bool, Option<u32>),
        selected_prior: Option<StageRoutingState>,
    ) -> (
        Option<StageOutputView>,
        Option<StageOutputView>,
        CaptureOverview,
        StageSourceKind,
    ) {
        // Dedicated `wesing_view` (always available for OBS `?source=wesing`)
        let wesing_view = self
            .slots
            .get("wesing")
            .filter(|s| cfg.enabled && cfg.wesing_enabled && s.phase != CapturePhase::Idle)
            .and_then(|s| {
                let rs = match selected_prior {
                    Some(state) => state,
                    None if s.phase == CapturePhase::Playing => StageRoutingState::Active,
                    None => StageRoutingState::Idle,
                };
                build_stage_view(s, rs, lyric_offset_ms, now_ms)
            });

        // Choose `auto_view`: Prior wins if active/holding; otherwise Normal group
        let (auto_view, active_source, active_id, active_label, routing_state) =
            if let Some(prior_state) = selected_prior {
                let view = self
                    .slots
                    .get("wesing")
                    .and_then(|s| build_stage_view(s, prior_state, lyric_offset_ms, now_ms));
                let label = view
                    .as_ref()
                    .map(|v| v.source_label.clone())
                    .unwrap_or_else(|| "全民K歌".into());
                (
                    view,
                    StageSourceKind::WeSing,
                    "wesing".to_string(),
                    label,
                    prior_state,
                )
            } else {
                // Normal group: highest `last_active_at_ms` among actively Playing sources
                let best_playing = self
                    .slots
                    .iter()
                    .filter(|(_, s)| {
                        s.source != StageSourceKind::WeSing
                            && s.phase == CapturePhase::Playing
                            && s.data.is_some()
                            && (s.source == StageSourceKind::Internal
                                || (cfg.enabled && cfg.gsmtc_enabled))
                    })
                    .max_by_key(|(id, s)| (s.last_active_at_ms, *id == INTERNAL_SOURCE_ID))
                    .map(|(id, _)| id.clone());

                let chosen_id = best_playing.or_else(|| {
                    // Fallback: prefer Internal while actively Loading (prevents flashing Idle between
                    // internal songs), otherwise rank non-suppressed Paused Normal sources strictly by
                    // most recent `last_active_at_ms` so a ducked/old paused BGM NEVER hijacks OBS
                    // during an external player's brief track-switch or pause grace window!
                    self.slots
                        .iter()
                        .filter(|(id, s)| {
                            s.source != StageSourceKind::WeSing
                                && s.data.is_some()
                                && !s.suppressed_until_playing
                                && (s.phase == CapturePhase::Paused
                                    || (*id == INTERNAL_SOURCE_ID
                                        && s.phase == CapturePhase::Loading))
                                && (s.source == StageSourceKind::Internal
                                    || (cfg.enabled && cfg.gsmtc_enabled))
                        })
                        .max_by_key(|(id, s)| {
                            (
                                *id == INTERNAL_SOURCE_ID && s.phase == CapturePhase::Loading,
                                s.last_active_at_ms,
                                *id == INTERNAL_SOURCE_ID,
                            )
                        })
                        .map(|(id, _)| id.clone())
                });

                if let Some(cid) = chosen_id {
                    let slot = &self.slots[&cid];
                    let view = build_stage_view(
                        slot,
                        StageRoutingState::Active,
                        lyric_offset_ms,
                        now_ms,
                    );
                    let label = view
                        .as_ref()
                        .map(|v| v.source_label.clone())
                        .unwrap_or_else(|| INTERNAL_SOURCE_LABEL.into());
                    (view, slot.source, cid, label, StageRoutingState::Active)
                } else {
                    (
                        None,
                        StageSourceKind::Internal,
                        INTERNAL_SOURCE_ID.to_string(),
                        INTERNAL_SOURCE_LABEL.to_string(),
                        StageRoutingState::Idle,
                    )
                }
            };

        let mut sources: Vec<CaptureSourceStatus> =
            self.collector_statuses.values().cloned().collect();
        sources.sort_by(|a, b| a.id.cmp(&b.id));

        let internal_ducked_by_external =
            self.internal_ducked_by_prior || self.internal_ducked_by_gsmtc;
        let ducked_by_label = if self.internal_ducked_by_prior {
            Some("全民K歌".to_string())
        } else if self.internal_ducked_by_gsmtc {
            Some(
                self.gsmtc_ducked_label
                    .clone()
                    .unwrap_or_else(|| "外部播放器".to_string()),
            )
        } else {
            None
        };

        let capture = CaptureOverview {
            active_source,
            active_source_id: active_id,
            active_source_label: active_label,
            routing_state,
            internal_ducked_by_prior: self.internal_ducked_by_prior,
            internal_ducked_by_external,
            ducked_by_label,
            wasapi_helper_active: wasapi_status.0,
            wasapi_helper_pid: wasapi_status.1,
            sources,
        };

        (auto_view, wesing_view, capture, active_source)
    }
}

fn sanitize_non_neg(v: f64) -> f64 {
    if v.is_finite() && v >= 0.0 {
        v.min(86_400.0)
    } else {
        0.0
    }
}

fn build_stage_view(
    slot: &RouterSlot,
    routing_state: StageRoutingState,
    lyric_offset_ms: i32,
    now_ms: i64,
) -> Option<StageOutputView> {
    let data = slot.data.as_ref()?;
    let status = match slot.phase {
        CapturePhase::Playing => PlayerStatus::Playing,
        CapturePhase::Paused => PlayerStatus::Paused,
        CapturePhase::Loading => PlayerStatus::Loading,
        CapturePhase::Idle => PlayerStatus::Idle,
    };

    let safe_dur = sanitize_non_neg(data.duration_secs);
    let safe_base_pos = sanitize_non_neg(data.position_secs);
    let safe_rate = if data.playback_rate.is_finite() && data.playback_rate > 0.0 {
        data.playback_rate.clamp(0.25, 4.0)
    } else {
        1.0
    };

    // Extrapolate live position smoothly for active playback
    let live_pos = if status == PlayerStatus::Playing {
        let elapsed = (now_ms.saturating_sub(data.position_at_ms).clamp(0, 15_000) as f64) / 1000.0;
        let max_d = if safe_dur > 0.0 { safe_dur } else { 86_400.0 };
        sanitize_non_neg(safe_base_pos + elapsed * (safe_rate as f64)).min(max_d)
    } else {
        safe_base_pos
    };

    let adjusted = (live_pos + (lyric_offset_ms.clamp(-2000, 2000) as f64) / 1000.0).max(0.0);
    let (lyric_now, lyric_trans, lyric_roma) = align_active_lyrics_rich(&data.lyrics, adjusted);

    Some(StageOutputView {
        source: data.source,
        source_id: data.source_id.clone(),
        source_label: data.source_label.clone(),
        routing_state,
        status,
        track_key: data.track_key.clone(),
        title: data.title.clone(),
        artist: data.artist.clone(),
        album: data.album.clone(),
        cover_url: data.cover_url.clone(),
        requester_name: data.requester_name.clone(),
        duration_secs: safe_dur,
        position_secs: live_pos,
        position_at_ms: now_ms,
        playback_rate: safe_rate,
        lyrics: data.lyrics.clone(),
        lyric_now,
        lyric_trans,
        lyric_roma,
        audio_pid: data.audio_pid,
    })
}

fn compute_track_key(source_id: &str, title: &str, artist: &str, extra: &str) -> String {
    let payload = format!(
        "{}|{}|{}|{}",
        source_id.trim().to_ascii_lowercase(),
        title.trim().to_ascii_lowercase(),
        artist.trim().to_ascii_lowercase(),
        extra.trim()
    );
    format!("{:016x}", fnv1a_64(payload.as_bytes()))
}

fn lyrics_summary_sig(lyrics: &[Lyrics]) -> (usize, usize, usize, usize) {
    let tracks = lyrics.len();
    let mut lines = 0usize;
    let mut words = 0usize;
    let mut romas = 0usize;
    for t in lyrics {
        lines += t.lines.len();
        for l in &t.lines {
            words += l.words.len();
            romas += l.roma_words.len() + l.furigana.len();
        }
    }
    (tracks, lines, words, romas)
}

fn quantize_routing_state_key(state: StageRoutingState) -> (u8, u64) {
    match state {
        StageRoutingState::Idle => (0, 0),
        StageRoutingState::Active => (1, 0),
        StageRoutingState::Holding { remaining_ms } => (2, remaining_ms.div_ceil(1000)),
    }
}

fn compute_router_fingerprint(
    auto_view: &Option<StageOutputView>,
    wesing_view: &Option<StageOutputView>,
    capture: &CaptureOverview,
) -> u64 {
    let mut buf = String::with_capacity(320);
    if let Some(v) = auto_view {
        let lsig = lyrics_summary_sig(&v.lyrics);
        let rq = quantize_routing_state_key(v.routing_state);
        buf.push_str(&v.source_id);
        buf.push('|');
        buf.push_str(&v.track_key);
        buf.push('|');
        buf.push_str(&v.cover_url);
        buf.push('|');
        buf.push_str(&format!(
            "{:?}|{}:{}|{}:{}:{}:{}|",
            v.status, rq.0, rq.1, lsig.0, lsig.1, lsig.2, lsig.3
        ));
    } else {
        buf.push_str("auto:none|");
    }
    if let Some(w) = wesing_view {
        let wsig = lyrics_summary_sig(&w.lyrics);
        buf.push_str(&format!(
            "ws:{}|{}|{:?}|{}:{}:{}:{}|",
            w.track_key, w.cover_url, w.status, wsig.0, wsig.1, wsig.2, wsig.3
        ));
    }
    // Quantize holding countdown to whole seconds in the fingerprint so UI updates smoothly at 1Hz
    let cap_rq = quantize_routing_state_key(capture.routing_state);
    buf.push_str(&format!(
        "cap:{:?}|{}:{}|{}|{}|{:?}|{}|{:?}|{}",
        capture.active_source,
        cap_rq.0,
        cap_rq.1,
        capture.internal_ducked_by_prior,
        capture.internal_ducked_by_external,
        capture.ducked_by_label,
        capture.wasapi_helper_active,
        capture.wasapi_helper_pid,
        capture.sources.len()
    ));
    for s in &capture.sources {
        buf.push_str(&format!(
            "|{}:{:?}:{:?}:{:?}:{:?}:{:?}:{:?}",
            s.id, s.phase, s.permission, s.active_title, s.active_artist, s.audio_pid, s.message
        ));
    }
    fnv1a_64(buf.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{PlaybackMode, QueueItem, RequestPriority};
    use firefly_liveroom::LiveUser;
    use firefly_miaosic::{MediaInfo, MediaKind, MediaMeta, Picture};

    fn make_internal_np(title: &str) -> NowPlaying {
        let item = QueueItem::new(
            MediaInfo {
                title: title.into(),
                artist: "周杰伦".into(),
                artists: vec!["周杰伦".into()],
                album: "十一月的萧邦".into(),
                cover: Picture::default(),
                duration_secs: Some(220),
                media_kind: MediaKind::Audio,
                meta: MediaMeta::new("netease", "1001"),
            },
            LiveUser::system(),
            PlaybackMode::AudioOnly,
            RequestPriority::Normal,
            false,
        );
        NowPlaying {
            item,
            effective_mode: PlaybackMode::AudioOnly,
            stream_token: None,
            proxy_url: None,
            duration_secs: 220.0,
            position_secs: 15.0,
            position_at_ms: 1000,
            video_quality_label: None,
            initial_seek_secs: 0.0,
            measured_lufs: None,
            loudness_gain_db: None,
            lyrics: Vec::new(),
            lyric_now: None,
            lyric_trans: None,
            lyric_roma: None,
        }
    }

    fn make_ext(
        kind: CaptureSourceKind,
        id: &str,
        label: &str,
        phase: CapturePhase,
        title: &str,
        pid: Option<u32>,
    ) -> CapturedMediaFrame {
        CapturedMediaFrame {
            source_kind: kind,
            source_id: id.into(),
            source_label: label.into(),
            phase,
            title: title.into(),
            artist: "米津玄师".into(),
            album: label.into(),
            song_mid: Some("0039MnYb0qxYhV".into()),
            cover_url: None,
            thumbnail_bytes: None,
            duration_secs: 240.0,
            position_secs: 12.0,
            sampled_at_ms: 5000,
            audio_pid: pid,
            lyrics: Vec::new(),
            has_native_lyrics: false,
        }
    }

    #[test]
    fn prior_wesing_preempts_ducks_holds_and_prevents_ghost_revival() {
        let mut router = StageRouter::new();
        let mut cfg = CaptureRouterConfig::default();
        cfg.prior_holding_secs = 15;
        cfg.auto_pause_internal_on_prior = true;
        cfg.auto_resume_internal_after_holding = true;

        // 1. Old GSMTC player was paused earlier; Internal BGM is playing
        let old_gsmtc = make_ext(
            CaptureSourceKind::Gsmtc,
            "gsmtc:qqmusic",
            "QQ音乐",
            CapturePhase::Paused,
            "旧歌",
            Some(9001),
        );
        router.update_external(&old_gsmtc, None, 1000);
        let np = make_internal_np("夜曲");
        router.update_internal(PlayerStatus::Playing, Some(&np), 15.0, 1.0, 2000);

        let d1 = router.evaluate(2000, &cfg, 0, (false, None));
        assert_eq!(d1.active_source, StageSourceKind::Internal);
        assert_eq!(d1.duck_action, DuckAction::None);
        assert_eq!(d1.desired_external_audio_pid, None);

        // 2. WeSing enters Playing -> preempts immediately + ducks Internal BGM + requests WeSing PID!
        let ws_play = make_ext(
            CaptureSourceKind::WeSing,
            "wesing",
            "全民K歌",
            CapturePhase::Playing,
            "Lemon",
            Some(7777),
        );
        router.update_external(&ws_play, None, 5000);
        let d2 = router.evaluate(5000, &cfg, 0, (false, None));
        assert_eq!(d2.active_source, StageSourceKind::WeSing);
        assert_eq!(
            d2.duck_action,
            DuckAction::PauseInternal {
                by_label: "全民K歌".into(),
                is_prior: true
            }
        );
        assert_eq!(d2.desired_external_audio_pid, Some(7777));
        assert!(d2.capture.internal_ducked_by_prior);
        assert!(d2.capture.internal_ducked_by_external);

        // Simulate engine pausing internal BGM
        router.update_internal(PlayerStatus::Paused, Some(&np), 18.0, 1.0, 5100);

        // 3. WeSing pauses -> enters 15s Holding grace countdown, stays on OBS!
        let ws_pause = make_ext(
            CaptureSourceKind::WeSing,
            "wesing",
            "全民K歌",
            CapturePhase::Paused,
            "Lemon",
            Some(7777),
        );
        router.update_external(&ws_pause, None, 10_000);
        let d3 = router.evaluate(10_000, &cfg, 0, (true, Some(7777)));
        assert_eq!(d3.active_source, StageSourceKind::WeSing);
        assert!(matches!(
            d3.capture.routing_state,
            StageRoutingState::Holding {
                remaining_ms: 15_000
            }
        ));

        // 4. Calling read-only `snapshot_views` right as Holding expires MUST NOT consume
        //    `DuckAction::ResumeInternal` or mutate `last_emitted_fingerprint`!
        let _snap_before_eval = router.snapshot_views(26_000, &cfg, 0, (false, None));

        // Now `evaluate` releases Prior, suppresses old paused GSMTC (NO ghost revival!),
        // and emits ResumeInternal + view_changed=true because auto_resume_internal_after_holding == true!
        let d4 = router.evaluate(26_000, &cfg, 0, (false, None));
        assert_eq!(
            d4.duck_action,
            DuckAction::ResumeInternal {
                by_label: "全民K歌".into(),
                is_prior: true
            }
        );
        assert!(d4.view_changed);
        assert_eq!(d4.active_source, StageSourceKind::Internal);
        assert!(!d4.capture.internal_ducked_by_prior);

        // Even if Internal stops completely, old paused GSMTC MUST stay suppressed until it actively plays again!
        router.update_internal(PlayerStatus::Idle, None, 0.0, 1.0, 27_000);
        let d5 = router.evaluate(27_000, &cfg, 0, (false, None));
        assert!(d5.auto_view.is_none(), "old paused GSMTC must not ghost-revive!");

        // Once GSMTC actively starts Playing again, it claims the stage cleanly!
        let mut gsmtc_play = old_gsmtc.clone();
        gsmtc_play.phase = CapturePhase::Playing;
        router.update_external(&gsmtc_play, None, 28_000);
        let d6 = router.evaluate(28_000, &cfg, 0, (false, None));
        assert_eq!(d6.active_source, StageSourceKind::Gsmtc);
        assert_eq!(d6.desired_external_audio_pid, Some(9001));
    }

    #[test]
    fn gsmtc_external_player_ducks_internal_bgm_survives_track_switch_and_auto_resumes() {
        let mut router = StageRouter::new();
        let mut cfg = CaptureRouterConfig::default();
        cfg.auto_pause_internal_on_gsmtc = true;
        cfg.auto_resume_internal_after_gsmtc = true;
        cfg.gsmtc_resume_grace_secs = 3;

        // 1. Internal BGM is playing
        let np = make_internal_np("晴天");
        router.update_internal(PlayerStatus::Playing, Some(&np), 10.0, 1.0, 1_000);
        let d1 = router.evaluate(1_000, &cfg, 0, (false, None));
        assert_eq!(d1.active_source, StageSourceKind::Internal);
        assert_eq!(d1.duck_action, DuckAction::None);

        // 2. Spotify starts playing -> immediately ducks internal BGM!
        let spot_play = make_ext(
            CaptureSourceKind::Gsmtc,
            "gsmtc:spotify",
            "Spotify",
            CapturePhase::Playing,
            "Kick Back",
            Some(4321),
        );
        router.update_external(&spot_play, None, 2_000);
        let d2 = router.evaluate(2_000, &cfg, 0, (false, None));
        assert_eq!(d2.active_source, StageSourceKind::Gsmtc);
        assert_eq!(
            d2.duck_action,
            DuckAction::PauseInternal {
                by_label: "Spotify".into(),
                is_prior: false
            }
        );
        assert!(d2.capture.internal_ducked_by_external);
        assert_eq!(d2.capture.ducked_by_label.as_deref(), Some("Spotify"));
        assert!(router.is_external_ducking_active(&cfg));

        // Engine pauses internal BGM
        router.update_internal(PlayerStatus::Paused, Some(&np), 10.5, 1.0, 2_100);

        // 3. Spotify switches track (brief 1s Paused gap) -> MUST hold Spotify on OBS (never flash
        // back to ducked/paused Internal BGM) and MUST NOT prematurely resume BGM!
        let mut spot_pause = spot_play.clone();
        spot_pause.phase = CapturePhase::Paused;
        router.update_external(&spot_pause, None, 10_000);
        let d3 = router.evaluate(10_000, &cfg, 0, (false, None));
        assert_eq!(d3.duck_action, DuckAction::None);
        assert_eq!(d3.active_source, StageSourceKind::Gsmtc);
        let d3b = router.evaluate(11_000, &cfg, 0, (false, None));
        assert_eq!(d3b.duck_action, DuckAction::None);
        assert_eq!(d3b.active_source, StageSourceKind::Gsmtc);

        // Track 2 starts at t=11_500 -> cancels resume timer!
        let mut spot_track2 = spot_play.clone();
        spot_track2.title = "Night Dancer".into();
        router.update_external(&spot_track2, None, 11_500);
        let d4 = router.evaluate(11_500, &cfg, 0, (false, None));
        assert_eq!(d4.duck_action, DuckAction::None);
        assert!(d4.capture.internal_ducked_by_external);

        // 4. User pauses Spotify permanently at t=20_000 -> after 3s grace (t=23_000), auto-resumes BGM!
        spot_track2.phase = CapturePhase::Paused;
        router.update_external(&spot_track2, None, 20_000);
        assert_eq!(router.evaluate(20_000, &cfg, 0, (false, None)).duck_action, DuckAction::None);
        assert_eq!(router.evaluate(22_500, &cfg, 0, (false, None)).duck_action, DuckAction::None);
        let d5 = router.evaluate(23_000, &cfg, 0, (false, None));
        assert_eq!(
            d5.duck_action,
            DuckAction::ResumeInternal {
                by_label: "Spotify".into(),
                is_prior: false
            }
        );
        assert!(!d5.capture.internal_ducked_by_external);
        assert_eq!(d5.active_source, StageSourceKind::Internal);
    }

    #[test]
    fn manually_paused_bgm_is_never_unexpectedly_resumed_by_external_player_stop() {
        let mut router = StageRouter::new();
        let cfg = CaptureRouterConfig::default();

        // Host had already paused internal BGM BEFORE opening Apple Music
        let np = make_internal_np("稻香");
        router.update_internal(PlayerStatus::Paused, Some(&np), 20.0, 1.0, 1_000);
        let _ = router.evaluate(1_000, &cfg, 0, (false, None));

        // Apple Music plays then pauses -> MUST NOT auto-resume host's manually paused BGM!
        let mut am = make_ext(
            CaptureSourceKind::Gsmtc,
            "gsmtc:apple_music",
            "Apple Music",
            CapturePhase::Playing,
            "Idol",
            Some(32388),
        );
        router.update_external(&am, None, 2_000);
        let d1 = router.evaluate(2_000, &cfg, 0, (false, None));
        assert_eq!(d1.duck_action, DuckAction::None);
        assert!(!d1.capture.internal_ducked_by_external);

        am.phase = CapturePhase::Paused;
        router.update_external(&am, None, 5_000);
        assert_eq!(router.evaluate(5_000, &cfg, 0, (false, None)).duck_action, DuckAction::None);
        assert_eq!(router.evaluate(15_000, &cfg, 0, (false, None)).duck_action, DuckAction::None);
    }

    #[test]
    fn live_reduction_of_prior_holding_secs_shrinks_active_holding_deadline() {
        let mut router = StageRouter::new();
        let mut cfg = CaptureRouterConfig::default();
        cfg.prior_holding_secs = 60;

        let mut ws = make_ext(
            CaptureSourceKind::WeSing,
            "wesing",
            "全民K歌",
            CapturePhase::Playing,
            "Lemon",
            Some(41520),
        );
        router.update_external(&ws, None, 1_000);
        let _ = router.evaluate(1_000, &cfg, 0, (false, None));

        ws.phase = CapturePhase::Paused;
        router.update_external(&ws, None, 2_000);
        let d_hold = router.evaluate(2_000, &cfg, 0, (false, None));
        assert!(matches!(
            d_hold.capture.routing_state,
            StageRoutingState::Holding {
                remaining_ms: 60_000
            }
        ));

        // User drags slider down from 60s -> 5s at t=3_000 -> deadline immediately caps to <= 5s!
        cfg.prior_holding_secs = 5;
        let d_shrunk = router.evaluate(3_000, &cfg, 0, (false, None));
        assert!(matches!(
            d_shrunk.capture.routing_state,
            StageRoutingState::Holding {
                remaining_ms: 5_000
            }
        ));
    }

    #[test]
    fn normal_group_last_active_wins_and_fnv1a_deduplicates() {
        let mut router = StageRouter::new();
        let mut cfg = CaptureRouterConfig::default();
        cfg.auto_pause_internal_on_gsmtc = false;

        let np = make_internal_np("晴天");
        router.update_internal(PlayerStatus::Playing, Some(&np), 10.0, 1.0, 1000);
        let d1 = router.evaluate(1000, &cfg, 0, (false, None));
        assert_eq!(d1.active_source, StageSourceKind::Internal);
        assert!(d1.view_changed);

        // Identical evaluate call deduplicates cleanly
        let d1_dup = router.evaluate(1100, &cfg, 0, (false, None));
        assert!(!d1_dup.view_changed);

        // External Spotify starts playing later -> wins Normal group
        let spot = make_ext(
            CaptureSourceKind::Gsmtc,
            "gsmtc:spotify",
            "Spotify",
            CapturePhase::Playing,
            "Kick Back",
            Some(4321),
        );
        router.update_external(&spot, None, 2000);
        let d2 = router.evaluate(2000, &cfg, 0, (false, None));
        assert_eq!(d2.active_source, StageSourceKind::Gsmtc);
        assert!(d2.view_changed);
        assert_eq!(d2.desired_external_audio_pid, Some(4321));
    }

    #[test]
    fn manual_internal_action_releases_holding_and_fingerprint_quantizes_seconds() {
        let mut router = StageRouter::new();
        let mut cfg = CaptureRouterConfig::default();
        cfg.prior_holding_secs = 20;

        let np = make_internal_np("稻香");
        router.update_internal(PlayerStatus::Paused, Some(&np), 5.0, 1.0, 1_000);

        let mut ws = make_ext(
            CaptureSourceKind::WeSing,
            "wesing",
            "全民K歌",
            CapturePhase::Playing,
            "Lemon",
            Some(41520),
        );
        router.update_external(&ws, None, 2_000);
        let _ = router.evaluate(2_000, &cfg, 0, (false, None));

        // WeSing pauses -> enters Holding (20_000ms)
        ws.phase = CapturePhase::Paused;
        router.update_external(&ws, None, 3_000);
        let d_h1 = router.evaluate(3_100, &cfg, 0, (false, None)); // 19_900ms -> 20s
        assert!(d_h1.view_changed);
        // 100ms later (19_800ms -> still 20s quantized!) MUST NOT emit duplicate StageOutputChanged!
        let d_h2 = router.evaluate(3_200, &cfg, 0, (false, None));
        assert!(!d_h2.view_changed);
        // Crossing into 19s (18_900ms) emits 1Hz update cleanly
        let d_h3 = router.evaluate(4_100, &cfg, 0, (false, None));
        assert!(d_h3.view_changed);

        // Host manually resumes Internal BGM during WeSing Holding -> immediately releases Holding!
        router.notify_manual_internal_action();
        router.update_internal(PlayerStatus::Playing, Some(&np), 5.0, 1.0, 4_200);
        let d_resumed = router.evaluate(4_200, &cfg, 0, (false, None));
        assert_eq!(d_resumed.active_source, StageSourceKind::Internal);
        assert_eq!(d_resumed.capture.routing_state, StageRoutingState::Active);
    }

    #[test]
    fn external_enrichment_does_not_overwrite_genuine_gsmtc_cover() {
        let mut router = StageRouter::new();
        let frame = make_ext(
            CaptureSourceKind::Gsmtc,
            "gsmtc:apple_music",
            "Apple Music",
            CapturePhase::Playing,
            "Idol",
            Some(100),
        );
        let (_, tkey) = router
            .update_external(
                &frame,
                Some("http://127.0.0.1:29580/api/capture/cover/real".into()),
                1_000,
            )
            .expect("new track");
        let changed = router.apply_external_enrichment(
            "gsmtc:apple_music",
            &tkey,
            None,
            Some("https://fallback.example/cover.jpg".into()),
        );
        assert!(!changed);
        let d = router.evaluate(1_000, &CaptureRouterConfig::default(), 0, (false, None));
        assert_eq!(
            d.auto_view.unwrap().cover_url,
            "http://127.0.0.1:29580/api/capture/cover/real"
        );
    }
}
