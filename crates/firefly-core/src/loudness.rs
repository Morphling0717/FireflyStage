//! Pure-Rust EBU R128 / ITU-R BS.1770-4 integrated loudness analyzer & true-peak-safe gain normalizer.
//! Eliminates jarring volume jumps across NetEase / QQ / Kuwo / Kugou / Bilibili / Local tracks.

use rodio::{Decoder, Source};
use serde::{Deserialize, Serialize};
use std::fs::File;
use std::io::BufReader;
use std::path::Path;

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct LoudnessAnalysis {
    pub integrated_lufs: f32,
    pub sample_peak: f32,
    pub applied_gain_db: f32,
    pub linear_gain: f32,
}

/// Direct Form II Transposed biquad filter.
#[derive(Debug, Clone, Copy)]
struct Biquad {
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
    z1: f64,
    z2: f64,
}

impl Biquad {
    fn new(b0: f64, b1: f64, b2: f64, a1: f64, a2: f64) -> Self {
        Self {
            b0,
            b1,
            b2,
            a1,
            a2,
            z1: 0.0,
            z2: 0.0,
        }
    }

    #[inline]
    fn process(&mut self, x: f64) -> f64 {
        let y = self.b0 * x + self.z1;
        self.z1 = self.b1 * x - self.a1 * y + self.z2;
        self.z2 = self.b2 * x - self.a2 * y;
        y
    }
}

/// Compute ITU-R BS.1770-4 K-weighting Stage 1 (pre-filter high-shelf) + Stage 2 (RLB high-pass)
/// for an arbitrary sample rate via bilinear transform.
fn make_k_weighting_filters(sample_rate: u32) -> (Biquad, Biquad) {
    let fs = (sample_rate.max(8000)) as f64;

    // Stage 1: Acoustic head-effect high-shelf (+4 dB above ~1.68 kHz)
    let f0_1 = 1681.974_450_955_533_f64;
    let g_db = 3.999_843_853_973_347_f64;
    let q_1 = 0.707_175_236_955_419_6_f64;
    let k1 = (std::f64::consts::PI * f0_1 / fs).tan();
    let vh = 10.0_f64.powf(g_db / 20.0);
    let vb = vh.powf(0.499_666_774_154_541_6);
    let a0_1 = 1.0 + k1 / q_1 + k1 * k1;
    let stage1 = Biquad::new(
        (vh + vb * k1 / q_1 + k1 * k1) / a0_1,
        2.0 * (k1 * k1 - vh) / a0_1,
        (vh - vb * k1 / q_1 + k1 * k1) / a0_1,
        2.0 * (k1 * k1 - 1.0) / a0_1,
        (1.0 - k1 / q_1 + k1 * k1) / a0_1,
    );

    // Stage 2: Revised Low-frequency B-weighting (RLB) high-pass (~38 Hz)
    let f0_2 = 38.135_470_876_024_44_f64;
    let q_2 = 0.500_327_037_323_877_3_f64;
    let k2 = (std::f64::consts::PI * f0_2 / fs).tan();
    let a0_2 = 1.0 + k2 / q_2 + k2 * k2;
    let stage2 = Biquad::new(
        1.0 / a0_2,
        -2.0 / a0_2,
        1.0 / a0_2,
        2.0 * (k2 * k2 - 1.0) / a0_2,
        (1.0 - k2 / q_2 + k2 * k2) / a0_2,
    );

    (stage1, stage2)
}

/// Measure ITU-R BS.1770-4 / EBU R128 integrated loudness (LUFS) & sample peak from interleaved f32 PCM.
pub fn measure_ebu_r128_pcm(
    samples: &[f32],
    channels: usize,
    sample_rate: u32,
) -> Option<(f32, f32)> {
    if channels == 0 || sample_rate == 0 || samples.len() < channels {
        return None;
    }

    let (base_s1, base_s2) = make_k_weighting_filters(sample_rate);
    let mut s1 = vec![base_s1; channels];
    let mut s2 = vec![base_s2; channels];

    // 100ms hop sub-blocks; 4 consecutive sub-blocks = 400ms momentary block (75% overlap)
    let hop_frames = ((sample_rate as usize) / 10).max(1);
    let mut sub_block_energies: Vec<f64> = Vec::new();
    let mut cur_energy = vec![0.0f64; channels];
    let mut cur_frames = 0usize;
    let mut sample_peak = 0.0f32;

    let channel_weight = |ch: usize| -> f64 {
        if channels >= 5 && (ch == 3) {
            0.0 // LFE excluded per BS.1770
        } else if channels >= 5 && (ch == 4 || ch == 5) {
            1.41 // Surround channels +1.5 dB
        } else {
            1.0
        }
    };

    for frame in samples.chunks_exact(channels) {
        for (ch, &raw) in frame.iter().enumerate() {
            let abs_s = raw.abs();
            if abs_s > sample_peak {
                sample_peak = abs_s;
            }
            let y1 = s1[ch].process(raw as f64);
            let y2 = s2[ch].process(y1);
            cur_energy[ch] += y2 * y2;
        }
        cur_frames += 1;

        if cur_frames == hop_frames {
            let mut weighted_ms = 0.0;
            for (ch, e) in cur_energy.iter_mut().enumerate() {
                weighted_ms += channel_weight(ch) * (*e / hop_frames as f64);
                *e = 0.0;
            }
            sub_block_energies.push(weighted_ms);
            cur_frames = 0;
        }
    }

    // Handle very short clips (< 400ms) gracefully
    if sub_block_energies.len() < 4 {
        if cur_frames > 0 {
            let mut weighted_ms = 0.0;
            for (ch, e) in cur_energy.iter().enumerate() {
                weighted_ms += channel_weight(ch) * (*e / cur_frames as f64);
            }
            sub_block_energies.push(weighted_ms);
        }
        if sub_block_energies.is_empty() {
            return None;
        }
        let mean_z = sub_block_energies.iter().sum::<f64>() / sub_block_energies.len() as f64;
        if mean_z <= 1e-12 {
            return None;
        }
        let lufs = (-0.691 + 10.0 * mean_z.log10()) as f32;
        return Some((lufs, sample_peak));
    }

    // Form 400ms blocks (average of 4 consecutive 100ms sub-blocks)
    let mut blocks_z: Vec<f64> = Vec::with_capacity(sub_block_energies.len() - 3);
    for w in sub_block_energies.windows(4) {
        let z = (w[0] + w[1] + w[2] + w[3]) * 0.25;
        if z > 1e-12 {
            let l_j = -0.691 + 10.0 * z.log10();
            // Step 1: Absolute gate > -70 LUFS
            if l_j > -70.0 {
                blocks_z.push(z);
            }
        }
    }

    if blocks_z.is_empty() {
        return None;
    }

    // Step 2: Relative threshold Gamma_r = ungated_mean_LUFS - 10 LU
    let mean_abs = blocks_z.iter().sum::<f64>() / blocks_z.len() as f64;
    let rel_threshold = -0.691 + 10.0 * mean_abs.log10() - 10.0;

    let mut gated_sum = 0.0;
    let mut gated_cnt = 0usize;
    for &z in &blocks_z {
        let l_j = -0.691 + 10.0 * z.log10();
        if l_j > rel_threshold {
            gated_sum += z;
            gated_cnt += 1;
        }
    }

    let final_z = if gated_cnt > 0 {
        gated_sum / gated_cnt as f64
    } else {
        mean_abs
    };
    if final_z <= 1e-12 {
        return None;
    }
    let integrated_lufs = (-0.691 + 10.0 * final_z.log10()) as f32;
    Some((integrated_lufs, sample_peak))
}

/// Compute safe normalization gain from measured LUFS & sample peak, preventing digital clipping.
pub fn compute_safe_gain(
    integrated_lufs: f32,
    sample_peak: f32,
    target_lufs: f32,
    min_gain_db: f32,
    max_gain_db: f32,
) -> LoudnessAnalysis {
    let raw_gain_db = (target_lufs - integrated_lufs).clamp(min_gain_db, max_gain_db);
    let mut linear_gain = 10.0_f32.powf(raw_gain_db / 20.0);

    // True-peak ceiling guard (keep peaks <= -0.35 dBFS to avoid distortion/clipping)
    const PEAK_CEILING: f32 = 0.96;
    if sample_peak > 1e-5 && linear_gain * sample_peak > PEAK_CEILING {
        linear_gain = (PEAK_CEILING / sample_peak).max(0.05);
    }
    let applied_gain_db = 20.0 * linear_gain.log10();
    LoudnessAnalysis {
        integrated_lufs,
        sample_peak,
        applied_gain_db,
        linear_gain,
    }
}

/// Analyze a decoded audio file (scanning up to `max_scan_secs` for fast startup latency)
/// and return EBU R128 integrated loudness + safe linear gain.
pub fn analyze_audio_file(
    path: &Path,
    target_lufs: f32,
    min_gain_db: f32,
    max_gain_db: f32,
    max_scan_secs: u32,
) -> Option<LoudnessAnalysis> {
    let file = File::open(path).ok()?;
    let decoder = Decoder::new(BufReader::new(file)).ok()?;
    let channels = decoder.channels() as usize;
    let sample_rate = decoder.sample_rate();
    if channels == 0 || sample_rate == 0 {
        return None;
    }

    let max_samples = (sample_rate as usize)
        .saturating_mul(channels)
        .saturating_mul(max_scan_secs.max(10) as usize);

    let samples: Vec<f32> = decoder
        .convert_samples::<f32>()
        .take(max_samples)
        .collect();

    let (lufs, peak) = measure_ebu_r128_pcm(&samples, channels, sample_rate)?;
    Some(compute_safe_gain(
        lufs,
        peak,
        target_lufs,
        min_gain_db,
        max_gain_db,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn measures_1khz_stereo_sine_accurately_and_clamps_peak() {
        let sample_rate = 48_000u32;
        let channels = 2usize;
        let secs = 2usize;
        // 1 kHz stereo sine wave at amplitude 0.1 (-20 dBFS peak, ~-23 dBFS RMS per ch,
        // summed across stereo => ~ -20.0 LUFS)
        let amp = 0.1f32;
        let mut pcm = Vec::with_capacity(sample_rate as usize * secs * channels);
        for n in 0..(sample_rate as usize * secs) {
            let s = amp * (2.0 * std::f32::consts::PI * 1000.0 * n as f32 / sample_rate as f32).sin();
            pcm.push(s);
            pcm.push(s);
        }

        let (lufs, peak) = measure_ebu_r128_pcm(&pcm, channels, sample_rate).unwrap();
        assert!(
            (-21.5..=-18.5).contains(&lufs),
            "expected ~-20 LUFS for stereo 0.1 amp 1kHz sine, got {lufs}"
        );
        assert!((peak - 0.1).abs() < 0.01);

        let res = compute_safe_gain(lufs, peak, -14.0, -12.0, 8.0);
        assert!(res.applied_gain_db > 4.0 && res.applied_gain_db <= 8.0);
        assert!(res.linear_gain * peak <= 0.96);

        // Loud signal near 0 dBFS should be attenuated, never clip
        let hot = compute_safe_gain(-8.0, 0.99, -14.0, -12.0, 6.0);
        assert!((hot.applied_gain_db - (-6.0)).abs() < 0.05);
        assert!(hot.linear_gain < 0.55);
    }
}
