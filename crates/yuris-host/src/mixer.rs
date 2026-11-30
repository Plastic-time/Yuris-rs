//! Deterministic software buffers. No audio device is opened.

use std::collections::BTreeMap;
use std::io::{self, Seek, SeekFrom, Write};

const MAX_BUFFER_BYTES: usize = 64 * 1024 * 1024;
const MAX_BUFFERS: usize = 4096;
const ONE: i64 = 1 << 30;

struct Buffer {
    bytes: Vec<u8>,
    rate: u32,
    channels: u16,
    bits: u16,
    frequency: u32,
    // Source frames times 1000. Only this buffer advances its physical cursor.
    phase: i128,
    volume: i32,
    pan: i32,
    gains: [i64; 2],
    playing: bool,
    play_ms: i64,
}

impl Buffer {
    fn align(&self) -> usize {
        usize::from(self.channels) * usize::from(self.bits / 8)
    }
    fn period(&self) -> i128 {
        (self.bytes.len() / self.align()) as i128 * 1000
    }
    fn gains(&mut self) {
        self.gains = [
            attenuation(self.volume.saturating_sub(self.pan.max(0))),
            attenuation(self.volume.saturating_sub(self.pan.saturating_neg().max(0))),
        ];
    }
    fn sample(&self, frame: i128, channel: usize) -> i16 {
        let frames = self.bytes.len() / self.align();
        let frame = frame.rem_euclid(frames as i128) as usize;
        let channel = if self.channels == 1 { 0 } else { channel };
        let offset = frame * self.align() + channel * usize::from(self.bits / 8);
        if self.bits == 8 {
            return (i16::from(self.bytes[offset]) - 128) << 8;
        }
        // The low bits of wider samples are not mixed.
        let end = offset + usize::from(self.bits / 8);
        i16::from_le_bytes([self.bytes[end - 2], self.bytes[end - 1]])
    }
}

fn attenuation(db: i32) -> i64 {
    if db <= -10_000 {
        0
    } else {
        (10f64.powf(f64::from(db.min(0)) / 2000.0) * ONE as f64).round_ties_even() as i64
    }
}

/// PCM rings and their physical cursors. The caller preserves the native
/// order of individual control calls, including repeated identical values.
pub struct AudioMixer {
    rate: u32,
    buffers: BTreeMap<Vec<u8>, Buffer>,
    bytes: usize,
    audio_ms: i64,
    game_ms: i64,
    interval: (i64, i64, i64, i64),
    written_frames: u64,
}

impl AudioMixer {
    pub fn new(sample_rate: u32) -> Result<Self, String> {
        if sample_rate == 0 || sample_rate > 200_000 {
            return Err("invalid mixer output sample rate".into());
        }
        Ok(Self {
            rate: sample_rate,
            buffers: BTreeMap::new(),
            bytes: 0,
            audio_ms: 0,
            game_ms: 0,
            interval: (0, 0, 0, 0),
            written_frames: 0,
        })
    }
    pub fn sample_rate(&self) -> u32 {
        self.rate
    }

    pub fn create(
        &mut self,
        id: &[u8],
        rate: u32,
        channels: u16,
        bits: u16,
        bytes: usize,
    ) -> Result<(), String> {
        if !(100..=200_000).contains(&rate)
            || !matches!(channels, 1 | 2)
            || !matches!(bits, 8 | 16 | 24 | 32)
        {
            return Err("unsupported mixer buffer format".into());
        }
        let align = usize::from(channels) * usize::from(bits / 8);
        let used = self.bytes - self.buffers.get(id).map_or(0, |b| b.bytes.len());
        if bytes == 0
            || !bytes.is_multiple_of(align)
            || bytes > MAX_BUFFER_BYTES.saturating_sub(used)
            || !self.buffers.contains_key(id) && self.buffers.len() == MAX_BUFFERS
        {
            return Err("mixer buffer allocation limit".into());
        }
        let mut storage = Vec::new();
        storage
            .try_reserve_exact(bytes)
            .map_err(|_| "mixer allocation failed")?;
        // DirectSound creates silent rings.
        storage.resize(bytes, if bits == 8 { 128 } else { 0 });
        self.buffers.insert(
            id.to_vec(),
            Buffer {
                bytes: storage,
                rate,
                channels,
                bits,
                frequency: rate,
                phase: 0,
                volume: 0,
                pan: 0,
                gains: [ONE; 2],
                playing: false,
                play_ms: 0,
            },
        );
        self.bytes = used + bytes;
        Ok(())
    }
    pub fn release(&mut self, id: &[u8]) {
        if let Some(buffer) = self.buffers.remove(id) {
            self.bytes -= buffer.bytes.len();
        }
    }
    pub fn write(&mut self, id: &[u8], offset: usize, bytes: &[u8]) -> Result<(), String> {
        let buffer = self.buffers.get_mut(id).ok_or("missing mixer buffer")?;
        let end = offset
            .checked_add(bytes.len())
            .ok_or("mixer write overflow")?;
        buffer
            .bytes
            .get_mut(offset..end)
            .ok_or("mixer write outside ring")?
            .copy_from_slice(bytes);
        Ok(())
    }
    /// Failed control requests preserve the previous device value.
    pub fn volume(&mut self, id: &[u8], db: i32) -> bool {
        let Some(b) = self.buffers.get_mut(id) else {
            return false;
        };
        if !(-10_000..=0).contains(&db) {
            return false;
        }
        b.volume = db;
        b.gains();
        true
    }
    pub fn pan(&mut self, id: &[u8], db: i32) -> bool {
        let Some(b) = self.buffers.get_mut(id) else {
            return false;
        };
        if !(-10_000..=10_000).contains(&db) {
            return false;
        }
        b.pan = db;
        b.gains();
        true
    }
    pub fn frequency(&mut self, id: &[u8], hz: u32) -> bool {
        let Some(b) = self.buffers.get_mut(id) else {
            return false;
        };
        if hz != 0 && !(100..=200_000).contains(&hz) {
            return false;
        }
        b.frequency = if hz == 0 { b.rate } else { hz };
        true
    }
    pub fn play(&mut self, id: &[u8]) {
        if let Some(b) = self.buffers.get_mut(id) {
            if !b.playing {
                b.play_ms = self.audio_ms;
            }
            b.playing = true;
        }
    }
    pub fn stop(&mut self, id: &[u8]) {
        if let Some(b) = self.buffers.get_mut(id) {
            b.playing = false;
        }
    }
    pub fn cursor(&self, id: &[u8]) -> Option<(u64, u16)> {
        self.buffers.get(id).map(|b| {
            (
                (b.phase / 1000) as u64 * b.align() as u64,
                (b.phase % 1000) as u16,
            )
        })
    }

    /// Audio-only busy-poll time moves cursors without lengthening the WAV.
    pub fn interval(&mut self, audio_ms: i64, game_ms: i64) -> Result<(), String> {
        if audio_ms < self.audio_ms || game_ms < self.game_ms {
            return Err("mixer clock moved backwards".into());
        }
        self.interval = (self.audio_ms, audio_ms, self.game_ms, game_ms);
        Ok(())
    }

    /// Linear interpolation and integer truncation are offline policies.
    /// DirectSound does not specify its internal resampling or quantization.
    pub fn advance(&mut self, audio_ms: i64, out: &mut impl Write) -> io::Result<()> {
        let (a0, a1, g0, g1) = self.interval;
        if audio_ms < self.audio_ms || audio_ms > a1 {
            return Err(io::Error::other("mixer tick outside interval"));
        }
        let delta = i128::from(a1 - a0);
        let game_delta = i128::from(g1 - g0);
        let end = if delta == 0 {
            i128::from(g1) * i128::from(self.rate) / 1000
        } else {
            (i128::from(g0) * delta + i128::from(audio_ms - a0) * game_delta)
                * i128::from(self.rate)
                / (delta * 1000)
        };
        let end = u64::try_from(end).map_err(|_| io::Error::other("mixer output time overflow"))?;
        let mut chunk = [0u8; 2048 * 4];
        while self.written_frames < end {
            let frames = (end - self.written_frames).min(2048) as usize;
            let denominator = (game_delta * i128::from(self.rate)).max(1);
            for (index, frame) in chunk[..frames * 4]
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .enumerate()
            {
                let output_frame = i128::from(self.written_frames) + index as i128;
                let time = i128::from(a0 - self.audio_ms) * denominator
                    + (output_frame * 1000 - i128::from(g0) * i128::from(self.rate)) * delta;
                let mut mixed = [0i64; 2];
                for b in self.buffers.values().filter(|b| b.playing) {
                    // The floored control frame can precede Play by a fraction
                    // of a frame. Never interpolate into its unplayed prefix.
                    let time = time.max(i128::from(b.play_ms - self.audio_ms) * denominator);
                    let phase = b.phase * denominator + time * i128::from(b.frequency);
                    let scale = 1000 * denominator;
                    let source = phase.div_euclid(scale);
                    let fraction = phase.rem_euclid(scale);
                    for (channel, sum) in mixed.iter_mut().enumerate() {
                        let first = i128::from(b.sample(source, channel));
                        let second = i128::from(b.sample(source + 1, channel));
                        let sample = first * scale + (second - first) * fraction;
                        *sum += (sample * i128::from(b.gains[channel]) / (scale * i128::from(ONE)))
                            as i64;
                    }
                }
                for (sample, dst) in mixed
                    .into_iter()
                    .zip(frame.as_chunks_mut::<2>().0.iter_mut())
                {
                    dst.copy_from_slice(&(sample.clamp(-32768, 32767) as i16).to_le_bytes());
                }
            }
            out.write_all(&chunk[..frames * 4])?;
            self.written_frames += frames as u64;
        }
        for b in self.buffers.values_mut().filter(|b| b.playing) {
            b.phase = (b.phase + i128::from(audio_ms - self.audio_ms) * i128::from(b.frequency))
                .rem_euclid(b.period());
        }
        self.audio_ms = audio_ms;
        if audio_ms == a1 {
            self.game_ms = g1;
        }
        Ok(())
    }
}

/// Streaming RIFF writer; no PCM is retained. The length limit is checked
/// before each write and the header is patched only when finished.
pub struct PcmWaveWriter<W> {
    output: W,
    bytes: u32,
}

impl<W: Write + Seek> PcmWaveWriter<W> {
    pub fn new(mut output: W, rate: u32) -> io::Result<Self> {
        let byte_rate = rate
            .checked_mul(4)
            .filter(|_| rate > 0)
            .ok_or_else(|| io::Error::other("WAV sample rate overflow"))?;
        output.write_all(b"RIFF\0\0\0\0WAVEfmt \x10\0\0\0\x01\0\x02\0")?;
        output.write_all(&rate.to_le_bytes())?;
        output.write_all(&byte_rate.to_le_bytes())?;
        output.write_all(&[4, 0, 16, 0])?;
        output.write_all(b"data\0\0\0\0")?;
        Ok(Self { output, bytes: 0 })
    }
    pub fn finish(mut self) -> io::Result<W> {
        self.output.seek(SeekFrom::Start(4))?;
        self.output.write_all(&(36 + self.bytes).to_le_bytes())?;
        self.output.seek(SeekFrom::Start(40))?;
        self.output.write_all(&self.bytes.to_le_bytes())?;
        self.output.seek(SeekFrom::End(0))?;
        self.output.flush()?;
        Ok(self.output)
    }
}

impl<W: Write + Seek> Write for PcmWaveWriter<W> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let added = u32::try_from(bytes.len())
            .ok()
            .and_then(|n| self.bytes.checked_add(n))
            .filter(|&n| n <= u32::MAX - 36 && n % 4 == 0)
            .ok_or_else(|| io::Error::other("WAV PCM length exceeds RIFF or frame bounds"))?;
        self.output.write_all(bytes)?;
        self.bytes = added;
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        self.output.flush()
    }
}

#[cfg(test)]
mod tests;
