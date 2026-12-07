use serde::{Deserialize, Serialize};
use std::f32::consts::PI;

pub const FFT_SIZE: usize = 2048;
pub const SPECTRUM_BANDS: usize = 32;
pub const LINEAR_SPECTRUM_BINS: usize = 512;
const FLUX_HIST_LEN: usize = 24;

const AGC_TARGET_DBFS: f32 = -14.0;
const AGC_NOISE_GATE_DBFS: f32 = -70.0;
const AGC_TAU_SECS: f32 = 1.3;
const AGC_STARTUP_JUMP_DB: f32 = 10.0;
const AGC_MAX_GAIN_DB: f32 = 30.0;
const AGC_MIN_GAIN_DB: f32 = -12.0;
const MIN_DISPLAY_DB: f32 = -58.0;
const MAX_DISPLAY_DB: f32 = -4.0;

/// Compact real-time spectrum frame broadcast at ~30fps over Drop-Oldest `/ws/spectrum`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpectrumFrame {
    /// Server epoch timestamp in milliseconds
    pub ts_ms: i64,
    /// 32 logarithmic perceptual frequency bands (`0..=255`)
    pub bands: [u8; SPECTRUM_BANDS],
    /// EMA-AGC normalized mono RMS energy (`0..=255`)
    pub rms: u8,
    /// EMA-AGC normalized left-channel peak (`0..=255`)
    pub peak_l: u8,
    /// EMA-AGC normalized right-channel peak (`0..=255`)
    pub peak_r: u8,
    /// True when audio energy exceeds the `-70 dBFS` silence gate
    pub active: bool,
    /// 20–150 Hz low bass energy (`0..=255`) for Effect Lyrics reactivity
    #[serde(default)]
    pub bass: u8,
    /// 150–400 Hz low-mid energy (`0..=255`)
    #[serde(default)]
    pub low_mid: u8,
    /// 400–1200 Hz mid energy (`0..=255`)
    #[serde(default)]
    pub mid: u8,
    /// 1000–3500 Hz vocal presence energy (`0..=255`)
    #[serde(default)]
    pub vocal: u8,
    /// 3500–16000 Hz treble / hi-hat energy (`0..=255`)
    #[serde(default)]
    pub treble: u8,
    /// Real-time spectral-flux beat impact envelope (`0..=255`, snappy attack / smooth decay)
    #[serde(default)]
    pub beat_pulse: u8,
    /// Real-time low-end downbeat/kick impact envelope (`0..=255`)
    #[serde(default)]
    pub downbeat_pulse: u8,
    /// Monotonic counter incremented on each detected beat transient
    #[serde(default)]
    pub beat_seq: u32,
    /// Monotonic counter incremented on each detected downbeat/kick transient
    #[serde(default)]
    pub downbeat_seq: u32,
    /// Monotonic counter incremented on each detected vocal syllable onset
    #[serde(default)]
    pub vocal_onset_seq: u32,
}

impl Default for SpectrumFrame {
    fn default() -> Self {
        Self::silence(0)
    }
}

impl SpectrumFrame {
    pub fn silence(ts_ms: i64) -> Self {
        Self {
            ts_ms,
            bands: [0u8; SPECTRUM_BANDS],
            rms: 0,
            peak_l: 0,
            peak_r: 0,
            active: false,
            bass: 0,
            low_mid: 0,
            mid: 0,
            vocal: 0,
            treble: 0,
            beat_pulse: 0,
            downbeat_pulse: 0,
            beat_seq: 0,
            downbeat_seq: 0,
            vocal_onset_seq: 0,
        }
    }
}

/// Linear 512-bin FFT amplitude snapshot (`46.875 Hz/bin` at 48 kHz) kept alongside `SpectrumFrame`
/// for byte-exact PlayerCap `/audio-ws` (`WATV` v1) binary frame encoding without running a second FFT.
#[derive(Debug, Clone)]
pub struct LinearAudioFrame {
    pub ts_ms: i64,
    pub rms: f32,
    pub peak_l: f32,
    pub peak_r: f32,
    pub normalized: bool,
    pub active: bool,
    pub bins: [f32; LINEAR_SPECTRUM_BINS],
}

impl Default for LinearAudioFrame {
    fn default() -> Self {
        Self::silence(0)
    }
}

impl LinearAudioFrame {
    pub fn silence(ts_ms: i64) -> Self {
        Self {
            ts_ms,
            rms: 0.0,
            peak_l: 0.0,
            peak_r: 0.0,
            normalized: true,
            active: false,
            bins: [0.0; LINEAR_SPECTRUM_BINS],
        }
    }
}

/// Zero-dependency in-place Radix-2 Cooley-Tukey FFT (works for any power-of-two length).
pub fn fft_radix2(re: &mut [f32], im: &mut [f32]) {
    let n = re.len();
    debug_assert_eq!(n, im.len());
    debug_assert!(n.is_power_of_two() && n >= 2);

    // Bit-reversal permutation
    let mut j = 0usize;
    for i in 1..n {
        let mut bit = n >> 1;
        while (j & bit) != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j ^= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }

    // Iterative butterfly stages
    let mut len = 2usize;
    while len <= n {
        let half = len >> 1;
        let angle = -2.0 * PI / (len as f32);
        let wlen_re = angle.cos();
        let wlen_im = angle.sin();

        let mut i = 0usize;
        while i < n {
            let mut w_re = 1.0f32;
            let mut w_im = 0.0f32;
            for k in 0..half {
                let u_re = re[i + k];
                let u_im = im[i + k];
                let v_re = re[i + k + half] * w_re - im[i + k + half] * w_im;
                let v_im = re[i + k + half] * w_im + im[i + k + half] * w_re;

                re[i + k] = u_re + v_re;
                im[i + k] = u_im + v_im;
                re[i + k + half] = u_re - v_re;
                im[i + k + half] = u_im - v_im;

                let next_w_re = w_re * wlen_re - w_im * wlen_im;
                let next_w_im = w_re * wlen_im + w_im * wlen_re;
                w_re = next_w_re;
                w_im = next_w_im;
            }
            i += len;
        }
        len <<= 1;
    }
}

/// Real-time 2048-pt FFT + 32-band logarithmic spectrum analyzer with EMA-AGC visual normalization.
///
/// Using `FFT_SIZE = 2048` gives ~21.5 Hz bin resolution at 44.1 kHz (4x sharper than 512-pt),
/// eliminating low-frequency bin collapse so bass, vocals, and treble all dance distinctly.
pub struct SpectrumAnalyzer {
    hann: Vec<f32>,
    mono_ring: Vec<f32>,
    ring_pos: usize,
    last_sample_rate: u32,
    pending_frames: usize,
    pending_sum_sq: f64,
    pending_peak_l: f32,
    pending_peak_r: f32,
    smoothed_bands: [f32; SPECTRUM_BANDS],
    smoothed_rms: f32,
    smoothed_peak_l: f32,
    smoothed_peak_r: f32,
    smoothed_bass: f32,
    smoothed_low_mid: f32,
    smoothed_mid: f32,
    smoothed_vocal: f32,
    smoothed_treble: f32,
    prev_shaped_bands: [f32; SPECTRUM_BANDS],
    beat_flux_hist: [f32; FLUX_HIST_LEN],
    downbeat_flux_hist: [f32; FLUX_HIST_LEN],
    vocal_flux_hist: [f32; FLUX_HIST_LEN],
    flux_hist_pos: usize,
    flux_hist_filled: usize,
    audio_clock_ms: f64,
    last_beat_ms: f64,
    last_downbeat_ms: f64,
    last_vocal_onset_ms: f64,
    beat_pulse: f32,
    downbeat_pulse: f32,
    beat_seq: u32,
    downbeat_seq: u32,
    vocal_onset_seq: u32,
    ema_db: f32,
    agc_initialized: bool,
    active_secs: f32,
    last_linear: LinearAudioFrame,
}

impl Default for SpectrumAnalyzer {
    fn default() -> Self {
        Self::new()
    }
}

impl SpectrumAnalyzer {
    pub fn new() -> Self {
        let mut hann = vec![0.0f32; FFT_SIZE];
        let denom = (FFT_SIZE - 1) as f32;
        for (i, w) in hann.iter_mut().enumerate() {
            *w = 0.5 * (1.0 - (2.0 * PI * (i as f32) / denom).cos());
        }
        Self {
            hann,
            mono_ring: vec![0.0f32; FFT_SIZE],
            ring_pos: 0,
            last_sample_rate: 48_000,
            pending_frames: 0,
            pending_sum_sq: 0.0,
            pending_peak_l: 0.0,
            pending_peak_r: 0.0,
            smoothed_bands: [0.0; SPECTRUM_BANDS],
            smoothed_rms: 0.0,
            smoothed_peak_l: 0.0,
            smoothed_peak_r: 0.0,
            smoothed_bass: 0.0,
            smoothed_low_mid: 0.0,
            smoothed_mid: 0.0,
            smoothed_vocal: 0.0,
            smoothed_treble: 0.0,
            prev_shaped_bands: [0.0; SPECTRUM_BANDS],
            beat_flux_hist: [0.0; FLUX_HIST_LEN],
            downbeat_flux_hist: [0.0; FLUX_HIST_LEN],
            vocal_flux_hist: [0.0; FLUX_HIST_LEN],
            flux_hist_pos: 0,
            flux_hist_filled: 0,
            audio_clock_ms: 0.0,
            last_beat_ms: -10_000.0,
            last_downbeat_ms: -10_000.0,
            last_vocal_onset_ms: -10_000.0,
            beat_pulse: 0.0,
            downbeat_pulse: 0.0,
            beat_seq: 0,
            downbeat_seq: 0,
            vocal_onset_seq: 0,
            ema_db: AGC_TARGET_DBFS,
            agc_initialized: false,
            active_secs: 0.0,
            last_linear: LinearAudioFrame::default(),
        }
    }

    /// Reset visual state cleanly on pause/stop so spectrum bars fall to zero.
    pub fn reset(&mut self) {
        self.mono_ring.fill(0.0);
        self.ring_pos = 0;
        self.pending_frames = 0;
        self.pending_sum_sq = 0.0;
        self.pending_peak_l = 0.0;
        self.pending_peak_r = 0.0;
        self.smoothed_bands.fill(0.0);
        self.smoothed_rms = 0.0;
        self.smoothed_peak_l = 0.0;
        self.smoothed_peak_r = 0.0;
        self.smoothed_bass = 0.0;
        self.smoothed_low_mid = 0.0;
        self.smoothed_mid = 0.0;
        self.smoothed_vocal = 0.0;
        self.smoothed_treble = 0.0;
        self.prev_shaped_bands.fill(0.0);
        self.beat_flux_hist.fill(0.0);
        self.downbeat_flux_hist.fill(0.0);
        self.vocal_flux_hist.fill(0.0);
        self.flux_hist_pos = 0;
        self.flux_hist_filled = 0;
        self.beat_pulse = 0.0;
        self.downbeat_pulse = 0.0;
        self.ema_db = AGC_TARGET_DBFS;
        self.agc_initialized = false;
        self.active_secs = 0.0;
        self.last_linear = LinearAudioFrame::default();
    }

    /// Latest 512-bin linear amplitude snapshot computed during the most recent `compute_frame`.
    pub fn last_linear_frame(&self) -> &LinearAudioFrame {
        &self.last_linear
    }

    /// Current EMA-AGC gain in dB (exposed for unit tests & diagnostics).
    pub fn current_agc_gain_db(&self) -> f32 {
        (AGC_TARGET_DBFS - self.ema_db).clamp(AGC_MIN_GAIN_DB, AGC_MAX_GAIN_DB)
    }

    /// Cheaply ingest interleaved `f32` PCM samples into the rolling 2048-sample ring buffer
    /// without running an FFT yet. Call `compute_frame(ts_ms)` at the desired ~30fps cadence.
    pub fn ingest_interleaved(&mut self, sample_rate: u32, channels: u16, samples: &[f32]) {
        let ch = (channels as usize).max(1);
        let frames = samples.len() / ch;
        if frames == 0 {
            return;
        }
        let new_sr = sample_rate.max(8_000);
        if new_sr != self.last_sample_rate {
            self.mono_ring.fill(0.0);
            self.ring_pos = 0;
            self.last_sample_rate = new_sr;
        }

        for f in 0..frames {
            let base = f * ch;
            let l = sanitize_sample(samples[base]);
            let r = if ch >= 2 {
                sanitize_sample(samples[base + 1])
            } else {
                l
            };
            let mono = if ch == 1 {
                l
            } else if ch == 2 {
                0.5 * (l + r)
            } else {
                let mut acc = 0.0f32;
                for c in 0..ch {
                    acc += sanitize_sample(samples[base + c]);
                }
                acc / (ch as f32)
            };

            self.pending_sum_sq += (mono as f64) * (mono as f64);
            let al = l.abs();
            let ar = r.abs();
            if al > self.pending_peak_l {
                self.pending_peak_l = al;
            }
            if ar > self.pending_peak_r {
                self.pending_peak_r = ar;
            }
            self.pending_frames += 1;

            self.mono_ring[self.ring_pos] = mono;
            self.ring_pos = (self.ring_pos + 1) % FFT_SIZE;
        }
    }

    /// Run 2048-pt FFT + 32-band perceptual mapping + EMA-AGC over the accumulated rolling window.
    pub fn compute_frame(&mut self, ts_ms: i64) -> SpectrumFrame {
        let frames = self.pending_frames;
        let sum_sq = self.pending_sum_sq;
        let peak_l = self.pending_peak_l;
        let peak_r = self.pending_peak_r;
        self.pending_frames = 0;
        self.pending_sum_sq = 0.0;
        self.pending_peak_l = 0.0;
        self.pending_peak_r = 0.0;

        if frames == 0 {
            return self.decay_silence(ts_ms);
        }

        let sr = self.last_sample_rate.max(8_000) as f32;
        let chunk_rms = (sum_sq / (frames as f64)).sqrt() as f32;

        // Also inspect the latest 512 mono samples (~11ms) so brief single-chunk zero crossings
        // never falsely trip the -70 dBFS silence gate and cause visual flicker.
        let mut win_sq = 0.0f64;
        const GATE_WIN: usize = 512;
        for i in 0..GATE_WIN {
            let idx = (self.ring_pos + FFT_SIZE - GATE_WIN + i) % FFT_SIZE;
            let s = self.mono_ring[idx] as f64;
            win_sq += s * s;
        }
        let win_rms = (win_sq / (GATE_WIN as f64)).sqrt() as f32;
        let rms_raw = chunk_rms.max(win_rms);
        let rms_db = 20.0 * rms_raw.max(1e-7).log10();

        // Noise gate: below -70 dBFS is silence -> NEVER raise AGC gain on floor noise!
        if rms_db < AGC_NOISE_GATE_DBFS {
            return self.decay_silence(ts_ms);
        }

        let dt_secs = (frames as f32 / sr).clamp(0.004, 0.25);
        self.active_secs += dt_secs;
        self.audio_clock_ms += (frames as f64 / sr as f64) * 1000.0;

        if !self.agc_initialized
            || (self.active_secs <= AGC_TAU_SECS && rms_db > self.ema_db + AGC_STARTUP_JUMP_DB)
        {
            self.ema_db = rms_db;
            self.agc_initialized = true;
        } else {
            let alpha = 1.0 - (-dt_secs / AGC_TAU_SECS).exp();
            self.ema_db += alpha * (rms_db - self.ema_db);
        }

        let gain_db = (AGC_TARGET_DBFS - self.ema_db).clamp(AGC_MIN_GAIN_DB, AGC_MAX_GAIN_DB);
        let visual_gain = 10.0_f32.powf(gain_db / 20.0);

        // Copy chronological 2048-sample window with Hann weighting
        let mut re = [0.0f32; FFT_SIZE];
        let mut im = [0.0f32; FFT_SIZE];
        for i in 0..FFT_SIZE {
            let idx = (self.ring_pos + i) % FFT_SIZE;
            re[i] = self.mono_ring[idx] * self.hann[i];
        }
        fft_radix2(&mut re, &mut im);

        // Normalized single-sided magnitude spectrum (bins 0..=1024)
        // Hann coherent gain is 0.5 -> divide by (N * 0.25) so full-scale sine yields magnitude ~1.0
        let mag_scale = 4.0 / (FFT_SIZE as f32);
        let half_n = FFT_SIZE / 2;
        let mut mags = [0.0f32; FFT_SIZE / 2 + 1];
        for k in 0..=half_n {
            mags[k] = (re[k] * re[k] + im[k] * im[k]).sqrt() * mag_scale;
        }

        // Map 1024 FFT bins onto 32 logarithmic perceptual bands (40 Hz .. 16 kHz)
        let f_min = 40.0_f32;
        let f_max = 16_000.0_f32.min(sr * 0.48);
        let df = sr / (FFT_SIZE as f32);
        let ratio = (f_max / f_min).max(2.0);
        let db_span = (MAX_DISPLAY_DB - MIN_DISPLAY_DB).max(12.0);

        let mut out_bands = [0u8; SPECTRUM_BANDS];
        let mut inst_shaped = [0.0f32; SPECTRUM_BANDS];
        for b in 0..SPECTRUM_BANDS {
            let f_lo = f_min * ratio.powf((b as f32) / (SPECTRUM_BANDS as f32));
            let f_hi = f_min * ratio.powf(((b + 1) as f32) / (SPECTRUM_BANDS as f32));
            let bin_lo_f = (f_lo / df).clamp(1.0, (half_n - 1) as f32);
            let bin_hi_f = (f_hi / df).clamp(bin_lo_f, half_n as f32);

            let raw_mag = if bin_hi_f - bin_lo_f < 1.0 {
                // Narrow sub-bass band: interpolate smoothly around band center
                let center = 0.5 * (bin_lo_f + bin_hi_f);
                let i0 = (center.floor() as usize).clamp(1, half_n - 1);
                let frac = center - (i0 as f32);
                mags[i0] * (1.0 - frac) + mags[i0 + 1] * frac
            } else {
                let i0 = (bin_lo_f.floor() as usize).clamp(1, half_n);
                let i1 = (bin_hi_f.ceil() as usize).clamp(i0, half_n);
                let mut peak_m = 0.0f32;
                let mut sum_sq_m = 0.0f32;
                let cnt = (i1 - i0 + 1) as f32;
                for &m in &mags[i0..=i1] {
                    if m > peak_m {
                        peak_m = m;
                    }
                    sum_sq_m += m * m;
                }
                let rms_m = (sum_sq_m / cnt).sqrt();
                // Blend peak and RMS energy so musical transients pop while dense chords stay lush
                0.65 * peak_m + 0.35 * rms_m
            };

            // Gentle pink-noise perceptual treble tilt (+0.32 dB/band) + EMA-AGC gain
            let tilt_db = (b as f32) * 0.32;
            let scaled = raw_mag * visual_gain * 10.0_f32.powf(tilt_db / 20.0);
            let db = 20.0 * scaled.max(1e-7).log10();
            let norm = ((db - MIN_DISPLAY_DB) / db_span).clamp(0.0, 1.0);
            // Musical contrast curve (1.42) keeps quiet floor low and lets beat peaks punch cleanly
            let shaped = norm.powf(1.42);
            inst_shaped[b] = shaped;

            // Snappy attack (0.78), fluid musical decay (0.26)
            let prev = self.smoothed_bands[b];
            let next = if shaped > prev {
                prev + (shaped - prev) * 0.78
            } else {
                prev + (shaped - prev) * 0.26
            };
            self.smoothed_bands[b] = next;
            out_bands[b] = (next * 255.0).round().clamp(0.0, 255.0) as u8;
        }

        // 5-band perceptual energies matching Folia AudioBands frequency ranges:
        // bass: 20-150Hz, lowMid: 150-400Hz, mid: 400-1200Hz, vocal: 1000-3500Hz, treble: 3500-16000Hz
        let inst_bass = compute_freq_range_energy(&mags, 20.0, 150.0, df, visual_gain, 0.0, db_span);
        let inst_low_mid = compute_freq_range_energy(&mags, 150.0, 400.0, df, visual_gain, 1.2, db_span);
        let inst_mid = compute_freq_range_energy(&mags, 400.0, 1200.0, df, visual_gain, 2.6, db_span);
        let inst_vocal = compute_freq_range_energy(&mags, 1000.0, 3500.0, df, visual_gain, 4.0, db_span);
        let inst_treble = compute_freq_range_energy(&mags, 3500.0, f_max, df, visual_gain, 6.0, db_span);

        self.smoothed_bass = smooth_level(self.smoothed_bass, inst_bass);
        self.smoothed_low_mid = smooth_level(self.smoothed_low_mid, inst_low_mid);
        self.smoothed_mid = smooth_level(self.smoothed_mid, inst_mid);
        self.smoothed_vocal = smooth_level(self.smoothed_vocal, inst_vocal);
        self.smoothed_treble = smooth_level(self.smoothed_treble, inst_treble);

        // Real-time positive spectral-flux onset detector (zero external deps, zero AI model)
        let mut beat_flux = 0.0f32;
        for b in 0..16 {
            let diff = inst_shaped[b] - self.prev_shaped_bands[b];
            if diff > 0.0 {
                beat_flux += diff;
            }
        }
        beat_flux /= 16.0;

        let mut downbeat_flux = 0.0f32;
        for b in 0..7 {
            let diff = inst_shaped[b] - self.prev_shaped_bands[b];
            if diff > 0.0 {
                downbeat_flux += diff;
            }
        }
        downbeat_flux /= 7.0;

        let mut vocal_flux = 0.0f32;
        for b in 15..25 {
            let diff = inst_shaped[b] - self.prev_shaped_bands[b];
            if diff > 0.0 {
                vocal_flux += diff;
            }
        }
        vocal_flux /= 10.0;

        self.prev_shaped_bands = inst_shaped;

        let hist_n = self.flux_hist_filled;
        let (beat_mean, beat_std) = hist_stats(&self.beat_flux_hist, hist_n);
        let (db_mean, db_std) = hist_stats(&self.downbeat_flux_hist, hist_n);
        let (voc_mean, voc_std) = hist_stats(&self.vocal_flux_hist, hist_n);

        // Exponential decay for envelopes (~180ms half-life feel at ~30fps)
        self.beat_pulse *= 0.72;
        if self.beat_pulse < 0.01 {
            self.beat_pulse = 0.0;
        }
        self.downbeat_pulse *= 0.76;
        if self.downbeat_pulse < 0.01 {
            self.downbeat_pulse = 0.0;
        }

        let beat_thresh = (beat_mean + 1.25 * beat_std).max(0.055);
        if beat_flux > beat_thresh && (self.audio_clock_ms - self.last_beat_ms) >= 180.0 {
            self.beat_seq = self.beat_seq.wrapping_add(1);
            self.last_beat_ms = self.audio_clock_ms;
            self.beat_pulse = ((beat_flux / beat_thresh) * 0.72).clamp(0.55, 1.0);
        }

        let db_thresh = (db_mean + 1.35 * db_std).max(0.075);
        if downbeat_flux > db_thresh
            && inst_bass > 0.22
            && (self.audio_clock_ms - self.last_downbeat_ms) >= 420.0
        {
            self.downbeat_seq = self.downbeat_seq.wrapping_add(1);
            self.last_downbeat_ms = self.audio_clock_ms;
            self.downbeat_pulse = ((downbeat_flux / db_thresh) * 0.78).clamp(0.65, 1.0);
            // A strong downbeat also reinforces beat_pulse
            self.beat_pulse = self.beat_pulse.max(self.downbeat_pulse);
        }

        let voc_thresh = (voc_mean + 1.25 * voc_std).max(0.065);
        if vocal_flux > voc_thresh
            && inst_vocal > 0.16
            && (self.audio_clock_ms - self.last_vocal_onset_ms) >= 90.0
        {
            self.vocal_onset_seq = self.vocal_onset_seq.wrapping_add(1);
            self.last_vocal_onset_ms = self.audio_clock_ms;
        }

        self.beat_flux_hist[self.flux_hist_pos] = beat_flux;
        self.downbeat_flux_hist[self.flux_hist_pos] = downbeat_flux;
        self.vocal_flux_hist[self.flux_hist_pos] = vocal_flux;
        self.flux_hist_pos = (self.flux_hist_pos + 1) % FLUX_HIST_LEN;
        if self.flux_hist_filled < FLUX_HIST_LEN {
            self.flux_hist_filled += 1;
        }

        // Downsample 1024 single-sided FFT bins -> 512 linear bins (46.875 Hz/bin at 48 kHz)
        // for byte-exact PlayerCap `/audio-ws` (`WATV` v1) binary compatibility.
        let mut linear_bins = [0.0f32; LINEAR_SPECTRUM_BINS];
        for i in 0..LINEAR_SPECTRUM_BINS {
            let b0 = mags[i * 2];
            let b1 = mags[i * 2 + 1];
            let avg = 0.5 * (b0 + b1) * visual_gain;
            linear_bins[i] = if avg.is_finite() { avg.max(0.0) } else { 0.0 };
        }
        let lin_rms = (rms_raw * visual_gain).max(0.0);
        let lin_pl = (peak_l * visual_gain).max(0.0);
        let lin_pr = (peak_r * visual_gain).max(0.0);
        self.last_linear = LinearAudioFrame {
            ts_ms,
            rms: if lin_rms.is_finite() { lin_rms } else { 0.0 },
            peak_l: if lin_pl.is_finite() { lin_pl } else { 0.0 },
            peak_r: if lin_pr.is_finite() { lin_pr } else { 0.0 },
            normalized: true,
            active: true,
            bins: linear_bins,
        };

        let norm_rms = ((rms_raw * visual_gain) * 2.2).clamp(0.0, 1.0);
        let norm_pl = ((peak_l * visual_gain) * 1.4).clamp(0.0, 1.0);
        let norm_pr = ((peak_r * visual_gain) * 1.4).clamp(0.0, 1.0);
        self.smoothed_rms = smooth_level(self.smoothed_rms, norm_rms);
        self.smoothed_peak_l = smooth_level(self.smoothed_peak_l, norm_pl);
        self.smoothed_peak_r = smooth_level(self.smoothed_peak_r, norm_pr);

        SpectrumFrame {
            ts_ms,
            bands: out_bands,
            rms: quantize_u8(self.smoothed_rms),
            peak_l: quantize_u8(self.smoothed_peak_l),
            peak_r: quantize_u8(self.smoothed_peak_r),
            active: true,
            bass: quantize_u8(self.smoothed_bass),
            low_mid: quantize_u8(self.smoothed_low_mid),
            mid: quantize_u8(self.smoothed_mid),
            vocal: quantize_u8(self.smoothed_vocal),
            treble: quantize_u8(self.smoothed_treble),
            beat_pulse: quantize_u8(self.beat_pulse),
            downbeat_pulse: quantize_u8(self.downbeat_pulse),
            beat_seq: self.beat_seq,
            downbeat_seq: self.downbeat_seq,
            vocal_onset_seq: self.vocal_onset_seq,
        }
    }

    /// Convenience helper combining `ingest_interleaved` + `compute_frame` in one call.
    pub fn process_interleaved(
        &mut self,
        sample_rate: u32,
        channels: u16,
        samples: &[f32],
        ts_ms: i64,
    ) -> SpectrumFrame {
        self.ingest_interleaved(sample_rate, channels, samples);
        self.compute_frame(ts_ms)
    }

    fn decay_silence(&mut self, ts_ms: i64) -> SpectrumFrame {
        let mut out_bands = [0u8; SPECTRUM_BANDS];
        for (i, v) in self.smoothed_bands.iter_mut().enumerate() {
            *v *= 0.62;
            if *v < 0.008 {
                *v = 0.0;
            }
            out_bands[i] = (*v * 255.0).round().clamp(0.0, 255.0) as u8;
        }
        self.smoothed_rms *= 0.62;
        self.smoothed_peak_l *= 0.62;
        self.smoothed_peak_r *= 0.62;
        self.smoothed_bass *= 0.62;
        self.smoothed_low_mid *= 0.62;
        self.smoothed_mid *= 0.62;
        self.smoothed_vocal *= 0.62;
        self.smoothed_treble *= 0.62;
        self.beat_pulse *= 0.62;
        self.downbeat_pulse *= 0.62;
        for v in [
            &mut self.smoothed_rms,
            &mut self.smoothed_peak_l,
            &mut self.smoothed_peak_r,
            &mut self.smoothed_bass,
            &mut self.smoothed_low_mid,
            &mut self.smoothed_mid,
            &mut self.smoothed_vocal,
            &mut self.smoothed_treble,
            &mut self.beat_pulse,
            &mut self.downbeat_pulse,
        ] {
            if *v < 0.008 {
                *v = 0.0;
            }
        }
        self.prev_shaped_bands.fill(0.0);
        self.last_linear = LinearAudioFrame::silence(ts_ms);
        if self.smoothed_rms == 0.0
            && self.smoothed_peak_l == 0.0
            && self.smoothed_peak_r == 0.0
            && out_bands.iter().all(|&b| b == 0)
        {
            self.mono_ring.fill(0.0);
            self.ring_pos = 0;
            self.active_secs = 0.0;
            self.agc_initialized = false;
        }
        SpectrumFrame {
            ts_ms,
            bands: out_bands,
            rms: quantize_u8(self.smoothed_rms),
            peak_l: quantize_u8(self.smoothed_peak_l),
            peak_r: quantize_u8(self.smoothed_peak_r),
            active: false,
            bass: quantize_u8(self.smoothed_bass),
            low_mid: quantize_u8(self.smoothed_low_mid),
            mid: quantize_u8(self.smoothed_mid),
            vocal: quantize_u8(self.smoothed_vocal),
            treble: quantize_u8(self.smoothed_treble),
            beat_pulse: quantize_u8(self.beat_pulse),
            downbeat_pulse: quantize_u8(self.downbeat_pulse),
            beat_seq: self.beat_seq,
            downbeat_seq: self.downbeat_seq,
            vocal_onset_seq: self.vocal_onset_seq,
        }
    }
}

#[inline]
fn quantize_u8(v: f32) -> u8 {
    (v * 255.0).round().clamp(0.0, 255.0) as u8
}

fn compute_freq_range_energy(
    mags: &[f32],
    f_lo: f32,
    f_hi: f32,
    df: f32,
    visual_gain: f32,
    tilt_db: f32,
    db_span: f32,
) -> f32 {
    let half_n = mags.len().saturating_sub(1);
    if half_n == 0 || df <= 0.0 {
        return 0.0;
    }
    let i0 = ((f_lo / df).floor() as usize).clamp(1, half_n);
    let i1 = ((f_hi / df).ceil() as usize).clamp(i0, half_n);
    let mut peak_m = 0.0f32;
    let mut sum_sq_m = 0.0f32;
    let cnt = (i1 - i0 + 1) as f32;
    for &m in &mags[i0..=i1] {
        if m > peak_m {
            peak_m = m;
        }
        sum_sq_m += m * m;
    }
    let rms_m = (sum_sq_m / cnt).sqrt();
    let blended = 0.60 * peak_m + 0.40 * rms_m;
    let scaled = blended * visual_gain * 10.0_f32.powf(tilt_db / 20.0);
    let db = 20.0 * scaled.max(1e-7).log10();
    let norm = ((db - MIN_DISPLAY_DB) / db_span).clamp(0.0, 1.0);
    norm.powf(1.35)
}

fn hist_stats(buf: &[f32; FLUX_HIST_LEN], filled: usize) -> (f32, f32) {
    if filled == 0 {
        return (0.0, 0.0);
    }
    let n = filled.min(FLUX_HIST_LEN);
    let mut sum = 0.0f32;
    for &v in &buf[..n] {
        sum += v;
    }
    let mean = sum / (n as f32);
    let mut var = 0.0f32;
    for &v in &buf[..n] {
        let d = v - mean;
        var += d * d;
    }
    (mean, (var / (n as f32)).sqrt())
}

#[inline]
fn sanitize_sample(s: f32) -> f32 {
    if s.is_finite() {
        s.clamp(-4.0, 4.0)
    } else {
        0.0
    }
}

#[inline]
fn smooth_level(prev: f32, target: f32) -> f32 {
    if target > prev {
        prev + (target - prev) * 0.72
    } else {
        prev + (target - prev) * 0.25
    }
}

/// Analytical log-band index for a given frequency (used in tests & UI band labels).
pub fn freq_to_band_index(freq_hz: f32, sample_rate: u32) -> usize {
    let sr = sample_rate.max(8_000) as f32;
    let f_min = 40.0_f32;
    let f_max = 16_000.0_f32.min(sr * 0.48);
    let ratio = (f_max / f_min).max(2.0);
    let clamped = freq_hz.clamp(f_min, f_max);
    let pos = (clamped / f_min).ln() / ratio.ln() * (SPECTRUM_BANDS as f32);
    (pos.floor() as usize).min(SPECTRUM_BANDS - 1)
}
