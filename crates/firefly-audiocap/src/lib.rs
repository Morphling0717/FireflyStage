pub mod dsp;
pub mod helper;
pub mod protocol;
pub mod tap;
#[cfg(target_os = "windows")]
pub mod wasapi;

pub use dsp::{
    fft_radix2, freq_to_band_index, LinearAudioFrame, SpectrumAnalyzer, SpectrumFrame, FFT_SIZE,
    LINEAR_SPECTRUM_BINS, SPECTRUM_BANDS,
};
pub use helper::ExternalLoopbackManager;
pub use protocol::{parse_audio_helper_args, EXIT_UNSUPPORTED_OS};
pub use tap::{SpectrumHub, SpectrumSubscription};
#[cfg(target_os = "windows")]
pub use wasapi::run_audio_helper_stdio;

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::PI;

    fn gen_stereo_sine(freq_hz: f32, sample_rate: u32, amp: f32, frames: usize) -> Vec<f32> {
        let mut out = Vec::with_capacity(frames * 2);
        for i in 0..frames {
            let s = amp * (2.0 * PI * freq_hz * (i as f32) / (sample_rate as f32)).sin();
            out.push(s);
            out.push(s);
        }
        out
    }

    #[test]
    fn fft_2048_locates_sub_bass_440hz_and_2khz_sine_peaks_accurately() {
        let sr = 48_000u32;

        // 80 Hz bass sine wave (proves 2048-pt FFT cleanly resolves distinct bass bands!)
        let mut a80 = SpectrumAnalyzer::new();
        let pcm80 = gen_stereo_sine(80.0, sr, 0.25, 4096);
        let mut frame80 = SpectrumFrame::default();
        for chunk in pcm80.chunks(1024) {
            frame80 = a80.process_interleaved(sr, 2, chunk, 50);
        }
        assert!(frame80.active);
        let peak80 = frame80
            .bands
            .iter()
            .enumerate()
            .max_by_key(|(_, &v)| v)
            .unwrap()
            .0;
        let expected80 = freq_to_band_index(80.0, sr);
        assert!(
            peak80.abs_diff(expected80) <= 1,
            "80Hz peak band {peak80} should be within ±1 of expected {expected80}"
        );

        // 440 Hz sine wave
        let mut a440 = SpectrumAnalyzer::new();
        let pcm440 = gen_stereo_sine(440.0, sr, 0.25, 4096);
        let mut frame440 = SpectrumFrame::default();
        for chunk in pcm440.chunks(1024) {
            frame440 = a440.process_interleaved(sr, 2, chunk, 100);
        }
        assert!(frame440.active);
        let peak440 = frame440
            .bands
            .iter()
            .enumerate()
            .max_by_key(|(_, &v)| v)
            .unwrap()
            .0;
        let expected440 = freq_to_band_index(440.0, sr);
        assert!(
            peak440.abs_diff(expected440) <= 1,
            "440Hz peak band {peak440} should be within ±1 of expected {expected440}"
        );
        assert!(frame440.bands[peak440] > 140, "440Hz peak energy too low");
        assert!(peak440 > peak80 + 4, "440Hz must sit clearly above 80Hz bass band");

        // 2000 Hz sine wave
        let mut a2k = SpectrumAnalyzer::new();
        let pcm2k = gen_stereo_sine(2000.0, sr, 0.25, 4096);
        let mut frame2k = SpectrumFrame::default();
        for chunk in pcm2k.chunks(1024) {
            frame2k = a2k.process_interleaved(sr, 2, chunk, 200);
        }
        let peak2k = frame2k
            .bands
            .iter()
            .enumerate()
            .max_by_key(|(_, &v)| v)
            .unwrap()
            .0;
        let expected2k = freq_to_band_index(2000.0, sr);
        assert!(
            peak2k.abs_diff(expected2k) <= 1,
            "2kHz peak band {peak2k} should be within ±1 of expected {expected2k}"
        );
        assert!(peak2k > peak440 + 4, "2kHz band must sit clearly above 440Hz band");
    }

    #[test]
    fn ema_agc_respects_silence_gate_and_normalizes_quiet_vs_loud_signals() {
        let sr = 48_000u32;

        // 1. -80 dBFS near-silence MUST stay below -70 dBFS gate and NEVER boost floor noise!
        let mut quiet_gate = SpectrumAnalyzer::new();
        let noise_amp = 10.0_f32.powf(-80.0 / 20.0);
        let silent_pcm = gen_stereo_sine(1000.0, sr, noise_amp, 2048);
        let mut f_sil = SpectrumFrame::default();
        for chunk in silent_pcm.chunks(512) {
            f_sil = quiet_gate.process_interleaved(sr, 2, chunk, 1);
        }
        assert!(!f_sil.active, "-80 dBFS must stay inactive below -70 dBFS noise gate");
        assert_eq!(f_sil.rms, 0);
        assert!(f_sil.bands.iter().all(|&b| b == 0));

        // 2. Quiet folk song (-32 dBFS) vs Loud EDM (-8 dBFS) -> EMA-AGC pulls BOTH near -14 dBFS visually!
        let mut agc_quiet = SpectrumAnalyzer::new();
        let pcm_quiet = gen_stereo_sine(1000.0, sr, 0.035, 8192);
        let mut f_q = SpectrumFrame::default();
        for chunk in pcm_quiet.chunks(512) {
            f_q = agc_quiet.process_interleaved(sr, 2, chunk, 10);
        }

        let mut agc_loud = SpectrumAnalyzer::new();
        let pcm_loud = gen_stereo_sine(1000.0, sr, 0.55, 8192);
        let mut f_l = SpectrumFrame::default();
        for chunk in pcm_loud.chunks(512) {
            f_l = agc_loud.process_interleaved(sr, 2, chunk, 20);
        }

        assert!(agc_quiet.current_agc_gain_db() > 10.0, "quiet signal should receive positive AGC boost");
        assert!(agc_loud.current_agc_gain_db() < 0.0, "loud signal should receive gentle AGC attenuation");
        let rms_diff = f_q.rms.abs_diff(f_l.rms);
        assert!(
            rms_diff <= 45,
            "EMA-AGC should visually normalize quiet ({}) and loud ({}) signals close together",
            f_q.rms,
            f_l.rms
        );
    }

    #[tokio::test]
    async fn spectrum_hub_is_zero_work_without_subscribers_and_drops_oldest() {
        let hub = SpectrumHub::new();
        assert!(!hub.has_subscribers());

        // Pushing PCM with 0 subscribers is a zero-work no-op
        let pcm = gen_stereo_sine(440.0, 48_000, 0.3, 1024);
        hub.push_pcm(48_000, 2, &pcm);
        tokio::time::sleep(std::time::Duration::from_millis(40)).await;
        assert!(!hub.latest_frame().active);

        // Subscribing activates DSP & watch broadcast; dropping auto-decrements
        {
            let mut sub = hub.subscribe();
            assert_eq!(hub.subscriber_count(), 1);
            for _ in 0..4 {
                hub.push_pcm(48_000, 2, &pcm);
                tokio::time::sleep(std::time::Duration::from_millis(35)).await;
            }
            let frame = tokio::time::timeout(std::time::Duration::from_secs(1), sub.next_frame())
                .await
                .expect("spectrum frame timeout")
                .expect("spectrum frame");
            assert!(frame.active);
            assert!(frame.rms > 0);
        }
        assert_eq!(hub.subscriber_count(), 0);
        assert!(!hub.has_subscribers());
    }

    #[test]
    fn broadband_musical_mix_resolves_bass_mid_treble_without_bin_collapse() {
        let sr = 44_100u32;
        let frames = 4096usize;
        let mut pcm = Vec::with_capacity(frames * 2);
        for i in 0..frames {
            let t = i as f32 / sr as f32;
            // Multi-band musical chord: 65Hz kick sub + 165Hz bass + 520Hz vocal + 1800Hz guitar + 6200Hz hi-hat
            let s = 0.24 * (2.0 * PI * 65.0 * t).sin()
                + 0.14 * (2.0 * PI * 165.0 * t).sin()
                + 0.16 * (2.0 * PI * 520.0 * t).sin()
                + 0.12 * (2.0 * PI * 1800.0 * t).sin()
                + 0.08 * (2.0 * PI * 6200.0 * t).sin();
            pcm.push(s);
            pcm.push(s);
        }

        let mut analyzer = SpectrumAnalyzer::new();
        let mut frame = SpectrumFrame::default();
        for chunk in pcm.chunks(1024) {
            frame = analyzer.process_interleaved(sr, 2, chunk, 1000);
        }
        assert!(frame.active);
        let bass_max = *frame.bands[0..8].iter().max().unwrap();
        let mid_max = *frame.bands[10..20].iter().max().unwrap();
        let treble_max = *frame.bands[22..32].iter().max().unwrap();
        assert!(bass_max > 90, "bass bands should be lively: {:?}", &frame.bands[0..8]);
        assert!(mid_max > 90, "mid bands should be lively: {:?}", &frame.bands[10..20]);
        assert!(treble_max > 70, "treble bands should be lively: {:?}", &frame.bands[22..32]);

        // Prove 2048-pt FFT avoids 512-pt bass plateau collapse: bands[0..8] must have real dynamic spread!
        let bass_min = *frame.bands[0..8].iter().min().unwrap();
        assert!(
            bass_max.saturating_sub(bass_min) >= 35,
            "bass bands [0..8] must show distinct frequency resolution, got {:?}",
            &frame.bands[0..8]
        );
    }

    #[tokio::test]
    async fn stress_pcm_burst_and_subscriber_churn_zero_backpressure_and_zero_leak() {
        let hub = std::sync::Arc::new(SpectrumHub::new());
        let pcm = gen_stereo_sine(440.0, 48_000, 0.35, 512); // 1024 interleaved samples

        // Hold 16 live subscribers concurrently while blasting 600 PCM chunks non-blocking
        let mut subs: Vec<_> = (0..16).map(|_| hub.subscribe()).collect();
        assert_eq!(hub.subscriber_count(), 16);

        let started = std::time::Instant::now();
        for _ in 0..600 {
            hub.push_pcm(48_000, 2, &pcm);
        }
        let elapsed = started.elapsed();
        assert!(
            elapsed < std::time::Duration::from_millis(250),
            "600 non-blocking push_pcm bursts must never stall audio callback (took {:?})",
            elapsed
        );

        // Give DSP worker time to emit, verify subscribers get Drop-Oldest active frames
        tokio::time::sleep(std::time::Duration::from_millis(80)).await;
        hub.push_pcm(48_000, 2, &pcm);
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        for sub in &subs {
            let f = sub.latest();
            assert!(f.active, "subscriber should observe active spectrum frame");
            assert!(f.rms > 0);
        }

        // Reset silence must immediately clear bands & active flag
        hub.reset_silence();
        assert!(!hub.latest_frame().active);
        assert!(hub.latest_frame().bands.iter().all(|&b| b == 0));

        // Concurrent subscribe/drop churn (50 tasks)
        let mut handles = Vec::new();
        for _ in 0..50 {
            let h = std::sync::Arc::clone(&hub);
            let p = pcm.clone();
            handles.push(tokio::spawn(async move {
                let s = h.subscribe();
                h.push_pcm(48_000, 2, &p);
                let _ = s.latest();
                drop(s);
            }));
        }
        for handle in handles {
            handle.await.unwrap();
        }
        subs.clear();
        assert_eq!(hub.subscriber_count(), 0, "subscriber count must return strictly to 0");
        assert!(!hub.has_subscribers());
    }

    #[test]
    fn five_perceptual_bands_isolate_bass_lowmid_mid_vocal_and_treble() {
        let sr = 48_000u32;
        let run_tone = |freq: f32| -> SpectrumFrame {
            let mut a = SpectrumAnalyzer::new();
            let pcm = gen_stereo_sine(freq, sr, 0.30, 4096);
            let mut f = SpectrumFrame::default();
            for chunk in pcm.chunks(1024) {
                f = a.process_interleaved(sr, 2, chunk, 100);
            }
            f
        };

        let f_bass = run_tone(80.0);
        assert!(f_bass.bass > 150 && f_bass.bass > f_bass.mid && f_bass.bass > f_bass.treble, "80Hz -> bass: {f_bass:?}");

        let f_lm = run_tone(250.0);
        assert!(f_lm.low_mid > 150 && f_lm.low_mid > f_lm.bass && f_lm.low_mid > f_lm.treble, "250Hz -> low_mid: {f_lm:?}");

        let f_mid = run_tone(700.0);
        assert!(f_mid.mid > 150 && f_mid.mid > f_mid.bass && f_mid.mid > f_mid.treble, "700Hz -> mid: {f_mid:?}");

        let f_voc = run_tone(2000.0);
        assert!(f_voc.vocal > 150 && f_voc.vocal > f_voc.bass && f_voc.vocal > f_voc.treble, "2kHz -> vocal: {f_voc:?}");

        let f_trb = run_tone(8000.0);
        assert!(f_trb.treble > 150 && f_trb.treble > f_trb.bass && f_trb.treble > f_trb.mid, "8kHz -> treble: {f_trb:?}");
    }

    #[test]
    fn realtime_spectral_flux_detects_kick_beats_vocal_onsets_and_emits_512_linear_bins() {
        let sr = 48_000u32;
        let mut a = SpectrumAnalyzer::new();
        // Prime steady soft background (500ms at -34 dBFS)
        let quiet = gen_stereo_sine(300.0, sr, 0.02, 1600);
        for step in 0..15 {
            let _ = a.process_interleaved(sr, 2, &quiet, step * 33);
        }
        let before_beats = a.process_interleaved(sr, 2, &quiet, 500).beat_seq;

        // Inject a sharp 75Hz kick transient + 2kHz vocal syllable burst
        let mut burst = Vec::with_capacity(1600 * 2);
        for i in 0..1600 {
            let t = i as f32 / sr as f32;
            let s = 0.55 * (2.0 * PI * 75.0 * t).sin() + 0.35 * (2.0 * PI * 2000.0 * t).sin();
            burst.push(s);
            burst.push(s);
        }
        let hit = a.process_interleaved(sr, 2, &burst, 540);
        assert!(hit.beat_seq > before_beats, "kick transient must increment beat_seq");
        assert!(hit.downbeat_seq >= 1, "75Hz kick must increment downbeat_seq");
        assert!(hit.vocal_onset_seq >= 1, "2kHz burst must increment vocal_onset_seq");
        assert!(hit.beat_pulse > 120, "beat_pulse should spike on transient");
        assert!(hit.downbeat_pulse > 120, "downbeat_pulse should spike on kick");

        // Verify 512-bin linear spectrum snapshot is finite and non-zero
        let lin = a.last_linear_frame();
        assert!(lin.active);
        assert_eq!(lin.bins.len(), LINEAR_SPECTRUM_BINS);
        assert!(lin.bins.iter().all(|v| v.is_finite() && *v >= 0.0));
        assert!(lin.bins.iter().copied().fold(0.0f32, f32::max) > 0.05);

        // Refractory guard: immediate repeated frame (<180ms) must NOT double-trigger beat_seq
        let seq_after_hit = hit.beat_seq;
        let next = a.process_interleaved(sr, 2, &burst, 573);
        assert_eq!(next.beat_seq, seq_after_hit, "beat refractory window (180ms) must prevent double fire");

        // Silence decay clears 5 bands & beat envelopes while preserving monotonic counters
        let mut decayed = next;
        for step in 0..20 {
            decayed = a.process_interleaved(sr, 2, &[], 600 + step * 50);
        }
        assert!(!decayed.active);
        assert_eq!(decayed.bass, 0);
        assert_eq!(decayed.beat_pulse, 0);
        assert_eq!(decayed.downbeat_pulse, 0);
        assert_eq!(decayed.beat_seq, seq_after_hit);
    }
}
