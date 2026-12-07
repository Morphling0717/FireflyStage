//! Compact binary PCM wire protocol & CLI argument parser for `--audio-helper --pid <PID>`.
//!
//! Frame layout (little-endian):
//! - `[0..4]`:  magic `b"FFPC"`
//! - `[4..8]`:  `sample_rate: u32`
//! - `[8..10]`: `channels: u16`
//! - `[10..12]`: reserved (`0u16`)
//! - `[12..16]`: `num_samples: u32` (interleaved `f32` count, capped at `MAX_FRAME_SAMPLES`)
//! - `[16..]`:  `num_samples * 4` bytes of IEEE-754 `f32` samples

use std::io::{self, Read, Write};

pub const PCM_FRAME_MAGIC: [u8; 4] = *b"FFPC";
pub const MAX_FRAME_SAMPLES: usize = 65_536;
pub const EXIT_UNSUPPORTED_OS: i32 = 2;

/// Parse `--audio-helper --pid <PID>` (or `--audio-helper --pid=<PID>`) from command-line args.
/// Returns `Some(pid)` only when BOTH `--audio-helper` and a valid non-zero PID are present.
pub fn parse_audio_helper_args<I, S>(args: I) -> Option<u32>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let mut is_helper = false;
    let mut pid: Option<u32> = None;
    let mut iter = args.into_iter().skip(1); // skip argv[0]
    while let Some(arg) = iter.next() {
        let s = arg.as_ref();
        if s == "--audio-helper" {
            is_helper = true;
        } else if s == "--pid" {
            if let Some(val) = iter.next() {
                if let Ok(parsed) = val.as_ref().trim().parse::<u32>() {
                    if parsed > 0 {
                        pid = Some(parsed);
                    }
                }
            }
        } else if let Some(rest) = s.strip_prefix("--pid=") {
            if let Ok(parsed) = rest.trim().parse::<u32>() {
                if parsed > 0 {
                    pid = Some(parsed);
                }
            }
        }
    }
    if is_helper {
        pid
    } else {
        None
    }
}

/// Write one or more framed PCM chunks to `writer` (helper stdout), automatically chunking
/// buffers larger than `MAX_FRAME_SAMPLES` on channel boundaries so audio is never silently dropped.
pub fn write_pcm_frame<W: Write>(
    writer: &mut W,
    sample_rate: u32,
    channels: u16,
    samples: &[f32],
) -> io::Result<()> {
    if samples.is_empty() || sample_rate == 0 || channels == 0 {
        return Ok(());
    }
    let ch = channels as usize;
    let max_chunk = (MAX_FRAME_SAMPLES / ch).max(1) * ch;
    let mut payload = Vec::new();
    for chunk in samples.chunks(max_chunk) {
        let mut hdr = [0u8; 16];
        hdr[0..4].copy_from_slice(&PCM_FRAME_MAGIC);
        hdr[4..8].copy_from_slice(&sample_rate.to_le_bytes());
        hdr[8..10].copy_from_slice(&channels.to_le_bytes());
        hdr[10..12].copy_from_slice(&0u16.to_le_bytes());
        hdr[12..16].copy_from_slice(&(chunk.len() as u32).to_le_bytes());
        writer.write_all(&hdr)?;

        payload.clear();
        payload.reserve(chunk.len() * 4);
        for &s in chunk {
            payload.extend_from_slice(&s.to_le_bytes());
        }
        writer.write_all(&payload)?;
    }
    writer.flush()
}

/// Read the next framed PCM chunk from `reader` (parent pipe).
/// Returns `Ok(None)` on clean EOF.
pub fn read_pcm_frame<R: Read>(reader: &mut R) -> io::Result<Option<(u32, u16, Vec<f32>)>> {
    let mut hdr = [0u8; 16];
    match reader.read_exact(&mut hdr) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(e),
    }
    if hdr[0..4] != PCM_FRAME_MAGIC {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "invalid FFPC audio helper frame magic",
        ));
    }
    let sample_rate = u32::from_le_bytes([hdr[4], hdr[5], hdr[6], hdr[7]]);
    let channels = u16::from_le_bytes([hdr[8], hdr[9]]);
    let num_samples = u32::from_le_bytes([hdr[12], hdr[13], hdr[14], hdr[15]]) as usize;
    if num_samples == 0 || num_samples > MAX_FRAME_SAMPLES || sample_rate == 0 || channels == 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "out-of-bounds FFPC audio helper frame header",
        ));
    }

    let mut payload = vec![0u8; num_samples * 4];
    reader.read_exact(&mut payload)?;
    let mut samples = Vec::with_capacity(num_samples);
    for c in payload.chunks_exact(4) {
        samples.push(f32::from_le_bytes([c[0], c[1], c[2], c[3]]));
    }
    Ok(Some((sample_rate, channels, samples)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn parses_audio_helper_cli_arguments() {
        assert_eq!(
            parse_audio_helper_args(["FireflyStage.exe", "--audio-helper", "--pid", "1234"]),
            Some(1234)
        );
        assert_eq!(
            parse_audio_helper_args(["FireflyStage.exe", "--audio-helper", "--pid=5678"]),
            Some(5678)
        );
        assert_eq!(
            parse_audio_helper_args(["FireflyStage.exe", "--pid", "1234"]),
            None
        );
        assert_eq!(
            parse_audio_helper_args(["FireflyStage.exe", "--audio-helper", "--pid", "0"]),
            None
        );
    }

    #[test]
    fn roundtrips_pcm_frames_and_rejects_oversized_or_bad_magic() {
        let mut buf = Vec::new();
        let src = vec![0.25f32, -0.5, 0.75, 0.0];
        write_pcm_frame(&mut buf, 48_000, 2, &src).unwrap();

        let mut cur = Cursor::new(buf);
        let (sr, ch, decoded) = read_pcm_frame(&mut cur).unwrap().unwrap();
        assert_eq!(sr, 48_000);
        assert_eq!(ch, 2);
        assert_eq!(decoded, src);
        assert!(read_pcm_frame(&mut cur).unwrap().is_none());

        // Reject oversized num_samples (> MAX_FRAME_SAMPLES)
        let mut bad = [0u8; 16];
        bad[0..4].copy_from_slice(&PCM_FRAME_MAGIC);
        bad[4..8].copy_from_slice(&48_000u32.to_le_bytes());
        bad[8..10].copy_from_slice(&2u16.to_le_bytes());
        bad[12..16].copy_from_slice(&((MAX_FRAME_SAMPLES + 10) as u32).to_le_bytes());
        assert!(read_pcm_frame(&mut Cursor::new(bad)).is_err());

        // Reject wrong magic
        bad[0..4].copy_from_slice(b"NOPE");
        assert!(read_pcm_frame(&mut Cursor::new(bad)).is_err());
    }
}
