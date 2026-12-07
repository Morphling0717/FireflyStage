use crate::dsp::{LinearAudioFrame, SpectrumAnalyzer, SpectrumFrame};
use parking_lot::Mutex;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};
use tokio::sync::watch;

enum DspCommand {
    Pcm {
        gen: u64,
        sample_rate: u32,
        channels: u16,
        samples: Vec<f32>,
    },
    ResetSilence {
        gen: u64,
    },
}

/// RAII subscription handle for `/ws/spectrum` clients.
/// Automatically increments active subscriber count on creation and decrements on Drop so
/// `SpectrumHub` incurs 0% CPU and 0 allocations when no spectrum visualizer is connected.
pub struct SpectrumSubscription {
    rx: watch::Receiver<SpectrumFrame>,
    subscribers: Arc<AtomicUsize>,
    sub_lock: Arc<Mutex<()>>,
    sub_count_tx: watch::Sender<usize>,
    watch_tx: watch::Sender<SpectrumFrame>,
    reset_gen: Arc<AtomicU64>,
}

impl SpectrumSubscription {
    pub fn latest(&self) -> SpectrumFrame {
        self.rx.borrow().clone()
    }

    pub async fn next_frame(&mut self) -> Option<SpectrumFrame> {
        self.rx.changed().await.ok()?;
        Some(self.rx.borrow_and_update().clone())
    }
}

impl Drop for SpectrumSubscription {
    fn drop(&mut self) {
        let _guard = self.sub_lock.lock();
        let prev = self.subscribers.fetch_sub(1, Ordering::AcqRel);
        let now_count = prev.saturating_sub(1);
        let _ = self.sub_count_tx.send(now_count);
        if now_count == 0 {
            // Last subscriber disconnected: invalidate stale visual state so the next subscriber
            // never inherits a frozen active frame from an earlier playback session.
            self.reset_gen.fetch_add(1, Ordering::AcqRel);
            let _ = self
                .watch_tx
                .send(SpectrumFrame::silence(chrono::Utc::now().timestamp_millis()));
        }
    }
}

/// Thread-safe, zero-backpressure Drop-Oldest hub distributing real-time audio spectrum frames.
///
/// - Backed by `tokio::sync::watch<SpectrumFrame>`: slow WebSocket clients ALWAYS jump directly
///   to the newest frame (Drop-Oldest), never building up queue lag or stalling audio playback.
/// - Backed by a bounded `sync_channel` (`try_send`) + dedicated DSP thread: audio callback
///   threads NEVER block, and when `subscriber_count() == 0`, PCM pushing is a 1-instruction no-op.
pub struct SpectrumHub {
    watch_tx: watch::Sender<SpectrumFrame>,
    linear_latest: Arc<Mutex<LinearAudioFrame>>,
    cmd_tx: mpsc::SyncSender<DspCommand>,
    subscribers: Arc<AtomicUsize>,
    sub_lock: Arc<Mutex<()>>,
    sub_count_tx: watch::Sender<usize>,
    reset_gen: Arc<AtomicU64>,
}

impl Default for SpectrumHub {
    fn default() -> Self {
        Self::new()
    }
}

impl SpectrumHub {
    pub fn new() -> Self {
        let initial = SpectrumFrame::silence(chrono::Utc::now().timestamp_millis());
        let (watch_tx, _rx) = watch::channel(initial);
        let linear_latest = Arc::new(Mutex::new(LinearAudioFrame::default()));
        let (sub_count_tx, _sub_rx) = watch::channel(0usize);
        let (cmd_tx, cmd_rx) = mpsc::sync_channel::<DspCommand>(32);
        let subscribers = Arc::new(AtomicUsize::new(0));
        let sub_lock = Arc::new(Mutex::new(()));
        let reset_gen = Arc::new(AtomicU64::new(0));

        let worker_tx = watch_tx.clone();
        let worker_linear = Arc::clone(&linear_latest);
        let worker_subs = Arc::clone(&subscribers);
        let worker_gen = Arc::clone(&reset_gen);
        std::thread::Builder::new()
            .name("firefly-spectrum-dsp".into())
            .spawn(move || dsp_worker_loop(cmd_rx, worker_tx, worker_linear, worker_subs, worker_gen))
            .expect("spawn firefly spectrum DSP thread");

        Self {
            watch_tx,
            linear_latest,
            cmd_tx,
            subscribers,
            sub_lock,
            sub_count_tx,
            reset_gen,
        }
    }

    #[inline]
    pub fn has_subscribers(&self) -> bool {
        self.subscribers.load(Ordering::Relaxed) > 0
    }

    #[inline]
    pub fn subscriber_count(&self) -> usize {
        self.subscribers.load(Ordering::Relaxed)
    }

    /// Subscribe to real-time Drop-Oldest `SpectrumFrame` updates.
    pub fn subscribe(&self) -> SpectrumSubscription {
        let _guard = self.sub_lock.lock();
        let now_count = self.subscribers.fetch_add(1, Ordering::AcqRel) + 1;
        let _ = self.sub_count_tx.send(now_count);
        SpectrumSubscription {
            rx: self.watch_tx.subscribe(),
            subscribers: Arc::clone(&self.subscribers),
            sub_lock: Arc::clone(&self.sub_lock),
            sub_count_tx: self.sub_count_tx.clone(),
            watch_tx: self.watch_tx.clone(),
            reset_gen: Arc::clone(&self.reset_gen),
        }
    }

    /// Observe live subscriber count transitions (0 <-> N) so Process Loopback helpers wake/sleep
    /// immediately on demand with 0% idle CPU.
    pub fn watch_subscriber_count(&self) -> watch::Receiver<usize> {
        self.sub_count_tx.subscribe()
    }

    /// Non-blocking PCM push from audio playback tap.
    /// Zero allocations and zero locks when `has_subscribers() == false`.
    #[inline]
    pub fn push_pcm(&self, sample_rate: u32, channels: u16, samples: &[f32]) {
        if !self.has_subscribers() || samples.is_empty() {
            return;
        }
        let gen = self.reset_gen.load(Ordering::Acquire);
        let _ = self.cmd_tx.try_send(DspCommand::Pcm {
            gen,
            sample_rate,
            channels,
            samples: samples.to_vec(),
        });
    }

    /// Immediately broadcast silence and reset analyzer state (called on pause / stop / track end).
    /// Guaranteed lossless even if the bounded PCM channel is momentarily full via monotonic `reset_gen`.
    pub fn reset_silence(&self) {
        let gen = self.reset_gen.fetch_add(1, Ordering::AcqRel) + 1;
        let _ = self.cmd_tx.try_send(DspCommand::ResetSilence { gen });
        let ts = chrono::Utc::now().timestamp_millis();
        *self.linear_latest.lock() = LinearAudioFrame::silence(ts);
        let _ = self.watch_tx.send(SpectrumFrame::silence(ts));
    }

    /// Latest frame snapshot (handy for diagnostics & tests).
    pub fn latest_frame(&self) -> SpectrumFrame {
        self.watch_tx.borrow().clone()
    }

    /// Latest 512-bin linear amplitude snapshot (for PlayerCap `/audio-ws` binary encoding).
    pub fn latest_linear_frame(&self) -> LinearAudioFrame {
        self.linear_latest.lock().clone()
    }
}

fn dsp_worker_loop(
    cmd_rx: mpsc::Receiver<DspCommand>,
    watch_tx: watch::Sender<SpectrumFrame>,
    linear_latest: Arc<Mutex<LinearAudioFrame>>,
    subscribers: Arc<AtomicUsize>,
    reset_gen: Arc<AtomicU64>,
) {
    let mut analyzer = SpectrumAnalyzer::new();
    let mut last_emit: Option<Instant> = None;
    let min_interval = Duration::from_millis(30); // ~33 fps cap
    let mut last_pcm_at = Instant::now();
    let mut active = false;
    let mut seen_gen = reset_gen.load(Ordering::Acquire);

    loop {
        match cmd_rx.recv_timeout(Duration::from_millis(50)) {
            Ok(DspCommand::Pcm {
                gen,
                sample_rate,
                channels,
                samples,
            }) => {
                let latest_gen = reset_gen.load(Ordering::Acquire);
                if latest_gen != seen_gen {
                    seen_gen = latest_gen;
                    analyzer.reset();
                    active = false;
                }
                if gen < latest_gen || subscribers.load(Ordering::Relaxed) == 0 {
                    continue;
                }
                let now = Instant::now();
                last_pcm_at = now;
                active = true;
                analyzer.ingest_interleaved(sample_rate, channels, &samples);
                if last_emit.is_none_or(|t| now.duration_since(t) >= min_interval) {
                    last_emit = Some(now);
                    let ts_ms = chrono::Utc::now().timestamp_millis();
                    let frame = analyzer.compute_frame(ts_ms);
                    *linear_latest.lock() = analyzer.last_linear_frame().clone();
                    let _ = watch_tx.send(frame);
                }
            }
            Ok(DspCommand::ResetSilence { gen }) => {
                let latest_gen = reset_gen.load(Ordering::Acquire).max(gen);
                seen_gen = latest_gen;
                analyzer.reset();
                active = false;
                let ts = chrono::Utc::now().timestamp_millis();
                *linear_latest.lock() = LinearAudioFrame::silence(ts);
                let _ = watch_tx.send(SpectrumFrame::silence(ts));
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                let latest_gen = reset_gen.load(Ordering::Acquire);
                if latest_gen != seen_gen {
                    seen_gen = latest_gen;
                    analyzer.reset();
                    active = false;
                }
                // If audio stopped arriving for >160ms while previously active, emit smooth decay -> silence
                if active
                    && subscribers.load(Ordering::Relaxed) > 0
                    && last_pcm_at.elapsed() >= Duration::from_millis(160)
                {
                    let ts_ms = chrono::Utc::now().timestamp_millis();
                    let silent = analyzer.process_interleaved(48_000, 2, &[], ts_ms);
                    *linear_latest.lock() = analyzer.last_linear_frame().clone();
                    let all_zero = silent.bands.iter().all(|&b| b == 0)
                        && silent.rms == 0
                        && silent.peak_l == 0
                        && silent.peak_r == 0;
                    let _ = watch_tx.send(silent);
                    if all_zero {
                        active = false;
                    }
                }
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
}
