use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, mpsc};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use yuris_core::vm::{
    MovieBackend, MovieCompletion, MovieCompletionReason, MovieEvent, MovieFailure, MovieFile,
    MovieRect, MovieReply,
};
use yuris_host::movie::{
    FailureClass, MovieAudioBus, MovieDecoder, MoviePcm, MoviePlayback, MovieSurface,
    PresentedMovie, VideoFrame, time_ns,
};

/// The only callback allowed while a movie command waits: dispatch window
/// messages and present. False means close, with no script or completion work.
struct Opening<'a>(&'a AtomicBool);
impl<'a> Opening<'a> {
    fn enter(opening: &'a AtomicBool) -> io::Result<Self> {
        opening
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .map_err(|_| io::Error::other("movie command re-entry while opening"))?;
        Ok(Self(opening))
    }
}
impl Drop for Opening<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}
pub(super) fn wait<T>(
    rx: &mpsc::Receiver<T>,
    opening: &AtomicBool,
    cancel: &AtomicBool,
    present: impl FnMut() -> io::Result<bool>,
) -> io::Result<Option<T>> {
    let _guard = Opening::enter(opening)?;
    receive(rx, cancel, present)
}
fn receive<T>(
    rx: &mpsc::Receiver<T>,
    cancel: &AtomicBool,
    mut present: impl FnMut() -> io::Result<bool>,
) -> io::Result<Option<T>> {
    loop {
        if !present()? {
            cancel.store(true, Ordering::Release);
            return Ok(None);
        }
        match rx.try_recv() {
            Ok(reply) => return Ok(Some(reply)),
            Err(mpsc::TryRecvError::Disconnected) => {
                return Err(io::Error::other("movie worker stopped before opening"));
            }
            Err(mpsc::TryRecvError::Empty) => thread::sleep(Duration::from_millis(1)),
        }
    }
}

pub(in crate::run) fn background<T: Send + 'static>(
    opening: &AtomicBool,
    work: impl FnOnce(Arc<AtomicBool>) -> io::Result<T> + Send + 'static,
    present: impl FnMut() -> io::Result<bool>,
) -> io::Result<Option<T>> {
    let _guard = Opening::enter(opening)?;
    let cancel = Arc::new(AtomicBool::new(false));
    let (tx, rx) = mpsc::sync_channel(1);
    let cancelled = cancel.clone();
    thread::Builder::new()
        .name("yuris-movie-open".into())
        .spawn(move || {
            let _ = tx.send(work(cancelled));
        })?;
    let result = receive(&rx, &cancel, present);
    cancel.store(true, Ordering::Release);
    result?.transpose()
}
pub(super) fn duration(
    path: std::path::PathBuf,
    cancel: Arc<AtomicBool>,
) -> io::Result<yuris_host::movie::MovieMetadata> {
    let input = || -> io::Result<Input> {
        Ok(Input {
            file: File::open(&path)?,
            cancel: cancel.clone(),
        })
    };
    let mut movie = MovieDecoder::open_with_duration(input()?, input()?)?;
    let mut metadata = movie.metadata().clone();
    if metadata.duration.is_none() {
        metadata.duration = super::measure(&mut movie)?;
    }
    Ok(metadata)
}

struct Input {
    file: File,
    cancel: Arc<AtomicBool>,
}
impl Input {
    fn check(&self) -> io::Result<()> {
        if self.cancel.load(Ordering::Acquire) {
            Err(io::Error::other("movie input cancelled"))
        } else {
            Ok(())
        }
    }
}
impl Read for Input {
    fn read(&mut self, data: &mut [u8]) -> io::Result<usize> {
        self.check()?;
        self.file.read(data)
    }
}
impl Seek for Input {
    fn seek(&mut self, position: SeekFrom) -> io::Result<u64> {
        self.check()?;
        self.file.seek(position)
    }
}

struct Session {
    file: MovieFile,
    rect: MovieRect,
    playback: MoviePlayback,
    cancel: Arc<AtomicBool>,
    target: Arc<AtomicU64>,
    thread: Option<JoinHandle<()>>,
    completed: bool,
}
impl Drop for Session {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
        self.playback.retire();
        // The worker owns every decoder/input allocation. Dropping its handle
        // detaches cleanup, so even a blocked file provider cannot hold a window.
        self.thread.take();
    }
}

pub(in crate::run) struct LiveMovies {
    sessions: [Option<Session>; 2],
    retiring: [Vec<JoinHandle<()>>; 2],
    opening: Arc<AtomicBool>,
    bus: MovieAudioBus,
    gains: [(i32, f32); 2],
}
fn slot(backend: MovieBackend) -> usize {
    usize::from(backend == MovieBackend::Mci)
}
pub(super) fn native_gain(backend: MovieBackend, native: i32) -> f32 {
    if backend == MovieBackend::Mci {
        native.clamp(0, 1000) as f32 / 1000.0
    } else if native <= -10000 {
        0.0
    } else {
        10f32.powf(native.clamp(-10000, 0) as f32 / 2000.0)
    }
}
fn default_gain(backend: MovieBackend, raw: i32) -> f32 {
    if backend == MovieBackend::Mci {
        native_gain(backend, raw * 1000 / 256)
    } else {
        native_gain(
            backend,
            if raw == 0 {
                -10000
            } else {
                (4000.0 * (f64::from(raw) / 256.0).log10()) as i32
            },
        )
    }
}
fn packed(size: (u32, u32)) -> u64 {
    u64::from(size.0) << 32 | u64::from(size.1)
}
fn unpacked(size: u64) -> (u32, u32) {
    ((size >> 32) as u32, size as u32)
}

impl LiveMovies {
    pub(in crate::run) fn new(bus: MovieAudioBus) -> Self {
        Self {
            sessions: [None, None],
            retiring: std::array::from_fn(|_| Vec::with_capacity(2)),
            opening: Arc::default(),
            bus,
            gains: [(256, 1.0); 2],
        }
    }
    fn retire(&mut self, index: usize) {
        if let Some(mut session) = self.sessions[index].take() {
            session.cancel.store(true, Ordering::Release);
            session.playback.retire();
            self.bus.clear_slot(index);
            if let Some(thread) = session.thread.take() {
                self.retiring[index].push(thread);
            }
        }
        self.retiring[index].retain(|thread| !thread.is_finished());
    }
    fn capacity(
        &mut self,
        index: usize,
        mut present: impl FnMut() -> io::Result<bool>,
    ) -> io::Result<bool> {
        let _guard = Opening::enter(&self.opening)?;
        loop {
            self.retiring[index].retain(|thread| !thread.is_finished());
            if self.retiring[index].len() < 2 {
                return Ok(true);
            }
            if !present()? {
                return Ok(false);
            }
            thread::sleep(Duration::from_millis(1));
        }
    }
    pub(in crate::run) fn views(&self) -> [Option<(MoviePlayback, MovieRect)>; 2] {
        std::array::from_fn(|i| {
            self.sessions[i]
                .as_ref()
                .map(|s| (s.playback.clone(), s.rect))
        })
    }
    pub(in crate::run) fn target(&self, index: usize, size: (u32, u32)) {
        if let Some(session) = &self.sessions[index] {
            session.playback.resize(size);
            session.target.store(packed(size), Ordering::Release);
        }
    }
    pub(in crate::run) fn completed(&mut self) -> [Option<MovieCompletion>; 2] {
        std::array::from_fn(|index| {
            let session = self.sessions[index].as_mut()?;
            if session.completed {
                return None;
            }
            let failed = session.playback.completed()?;
            session.completed = true;
            session.playback.stop();
            Some(MovieCompletion {
                backend: if index == 0 {
                    MovieBackend::DirectShow
                } else {
                    MovieBackend::Mci
                },
                generation: session.playback.generation(),
                reason: if failed {
                    MovieCompletionReason::ErrorAbort
                } else {
                    MovieCompletionReason::Complete
                },
            })
        })
    }
    pub(in crate::run) fn event(
        &mut self,
        event: MovieEvent<'_>,
        size: (u32, u32),
        mut present: impl FnMut() -> io::Result<bool>,
    ) -> io::Result<MovieReply> {
        if self.opening.load(Ordering::Acquire) {
            return Err(io::Error::other("movie command re-entry while opening"));
        }
        match event {
            MovieEvent::Volume {
                backend,
                raw,
                native,
            } => {
                let gain = native_gain(backend, native);
                self.gains[slot(backend)] = (raw, gain);
                if let Some(session) = &self.sessions[slot(backend)] {
                    session.playback.volume(gain);
                }
                Ok(MovieReply::Done)
            }
            MovieEvent::Release {
                backend,
                generation,
            } => {
                let index = slot(backend);
                if self.sessions[index]
                    .as_ref()
                    .is_some_and(|s| s.playback.generation() == generation)
                {
                    self.retire(index);
                }
                Ok(MovieReply::Done)
            }
            MovieEvent::Stop {
                backend,
                generation,
            } => {
                if let Some(session) = &self.sessions[slot(backend)]
                    && session.playback.generation() == generation
                {
                    session.playback.stop();
                }
                Ok(MovieReply::Done)
            }
            MovieEvent::Prepare {
                backend,
                generation,
                file,
                rect,
                volume,
            } => self.open(
                backend, generation, file, rect, volume, size, false, present,
            ),
            MovieEvent::Play {
                backend,
                generation,
                file,
                rect,
                volume,
                reuse,
            } => {
                let Some(file) = file else {
                    return Ok(MovieReply::Failed(MovieFailure::Missing));
                };
                if reuse
                    && let Some(session) = &mut self.sessions[slot(backend)]
                    && session.file == *file
                    && !session.completed
                {
                    session.rect = rect;
                    session.playback.play(generation);
                    self.bus.set_slot(slot(backend), session.playback.clone());
                    return Ok(MovieReply::Started);
                }
                self.open(
                    backend,
                    generation,
                    file,
                    rect,
                    volume,
                    size,
                    true,
                    &mut present,
                )
            }
            MovieEvent::Diagnostic { .. } => Ok(MovieReply::Done),
        }
    }
    #[allow(clippy::too_many_arguments)]
    fn open(
        &mut self,
        backend: MovieBackend,
        generation: u64,
        file: &MovieFile,
        rect: MovieRect,
        volume: i32,
        size: (u32, u32),
        playing: bool,
        mut present: impl FnMut() -> io::Result<bool>,
    ) -> io::Result<MovieReply> {
        let index = slot(backend);
        self.retire(index);
        if !self.capacity(index, &mut present)? {
            return Ok(MovieReply::Failed(MovieFailure::Invalid));
        }
        let gain = if self.gains[index].0 == volume {
            self.gains[index].1
        } else {
            default_gain(backend, volume)
        };
        let cancel = Arc::new(AtomicBool::new(false));
        let target = Arc::new(AtomicU64::new(packed(size)));
        let (ready, rx) = mpsc::sync_channel(1);
        let path = file.path.clone();
        let (cancel_worker, target_worker) = (cancel.clone(), target.clone());
        let thread = thread::Builder::new()
            .name("yuris-movie".into())
            .spawn(move || {
                let result = (|| -> io::Result<()> {
                    let input = || -> io::Result<Input> {
                        Ok(Input {
                            file: File::open(&path)?,
                            cancel: cancel_worker.clone(),
                        })
                    };
                    let mut movie = MovieDecoder::open_for_playback(input()?, input()?, size)?;
                    // Pending means unknown, not absent. Discover both tracks on
                    // this worker before selecting the device or monotonic clock.
                    let video_result = next_video(&mut movie);
                    let video_failed = video_result.is_err();
                    let video = video_result.ok().flatten();
                    let audio_result = next_audio(&mut movie)
                        .and_then(|first| first.map(MoviePcm::new).transpose());
                    let audio_failed = audio_result.is_err();
                    let mut pcm = audio_result.ok().flatten();
                    let audio_result = pcm
                        .as_mut()
                        .map(|pcm| pcm.next_block(|| next_audio(&mut movie)))
                        .transpose();
                    let audio_failed = audio_failed || audio_result.is_err();
                    let audio = audio_result.ok().flatten().flatten();
                    if video.is_none() && audio.is_none() {
                        return Err(io::Error::other("movie contains no decodable output"));
                    }
                    let playback = MoviePlayback::new(
                        movie.metadata().start,
                        audio.is_some(),
                        generation,
                        gain,
                    );
                    let has_video = video.is_some();
                    let has_audio = audio.is_some();
                    playback.resize(size);
                    if let Some(audio) = audio {
                        let pts = time_ns(audio.timing.pts);
                        playback.queue_audio(audio, pts)?;
                    }
                    if !has_audio {
                        playback.audio_done(audio_failed);
                    }
                    if !has_video {
                        playback.video_done(video_failed);
                    }
                    if ready.send(Ok(playback.clone())).is_err() {
                        return Ok(());
                    }
                    decode(
                        &mut movie,
                        &mut pcm,
                        &playback,
                        &cancel_worker,
                        &target_worker,
                        video,
                    );
                    Ok(())
                })();
                if let Err(error) = result {
                    let _ = ready.send(Err(error));
                }
            })?;
        let reply = wait(&rx, &self.opening, &cancel, present);
        match reply {
            Ok(Some(Ok(playback))) => {
                if playing {
                    playback.play(generation);
                    self.bus.set_slot(index, playback.clone());
                }
                self.sessions[index] = Some(Session {
                    file: file.clone(),
                    rect,
                    playback,
                    cancel,
                    target,
                    thread: Some(thread),
                    completed: false,
                });
                Ok(if playing {
                    MovieReply::Started
                } else {
                    MovieReply::Done
                })
            }
            other => {
                cancel.store(true, Ordering::Release);
                drop(thread);
                match other {
                    Ok(Some(Err(error))) => Ok(MovieReply::Failed(match error.kind() {
                        io::ErrorKind::NotFound => MovieFailure::Missing,
                        io::ErrorKind::Unsupported => MovieFailure::Unsupported,
                        _ => MovieFailure::Invalid,
                    })),
                    Ok(None) => Ok(MovieReply::Failed(MovieFailure::Invalid)),
                    Err(error) => Err(error),
                    _ => unreachable!(),
                }
            }
        }
    }
}

fn next_video(movie: &mut MovieDecoder) -> io::Result<Option<Arc<VideoFrame>>> {
    loop {
        match movie.next_video() {
            Ok(value) => return Ok(value),
            Err(error) if error.class == FailureClass::Recoverable => {}
            Err(error) => return Err(io::Error::other(error)),
        }
    }
}
fn next_audio(movie: &mut MovieDecoder) -> io::Result<Option<yuris_host::movie::AudioBlock>> {
    loop {
        match movie.next_audio() {
            Ok(value) => return Ok(value),
            Err(error) if error.class == FailureClass::Recoverable => {}
            Err(error) => return Err(io::Error::other(error)),
        }
    }
}
fn period(frame: &VideoFrame, previous: Option<i64>) -> i64 {
    frame
        .format
        .frame_rate
        .map(|r| 1_000_000_000i64 * i64::from(r.denominator()) / i64::from(r.numerator()))
        .or(previous)
        .unwrap_or(0)
}
fn decode(
    movie: &mut MovieDecoder,
    pcm: &mut Option<MoviePcm>,
    playback: &MoviePlayback,
    cancel: &AtomicBool,
    target: &AtomicU64,
    mut video: Option<Arc<VideoFrame>>,
) {
    let origin = Instant::now();
    let mut previous_period = None;
    while !cancel.load(Ordering::Acquire) && !playback.retired() {
        playback.monotonic(origin.elapsed().as_nanos().min(i64::MAX as u128) as i64);
        let mut worked = false;
        if playback.wants_audio() {
            worked = true;
            let next = pcm
                .as_mut()
                .map(|pcm| pcm.next_block(|| next_audio(movie)))
                .transpose()
                .map(Option::flatten);
            match next {
                Ok(Some(block)) => {
                    let pts = time_ns(block.timing.pts);
                    if playback.queue_audio(block, pts).is_err() {
                        playback.audio_done(true);
                    }
                }
                Ok(None) => playback.audio_done(false),
                Err(_) => playback.audio_done(true),
            }
        }
        if playback.wants_video() {
            worked = true;
            let next = next_video(movie);
            let (next, failed) = match next {
                Ok(next) => (next, false),
                Err(_) => (None, true),
            };
            if let Some(frame) = video.take() {
                let pts = time_ns(frame.timing.pts);
                let end = next
                    .as_ref()
                    .map(|n| time_ns(n.timing.pts))
                    .unwrap_or_else(|| pts.saturating_add(period(&frame, previous_period)));
                previous_period = Some(end.saturating_sub(pts));
                // Late pictures still passed through the reference decoder.
                if end > playback.position_ns() || next.is_none() {
                    if cancel.load(Ordering::Acquire) || playback.retired() {
                        break;
                    }
                    match MovieSurface::convert(&frame, unpacked(target.load(Ordering::Acquire))) {
                        Ok(surface) => playback.queue_video(PresentedMovie {
                            pts_ns: pts,
                            end_ns: end,
                            surface: Arc::new(surface),
                        }),
                        Err(_) => {
                            playback.video_done(true);
                            video = None;
                            continue;
                        }
                    }
                }
            }
            video = next;
            if video.is_none() {
                playback.video_done(failed);
            }
        }
        if !worked {
            thread::sleep(Duration::from_millis(1));
        }
    }
}

#[cfg(test)]
mod tests;
