//! The device behind a thread of its own. Opening, reopening or closing one
//! can block for seconds; neither the mixer nor the window waits for it.

use std::io;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, TrySendError, sync_channel};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use yuris_host::movie::{MovieAudioBus, MovieDevice};
use yuris_host::{AudioDevice, AudioOutput};

/// Where the mixer leaves its output.
pub(super) trait Sink {
    fn push(&mut self, pcm: &[[f32; 2]]) -> io::Result<()>;
    /// Once per mixer wake-up, and once before the first one.
    fn poll(&mut self, now: i64) -> io::Result<()>;
    /// Whether the device is open now.
    fn enabled(&self) -> bool;
}

impl<D: AudioDevice> Sink for AudioOutput<D> {
    fn push(&mut self, pcm: &[[f32; 2]]) -> io::Result<()> {
        AudioOutput::push(self, pcm);
        Ok(())
    }
    fn poll(&mut self, now: i64) -> io::Result<()> {
        AudioOutput::poll(self, now);
        Ok(())
    }
    fn enabled(&self) -> bool {
        AudioOutput::enabled(self)
    }
}

/// At least a quarter of a second of blocks; more is stale anyway.
const BLOCKS: usize = 256;
const POLL: Duration = Duration::from_millis(5);
const FIRST_OPEN: Duration = Duration::from_secs(3);
const CLOSE: Duration = Duration::from_secs(2);

/// Consecutive frames of the mix.
type Block = Vec<[f32; 2]>;
type Factory<D> = Box<dyn FnOnce() -> D + Send>;

pub(super) struct DeviceThread<D> {
    movies: MovieAudioBus,
    factory: Option<Factory<D>>,
    blocks: Option<SyncSender<Block>>,
    thread: Option<JoinHandle<()>>,
    enabled: Arc<AtomicBool>,
}

impl<D: AudioDevice + 'static> DeviceThread<D> {
    /// Nothing is opened before the first `poll`.
    #[cfg(test)]
    pub(super) fn new(factory: impl FnOnce() -> D + Send + 'static) -> Self {
        Self::with_movies(factory, MovieAudioBus::default())
    }
    pub(super) fn with_movies(
        factory: impl FnOnce() -> D + Send + 'static,
        movies: MovieAudioBus,
    ) -> Self {
        Self {
            movies,
            factory: Some(Box::new(factory)),
            blocks: None,
            thread: None,
            enabled: Arc::default(),
        }
    }

    fn start(&mut self, factory: Factory<D>) -> io::Result<()> {
        let (blocks, input) = sync_channel(BLOCKS);
        let (ready, first) = sync_channel(1);
        let enabled = self.enabled.clone();
        let movies = self.movies.clone();
        self.thread = Some(
            thread::Builder::new()
                .name("yuris-audio".into())
                .spawn(move || {
                    run(
                        MovieDevice::new(factory(), movies),
                        &input,
                        &enabled,
                        || {
                            let _ = ready.try_send(());
                        },
                    );
                })?,
        );
        self.blocks = Some(blocks);
        // @4 is decided once, at startup. A driver slower than this counts as
        // absent until its first success.
        let _ = first.recv_timeout(FIRST_OPEN);
        Ok(())
    }
}

fn run<D: AudioDevice>(device: D, input: &Receiver<Block>, enabled: &AtomicBool, ready: impl Fn()) {
    let origin = Instant::now();
    let clock = || origin.elapsed().as_millis() as i64;
    let mut output = AudioOutput::new(device);
    loop {
        let was_open = output.enabled();
        output.poll_at(clock);
        if output.enabled() && !was_open {
            // Whatever was mixed while the driver was opening is late.
            while input.try_recv().is_ok() {}
        }
        enabled.store(output.enabled(), Ordering::Relaxed);
        ready();
        match input.recv_timeout(POLL) {
            Ok(block) => {
                let blocks =
                    std::iter::once(block).chain(std::iter::from_fn(|| input.try_recv().ok()));
                for block in blocks {
                    output.push(&block);
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

impl<D: AudioDevice + 'static> Sink for DeviceThread<D> {
    fn push(&mut self, pcm: &[[f32; 2]]) -> io::Result<()> {
        let Some(blocks) = &self.blocks else {
            return Ok(());
        };
        if pcm.is_empty() {
            return Ok(());
        }
        match blocks.try_send(pcm.to_vec()) {
            // A driver that blocks this long has no use for the sound.
            Ok(()) | Err(TrySendError::Full(_)) => Ok(()),
            Err(TrySendError::Disconnected(_)) => Err(io::Error::other("audio thread stopped")),
        }
    }
    fn poll(&mut self, _: i64) -> io::Result<()> {
        match self.factory.take() {
            Some(factory) => self.start(factory),
            None => Ok(()),
        }
    }
    fn enabled(&self) -> bool {
        self.enabled.load(Ordering::Relaxed)
    }
}

impl<D> Drop for DeviceThread<D> {
    fn drop(&mut self) {
        self.blocks = None;
        let Some(thread) = self.thread.take() else {
            return;
        };
        // A driver that does not return cannot be stopped. It owns everything
        // it touches, so leave it behind rather than hang on exit.
        let deadline = Instant::now() + CLOSE;
        while !thread.is_finished() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(2));
        }
        if thread.is_finished() {
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
mod tests;
