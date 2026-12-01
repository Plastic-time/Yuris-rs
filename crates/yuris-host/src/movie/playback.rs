//! Device-paced movie queues. Decoding and conversion have no device calls.
use std::collections::VecDeque;
use std::io;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use super::{AudioBlock, MovieSurface};
use crate::{AudioDevice, AudioDeviceStatus, Limiter, OUTPUT_RATE};

const NS: i64 = 1_000_000_000;
const AUDIO_BYTES: usize = 1024 * 1024;
/// Of this the device holds an eighth of a second. The rest covers the time one
/// picture takes to decode and convert.
const AUDIO_AHEAD_NS: i64 = 500_000_000;
/// A device that reports nothing for this long no longer paces the movie.
const DEVICE_WAIT_NS: i64 = 500_000_000;
const NO_ANCHOR: u64 = u64::MAX;
const TAIL: u32 = OUTPUT_RATE * 8 / 1000;
// The common output limiter delays both ordinary and movie PCM by 5 ms.
const LIMITER_DELAY: u64 = (OUTPUT_RATE * 5 / 1000) as u64;

pub struct PresentedMovie {
    pub pts_ns: i64,
    pub end_ns: i64,
    pub surface: Arc<MovieSurface>,
}

struct Queues {
    video: VecDeque<PresentedMovie>,
    audio: VecDeque<AudioBlock>,
    audio_bytes: usize,
    video_end: Option<i64>,
    audio_end: Option<i64>,
    video_done: bool,
    audio_done: bool,
    video_failed: bool,
    audio_failed: bool,
    /// The picture the window took last, at the size it was made for.
    shown: Option<(i64, (u32, u32))>,
    refreshed: Option<PresentedMovie>,
    target: (u32, u32),
}
impl Default for Queues {
    fn default() -> Self {
        Self {
            video: VecDeque::with_capacity(2),
            audio: VecDeque::with_capacity(256),
            audio_bytes: 0,
            video_end: None,
            audio_end: None,
            video_done: false,
            audio_done: false,
            video_failed: false,
            audio_failed: false,
            shown: None,
            refreshed: None,
            target: (1, 1),
        }
    }
}

impl Queues {
    fn drop_audio(&mut self, heard: i64) {
        while self.audio.front().is_some_and(|b| block_end(b) < heard) {
            self.audio_bytes -= self.audio.pop_front().unwrap().samples.capacity() * 4;
        }
    }
}

struct Shared {
    queues: Mutex<Queues>,
    audio: bool,
    running: AtomicBool,
    stopped: AtomicBool,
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
    /// Counts the device's progress, and the worker's last look at it.
    heard: AtomicU64,
    watch: Mutex<(u64, i64)>,
    /// Whether there is a device to wait for, and whether it may still begin.
    device: AtomicBool,
    begins: AtomicBool,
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
            stopped: AtomicBool::new(false),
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
            heard: AtomicU64::new(0),
            watch: Mutex::new((0, i64::MIN)),
            device: AtomicBool::new(true),
            begins: AtomicBool::new(true),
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
    pub fn stopped(&self) -> bool {
        self.0.stopped.load(Ordering::Acquire)
    }
    pub fn target_size(&self) -> (u32, u32) {
        self.queues().target
    }
    fn queues(&self) -> MutexGuard<'_, Queues> {
        self.0.queues.lock().unwrap_or_else(|p| p.into_inner())
    }
    pub fn seek_ns(&self, position: i64) {
        let position = position.max(time_ns(self.0.origin));
        let delta = i128::from(position) - i128::from(time_ns(self.0.origin));
        let frames = (delta * i128::from(OUTPUT_RATE) + i128::from(NS) / 2) / i128::from(NS);
        self.0.position.store(position, Ordering::Release);
        self.0
            .position_frames
            .store(frames as u64, Ordering::Release);
    }
    /// The next device frame plays this position.
    fn anchor(&self) {
        self.0.base.store(self.position_ns(), Ordering::Release);
        self.0.base_frames.store(
            self.0.position_frames.load(Ordering::Acquire),
            Ordering::Release,
        );
        self.0.anchor.store(NO_ANCHOR, Ordering::Release);
    }
    fn heard(&self) {
        self.0.device.store(true, Ordering::Release);
        self.0.heard.fetch_add(1, Ordering::AcqRel);
    }
    pub fn volume(&self, gain: f32) {
        self.0.gain.store(gain.to_bits(), Ordering::Release);
    }

    pub fn play(&self, generation: u64) {
        if self.running() {
            self.0.generation.store(generation, Ordering::Release);
            return;
        }
        self.anchor();
        *self.0.watch.lock().unwrap_or_else(|p| p.into_inner()) = (0, i64::MIN);
        self.0.last_mono.store(-1, Ordering::Release);
        self.0.generation.store(generation, Ordering::Release);
        self.0.stopped.store(false, Ordering::Release);
        self.0.running.store(true, Ordering::Release);
    }
    pub fn stop(&self) {
        self.0.running.store(false, Ordering::Release);
        self.0.stopped.store(true, Ordering::Release);
        self.0.anchor.store(NO_ANCHOR, Ordering::Release);
        let mut queues = self.queues();
        queues.audio.clear();
        queues.audio_bytes = 0;
        queues.video.clear();
    }
    pub fn retire(&self) {
        self.0.retired.store(true, Ordering::Release);
        self.stop();
    }
    /// The window goes on with this playback and still has the other's picture.
    pub fn follow(&self, other: &MoviePlayback) -> Option<i64> {
        let shown = other.queues().shown;
        self.queues().shown = shown;
        shown.map(|(pts, _)| pts)
    }
    /// Pictures of the old size stay until the worker has made them again.
    pub fn resize(&self, size: (u32, u32)) {
        self.queues().target = super::present::surface_size(size);
    }
    /// A picture the window has or will take that is not of its size.
    pub fn stale(&self) -> Option<i64> {
        let q = self.queues();
        let queued = q.video.iter().map(|v| (v.pts_ns, v.surface.size));
        let shown = q.refreshed.as_ref().map(|v| (v.pts_ns, v.surface.size));
        queued
            .chain(shown.or(q.shown))
            .find(|(_, size)| *size != q.target)
            .map(|(pts, _)| pts)
    }
    pub fn refresh(&self, pts_ns: i64, surface: Arc<MovieSurface>) {
        let mut q = self.queues();
        let target = q.target;
        let mut queued = q.video.iter_mut();
        let queued = queued.find(|v| v.pts_ns == pts_ns && v.surface.size != target);
        if let Some(queued) = queued {
            queued.surface = surface;
        } else if q.shown.is_some_and(|(pts, _)| pts == pts_ns) && !self.retired() {
            q.refreshed = Some(PresentedMovie {
                pts_ns,
                end_ns: pts_ns,
                surface,
            });
        }
    }
    /// The clock of a silent movie, of one without a device, and of one whose
    /// device has not moved for half a second. A long discontinuity counts no
    /// time: waking resumes where playback stopped.
    pub fn monotonic(&self, now_ns: i64) {
        if !self.running() {
            return;
        }
        let heard = self.0.heard.load(Ordering::Acquire);
        if self.0.audio {
            let mut watch = self.0.watch.lock().unwrap_or_else(|p| p.into_inner());
            if watch.0 != heard || watch.1 == i64::MIN {
                *watch = (heard, now_ns);
            }
            let waits = self.0.device.load(Ordering::Acquire);
            if waits && now_ns.saturating_sub(watch.1) < DEVICE_WAIT_NS {
                self.0.last_mono.store(now_ns, Ordering::Release);
                return;
            }
        }
        let old = self.0.last_mono.swap(now_ns, Ordering::AcqRel);
        let delta = now_ns.saturating_sub(old);
        if old < 0 || !(0..=NS).contains(&delta) {
            return;
        }
        if self.0.audio {
            // The device thread begins and reports with this lock held. What it
            // has begun is not moved.
            let mut q = self.queues();
            if self.0.heard.load(Ordering::Acquire) != heard {
                return;
            }
            self.seek_ns(self.position_ns().saturating_add(delta));
            self.anchor();
            q.drop_audio(self.position_ns());
        } else {
            self.0.position.fetch_add(delta, Ordering::AcqRel);
        }
    }
    pub fn wants_video(&self) -> bool {
        let q = self.queues();
        q.video.len() < 2 && !q.video_done
    }
    pub fn wants_audio(&self) -> bool {
        let q = self.queues();
        !q.audio_done
            && q.audio.len() < 256
            && q.audio_bytes < AUDIO_BYTES / 2
            && q.audio_end
                .is_none_or(|end| end - self.position_ns() < AUDIO_AHEAD_NS)
    }
    /// A stopped movie takes no pictures.
    pub fn queue_video(&self, frame: PresentedMovie) -> bool {
        // Storage is reserved at construction. No conversion or allocation
        // happens while a queue lock can be held against the window's retire.
        let mut q = self.queues();
        q.video_end = Some(frame.end_ns);
        if self.retired() || self.stopped() {
            return false;
        }
        if q.video.len() == 2 {
            q.video.pop_front();
        }
        q.video.push_back(frame);
        true
    }
    pub fn queue_audio(&self, block: AudioBlock, pts_ns: i64) -> io::Result<()> {
        if block.sample_rate != OUTPUT_RATE
            || block.channels == 0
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
        let mut q = self.queues();
        if size > AUDIO_BYTES.saturating_sub(q.audio_bytes) || q.audio.len() == 256 {
            return Err(io::Error::other(
                "movie PCM queue exceeds its storage budget",
            ));
        }
        let frames = block.samples.len() / usize::from(block.channels);
        q.audio_end =
            Some(pts_ns.saturating_add(frames as i64 * NS / i64::from(block.sample_rate)));
        if !self.retired() && !self.stopped() {
            q.audio_bytes += size;
            q.audio.push_back(block);
        }
        Ok(())
    }
    pub fn video_done(&self, failed: bool) {
        let mut q = self.queues();
        q.video_done = true;
        q.video_failed |= failed;
    }
    pub fn audio_done(&self, failed: bool) {
        let mut q = self.queues();
        q.audio_done = true;
        q.audio_failed |= failed;
    }
    /// A window never waits for a decoder holding this lock. All expired
    /// presentations are discarded, but every reference picture was decoded.
    pub fn take_video(&self) -> Option<PresentedMovie> {
        let mut q = self.0.queues.try_lock().ok()?;
        let now = self.position_ns();
        let mut frame = None;
        while q.video.front().is_some_and(|v| v.pts_ns <= now) {
            frame = q.video.pop_front();
            q.refreshed = None;
        }
        let frame = frame.or_else(|| q.refreshed.take());
        if let Some(frame) = &frame {
            q.shown = Some((frame.pts_ns, frame.surface.size));
        }
        frame
    }
    pub fn completed(&self) -> Option<bool> {
        if !self.running() {
            return None;
        }
        let q = self.0.queues.try_lock().ok()?;
        let end = q.video_end.into_iter().chain(q.audio_end).max();
        let failed = q.video_failed && (q.audio_failed || !self.0.audio)
            || q.audio_failed && q.video_end.is_none();
        (q.video_done && q.audio_done && end.is_none_or(|end| self.position_ns() >= end))
            .then_some(failed)
    }
    pub fn queue_levels(&self) -> (usize, usize) {
        let q = self.queues();
        (q.video.len(), q.audio_bytes)
    }
}

#[derive(Clone, Default)]
pub struct MovieAudioBus(Arc<Mutex<[Option<MoviePlayback>; 2]>>, Arc<AtomicBool>);
impl MovieAudioBus {
    pub fn set(&self, playback: MoviePlayback) {
        self.set_slot(0, playback);
    }
    pub fn set_slot(&self, index: usize, playback: MoviePlayback) -> bool {
        let mut slots = self.0.lock().unwrap_or_else(|p| p.into_inner());
        let Some(slot) = slots.get_mut(index) else {
            return false;
        };
        let device = self.1.load(Ordering::Acquire);
        playback.0.device.store(device, Ordering::Release);
        *slot = Some(playback);
        true
    }
    pub fn clear_slot(&self, index: usize) {
        if let Some(slot) = self
            .0
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get_mut(index)
        {
            *slot = None;
        }
    }
    pub fn clear(&self) {
        *self.0.lock().unwrap_or_else(|p| p.into_inner()) = [None, None];
    }
    fn current(&self) -> [Option<MoviePlayback>; 2] {
        self.0.lock().unwrap_or_else(|p| p.into_inner()).clone()
    }
}

/// Inserts movie PCM after the ordinary mix's device-rate correction and before
/// the common limiter. Its clock is exactly the device's consumed frame count.
/// The original software mixer, output queue and single device remain in use.
pub struct MovieDevice<D> {
    inner: D,
    bus: MovieAudioBus,
    voices: [MovieVoice; 2],
    submitted: u64,
    limiter: Limiter,
    pending: Vec<[f32; 2]>,
    pending_at: usize,
}
impl<D> MovieDevice<D> {
    pub fn new(inner: D, bus: MovieAudioBus) -> Self {
        Self {
            inner,
            bus,
            voices: std::array::from_fn(|_| MovieVoice::new()),
            submitted: 0,
            limiter: Limiter::default(),
            pending: Vec::new(),
            pending_at: 0,
        }
    }
    fn mix(&mut self, frames: &mut [[f32; 2]]) {
        for (voice, next) in self.voices.iter_mut().zip(self.bus.current()) {
            voice.mix(frames, next, self.submitted);
        }
        self.limiter.apply(frames);
    }
}
struct MovieVoice {
    voice: Option<MoviePlayback>,
    played: u64,
    last: [f32; 2],
    /// What the last join was off by. It decays, so no join is a step.
    offset: [f32; 2],
    tail: u32,
    /// The output frame after the last one of a source block.
    next: Option<i64>,
    start: i64,
    level: f32,
    begins: bool,
}

impl MovieVoice {
    fn new() -> Self {
        Self {
            voice: None,
            played: 0,
            last: [0.0; 2],
            offset: [0.0; 2],
            tail: 0,
            next: None,
            start: i64::MIN,
            level: 0.0,
            begins: false,
        }
    }
    fn update_voice(&mut self, next: Option<MoviePlayback>) {
        let next = next.filter(|v| v.has_audio() && v.running() && !v.retired());
        let same = self
            .voice
            .as_ref()
            .zip(next.as_ref())
            .is_some_and(|(a, b)| Arc::ptr_eq(&a.0, &b.0));
        if same {
            return;
        }
        if self.voice.is_none() && next.is_none() {
            return;
        }
        self.voice = next;
        // A device that takes its first frames gets time to play them, once.
        if let Some(voice) = &self.voice
            && voice.0.begins.swap(false, Ordering::AcqRel)
        {
            self.begins = true;
        }
        // Whatever follows is a join, unless silence already was.
        self.start = i64::MIN;
        self.next = self.next.map(|_| i64::MAX);
        self.level = 0.0;
    }
    fn mix(&mut self, frames: &mut [[f32; 2]], next: Option<MoviePlayback>, submitted: u64) {
        self.update_voice(next);
        let voice = self.voice.clone();
        let mut queues = voice.as_ref().map(MoviePlayback::queues);
        if let Some(voice) = &voice
            && std::mem::take(&mut self.begins)
        {
            voice.heard();
        }
        for (index, out) in frames.iter_mut().enumerate() {
            let Some(voice) = &voice else {
                let continuous = self.next.take().is_none();
                self.emit(out, [0.0; 2], continuous);
                continue;
            };
            let at = submitted + index as u64;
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
            q.drop_audio(voice.position_ns());
            let found = q
                .audio
                .iter()
                .find_map(|b| sample(b, voice.0.origin, source_frame));
            // Contiguous blocks can round to one frame more or less.
            let start = found.map(|(start, _, _)| start);
            let continuous = match (self.next, start) {
                (Some(end), Some(start)) => self.start == start || end.abs_diff(start) <= 1,
                (None, None) => true,
                _ => false,
            };
            if let Some(start) = start {
                self.start = start;
            }
            self.next = found.map(|(_, end, _)| end);
            let sample = found.map_or([0.0; 2], |(_, _, sample)| sample);
            let target = f32::from_bits(voice.0.gain.load(Ordering::Acquire));
            let step = 1.0 / (OUTPUT_RATE * 4 / 1000) as f32;
            self.level += (target - self.level).clamp(-step, step);
            let value = sample.map(|value| value.clamp(-1.0, 1.0) * self.level);
            self.emit(out, value, continuous);
        }
    }
    fn emit(&mut self, out: &mut [f32; 2], value: [f32; 2], continuous: bool) {
        if !continuous {
            self.offset = std::array::from_fn(|i| self.last[i] - value[i]);
            self.tail = TAIL;
        }
        let gain = (1.0 - (std::f32::consts::PI * self.tail as f32 / TAIL as f32).cos()) * 0.5;
        self.tail = self.tail.saturating_sub(1);
        self.last = std::array::from_fn(|i| value[i] + self.offset[i] * gain);
        for (out, value) in out.iter_mut().zip(self.last) {
            *out += value;
        }
    }
    fn consumed(&mut self, played: u64) {
        // A device that reports and does not move paces nothing.
        if let Some(voice) = &self.voice
            && played > self.played
        {
            let _queues = voice.queues();
            voice.heard();
            voice.0.begins.store(true, Ordering::Release);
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

/// The output frames a block covers and the sample at one of them.
fn sample(
    block: &AudioBlock,
    origin: super::MediaTime,
    output_frame: u64,
) -> Option<(i64, i64, [f32; 2])> {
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
    let start = i64::try_from(output_frame).ok()? - frame as i64;
    let end = start + (block.samples.len() / channels) as i64;
    Some((
        start,
        end,
        [values[0], values[if channels == 1 { 0 } else { 1 }]],
    ))
}

pub fn time_ns(time: super::MediaTime) -> i64 {
    (i128::from(time.ticks()) * i128::from(NS) / i128::from(time.rate()))
        .clamp(i128::from(i64::MIN), i128::from(i64::MAX)) as i64
}

impl<D: AudioDevice> AudioDevice for MovieDevice<D> {
    fn open(&mut self) -> io::Result<()> {
        self.inner.open()?;
        self.bus.1.store(true, Ordering::Release);
        self.submitted = 0;
        self.pending.clear();
        self.pending_at = 0;
        self.limiter = Limiter::default();
        for track in &mut self.voices {
            if let Some(voice) = std::mem::replace(track, MovieVoice::new()).voice {
                voice.anchor();
            }
        }
        Ok(())
    }
    fn status(&mut self) -> io::Result<AudioDeviceStatus> {
        let status = self.inner.status()?;
        // AudioOutput will reconnect a reset device. Reject its counter before
        // changing the movie position that reconnect must preserve.
        if self
            .voices
            .iter()
            .any(|voice| status.played_frames < voice.played)
        {
            return Err(io::Error::other("movie device counter moved backwards"));
        }
        for voice in &mut self.voices {
            voice.consumed(status.played_frames);
        }
        self.submitted = self.submitted.max(status.played_frames);
        Ok(status)
    }
    fn write(&mut self, frames: &[[f32; 2]]) -> io::Result<usize> {
        if frames.is_empty() {
            return Ok(0);
        }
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
        let requested = frames.len().min(self.pending.len() - self.pending_at);
        let count = self
            .inner
            .write(&self.pending[self.pending_at..][..requested])?;
        if count > requested {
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
        self.bus.1.store(false, Ordering::Release);
        self.inner.close();
    }
}

#[cfg(test)]
mod tests;
