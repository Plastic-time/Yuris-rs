use std::sync::Arc;

use super::{AudioInfo, MAX_FILE_BYTES, vorbis, wav};

enum Decoder {
    Wave(wav::Stream),
    Vorbis(Box<vorbis::Stream>),
}

/// An owned, single-stream decoder with bounded PCM storage.
///
/// Opening validates the codec headers. Container and audio errors after those
/// headers are reported by the read or seek that reaches them. Chained Vorbis
/// streams are rejected. Seeking past the last frame selects the end of stream.
pub struct AudioDecoder {
    bytes: Arc<[u8]>,
    decoder: Decoder,
}

impl AudioDecoder {
    /// Several decoders of one file can share its bytes.
    pub fn new(bytes: impl Into<Arc<[u8]>>) -> Result<Self, String> {
        let bytes = bytes.into();
        check_size(bytes.len())?;
        let decoder = if bytes.starts_with(b"RIFF") {
            Decoder::Wave(wav::Stream::new(&bytes)?)
        } else if bytes.starts_with(b"OggS") {
            Decoder::Vorbis(Box::new(vorbis::Stream::new(&bytes)?))
        } else {
            return Err("unrecognized audio signature".into());
        };
        Ok(Self { bytes, decoder })
    }

    pub fn encoded(&self) -> &Arc<[u8]> {
        &self.bytes
    }

    pub fn info(&self) -> &AudioInfo {
        match &self.decoder {
            Decoder::Wave(decoder) => decoder.info(),
            Decoder::Vorbis(decoder) => decoder.info(),
        }
    }

    pub fn seek_frame(&mut self, frame: u64) -> Result<(), String> {
        let frame = frame.min(self.info().frames);
        match &mut self.decoder {
            Decoder::Wave(decoder) => {
                decoder.seek(frame);
                Ok(())
            }
            Decoder::Vorbis(decoder) => decoder.seek(&self.bytes, frame),
        }
    }

    pub fn seek_ms(&mut self, milliseconds: u64) -> Result<(), String> {
        let info = self.info();
        let frame = match &self.decoder {
            Decoder::Wave(_) => {
                let frame = u128::from(milliseconds) * u128::from(info.sample_rate) / 1000;
                frame.min(u128::from(info.frames)) as u64
            }
            Decoder::Vorbis(_) => {
                ((milliseconds as f64 / 1000.0) * f64::from(info.sample_rate)).trunc() as u64
            }
        };
        self.seek_frame(frame)
    }

    /// Fill complete interleaved frames and return the number of frames read.
    /// The unused tail of `output` is left untouched. An empty output is a no-op.
    pub fn read_frames(&mut self, output: &mut [i16]) -> Result<usize, String> {
        if !output
            .len()
            .is_multiple_of(usize::from(self.info().channels))
        {
            return Err("audio output does not contain complete frames".into());
        }
        if output.is_empty() {
            return Ok(0);
        }
        match &mut self.decoder {
            Decoder::Wave(decoder) => decoder.read(&self.bytes, output),
            Decoder::Vorbis(decoder) => decoder.read(&self.bytes, output),
        }
    }

    pub fn position(&self) -> u64 {
        match &self.decoder {
            Decoder::Wave(decoder) => decoder.position(),
            Decoder::Vorbis(decoder) => decoder.position(),
        }
    }

    /// PCM elements retained internally, including the previous MDCT block.
    /// This is at most `channels * (8192 + 4096)` and independent of duration.
    pub fn buffered_samples(&self) -> usize {
        match &self.decoder {
            Decoder::Wave(_) => 0,
            Decoder::Vorbis(decoder) => decoder.buffered_samples(),
        }
    }

    /// A conservative capacity estimate for cache eviction, including encoded
    /// bytes, setup tables, transform plans and retained PCM allocations.
    pub fn resident_bytes(&self) -> usize {
        std::mem::size_of::<Self>()
            + self.bytes.len()
            + match &self.decoder {
                Decoder::Wave(_) => 0,
                Decoder::Vorbis(decoder) => decoder.resident_bytes(),
            }
    }
}

/// Read single-stream metadata without synthesizing PCM. Later container or
/// packet errors are deferred just as they are by `AudioDecoder::new`.
pub fn probe_stream_audio(bytes: &[u8]) -> Result<AudioInfo, String> {
    check_size(bytes.len())?;
    if bytes.starts_with(b"RIFF") {
        return wav::probe(bytes);
    }
    if bytes.starts_with(b"OggS") {
        return vorbis::Stream::probe(bytes);
    }
    Err("unrecognized audio signature".into())
}

fn check_size(length: usize) -> Result<(), String> {
    if length > MAX_FILE_BYTES {
        return Err("audio file exceeds the byte limit".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encoded_size_limit_includes_its_exact_boundary_without_allocating_input() {
        for length in [0, MAX_FILE_BYTES - 1, MAX_FILE_BYTES] {
            assert!(check_size(length).is_ok(), "length {length}");
        }
        for length in [MAX_FILE_BYTES + 1, usize::MAX] {
            assert_eq!(
                check_size(length).unwrap_err(),
                "audio file exceeds the byte limit",
                "length {length}"
            );
        }
    }
}
