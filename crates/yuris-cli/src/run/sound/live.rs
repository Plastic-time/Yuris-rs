use std::io;
use std::panic::AssertUnwindSafe;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use super::{Assets, SoundHost};
use yuris_core::vm::{
    Fault, Host, Site, SoundAsset, SoundCursor, SoundDriver, SoundOutput, SoundReply, SoundRequest,
    SoundRuntime,
};
use yuris_host::AudioDevice;

mod device;
use device::{DeviceThread, Sink};

#[derive(Clone)]
pub(in crate::run) struct WindowState {
    pub movies: yuris_host::movie::MovieAudioBus,
    pub active: Arc<AtomicBool>,
    pub background: Arc<AtomicBool>,
    pub forced: Arc<AtomicBool>,
    /// Set when the sound thread is gone; a window that waits for activation
    /// must not keep the reason to itself.
    pub failed: Arc<AtomicBool>,
}

impl WindowState {
    pub(in crate::run) fn new(active: Arc<AtomicBool>) -> Self {
        Self {
            movies: yuris_host::movie::MovieAudioBus::default(),
            active,
            background: Arc::new(AtomicBool::new(true)),
            forced: Arc::new(AtomicBool::new(false)),
            failed: Arc::new(AtomicBool::new(false)),
        }
    }
}

struct WorkerHost {
    sound: SoundHost,
    assets: Assets,
}
impl Host for WorkerHost {
    fn word(&mut self, _: Site, _: &[u8]) -> io::Result<()> {
        Ok(())
    }
    fn sound_output_enabled(&self) -> bool {
        true
    }
    fn sound_output(&mut self, event: SoundOutput<'_>) -> io::Result<()> {
        self.sound.output(event)
    }
    fn sound_cursor(&mut self, id: &[u8]) -> io::Result<Option<SoundCursor>> {
        Ok(self.sound.cursor(id))
    }
    fn sound_output_dispose(&mut self, id: &[u8]) -> io::Result<()> {
        self.sound.dispose_output(id);
        Ok(())
    }
    fn sound_output_read_buffer(
        &mut self,
        id: &[u8],
        name: &[u8],
        source: u64,
        bytes: u64,
    ) -> io::Result<bool> {
        self.sound
            .output_read_buffer(&mut self.assets, id, name, source, bytes)
    }
    fn sound_asset(&mut self, name: &[u8]) -> io::Result<SoundAsset> {
        self.sound.asset(&mut self.assets, name)
    }
    fn sound_prepare(&mut self, name: &[u8]) -> io::Result<bool> {
        self.sound.prepare(&mut self.assets, name)
    }
    fn sound_sample(&mut self, name: &[u8], frame: u64, channel: u16) -> io::Result<Option<i16>> {
        self.sound.sample(&mut self.assets, name, frame, channel)
    }
}

struct Engine<S> {
    version: u32,
    initialized: bool,
    runtime: SoundRuntime,
    host: WorkerHost,
    output: S,
    requested: bool,
    now: i64,
    /// System time that did not count, see `tick`.
    skipped: i64,
}

/// A worker that is later than this did not run: the machine slept or the
/// process was suspended. Sounds go on from where they were.
const MAX_LAG_MS: i64 = 1000;

impl<S: Sink> Engine<S> {
    fn new(version: u32, config: Option<&[u8]>, game: &Path, mut output: S) -> Result<Self, Fault> {
        let mut sound = SoundHost::new(config);
        sound.script_version(version);
        let requested = sound.requested();
        sound.live_output().map_err(Fault::Host)?;
        if requested {
            output.poll(0).map_err(Fault::Host)?;
        }
        let initialized = requested && output.enabled();
        Ok(Self {
            version,
            initialized,
            runtime: SoundRuntime::new(version, initialized)?,
            host: WorkerHost {
                sound,
                assets: Assets::new(game).map_err(Fault::Host)?,
            },
            output,
            requested,
            now: 0,
            skipped: 0,
        })
    }

    /// Follows the system clock. Mixing every hour of a night asleep would
    /// hold the window's next command for as long as that takes.
    fn tick(
        &mut self,
        elapsed: i64,
        window: &WindowState,
        stopped: impl FnMut() -> bool,
    ) -> Result<(), Fault> {
        let late = elapsed
            .saturating_sub(self.skipped)
            .saturating_sub(self.now);
        self.skipped += (late - MAX_LAG_MS).max(0);
        self.advance_until(elapsed - self.skipped, window, stopped)
    }

    fn advance_until(
        &mut self,
        now: i64,
        window: &WindowState,
        mut stopped: impl FnMut() -> bool,
    ) -> Result<(), Fault> {
        if now < self.now {
            return Err(Fault::Invalid("live sound clock moved backwards"));
        }
        // Even a long OS stall never allocates or mixes a whole catch-up in one
        // chunk. The same runtime visits every refill and loop along the way.
        loop {
            if stopped() {
                return Ok(());
            }
            let next = now.min(self.now.saturating_add(20));
            if next == now {
                self.runtime.window_state(
                    window.background.load(Ordering::Relaxed),
                    window.active.load(Ordering::Relaxed),
                    window.forced.load(Ordering::Relaxed),
                );
            }
            self.runtime.advance(next, &mut self.host)?;
            let pcm = self.host.sound.take_live_pcm();
            if self.requested {
                // Drop output older than the bounded queue after an OS stall.
                if now.saturating_sub(next) <= i64::from(yuris_host::OUTPUT_MAX_LATENCY_MS) {
                    self.output.push(&pcm).map_err(Fault::Host)?;
                }
            }
            self.now = next;
            if next == now {
                if self.requested {
                    self.output.poll(now).map_err(Fault::Host)?;
                    if self.output.enabled() && !self.initialized {
                        // No SOUND could run while @4 was zero. Initialize the
                        // private leaf once; later losses retain every voice.
                        self.runtime = SoundRuntime::new_at(self.version, true, now)?;
                        if let Some(play_retry) = self.host.sound.play_retry {
                            self.runtime.set_play_retry(play_retry);
                        }
                        self.runtime.advance(now, &mut self.host)?;
                        self.initialized = true;
                    }
                }
                return Ok(());
            }
        }
    }

    fn request(&mut self, request: SoundRequest) -> Result<SoundReply, Fault> {
        self.runtime.request(request, &mut self.host)
    }
}

fn panic_text(panic: &(dyn std::any::Any + Send)) -> String {
    let text = panic
        .downcast_ref::<String>()
        .map(String::as_str)
        .or_else(|| panic.downcast_ref::<&str>().copied());
    format!("panicked: {}", text.unwrap_or("unknown"))
}

enum Message {
    Request(SoundRequest),
    Stop,
}

pub(in crate::run) struct LiveSound {
    tx: mpsc::Sender<Message>,
    rx: mpsc::Receiver<Result<SoundReply, Fault>>,
    thread: Option<JoinHandle<()>>,
    enabled: Arc<AtomicBool>,
    fault: Arc<Mutex<Option<Fault>>>,
    stopped: Arc<AtomicBool>,
}

impl LiveSound {
    pub(in crate::run) fn start<D: AudioDevice + 'static>(
        version: u32,
        play_retry: Option<yuris_core::vm::SoundPlayRetry>,
        config: Option<Vec<u8>>,
        game: PathBuf,
        window: WindowState,
        configure: impl FnOnce() + Send + 'static,
        factory: impl FnOnce() -> D + Send + 'static,
    ) -> io::Result<Self> {
        let (tx, requests) = mpsc::channel();
        let (reply, rx) = mpsc::channel();
        let (ready, init) = mpsc::sync_channel(0);
        let enabled = Arc::new(AtomicBool::new(false));
        let fault = Arc::new(Mutex::new(None));
        let stopped = Arc::new(AtomicBool::new(false));
        let state = (enabled.clone(), fault.clone(), stopped.clone());
        let failed = window.failed.clone();
        let thread = thread::Builder::new()
            .name("yuris-sound".into())
            .spawn(move || {
                let (enabled, fault, stopped) = state;
                let result = std::panic::catch_unwind(AssertUnwindSafe(|| -> Result<(), Fault> {
                    configure();
                    let output = DeviceThread::with_movies(factory, window.movies.clone());
                    let mut engine = Engine::new(version, config.as_deref(), &game, output)?;
                    engine.host.sound.play_retry = play_retry;
                    if let Some(play_retry) = play_retry {
                        engine.runtime.set_play_retry(play_retry);
                    }
                    engine.tick(0, &window, || false)?;
                    enabled.store(engine.initialized, Ordering::Relaxed);
                    if ready.send(()).is_err() {
                        return Ok(());
                    }
                    let origin = Instant::now();
                    loop {
                        let message = requests.recv_timeout(Duration::from_millis(5));
                        let now = origin.elapsed().as_millis().min(i64::MAX as u128) as i64;
                        engine.tick(now, &window, || stopped.load(Ordering::Relaxed))?;
                        if stopped.load(Ordering::Relaxed) {
                            break;
                        }
                        // A lost device does not undo its initialization, so
                        // scripts keep sending SOUND until it is back.
                        enabled.store(engine.initialized, Ordering::Relaxed);
                        match message {
                            Ok(Message::Stop) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
                            Ok(Message::Request(request)) => {
                                // Replies own their data. No sound lock or callback
                                // ever waits for the window to read this channel.
                                if reply.send(engine.request(request)).is_err() {
                                    break;
                                }
                            }
                            Err(mpsc::RecvTimeoutError::Timeout) => {}
                        }
                    }
                    Ok(())
                }))
                .unwrap_or_else(|panic| Err(Fault::Host(io::Error::other(panic_text(&*panic)))));
                enabled.store(false, Ordering::Relaxed);
                // Stored before the reply channel goes, so that the window
                // reads the reason instead of a closed channel.
                if let Err(error) = result {
                    *fault.lock().unwrap_or_else(|p| p.into_inner()) = Some(error);
                    failed.store(true, Ordering::Release);
                }
            })?;
        let mut result = Self {
            tx,
            rx,
            thread: Some(thread),
            enabled,
            fault,
            stopped,
        };
        if init.recv().is_err() {
            result.stop();
            return Err(result
                .check()
                .err()
                .unwrap_or_else(|| io::Error::other("sound thread initialization failed")));
        }
        Ok(result)
    }
    pub(in crate::run) fn enabled(&self) -> bool {
        self.enabled.load(Ordering::Relaxed)
    }
    pub(in crate::run) fn check(&self) -> io::Result<()> {
        if let Some(error) = self
            .fault
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .as_ref()
        {
            return Err(io::Error::other(format!("sound thread: {error:?}")));
        }
        if self
            .thread
            .as_ref()
            .is_some_and(|thread| thread.is_finished())
        {
            return Err(io::Error::other("sound thread stopped"));
        }
        Ok(())
    }
    fn gone(&self) -> Fault {
        Fault::Host(
            self.check()
                .err()
                .unwrap_or_else(|| io::Error::other("sound thread stopped")),
        )
    }
    fn stop(&mut self) {
        self.stopped.store(true, Ordering::Relaxed);
        let _ = self.tx.send(Message::Stop);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
impl Drop for LiveSound {
    fn drop(&mut self) {
        self.stop();
    }
}
impl SoundDriver for LiveSound {
    fn request(&mut self, request: SoundRequest) -> Result<SoundReply, Fault> {
        self.check().map_err(Fault::Host)?;
        self.tx
            .send(Message::Request(request))
            .map_err(|_| self.gone())?;
        self.rx.recv().map_err(|_| self.gone())?
    }
}

impl SoundHost {
    #[cfg(windows)]
    pub(in crate::run) fn start_live(
        &mut self,
        version: u32,
        config: Option<&[u8]>,
        game: &Path,
        window: WindowState,
        muted: bool,
    ) -> io::Result<()> {
        self.script_version(version);
        self.live = Some(LiveSound::start(
            version,
            self.play_retry,
            config.map(<[u8]>::to_vec),
            game.to_path_buf(),
            window,
            yuris_desktop::raise_sound_thread,
            move || {
                yuris_desktop::raise_sound_thread();
                yuris_desktop::WaveOut::new(muted)
            },
        )?);
        Ok(())
    }
    pub(in crate::run) fn driver(&mut self) -> Option<&mut dyn SoundDriver> {
        self.live.as_mut().map(|live| live as &mut dyn SoundDriver)
    }
    pub(in crate::run) fn check_live(&self) -> io::Result<()> {
        self.live.as_ref().map_or(Ok(()), LiveSound::check)
    }
    pub(in crate::run) fn stop_live(&mut self) -> io::Result<()> {
        if let Some(mut live) = self.live.take() {
            live.stop();
            live.check()?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
