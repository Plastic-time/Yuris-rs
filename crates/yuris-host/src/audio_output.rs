//! Bounded delivery of a system-clock software mix to an independent device.

use std::collections::VecDeque;
use std::io;

pub const OUTPUT_RATE: u32 = 44100;
pub const OUTPUT_LATENCY_MS: u32 = 120;
pub const OUTPUT_MAX_LATENCY_MS: u32 = 240;
const PRIME_FRAMES: usize = (OUTPUT_RATE * OUTPUT_LATENCY_MS / 1000) as usize;
const MAX_FRAMES: usize = (OUTPUT_RATE * OUTPUT_MAX_LATENCY_MS / 1000) as usize;
const BLOCK_FRAMES: usize = 441;

#[derive(Clone, Copy, Debug)]
pub struct AudioDeviceStatus {
    pub played_frames: u64,
    pub writable_frames: usize,
}

/// All methods run on the sound thread. Position is consumption feedback,
/// never a source of script time. Writes may accept any whole-frame prefix.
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
    progress_ms: i64,
    pending: VecDeque<u8>,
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
            progress_ms: 0,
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

    /// Keep only recent output while disconnected or backpressured.
    pub fn push(&mut self, pcm: &[u8]) -> io::Result<()> {
        if !pcm.len().is_multiple_of(4) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "partial output frame",
            ));
        }
        let queued = self
            .submitted
            .saturating_sub(self.played)
            .min(MAX_FRAMES as u64) as usize;
        let limit = MAX_FRAMES.saturating_sub(queued) * 4;
        let keep = pcm.len().min(limit);
        let old = self.pending.len();
        let discard = old.saturating_add(keep).saturating_sub(limit);
        self.pending.drain(..discard);
        self.pending.extend(&pcm[pcm.len() - keep..]);
        self.dropped_frames += ((discard + pcm.len() - keep) / 4) as u64;
        Ok(())
    }

    fn lost(&mut self, now: i64) {
        self.device.close();
        self.open = false;
        self.retry_ms = now.saturating_add(1000);
        self.submitted = 0;
        self.played = 0;
        self.dropped_frames += (self.pending.len() / 4) as u64;
        self.pending.clear();
    }

    /// Failure affects only the physical output. Callers continue advancing
    /// their sound runtime while this sink retries once a second.
    pub fn poll(&mut self, now: i64) {
        if !self.open {
            if now < self.retry_ms {
                return;
            }
            if self.device.open().is_err() {
                self.lost(now);
                return;
            }
            self.open = true;
            self.submitted = 0;
            self.played = 0;
            self.progress_ms = now;
            // A new device starts at the present; never replay disconnected PCM.
            self.dropped_frames += (self.pending.len() / 4) as u64;
            self.pending.clear();
            self.pending.resize(PRIME_FRAMES * 4, 0);
        }
        let status = match self.device.status() {
            Ok(status) => status,
            Err(_) => {
                self.lost(now);
                return;
            }
        };
        if status.played_frames < self.played {
            self.lost(now);
            return;
        }
        if status.played_frames != self.played {
            self.played = status.played_frames;
            self.progress_ms = now;
        }
        let queued = self.submitted.saturating_sub(self.played);
        if queued > MAX_FRAMES as u64 || queued != 0 && now.saturating_sub(self.progress_ms) > 500 {
            self.lost(now);
            return;
        }
        let mut available = status.writable_frames.min(MAX_FRAMES - queued as usize);
        while available != 0 && !self.pending.is_empty() {
            let count = available.min(BLOCK_FRAMES).min(self.pending.len() / 4);
            let bytes = &self.pending.make_contiguous()[..count * 4];
            let written = match self.device.write(bytes) {
                Ok(0) => break,
                Ok(n) if n <= count => n,
                _ => {
                    self.lost(now);
                    return;
                }
            };
            self.pending.drain(..written * 4);
            self.submitted = self.submitted.saturating_add(written as u64);
            available -= written;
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
