//! Bounded delivery of a system-clock software mix to an independent device.
//!
//! The mix follows the system clock and the device follows its own crystal.
//! A small rate correction keeps the queue near its target length. Without
//! it any difference, however small, ends in gaps or in a full queue.

use std::collections::VecDeque;
use std::io;

mod resample;
use resample::Resampler;

pub const OUTPUT_RATE: u32 = 44100;
pub const OUTPUT_LATENCY_MS: u32 = 120;
pub const OUTPUT_MAX_LATENCY_MS: u32 = 240;
const PRIME_FRAMES: usize = (OUTPUT_RATE * OUTPUT_LATENCY_MS / 1000) as usize;
const MAX_FRAMES: usize = (OUTPUT_RATE * OUTPUT_MAX_LATENCY_MS / 1000) as usize;
const BLOCK_FRAMES: usize = 441;
/// Queue length is averaged over about this time before it is corrected.
const LEVEL_MS: f64 = 2000.0;
/// One millisecond of error changes the rate by 1/10000 (0.17 cent).
const CORRECTION: f64 = 1e-4;
const MAX_CORRECTION: f64 = 0.005;
/// Length of the joins after a gap or a skip: 3 ms.
const FADE_FRAMES: usize = 132;
const STALL_MS: i64 = 500;
/// A device may take longer than that before its first frame moves.
const START_MS: i64 = 3000;
const RETRY_MS: i64 = 1000;

#[derive(Clone, Copy, Debug)]
pub struct AudioDeviceStatus {
    pub played_frames: u64,
    pub writable_frames: usize,
}

/// All methods run on one thread. Position is consumption feedback, never a
/// source of script time. Writes are at most 10 ms long and may accept any
/// whole-frame prefix. A device that needs a slot per write must have enough of
/// them for 240 ms of short writes, or it accepts nothing until one is free.
pub trait AudioDevice {
    fn open(&mut self) -> io::Result<()>;
    fn status(&mut self) -> io::Result<AudioDeviceStatus>;
    fn write(&mut self, stereo16: &[u8]) -> io::Result<usize>;
    fn close(&mut self);
}

pub struct AudioOutput<D: AudioDevice> {
    device: D,
    open: bool,
    retry_ms: i64,
    submitted: u64,
    played: u64,
    opened_ms: i64,
    polled_ms: i64,
    progress_ms: i64,
    /// The device has consumed everything written to it.
    starved: bool,
    /// Averaged distance of the queue from its target, in frames.
    error: f64,
    resampler: Resampler,
    /// Corrected frames the device has not taken yet.
    pending: VecDeque<[u8; 4]>,
    dropped_frames: u64,
}

impl<D: AudioDevice> AudioOutput<D> {
    pub fn new(device: D) -> Self {
        Self {
            device,
            open: false,
            retry_ms: 0,
            submitted: 0,
            played: 0,
            opened_ms: 0,
            polled_ms: 0,
            progress_ms: 0,
            starved: false,
            error: 0.0,
            resampler: Resampler::new(),
            pending: VecDeque::new(),
            dropped_frames: 0,
        }
    }
    pub fn enabled(&self) -> bool {
        self.open
    }
    pub fn dropped_frames(&self) -> u64 {
        self.dropped_frames
    }

    fn queued(&self) -> usize {
        (self.submitted - self.played) as usize
    }

    /// Takes the next stretch of the mix. Output made while disconnected is
    /// dropped, and so is the oldest part of what nobody came to collect.
    pub fn push(&mut self, pcm: &[u8]) -> io::Result<()> {
        if !pcm.len().is_multiple_of(4) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "partial output frame",
            ));
        }
        if !self.open {
            self.dropped_frames += (pcm.len() / 4) as u64;
            return Ok(());
        }
        for block in pcm.chunks(BLOCK_FRAMES * 4) {
            let pending = &mut self.pending;
            self.resampler.push(block, |frame| pending.push_back(frame));
            if self.pending.len() > MAX_FRAMES {
                self.skip(self.pending.len() - PRIME_FRAMES);
            }
        }
        Ok(())
    }

    /// Drops the oldest frames the device does not hold yet. What follows
    /// fades in over what would have come next.
    fn skip(&mut self, frames: usize) {
        let old: Vec<_> = self.pending.iter().take(FADE_FRAMES).copied().collect();
        self.pending.drain(..frames);
        self.dropped_frames += frames as u64;
        fade(&mut self.pending, &old);
        self.error = 0.0;
    }

    fn lost(&mut self, now: i64) {
        // A device that worked may be back at once, under another endpoint.
        let retry = if self.open && self.played != 0 && now - self.opened_ms >= RETRY_MS {
            0
        } else {
            RETRY_MS
        };
        self.device.close();
        self.open = false;
        self.retry_ms = now.saturating_add(retry);
        self.submitted = 0;
        self.played = 0;
        self.dropped_frames += self.pending.len() as u64;
        self.pending.clear();
    }

    /// Failure affects only the physical output. Callers continue advancing
    /// their sound runtime while this sink retries once a second.
    pub fn poll(&mut self, now: i64) {
        self.poll_at(|| now);
    }

    /// `poll` for devices that block: the clock is read again after opening.
    pub fn poll_at(&mut self, mut clock: impl FnMut() -> i64) {
        let mut now = clock();
        if !self.open {
            if now < self.retry_ms {
                return;
            }
            let opened = self.device.open();
            now = clock();
            if opened.is_err() {
                self.lost(now);
                return;
            }
            self.open = true;
            self.submitted = 0;
            self.played = 0;
            self.opened_ms = now;
            self.polled_ms = now;
            self.progress_ms = now;
            self.starved = false;
            self.error = 0.0;
            // A new device starts at the present; never replay disconnected PCM.
            self.resampler.reset();
            self.pending.clear();
            self.pending.resize(PRIME_FRAMES, [0; 4]);
        }
        let status = match self.device.status() {
            Ok(status) if status.played_frames >= self.played => status,
            _ => {
                self.lost(now);
                return;
            }
        };
        let elapsed = now.saturating_sub(self.polled_ms);
        self.polled_ms = now;
        if status.played_frames != self.played {
            self.played = status.played_frames;
            self.progress_ms = now;
        } else if elapsed > STALL_MS {
            // Nobody looked in between, so this says nothing about the device.
            self.progress_ms = self.progress_ms.saturating_add(elapsed);
        }
        // Some drivers count what they played while they had nothing to play.
        self.submitted = self.submitted.max(self.played);
        let total = self.queued() + self.pending.len();
        if self.submitted != 0 && self.queued() == 0 && !self.starved {
            self.restart();
        } else if total > MAX_FRAMES {
            self.skip((total - PRIME_FRAMES).min(self.pending.len()));
        }
        if !self.write(status.writable_frames) {
            self.lost(now);
            return;
        }
        let waiting = self.queued() != 0 || !self.pending.is_empty();
        let limit = if self.played == 0 { START_MS } else { STALL_MS };
        if waiting && now.saturating_sub(self.progress_ms) > limit {
            self.lost(now);
            return;
        }
        let level = (self.queued() + self.pending.len()) as f64;
        let weight = 1.0 - (-(elapsed as f64) / LEVEL_MS).exp();
        self.error += (level - PRIME_FRAMES as f64 - self.error) * weight;
        let correction = self.error * 1000.0 / f64::from(OUTPUT_RATE) * CORRECTION;
        self.resampler
            .set_correction(correction.clamp(-MAX_CORRECTION, MAX_CORRECTION));
    }

    /// The device ran dry: rebuild the whole queue once instead of gapping
    /// again on every later wake-up.
    fn restart(&mut self) {
        self.starved = true;
        let excess = self.pending.len().saturating_sub(PRIME_FRAMES);
        self.pending.drain(..excess);
        self.dropped_frames += excess as u64;
        fade(&mut self.pending, &[[0; 4]; FADE_FRAMES]);
        while self.pending.len() < PRIME_FRAMES {
            self.pending.push_front([0; 4]);
        }
        self.error = 0.0;
    }

    /// The device holds at most the target; the rest can still be skipped.
    fn write(&mut self, writable: usize) -> bool {
        let mut available = writable.min(PRIME_FRAMES.saturating_sub(self.queued()));
        while available != 0 && !self.pending.is_empty() {
            let count = available.min(BLOCK_FRAMES).min(self.pending.len());
            let frames = &self.pending.make_contiguous()[..count];
            let written = match self.device.write(frames.as_flattened()) {
                Ok(0) => break,
                Ok(n) if n <= count => n,
                _ => return false,
            };
            self.pending.drain(..written);
            self.submitted = self.submitted.saturating_add(written as u64);
            self.starved = false;
            available -= written;
        }
        true
    }
}

/// Fades the front of `frames` in, and `old` out, in place.
fn fade(frames: &mut VecDeque<[u8; 4]>, old: &[[u8; 4]]) {
    let length = old.len().min(frames.len()) as i32;
    for (at, (frame, old)) in (1..).zip(frames.iter_mut().zip(old)) {
        for sample in [0, 2] {
            let new = i32::from(i16::from_le_bytes([frame[sample], frame[sample + 1]]));
            let old = i32::from(i16::from_le_bytes([old[sample], old[sample + 1]]));
            let mixed = old + (new - old) * at / length;
            frame[sample..sample + 2].copy_from_slice(&(mixed as i16).to_le_bytes());
        }
    }
}

impl<D: AudioDevice> Drop for AudioOutput<D> {
    fn drop(&mut self) {
        self.device.close();
    }
}

#[cfg(test)]
mod tests;
