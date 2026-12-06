//! Custom pure-Rust `rodio::Source` built directly on `symphonia`.
//! Fixes `rodio 0.19`'s `ReadSeekSource::byte_len() == None` panic on MP4/M4A/M4S containers
//! (e.g. Bilibili DASH audio & Bilibili `au` M4A), supports magic-byte container probing
//! (including Matroska `.mkv`/`.mka`), skips video tracks cleanly, and never panics.

use rodio::source::SeekError;
use rodio::Source;
use std::fs::File;
use std::path::Path;
use std::time::Duration;
use symphonia::core::audio::{AudioBufferRef, SampleBuffer};
use symphonia::core::codecs::{Decoder, DecoderOptions, CODEC_TYPE_NULL};
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::{FormatOptions, FormatReader, SeekMode, SeekTo};
use symphonia::core::io::{MediaSource, MediaSourceStream};
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;
use symphonia::core::units::{Time, TimeBase};

const MAX_CONSECUTIVE_DECODE_ERRORS: usize = 12;

pub struct SymphoniaSource {
    format: Box<dyn FormatReader>,
    decoder: Box<dyn Decoder>,
    track_id: u32,
    channels: u16,
    sample_rate: u32,
    total_duration: Option<Duration>,
    samples: Vec<f32>,
    sample_pos: usize,
    eof: bool,
}

impl SymphoniaSource {
    /// Open an audio (or muxed video+audio) file from disk with full `byte_len()` & seekability.
    pub fn open(path: &Path) -> std::result::Result<Self, String> {
        Self::open_track(path, 0)
    }

    /// Open a specific decodable audio track (0-based among decodable audio tracks, falling back to 0).
    pub fn open_track(path: &Path, audio_track_index: usize) -> std::result::Result<Self, String> {
        let ext = path
            .extension()
            .and_then(|s| s.to_str())
            .map(|s| s.to_lowercase());

        // Try probing with extension hint first; if container disagrees (e.g. Matroska saved as .mp3),
        // retry with magic-byte auto-detection (no extension hint).
        match Self::open_with_hint(path, ext.as_deref(), audio_track_index) {
            Ok(src) => Ok(src),
            Err(first_err) => {
                if ext.is_some() {
                    Self::open_with_hint(path, None, audio_track_index).map_err(|second_err| {
                        format!("音频解码失败 ({first_err} / 无后缀重试: {second_err})")
                    })
                } else {
                    Err(format!("音频解码失败: {first_err}"))
                }
            }
        }
    }

    fn open_with_hint(
        path: &Path,
        ext: Option<&str>,
        audio_track_index: usize,
    ) -> std::result::Result<Self, String> {
        let file = File::open(path).map_err(|e| format!("无法打开音频文件: {e}"))?;
        let mss = MediaSourceStream::new(Box::new(file) as Box<dyn MediaSource>, Default::default());

        let mut hint = Hint::new();
        if let Some(e) = ext {
            hint.with_extension(e);
        }

        let format_opts = FormatOptions {
            enable_gapless: true,
            ..Default::default()
        };
        let probed = symphonia::default::get_probe()
            .format(&hint, mss, &format_opts, &MetadataOptions::default())
            .map_err(|e| format!("容器探测失败: {e}"))?;

        let mut format = probed.format;

        // Collect all decodable audio tracks (skips H.264/HEVC video tracks!)
        let mut decodable_tracks = Vec::new();
        for track in format.tracks() {
            if track.codec_params.codec == CODEC_TYPE_NULL {
                continue;
            }
            if let Ok(dec) =
                symphonia::default::get_codecs().make(&track.codec_params, &DecoderOptions::default())
            {
                let total_duration = track
                    .codec_params
                    .time_base
                    .zip(track.codec_params.n_frames)
                    .map(|(tb, frames)| time_to_duration(tb.calc_time(frames)))
                    .or_else(|| {
                        match (track.codec_params.sample_rate, track.codec_params.n_frames) {
                            (Some(sr), Some(frames)) if sr > 0 => {
                                Some(Duration::from_secs_f64(frames as f64 / sr as f64))
                            }
                            _ => None,
                        }
                    });
                decodable_tracks.push((
                    track.id,
                    dec,
                    track.codec_params.channels.map(|c| c.count() as u16),
                    track.codec_params.sample_rate,
                    total_duration,
                ));
            }
        }

        if decodable_tracks.is_empty() {
            return Err("文件中未找到可解码的音频轨道".to_string());
        }
        let pick_idx = if audio_track_index < decodable_tracks.len() {
            audio_track_index
        } else {
            0
        };
        let (track_id, mut decoder, hint_channels, hint_sr, total_duration) =
            decodable_tracks.swap_remove(pick_idx);

        // Decode first audio packet to confirm exact channels & sample_rate
        let mut first_samples = Vec::new();
        let mut channels = hint_channels.unwrap_or(2);
        let mut sample_rate = hint_sr.unwrap_or(44_100);
        let mut errs = 0usize;

        loop {
            match format.next_packet() {
                Ok(packet) => {
                    if packet.track_id() != track_id {
                        continue;
                    }
                    match decoder.decode(&packet) {
                        Ok(decoded) => {
                            let spec = *decoded.spec();
                            channels = spec.channels.count().max(1) as u16;
                            sample_rate = spec.rate.max(8_000);
                            extract_f32_samples(decoded, &mut first_samples);
                            if !first_samples.is_empty() {
                                break;
                            }
                        }
                        Err(SymphoniaError::DecodeError(_)) => {
                            errs += 1;
                            if errs > MAX_CONSECUTIVE_DECODE_ERRORS {
                                return Err("连续解码错误超过上限".into());
                            }
                        }
                        Err(SymphoniaError::ResetRequired) => {
                            decoder.reset();
                        }
                        Err(e) => return Err(format!("首帧解码失败: {e}")),
                    }
                }
                Err(SymphoniaError::IoError(e))
                    if e.kind() == std::io::ErrorKind::UnexpectedEof =>
                {
                    if first_samples.is_empty() {
                        return Err("音频流提前结束（无有效音频帧）".into());
                    }
                    break;
                }
                Err(e) => return Err(format!("读取音频包失败: {e}")),
            }
        }

        Ok(Self {
            format,
            decoder,
            track_id,
            channels,
            sample_rate,
            total_duration,
            samples: first_samples,
            sample_pos: 0,
            eof: false,
        })
    }

    fn decode_next_packet(&mut self) -> bool {
        if self.eof {
            return false;
        }
        self.samples.clear();
        self.sample_pos = 0;

        let mut errs = 0usize;
        loop {
            match self.format.next_packet() {
                Ok(packet) => {
                    if packet.track_id() != self.track_id {
                        continue;
                    }
                    match self.decoder.decode(&packet) {
                        Ok(decoded) => {
                            extract_f32_samples(decoded, &mut self.samples);
                            if !self.samples.is_empty() {
                                return true;
                            }
                        }
                        Err(SymphoniaError::DecodeError(_)) => {
                            errs += 1;
                            if errs > MAX_CONSECUTIVE_DECODE_ERRORS {
                                self.eof = true;
                                return false;
                            }
                        }
                        Err(SymphoniaError::ResetRequired) => {
                            self.decoder.reset();
                        }
                        Err(_) => {
                            self.eof = true;
                            return false;
                        }
                    }
                }
                Err(_) => {
                    self.eof = true;
                    return false;
                }
            }
        }
    }
}

fn time_to_duration(t: Time) -> Duration {
    let secs = (t.seconds as f64) + t.frac;
    if secs.is_finite() && secs >= 0.0 {
        Duration::from_secs_f64(secs)
    } else {
        Duration::ZERO
    }
}

fn extract_f32_samples(decoded: AudioBufferRef<'_>, out: &mut Vec<f32>) {
    let frames = decoded.frames();
    if frames == 0 {
        return;
    }
    let spec = *decoded.spec();
    let mut buf = SampleBuffer::<f32>::new(frames as u64, spec);
    buf.copy_interleaved_ref(decoded);
    out.extend_from_slice(buf.samples());
}

impl Iterator for SymphoniaSource {
    type Item = f32;

    #[inline]
    fn next(&mut self) -> Option<f32> {
        if self.sample_pos < self.samples.len() {
            let s = self.samples[self.sample_pos];
            self.sample_pos += 1;
            return Some(s);
        }
        if self.decode_next_packet() && !self.samples.is_empty() {
            let s = self.samples[0];
            self.sample_pos = 1;
            Some(s)
        } else {
            None
        }
    }
}

impl Source for SymphoniaSource {
    #[inline]
    fn current_frame_len(&self) -> Option<usize> {
        let rem = self.samples.len().saturating_sub(self.sample_pos);
        if rem > 0 {
            Some(rem)
        } else {
            None
        }
    }

    #[inline]
    fn channels(&self) -> u16 {
        self.channels
    }

    #[inline]
    fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    #[inline]
    fn total_duration(&self) -> Option<Duration> {
        self.total_duration
    }

    fn try_seek(&mut self, pos: Duration) -> std::result::Result<(), SeekError> {
        let tb = TimeBase::new(1, self.sample_rate.max(1));
        let target = Time::from(pos.as_secs_f64());
        let _ = tb;
        match self.format.seek(
            SeekMode::Accurate,
            SeekTo::Time {
                time: target,
                track_id: Some(self.track_id),
            },
        ) {
            Ok(_) => {
                self.decoder.reset();
                self.samples.clear();
                self.sample_pos = 0;
                self.eof = false;
                Ok(())
            }
            Err(_) => Err(SeekError::NotSupported {
                underlying_source: "SymphoniaSource",
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn symphonia_source_decodes_and_seeks_pcm_wav_even_with_mismatched_extension() {
        // Generate a valid 1-second 44.1kHz stereo 16-bit PCM WAV saved with `.mp3` extension
        // to test both real `File` byte_len/seekability AND extension-mismatch fallback!
        let sr: u32 = 44_100;
        let ch: u16 = 2;
        let num_frames: u32 = sr;
        let data_bytes: u32 = num_frames * (ch as u32) * 2;
        let mut wav = Vec::with_capacity(44 + data_bytes as usize);
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36 + data_bytes).to_le_bytes());
        wav.extend_from_slice(b"WAVE");
        wav.extend_from_slice(b"fmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes()); // PCM
        wav.extend_from_slice(&ch.to_le_bytes());
        wav.extend_from_slice(&sr.to_le_bytes());
        wav.extend_from_slice(&(sr * (ch as u32) * 2).to_le_bytes());
        wav.extend_from_slice(&(ch * 2).to_le_bytes());
        wav.extend_from_slice(&16u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&data_bytes.to_le_bytes());
        for i in 0..num_frames {
            let v = ((i as f32 * 440.0 * std::f32::consts::TAU / sr as f32).sin() * 16000.0) as i16;
            wav.extend_from_slice(&v.to_le_bytes());
            wav.extend_from_slice(&v.to_le_bytes());
        }

        let tmp = std::env::temp_dir().join("firefly_symphonia_test_mismatch.mp3");
        {
            let mut f = std::fs::File::create(&tmp).unwrap();
            f.write_all(&wav).unwrap();
        }

        let mut src = SymphoniaSource::open(&tmp).expect("should auto-probe WAV despite .mp3 ext");
        assert_eq!(src.sample_rate(), sr);
        assert_eq!(src.channels(), ch);
        assert!(src.total_duration().unwrap().as_secs_f64() >= 0.95);
        assert!(src.next().is_some());
        assert!(src.try_seek(Duration::from_millis(500)).is_ok());
        let rem: usize = src.count();
        assert!(rem > 20_000, "expected samples after seeking to 0.5s, got {rem}");

        let _ = std::fs::remove_file(&tmp);
    }

    #[test]
    #[ignore = "Requires local cached MP3/M4A audio files on developer machine"]
    fn live_verify_real_cached_music_2048pt_fft_spectrum() {
        let local_app = std::env::var("LOCALAPPDATA").unwrap_or_default();
        let cache_dir = std::path::PathBuf::from(local_app)
            .join("Morphling0717")
            .join("FireflyStage")
            .join("data")
            .join("cache");
        let mut files: Vec<_> = std::fs::read_dir(&cache_dir)
            .expect("cache dir exists")
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                matches!(
                    p.extension().and_then(|e| e.to_str()),
                    Some("mp3" | "m4a" | "flac" | "ogg")
                )
            })
            .collect();
        files.sort();
        assert!(!files.is_empty(), "expected cached audio files in {cache_dir:?}");

        let mut tested = 0usize;
        for path in files.iter().take(3) {
            let mut src = SymphoniaSource::open(path).expect("decode real cached track");
            let sr = src.sample_rate();
            let ch = src.channels();
            // Skip ahead ~45s into the chorus where full drums/bass/vocals play
            let _ = src.try_seek(Duration::from_secs(45));

            let mut analyzer = firefly_audiocap::SpectrumAnalyzer::new();
            let mut active_frames = 0usize;
            let mut bass_spread_max = 0u8;
            let mut peak_band_seen = 0u8;
            let mut sample_frame = firefly_audiocap::SpectrumFrame::default();

            let mut chunk = Vec::with_capacity(1024);
            // Process ~3 seconds of real audio
            let target_samples = (sr as usize) * (ch as usize) * 3;
            let mut consumed = 0usize;
            while consumed < target_samples {
                chunk.clear();
                for _ in 0..1024 {
                    if let Some(s) = src.next() {
                        chunk.push(s);
                    } else {
                        break;
                    }
                }
                if chunk.is_empty() {
                    break;
                }
                consumed += chunk.len();
                analyzer.ingest_interleaved(sr, ch, &chunk);
                if consumed % 3072 == 0 {
                    let f = analyzer.compute_frame(consumed as i64);
                    if f.active {
                        active_frames += 1;
                        let bmax = *f.bands[0..8].iter().max().unwrap();
                        let bmin = *f.bands[0..8].iter().min().unwrap();
                        bass_spread_max = bass_spread_max.max(bmax.saturating_sub(bmin));
                        peak_band_seen = peak_band_seen.max(*f.bands.iter().max().unwrap());
                        sample_frame = f;
                    }
                }
            }
            println!(
                "[REAL TRACK] {:?} sr={} ch={} active_frames={} peak_band={} bass_spread={} sample_bands={:?} rms={}",
                path.file_name().unwrap(),
                sr,
                ch,
                active_frames,
                peak_band_seen,
                bass_spread_max,
                sample_frame.bands,
                sample_frame.rms
            );
            assert!(active_frames >= 20, "real track should produce continuous active frames");
            assert!(peak_band_seen >= 120, "real track should produce punchy spectrum peaks");
            assert!(
                bass_spread_max >= 12,
                "2048-pt FFT should produce distinct bass band spread on real music (got {bass_spread_max})"
            );
            tested += 1;
        }
        assert!(tested > 0);
    }
}
