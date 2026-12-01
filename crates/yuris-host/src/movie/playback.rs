//! Device-paced movie queues. Decoding and conversion have no device calls.
use std::collections::VecDeque;
use std::io;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use super::{AudioBlock, MovieSurface};
use crate::{AudioDevice, AudioDeviceStatus, Limiter, OUTPUT_RATE};

const NS: i64 = 1_000_000_000;
const AUDIO_BYTES: usize = 1024 * 1024;
const AUDIO_AHEAD_NS: i64 = 200_000_000;
const NO_ANCHOR: u64 = u64::MAX;
const TAIL: u32 = OUTPUT_RATE * 8 / 1000;
// The common output limiter delays both ordinary and movie PCM by 5 ms.
const LIMITER_DELAY: u64 = (OUTPUT_RATE * 5 / 1000) as u64;

pub struct PresentedMovie {
    pub pts_ns: i64,
    pub end_ns: i64,
    pub surface: Arc<MovieSurface>,
}

#[derive(Default)]
struct Queues {
    video: VecDeque<PresentedMovie>,
    audio: VecDeque<AudioBlock>,
    audio_bytes: usize,
    video_end: Option<i64>,
    audio_end: Option<i64>,
    video_done: bool,
    audio_done: bool,
    failed: bool,
}

struct Shared {
    queues: Mutex<Queues>,
    audio: bool,
    running: AtomicBool,
    retired: AtomicBool,
    position: AtomicI64,
    anchor: AtomicU64,
    base: AtomicI64,
    origin: super::MediaTime,
    base_frames: AtomicU64,
    position_frames: AtomicU64,
    gain: AtomicU32,
    last_mono: AtomicI64,
    generation: AtomicU64,
}

/// One bounded stream. Clones share the same queues, clock and generation.
#[derive(Clone)]
pub struct MoviePlayback(Arc<Shared>);

impl MoviePlayback {
    pub fn new(start: super::MediaTime, audio: bool, generation: u64, gain: f32) -> Self {
        let start_ns = time_ns(start);
        Self(Arc::new(Shared {
            queues: Mutex::default(),
            audio,
            running: AtomicBool::new(false),
            retired: AtomicBool::new(false),
            position: AtomicI64::new(start_ns),
            base: AtomicI64::new(start_ns),
            anchor: AtomicU64::new(NO_ANCHOR),
            origin: start,
            base_frames: AtomicU64::new(0),
            position_frames: AtomicU64::new(0),
            gain: AtomicU32::new(gain.to_bits()),
            last_mono: AtomicI64::new(-1),
            generation: AtomicU64::new(generation),
        }))
    }
    pub fn generation(&self) -> u64 {
        self.0.generation.load(Ordering::Acquire)
    }
    pub fn position_ns(&self) -> i64 {
        self.0.position.load(Ordering::Acquire)
    }
    pub fn has_audio(&self) -> bool {
        self.0.audio
    }
    pub fn running(&self) -> bool {
        self.0.running.load(Ordering::Acquire)
    }
    pub fn retired(&self) -> bool {
        self.0.retired.load(Ordering::Acquire)
    }
    pub fn volume(&self, gain: f32) {
        self.0.gain.store(gain.to_bits(), Ordering::Release);
    }

    pub fn play(&self, generation: u64) {
        self.0.base.store(self.position_ns(), Ordering::Release);
        self.0.base_frames.store(
            self.0.position_frames.load(Ordering::Acquire),
            Ordering::Release,
        );
        self.0.anchor.store(NO_ANCHOR, Ordering::Release);
        self.0.last_mono.store(-1, Ordering::Release);
        self.0.generation.store(generation, Ordering::Release);
        self.0.running.store(true, Ordering::Release);
    }
    pub fn stop(&self) {
        self.0.running.store(false, Ordering::Release);
        self.0.anchor.store(NO_ANCHOR, Ordering::Release);
    }
    pub fn retire(&self) {
        self.stop();
        self.0.retired.store(true, Ordering::Release);
        let mut queues = self.0.queues.lock().unwrap_or_else(|p| p.into_inner());
        queues.audio.clear();
        queues.audio_bytes = 0;
        queues.video.clear();
    }
    /// The monotonic clock is only an authority for a silent movie. A long
    /// discontinuity counts no time: waking resumes where playback stopped.
    pub fn monotonic(&self, now_ns: i64) {
        if self.0.audio || !self.running() {
            return;
        }
        let old = self.0.last_mono.swap(now_ns, Ordering::AcqRel);
        let delta = now_ns.saturating_sub(old);
        if old >= 0 && (0..=NS).contains(&delta) {
            self.0.position.fetch_add(delta, Ordering::AcqRel);
        }
    }
    pub fn wants_video(&self) -> bool {
        let q = self.0.queues.lock().unwrap_or_else(|p| p.into_inner());
        q.video.len() < 2 && !q.video_done
    }
    pub fn wants_audio(&self) -> bool {
        let q = self.0.queues.lock().unwrap_or_else(|p| p.into_inner());
        !q.audio_done
            && q.audio_bytes < AUDIO_BYTES / 2
            && q.audio_end
                .is_none_or(|end| end - self.position_ns() < AUDIO_AHEAD_NS)
    }
    pub fn queue_video(&self, frame: PresentedMovie) {
        let mut q = self.0.queues.lock().unwrap_or_else(|p| p.into_inner());
        q.video_end = Some(frame.end_ns);
        if !self.retired() {
            q.video.push_back(frame);
        }
    }
    pub fn queue_audio(&self, block: AudioBlock, pts_ns: i64) -> io::Result<()> {
        if block.channels == 0
            || block.sample_rate == 0
            || !block
                .samples
                .len()
                .is_multiple_of(usize::from(block.channels))
        {
            return Err(io::Error::other("invalid movie PCM format"));
        }
        let size = block
            .samples
            .capacity()
            .checked_mul(4)
            .ok_or_else(|| io::Error::other("movie PCM storage overflow"))?;
        let mut q = self.0.queues.lock().unwrap_or_else(|p| p.into_inner());
        if size > AUDIO_BYTES.saturating_sub(q.audio_bytes) {
            return Err(io::Error::other(
                "movie PCM queue exceeds its storage budget",
            ));
        }
        let frames = block.samples.len() / usize::from(block.channels);
        q.audio_end =
            Some(pts_ns.saturating_add(frames as i64 * NS / i64::from(block.sample_rate)));
        if !self.retired() {
            q.audio_bytes += size;
            q.audio.push_back(block);
        }
        Ok(())
    }
    pub fn video_done(&self, failed: bool) {
        let mut q = self.0.queues.lock().unwrap_or_else(|p| p.into_inner());
        q.video_done = true;
        q.failed |= failed;
    }
    pub fn audio_done(&self, failed: bool) {
        let mut q = self.0.queues.lock().unwrap_or_else(|p| p.into_inner());
        q.audio_done = true;
        q.failed |= failed;
    }
    /// A window never waits for a decoder holding this lock. All expired
    /// presentations are discarded, but every reference picture was decoded.
    pub fn take_video(&self) -> Option<PresentedMovie> {
        let mut q = self.0.queues.try_lock().ok()?;
        let now = self.position_ns();
        let mut frame = None;
        while q.video.front().is_some_and(|v| v.pts_ns <= now) {
            frame = q.video.pop_front();
        }
        frame
    }
    pub fn completed(&self) -> Option<bool> {
        if !self.running() {
            return None;
        }
        let q = self.0.queues.try_lock().ok()?;
        let end = q.video_end.into_iter().chain(q.audio_end).max();
        (q.video_done && q.audio_done && end.is_none_or(|end| self.position_ns() >= end))
            .then_some(q.failed)
    }
    pub fn queue_levels(&self) -> (usize, usize) {
        let q = self.0.queues.lock().unwrap_or_else(|p| p.into_inner());
        (q.video.len(), q.audio_bytes)
    }
}

#[derive(Clone, Default)]
pub struct MovieAudioBus(Arc<Mutex<Option<MoviePlayback>>>);
impl MovieAudioBus {
    pub fn set(&self, playback: MoviePlayback) {
        *self.0.lock().unwrap_or_else(|p| p.into_inner()) = Some(playback);
    }
    pub fn clear(&self) {
        *self.0.lock().unwrap_or_else(|p| p.into_inner()) = None;
    }
    fn current(&self) -> Option<MoviePlayback> {
        self.0.lock().unwrap_or_else(|p| p.into_inner()).clone()
    }
}

/// Inserts movie PCM after the ordinary mix's device-rate correction and before
/// the common limiter. Its clock is exactly the device's consumed frame count.
/// The original software mixer, output queue and single device remain in use.
pub struct MovieDevice<D> {
    inner: D,
    bus: MovieAudioBus,
    voice: Option<MoviePlayback>,
    generation: u64,
    submitted: u64,
    played: u64,
    last: [f32; 2],
    tail: u32,
    level: f32,
    limiter: Limiter,
    pending: Vec<[f32; 2]>,
    pending_at: usize,
}

impl<D> MovieDevice<D> {
    pub fn new(inner: D, bus: MovieAudioBus) -> Self {
        Self {
            inner,
            bus,
            voice: None,
            generation: 0,
            submitted: 0,
            played: 0,
            last: [0.0; 2],
            tail: 0,
            level: 0.0,
            limiter: Limiter::default(),
            pending: Vec::new(),
            pending_at: 0,
        }
    }
    fn update_voice(&mut self) {
        let next = self.bus.current().filter(|v| v.running() && !v.retired());
        let same = self
            .voice
            .as_ref()
            .zip(next.as_ref())
            .is_some_and(|(a, b)| Arc::ptr_eq(&a.0, &b.0) && self.generation == b.generation());
        if same || self.voice.is_none() && next.is_none() {
            return;
        }
        self.tail = if self.last == [0.0; 2] { 0 } else { TAIL };
        self.voice = next;
        self.generation = self.voice.as_ref().map_or(0, MoviePlayback::generation);
        self.level = 0.0;
    }
    fn mix(&mut self, frames: &mut [[f32; 2]]) {
        self.update_voice();
        let voice = self.voice.clone();
        let mut queues = voice
            .as_ref()
            .map(|v| v.0.queues.lock().unwrap_or_else(|p| p.into_inner()));
        for (index, out) in frames.iter_mut().enumerate() {
            if self.tail != 0 {
                let gain =
                    (1.0 - (std::f32::consts::PI * self.tail as f32 / TAIL as f32).cos()) * 0.5;
                for (out, last) in out.iter_mut().zip(self.last) {
                    *out += last * gain;
                }
                self.tail -= 1;
                continue;
            }
            let Some(voice) = &voice else {
                self.last = [0.0; 2];
                continue;
            };
            let at = self.submitted + index as u64;
            let anchor = match voice.0.anchor.compare_exchange(
                NO_ANCHOR,
                at,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => at,
                Err(anchor) => anchor,
            };
            let source_frame = voice
                .0
                .base_frames
                .load(Ordering::Acquire)
                .saturating_add(at.saturating_sub(anchor));
            let q = queues.as_mut().unwrap();
            // Retain already submitted PCM until it has actually been heard,
            // including the source window needed by STOP/resume.
            let heard = voice.position_ns();
            while q.audio.front().is_some_and(|b| block_end(b) < heard) {
                q.audio_bytes -= q.audio.pop_front().unwrap().samples.capacity() * 4;
            }
            let sample = q
                .audio
                .iter()
                .find_map(|b| sample(b, voice.0.origin, source_frame))
                .unwrap_or([0.0; 2]);
            let target = f32::from_bits(voice.0.gain.load(Ordering::Acquire));
            let step = 1.0 / (OUTPUT_RATE * 4 / 1000) as f32;
            self.level += (target - self.level).clamp(-step, step);
            self.last = sample.map(|value| value.clamp(-1.0, 1.0) * self.level);
            for (out, value) in out.iter_mut().zip(self.last) {
                *out += value;
            }
        }
        self.limiter.apply(frames);
        for frame in frames {
            for value in frame {
                *value = value.clamp(-1.0, 1.0);
            }
        }
    }
    fn consumed(&mut self, played: u64) {
        if let Some(voice) = &self.voice {
            let anchor = voice.0.anchor.load(Ordering::Acquire);
            if anchor != NO_ANCHOR && voice.running() {
                // A device discontinuity after sleep keeps the last media PTS.
                if played.saturating_sub(self.played) > u64::from(OUTPUT_RATE) {
                    voice.0.base.store(voice.position_ns(), Ordering::Release);
                    voice.0.base_frames.store(
                        voice.0.position_frames.load(Ordering::Acquire),
                        Ordering::Release,
                    );
                    voice.0.anchor.store(played, Ordering::Release);
                } else {
                    let elapsed = played.saturating_sub(anchor.saturating_add(LIMITER_DELAY));
                    let total = voice
                        .0
                        .base_frames
                        .load(Ordering::Acquire)
                        .saturating_add(elapsed);
                    let ns = (u128::from(elapsed) * NS as u128 / u128::from(OUTPUT_RATE))
                        .min(i64::MAX as u128) as i64;
                    let now = voice.0.base.load(Ordering::Acquire).saturating_add(ns);
                    voice.0.position.store(now, Ordering::Release);
                    voice.0.position_frames.store(total, Ordering::Release);
                }
            }
        }
        self.played = played;
    }
}

fn block_end(block: &AudioBlock) -> i64 {
    let pts = time_ns(block.timing.pts);
    pts.saturating_add(
        (block.samples.len() / usize::from(block.channels)) as i64 * NS
            / i64::from(block.sample_rate),
    )
}

fn sample(block: &AudioBlock, origin: super::MediaTime, output_frame: u64) -> Option<[f32; 2]> {
    let delta = origin.checked_sub(block.timing.pts).ok()?;
    let ticks = i128::from(delta.ticks())
        .checked_mul(i128::from(OUTPUT_RATE))?
        .checked_add(i128::from(output_frame).checked_mul(i128::from(delta.rate()))?)?;
    if ticks < 0 {
        return None;
    }
    let phase = ticks.checked_mul(i128::from(block.sample_rate))?;
    let frame =
        usize::try_from(phase / (i128::from(delta.rate()) * i128::from(OUTPUT_RATE))).ok()?;
    let channels = usize::from(block.channels);
    let values = block
        .samples
        .get(frame.checked_mul(channels)?..)?
        .get(..channels)?;
    Some(if channels == 1 {
        [values[0]; 2]
    } else {
        [values[0], values[1]]
    })
}

pub fn time_ns(time: super::MediaTime) -> i64 {
    (i128::from(time.ticks()) * i128::from(NS) / i128::from(time.rate()))
        .clamp(i128::from(i64::MIN), i128::from(i64::MAX)) as i64
}

impl<D: AudioDevice> AudioDevice for MovieDevice<D> {
    fn open(&mut self) -> io::Result<()> {
        self.inner.open()?;
        self.submitted = 0;
        self.played = 0;
        self.pending.clear();
        self.pending_at = 0;
        self.limiter = Limiter::default();
        if let Some(voice) = &self.voice {
            voice.0.base.store(voice.position_ns(), Ordering::Release);
            voice.0.anchor.store(NO_ANCHOR, Ordering::Release);
        }
        Ok(())
    }
    fn status(&mut self) -> io::Result<AudioDeviceStatus> {
        let status = self.inner.status()?;
        self.consumed(status.played_frames);
        self.submitted = self.submitted.max(status.played_frames);
        Ok(status)
    }
    fn write(&mut self, frames: &[[f32; 2]]) -> io::Result<usize> {
        if self.pending.is_empty() {
            // AudioOutput writes no more than 10 ms. A malicious device never
            // causes allocation proportional to its claimed writable count.
            if frames.len() > OUTPUT_RATE as usize / 100 {
                return Err(io::Error::other("oversized audio write"));
            }
            self.pending.extend_from_slice(frames);
            let mut pcm = std::mem::take(&mut self.pending);
            self.mix(&mut pcm);
            self.pending = pcm;
            self.pending_at = 0;
        }
        let count = self.inner.write(&self.pending[self.pending_at..])?;
        if count > self.pending.len() - self.pending_at {
            return Err(io::Error::other("invalid movie output write count"));
        }
        self.pending_at += count;
        self.submitted += count as u64;
        if self.pending_at == self.pending.len() {
            self.pending.clear();
            self.pending_at = 0;
        }
        Ok(count)
    }
    fn close(&mut self) {
        self.inner.close();
    }
}

#[cfg(test)]
mod tests;
