//! Streaming float PCM through the ordinary mixer's measured sinc kernel.
use super::{AudioBlock, FrameTiming, MediaTime, TimestampOrigin};
use crate::{OUTPUT_RATE, mixer::kernel::Kernel};
use std::io;

const MAX_BLOCK: usize = 1024 * 1024;
/// One over the shortest displacement in seconds that is a real one.
const JOIN_LIMIT: i128 = 50;
const CHUNK: usize = OUTPUT_RATE as usize / 100;

pub struct MoviePcm {
    block: Option<AudioBlock>,
    at: usize,
    base: MediaTime,
    rate: u32,
    total: i64,
    output: i64,
    kernel: Option<Kernel>,
    window: Vec<[f32; 2]>,
    head: usize,
    center: i64,
    initialized: bool,
    ended: bool,
    pending: Option<AudioBlock>,
    terminal: Option<io::Error>,
}

impl MoviePcm {
    pub fn new(first: AudioBlock) -> io::Result<Self> {
        let mut pcm = Self {
            block: None,
            at: 0,
            base: MediaTime::default(),
            rate: 0,
            total: 0,
            output: 0,
            kernel: None,
            window: Vec::new(),
            head: 0,
            center: 0,
            initialized: false,
            ended: false,
            pending: None,
            terminal: None,
        };
        pcm.reset(first)?;
        Ok(pcm)
    }
    fn validate(block: &AudioBlock) -> io::Result<usize> {
        let channels = usize::from(block.channels);
        if block.sample_rate == 0
            || channels == 0
            || !block.samples.len().is_multiple_of(channels)
            || block
                .samples
                .capacity()
                .checked_mul(4)
                .is_none_or(|n| n > MAX_BLOCK)
        {
            return Err(io::Error::other(
                "movie resampler input exceeds its format or storage bound",
            ));
        }
        Ok(block.samples.len() / channels)
    }
    fn reset(&mut self, block: AudioBlock) -> io::Result<()> {
        let frames = Self::validate(&block)?;
        // Release the old table before constructing a new one; format changes
        // never transiently retain two megabyte-sized kernels.
        self.kernel = None;
        self.window.clear();
        if block.sample_rate != OUTPUT_RATE {
            let kernel =
                Kernel::bounded(block.sample_rate, OUTPUT_RATE, MAX_BLOCK).ok_or_else(|| {
                    io::Error::other("movie resampling kernel exceeds its storage bound")
                })?;
            let count = kernel.half() * 4;
            self.window
                .try_reserve_exact(count.saturating_sub(self.window.len()))
                .map_err(io::Error::other)?;
            self.window.resize(count, [0.0; 2]);
            self.kernel = Some(kernel);
        }
        self.base = block.timing.pts;
        self.rate = block.sample_rate;
        self.total = frames as i64;
        self.output = 0;
        self.at = 0;
        self.head = 0;
        self.center = 0;
        self.initialized = false;
        self.ended = false;
        self.block = Some(block);
        Ok(())
    }
    fn source(&mut self, read: &mut impl FnMut() -> io::Result<Option<AudioBlock>>) -> [f32; 2] {
        loop {
            if self.ended {
                return [0.0; 2];
            }
            if let Some(block) = &self.block {
                let channels = usize::from(block.channels);
                if self.at < block.samples.len() / channels {
                    let values = &block.samples[self.at * channels..][..channels];
                    self.at += 1;
                    return [values[0], values[if channels == 1 { 0 } else { 1 }]]
                        .map(|value| value.clamp(-1.0, 1.0));
                }
            }
            // Only the window retains old source samples. Free the exhausted
            // raw block before asking the decoder to allocate its next block.
            self.block = None;
            let result = read().and_then(|block| {
                let Some(block) = block else { return Ok(None) };
                let frames = Self::validate(&block)?;
                let expected = self.base.add_units(self.total, u64::from(self.rate))?;
                let delta = block.timing.pts.checked_sub(expected)?;
                // Timestamps are rounded to 90 kHz in MPEG and to milliseconds
                // in ASF, and the samples are the better clock. Only a larger
                // displacement starts a new timed segment.
                let continuous = block.sample_rate == self.rate
                    && i128::from(delta.ticks()).abs() * JOIN_LIMIT < i128::from(delta.rate());
                if !continuous {
                    self.pending = Some(block);
                    return Ok(None);
                }
                self.total = self
                    .total
                    .checked_add(frames as i64)
                    .ok_or_else(|| io::Error::other("movie PCM frame count overflow"))?;
                Ok(Some(block))
            });
            match result {
                Ok(Some(block)) => {
                    self.block = Some(block);
                    self.at = 0;
                }
                Ok(None) => self.ended = true,
                Err(error) => {
                    self.terminal = Some(error);
                    self.ended = true;
                }
            }
        }
    }
    fn push(&mut self, value: [f32; 2]) {
        let taps = self.window.len() / 2;
        self.window[self.head] = value;
        self.window[self.head + taps] = value;
        self.head = (self.head + 1) % taps;
    }
    fn finished(&self) -> bool {
        self.ended
            && i128::from(self.output) * i128::from(self.rate)
                >= i128::from(self.total) * i128::from(OUTPUT_RATE)
    }
    pub fn next_block(
        &mut self,
        mut read: impl FnMut() -> io::Result<Option<AudioBlock>>,
    ) -> io::Result<Option<AudioBlock>> {
        loop {
            if self.finished() {
                if let Some(error) = self.terminal.take() {
                    return Err(error);
                }
                if let Some(block) = self.pending.take() {
                    self.reset(block)?;
                } else {
                    return Ok(None);
                }
            }
            let pts = self.base.add_units(self.output, u64::from(OUTPUT_RATE))?;
            let mut samples = Vec::new();
            samples
                .try_reserve_exact(CHUNK * 2)
                .map_err(io::Error::other)?;
            if !self.initialized
                && let Some(kernel) = &self.kernel
            {
                let half = kernel.half();
                for _ in 0..=half {
                    let value = self.source(&mut read);
                    self.push(value);
                }
                self.initialized = true;
            }
            for _ in 0..CHUNK {
                let phase = i128::from(self.output) * i128::from(self.rate);
                let center = (phase / i128::from(OUTPUT_RATE)) as i64;
                let value = if self.kernel.is_some() {
                    while self.center < center {
                        let value = self.source(&mut read);
                        self.push(value);
                        self.center += 1;
                    }
                    if self.finished() {
                        break;
                    }
                    let kernel = self.kernel.as_ref().unwrap();
                    kernel.sample(
                        &self.window[self.head..][..kernel.half() * 2],
                        (phase % i128::from(OUTPUT_RATE)) as f64 / f64::from(OUTPUT_RATE),
                    )
                } else {
                    let value = self.source(&mut read);
                    if self.finished() {
                        break;
                    }
                    value
                };
                samples.extend(value);
                self.output = self
                    .output
                    .checked_add(1)
                    .ok_or_else(|| io::Error::other("movie PCM timestamp overflow"))?;
            }
            if !samples.is_empty() {
                return Ok(Some(AudioBlock {
                    sample_rate: OUTPUT_RATE,
                    channels: 2,
                    samples,
                    offset: 0,
                    timing: FrameTiming {
                        pts,
                        origin: TimestampOrigin::Inferred,
                        ..FrameTiming::default()
                    },
                    damaged: false,
                }));
            }
        }
    }
}

#[cfg(test)]
mod tests;
