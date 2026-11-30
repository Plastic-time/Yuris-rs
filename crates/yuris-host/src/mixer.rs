//! Deterministic software buffers. No audio device is opened.
//!
//! Gains, their ramps and the resampling follow measurements of the system's
//! DirectSound mixer, see docs/formats/sound.md.

use std::collections::{BTreeMap, VecDeque};
use std::io::{self, Seek, SeekFrom, Write};
use std::sync::Arc;

mod kernel;
use kernel::Kernel;

const MAX_BUFFER_BYTES: usize = 64 * 1024 * 1024;
const MAX_BUFFERS: usize = 4096;
const BLOCK: usize = 512;
/// A changed gain is reached in a straight line over this time.
const RAMP_MS: u32 = 4;
/// A sound cut off while heard dies away over this time, see `soft_cuts`.
const TAIL_MS: u32 = 8;
/// Kernels kept for source rates above the output's.
const MAX_KERNELS: usize = 16;

/// Stereo frames of a mix. Full scale is 1; a sum may go beyond it.
pub trait AudioSink {
    fn frames(&mut self, frames: &[[f32; 2]]) -> io::Result<()>;
}

impl AudioSink for Vec<[f32; 2]> {
    fn frames(&mut self, frames: &[[f32; 2]]) -> io::Result<()> {
        self.extend_from_slice(frames);
        Ok(())
    }
}

/// The source frames around the play cursor: `half - 1` before it, its own,
/// and `half` after it. Stored twice, so that a window is always one slice.
#[derive(Clone)]
struct Window {
    frames: Vec<[f32; 2]>,
    half: usize,
    head: usize,
    /// The play cursor's frame, counted on past the end of the ring.
    center: i128,
}

impl Window {
    fn taps(&self) -> usize {
        self.half * 2
    }
    fn new(half: usize, center: i128, read: impl Fn(i128) -> [f32; 2]) -> Self {
        let mut window = Self {
            frames: vec![[0.0; 2]; half * 4],
            half,
            head: 0,
            center,
        };
        for at in 0..=half as i128 {
            window.push(read(center + at));
        }
        window
    }
    fn push(&mut self, frame: [f32; 2]) {
        let taps = self.taps();
        self.frames[self.head] = frame;
        self.frames[self.head + taps] = frame;
        self.head = (self.head + 1) % taps;
    }
    fn slice(&self) -> &[[f32; 2]] {
        &self.frames[self.head..self.head + self.taps()]
    }
    fn move_to(&mut self, center: i128, read: impl Fn(i128) -> [f32; 2]) {
        let half = self.half as i128;
        let moved = center - self.center;
        let first = if (0..=2 * half).contains(&moved) {
            self.center + half + 1
        } else {
            center - half + 1
        };
        for at in first..=center + half {
            self.push(read(at));
        }
        self.center = center;
    }
    /// Reads what lies ahead again. What was heard stays.
    fn refresh(&mut self, read: impl Fn(i128) -> [f32; 2]) {
        let taps = self.taps();
        self.head = (self.head + self.half) % taps;
        for at in 1..=self.half as i128 {
            self.push(read(self.center + at));
        }
    }
}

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
    gains: [f32; 2],
    /// The gains of the next frame, on their way to `gains`.
    level: [f32; 2],
    step: [f32; 2],
    ramp: u32,
    mixed: bool,
    /// A changed frequency is interpolated over four frames only.
    cubic: bool,
    /// What passing frames through cuts off their positions. It stays off
    /// when the frequency changes, or the sound would jump by it.
    skew: f64,
    window: Option<Window>,
    refresh: bool,
    playing: bool,
}

impl Buffer {
    fn align(&self) -> usize {
        usize::from(self.channels) * usize::from(self.bits / 8)
    }
    fn period(&self) -> i128 {
        (self.bytes.len() / self.align()) as i128 * 1000
    }
    fn gains(&mut self, ramp: u32) {
        let gains = [
            gain(self.volume.saturating_sub(self.pan.max(0))),
            gain(self.volume.saturating_sub(self.pan.saturating_neg().max(0))),
        ];
        if gains == self.gains {
            return;
        }
        self.gains = gains;
        if self.mixed {
            self.ramp = ramp;
            self.step = [0, 1].map(|at| (gains[at] - self.level[at]) / ramp as f32);
        } else {
            self.level = gains;
        }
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
    fn frame(&self, frame: i128) -> [f32; 2] {
        [0, 1].map(|channel| f32::from(self.sample(frame, channel)) / 32768.0)
    }

    /// Adds the frames whose source positions start at `phase` / `scale` and
    /// are `step` / `scale` apart.
    fn mix(
        &mut self,
        out: &mut [[f32; 2]],
        kernel: &Kernel,
        phase: i128,
        step: i128,
        scale: i128,
        start: i128,
    ) {
        self.mixed = true;
        let mut window = self
            .window
            .take()
            .unwrap_or_else(|| Window::new(kernel.half(), start, |at| self.frame(at)));
        if self.ramp == 0 && self.level == [0.0; 2] {
            self.window = Some(window);
            self.refresh = true;
            return;
        }
        if std::mem::take(&mut self.refresh) {
            window.refresh(|at| self.frame(at));
        }
        let exact = step == scale && !self.cubic || step == 0;
        let (step_whole, step_rest) = (step / scale, step % scale);
        let mut whole = phase.div_euclid(scale);
        let mut rest = phase.rem_euclid(scale);
        if exact && step != 0 {
            self.skew = rest as f64 / scale as f64;
        } else if self.cubic {
            let late = phase - (self.skew * scale as f64) as i128;
            whole = late.div_euclid(scale);
            rest = late.rem_euclid(scale);
        }
        for out in out {
            if whole != window.center {
                window.move_to(whole, |at| self.frame(at));
            }
            let frames = window.slice();
            let at = window.half - 1;
            let frame = if exact {
                frames[at]
            } else {
                let fraction = rest as f64 / scale as f64;
                if self.cubic {
                    kernel::cubic(&frames[at - 1..at + 3], fraction as f32)
                } else {
                    kernel.sample(frames, fraction)
                }
            };
            if self.ramp != 0 {
                self.ramp -= 1;
                self.level = if self.ramp == 0 {
                    self.gains
                } else {
                    [0, 1].map(|at| self.level[at] + self.step[at])
                };
            }
            out[0] += frame[0] * self.level[0];
            out[1] += frame[1] * self.level[1];
            whole += step_whole;
            rest += step_rest;
            if rest >= scale {
                rest -= scale;
                whole += 1;
            }
        }
        self.window = Some(window);
    }
}

/// Tenths of a decibel, then a 16-bit factor, as the system computes them.
fn gain(db: i32) -> f32 {
    if db >= 0 {
        return 1.0;
    }
    let tenths = ((db.saturating_neg() - 5) / 10).max(1);
    let factor = (10f64.powf(f64::from(tenths) / -200.0) * 65536.0).floor();
    (factor / 65535.0) as f32
}

/// PCM rings and their physical cursors. The caller preserves the native
/// order of individual control calls, including repeated identical values.
pub struct AudioMixer {
    rate: u32,
    buffers: BTreeMap<Vec<u8>, Buffer>,
    bytes: usize,
    kernels: Vec<(u32, Arc<Kernel>)>,
    audio_ms: i64,
    game_ms: i64,
    interval: (i64, i64, i64, i64),
    written_frames: u64,
    soft_cuts: bool,
    /// What sounds that were cut off still add to the coming frames.
    tail: VecDeque<[f32; 2]>,
}

impl AudioMixer {
    pub fn new(sample_rate: u32) -> Result<Self, String> {
        if !(1000..=200_000).contains(&sample_rate) {
            return Err("invalid mixer output sample rate".into());
        }
        Ok(Self {
            rate: sample_rate,
            buffers: BTreeMap::new(),
            bytes: 0,
            kernels: Vec::new(),
            audio_ms: 0,
            game_ms: 0,
            interval: (0, 0, 0, 0),
            written_frames: 0,
            soft_cuts: false,
            tail: VecDeque::new(),
        })
    }
    pub fn sample_rate(&self) -> u32 {
        self.rate
    }
    /// Stop and release let a sound that is heard die away within `TAIL_MS`
    /// instead of breaking it off, which clicks. Cursors stop at once all the
    /// same. Only for mixers whose two clocks run alike.
    pub fn soft_cuts(&mut self, on: bool) {
        self.soft_cuts = on;
    }
    fn cut(&mut self, id: &[u8]) {
        let Some((id, mut b)) = self.buffers.remove_entry(id) else {
            return;
        };
        if self.soft_cuts && b.playing && b.mixed {
            let rate = i128::from(self.rate);
            let kernel = self.kernel(b.rate);
            // The sound itself stays as it is, should it be played again.
            let before = (b.window.clone(), b.level, b.ramp, b.refresh, b.skew);
            b.ramp = 0;
            let mut tail = vec![[0.0; 2]; (self.rate * TAIL_MS / 1000) as usize];
            let (a0, _, g0, _) = self.interval;
            let now = i128::from(g0) + i128::from(self.audio_ms - a0);
            let late = i128::from(self.written_frames) * 1000 - now * rate;
            let frequency = i128::from(b.frequency);
            b.mix(
                &mut tail,
                &kernel,
                b.phase * rate + late * frequency,
                1000 * frequency,
                1000 * rate,
                b.phase / 1000,
            );
            (b.window, b.level, b.ramp, b.refresh, b.skew) = before;
            let length = tail.len() as f32;
            if self.tail.len() < tail.len() {
                self.tail.resize(tail.len(), [0.0; 2]);
            }
            for (at, (sum, frame)) in self.tail.iter_mut().zip(&tail).enumerate() {
                // Half a cosine, from one down to zero.
                let fade = ((at as f32 / length * std::f32::consts::PI).cos() + 1.0) / 2.0;
                *sum = [0, 1].map(|ch| sum[ch] + frame[ch] * fade);
            }
        }
        b.playing = false;
        self.buffers.insert(id, b);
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
        self.cut(id);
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
                gains: [1.0; 2],
                level: [1.0; 2],
                step: [0.0; 2],
                ramp: 0,
                mixed: false,
                cubic: false,
                skew: 0.0,
                window: None,
                refresh: false,
                playing: false,
            },
        );
        self.bytes = used + bytes;
        Ok(())
    }
    pub fn release(&mut self, id: &[u8]) {
        self.cut(id);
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
    fn ramp(&self) -> u32 {
        self.rate * RAMP_MS / 1000
    }
    /// Failed control requests preserve the previous device value.
    pub fn volume(&mut self, id: &[u8], db: i32) -> bool {
        let ramp = self.ramp();
        let Some(b) = self.buffers.get_mut(id) else {
            return false;
        };
        if !(-10_000..=0).contains(&db) {
            return false;
        }
        b.volume = db;
        b.gains(ramp);
        true
    }
    pub fn pan(&mut self, id: &[u8], db: i32) -> bool {
        let ramp = self.ramp();
        let Some(b) = self.buffers.get_mut(id) else {
            return false;
        };
        if !(-10_000..=10_000).contains(&db) {
            return false;
        }
        b.pan = db;
        b.gains(ramp);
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
        b.cubic |= b.playing || b.frequency != b.rate;
        true
    }
    pub fn play(&mut self, id: &[u8]) {
        if let Some(b) = self.buffers.get_mut(id) {
            b.refresh |= !b.playing;
            b.playing = true;
        }
    }
    pub fn stop(&mut self, id: &[u8]) {
        self.cut(id);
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

    fn kernel(&mut self, source: u32) -> Arc<Kernel> {
        let source = source.max(self.rate);
        if let Some((_, kernel)) = self.kernels.iter().find(|(rate, _)| *rate == source) {
            return kernel.clone();
        }
        if self.kernels.len() == MAX_KERNELS {
            self.kernels.remove(0);
        }
        let kernel = Arc::new(Kernel::new(source, self.rate));
        self.kernels.push((source, kernel.clone()));
        kernel
    }

    pub fn advance(&mut self, audio_ms: i64, out: &mut impl AudioSink) -> io::Result<()> {
        let (a0, a1, g0, g1) = self.interval;
        if audio_ms < self.audio_ms || audio_ms > a1 {
            return Err(io::Error::other("mixer tick outside interval"));
        }
        let delta = i128::from(a1 - a0);
        let game_delta = i128::from(g1 - g0);
        // Every frame before the tick is written here: a refill, Play or Stop
        // at the tick must not reach back to the frame that precedes it.
        let (time, scale) = if delta == 0 {
            (i128::from(g1), 1000)
        } else {
            let time = i128::from(g0) * delta + i128::from(audio_ms - a0) * game_delta;
            (time, delta * 1000)
        };
        let end = (time * i128::from(self.rate) + scale - 1) / scale;
        let end = u64::try_from(end).map_err(|_| io::Error::other("mixer output time overflow"))?;
        let denominator = (game_delta * i128::from(self.rate)).max(1);
        let mut block = [[0f32; 2]; BLOCK];
        while self.written_frames < end {
            let block = &mut block[..(end - self.written_frames).min(BLOCK as u64) as usize];
            block.fill([0.0; 2]);
            let time = i128::from(a0 - self.audio_ms) * denominator
                + (i128::from(self.written_frames) * 1000 - i128::from(g0) * i128::from(self.rate))
                    * delta;
            let mut buffers = std::mem::take(&mut self.buffers);
            for b in buffers.values_mut().filter(|b| b.playing) {
                let kernel = self.kernel(b.rate);
                b.mix(
                    block,
                    &kernel,
                    b.phase * denominator + time * i128::from(b.frequency),
                    1000 * delta * i128::from(b.frequency),
                    1000 * denominator,
                    b.phase / 1000,
                );
            }
            self.buffers = buffers;
            let tail = self.tail.len().min(block.len());
            for (out, frame) in block.iter_mut().zip(self.tail.drain(..tail)) {
                *out = [0, 1].map(|ch| out[ch] + frame[ch]);
            }
            out.frames(block)?;
            self.written_frames += block.len() as u64;
        }
        for b in self.buffers.values_mut().filter(|b| b.playing) {
            let phase = b.phase + i128::from(audio_ms - self.audio_ms) * i128::from(b.frequency);
            let period = b.period();
            b.phase = phase.rem_euclid(period);
            if let Some(window) = &mut b.window {
                window.center -= (phase - b.phase) / 1000;
            }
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

/// Beyond full scale the file clips; a live device leaves that to the system.
impl<W: Write + Seek> AudioSink for PcmWaveWriter<W> {
    fn frames(&mut self, frames: &[[f32; 2]]) -> io::Result<()> {
        let mut bytes = [0; BLOCK * 4];
        for frames in frames.chunks(BLOCK) {
            let bytes = &mut bytes[..frames.len() * 4];
            for (bytes, sample) in bytes
                .as_chunks_mut::<2>()
                .0
                .iter_mut()
                .zip(frames.as_flattened())
            {
                *bytes = ((sample * 32768.0).round() as i16).to_le_bytes();
            }
            self.write_all(bytes)?;
        }
        Ok(())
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
