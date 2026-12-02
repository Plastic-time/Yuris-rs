//! WAV and Ogg Vorbis decoding. No device access is performed here.

mod ogg;
mod stream;
mod vorbis;
mod wav;

pub use stream::{AudioDecoder, probe_stream_audio};

/// A physical file may contain several chained Vorbis logical streams.
#[derive(Debug)]
pub struct Audio {
    pub streams: Vec<Pcm>,
}

/// A single logical stream, preserving its native channel order and rate.
#[derive(Debug)]
pub struct Pcm {
    pub sample_rate: u32,
    pub channels: u16,
    /// Original WAV width, or 16 for the Vorbis decoder's PCM output.
    pub bits_per_sample: u16,
    pub samples: Vec<i16>,
    pub comments: Vec<Vec<u8>>,
}

impl Pcm {
    pub fn frames(&self) -> u64 {
        self.samples.len() as u64 / u64::from(self.channels)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AudioInfo {
    pub sample_rate: u32,
    pub channels: u16,
    pub bits_per_sample: u16,
    pub frames: u64,
    pub comments: Vec<Vec<u8>>,
}

const MAX_FILE_BYTES: usize = 512 * 1024 * 1024;
const MAX_PCM_SAMPLES: usize = 128 * 1024 * 1024;

pub fn decode_audio(bytes: &[u8]) -> Result<Audio, String> {
    if bytes.len() > MAX_FILE_BYTES {
        return Err("audio file exceeds the byte limit".into());
    }
    if bytes.starts_with(b"RIFF") {
        return Ok(Audio {
            streams: vec![wav::decode(bytes)?],
        });
    }
    if bytes.starts_with(b"OggS") {
        return ogg::decode(bytes);
    }
    Err("unrecognized audio signature".into())
}

/// Read duration and format without synthesizing PCM or opening a device.
pub fn probe_audio(bytes: &[u8]) -> Result<Vec<AudioInfo>, String> {
    if bytes.len() > MAX_FILE_BYTES {
        return Err("audio file exceeds the byte limit".into());
    }
    if bytes.starts_with(b"RIFF") {
        return Ok(vec![wav::probe(bytes)?]);
    }
    if bytes.starts_with(b"OggS") {
        return ogg::probe(bytes);
    }
    Err("unrecognized audio signature".into())
}

fn allocated<T>(count: usize) -> Result<Vec<T>, String> {
    let mut values = Vec::new();
    values
        .try_reserve_exact(count)
        .map_err(|_| "audio allocation failed".to_owned())?;
    Ok(values)
}

fn u16le(bytes: &[u8], offset: usize) -> Result<u16, String> {
    let raw = bytes
        .get(offset..offset.saturating_add(2))
        .ok_or("truncated audio word")?;
    Ok(u16::from_le_bytes([raw[0], raw[1]]))
}

fn u32le(bytes: &[u8], offset: usize) -> Result<u32, String> {
    let raw = bytes
        .get(offset..offset.saturating_add(4))
        .ok_or("truncated audio word")?;
    Ok(u32::from_le_bytes([raw[0], raw[1], raw[2], raw[3]]))
}

fn quantize(sample: f64) -> i16 {
    // Use nearest-even, the default inferred from the original x87 conversion.
    // The original decoder's live control word has not been measured.
    (sample * 32768.0)
        .round_ties_even()
        .clamp(-32768.0, 32767.0) as i16
}

#[cfg(test)]
mod tests;
