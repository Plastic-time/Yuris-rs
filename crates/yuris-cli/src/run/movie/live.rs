use std::collections::VecDeque;
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::sync::atomic::{AtomicBool, Ordering};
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
        match present() {
            Ok(true) => {}
            result => {
                cancel.store(true, Ordering::Release);
                return result.map(|_| None);
            }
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

/// Runs file access of a command away from the window thread.
pub(in crate::run) fn background<T: Send + 'static>(
    opening: &AtomicBool,
    work: impl FnOnce() -> io::Result<T> + Send + 'static,
    present: impl FnMut() -> io::Result<bool>,
) -> io::Result<Option<T>> {
    let _guard = Opening::enter(opening)?;
    let (tx, rx) = mpsc::sync_channel(1);
    thread::Builder::new()
        .name("yuris-movie-open".into())
        .spawn(move || {
            let _ = tx.send(work());
        })?;
    receive(&rx, &AtomicBool::new(false), present)?.transpose()
}

fn input_check(failed: &AtomicBool) -> io::Result<()> {
    if failed.load(Ordering::Acquire) {
        Err(io::Error::other("movie input I/O failed"))
    } else {
        Ok(())
    }
}

struct Input {
    file: File,
    cancel: Arc<AtomicBool>,
    failed: Arc<AtomicBool>,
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
        self.file.read(data).inspect_err(|error| {
            if error.kind() != io::ErrorKind::Interrupted {
                self.failed.store(true, Ordering::Release);
            }
        })
    }
}
impl Seek for Input {
    fn seek(&mut self, position: SeekFrom) -> io::Result<u64> {
        self.check()?;
        self.file.seek(position).inspect_err(|error| {
            if error.kind() != io::ErrorKind::Interrupted {
                self.failed.store(true, Ordering::Release);
            }
        })
    }
}

struct Session {
    file: MovieFile,
    rect: MovieRect,
    playback: MoviePlayback,
    cancel: Arc<AtomicBool>,
    control: mpsc::SyncSender<Resume>,
    thread: Option<JoinHandle<()>>,
    completed: bool,
}
struct Resume {
    generation: u64,
    position: Option<i64>,
    gain: f32,
    reply: mpsc::SyncSender<io::Result<MoviePlayback>>,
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
                {
                    session.rect = rect;
                    if session.playback.stopped() {
                        let (reply, rx) = mpsc::sync_channel(1);
                        let position = (!session.completed).then(|| session.playback.position_ns());
                        let gain = if self.gains[slot(backend)].0 == volume {
                            self.gains[slot(backend)].1
                        } else {
                            default_gain(backend, volume)
                        };
                        if session
                            .control
                            .try_send(Resume {
                                generation,
                                position,
                                gain,
                                reply,
                            })
                            .is_err()
                        {
                            return Ok(MovieReply::Failed(MovieFailure::Invalid));
                        }
                        match wait(&rx, &self.opening, &session.cancel, &mut present)? {
                            Some(Ok(playback)) => {
                                // Not retired: the window keeps its picture.
                                session.playback = playback;
                            }
                            Some(Err(_)) | None => {
                                return Ok(MovieReply::Failed(MovieFailure::Invalid));
                            }
                        }
                        session.completed = false;
                    }
                    session.playback.play(generation);
                    self.bus.set_slot(slot(backend), session.playback.clone());
                    return Ok(MovieReply::Started);
                }
                if reuse {
                    return Ok(MovieReply::Failed(MovieFailure::Invalid));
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
        let (ready, rx) = mpsc::sync_channel(1);
        let (control, controls) = mpsc::sync_channel(1);
        let path = file.path.clone();
        let cancel_worker = cancel.clone();
        let thread = thread::Builder::new()
            .name("yuris-movie".into())
            .spawn(move || {
                let failed = Arc::new(AtomicBool::new(false));
                let result = (|| -> io::Result<()> {
                    let input = || -> io::Result<Input> {
                        Ok(Input {
                            file: File::open(&path)?,
                            cancel: cancel_worker.clone(),
                            failed: failed.clone(),
                        })
                    };
                    let mut movie = MovieDecoder::open_for_playback(input()?, input()?)?;
                    let prepared =
                        Prepared::read(&mut movie, generation, gain, size, None, &failed)?;
                    if ready.send(Ok(prepared.playback.clone())).is_err() {
                        return Ok(());
                    }
                    decode(&mut movie, prepared, &cancel_worker, &failed, &controls);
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
                    control,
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
            Err(error) => return Err(error.into()),
        }
    }
}
fn next_audio(movie: &mut MovieDecoder) -> io::Result<Option<yuris_host::movie::AudioBlock>> {
    loop {
        match movie.next_audio() {
            Ok(value) => return Ok(value),
            Err(error) if error.class == FailureClass::Recoverable => {}
            Err(error) => return Err(error.into()),
        }
    }
}
struct Prepared {
    playback: MoviePlayback,
    pcm: Option<MoviePcm>,
    video: Option<Arc<VideoFrame>>,
    lookahead: Option<Arc<VideoFrame>>,
    period: Option<i64>,
}
impl Prepared {
    fn read(
        movie: &mut MovieDecoder,
        generation: u64,
        gain: f32,
        size: (u32, u32),
        position: Option<i64>,
        input_failed: &AtomicBool,
    ) -> io::Result<Self> {
        // Pending means unknown, not absent. Each track is independently usable.
        let video_result = next_video(movie);
        let mut video_failed = video_result.is_err();
        let mut video = video_result.ok().flatten();
        let mut lookahead = None;
        let mut period = None;
        while let (Some(position), Some(frame)) = (position, &video) {
            if time_ns(frame.timing.pts) > position {
                break;
            }
            match next_video(movie) {
                Ok(Some(next)) if time_ns(next.timing.pts) <= position => {
                    period =
                        Some(time_ns(next.timing.pts).saturating_sub(time_ns(frame.timing.pts)));
                    video = Some(next);
                }
                Ok(next) => {
                    lookahead = next;
                    break;
                }
                Err(_) => {
                    video_failed = true;
                    video = None;
                    break;
                }
            }
        }
        let pcm_result = next_audio(movie).and_then(|first| first.map(MoviePcm::new).transpose());
        let mut audio_failed = pcm_result.is_err();
        let mut pcm = pcm_result.ok().flatten();
        let mut audio = None;
        if let Some(pcm) = &mut pcm {
            loop {
                match pcm.next_block(|| next_audio(movie)) {
                    Ok(Some(block)) => {
                        let end = block.timing.pts.add_units(
                            (block.samples.len() / usize::from(block.channels)) as i64,
                            u64::from(block.sample_rate),
                        )?;
                        if position.is_some_and(|position| time_ns(end) <= position) {
                            continue;
                        }
                        audio = Some(block);
                        break;
                    }
                    Ok(None) => break,
                    Err(_) => {
                        audio_failed = true;
                        break;
                    }
                }
            }
        }
        // A file that cannot be read has not ended, and neither track is usable.
        input_check(input_failed)?;
        if video.is_none() && audio.is_none() {
            return Err(io::Error::other(
                "movie contains no usable output at its position",
            ));
        }
        let playback =
            MoviePlayback::new(movie.metadata().start, audio.is_some(), generation, gain);
        playback.resize(size);
        if let Some(position) = position {
            playback.seek_ns(position);
        }
        if let Some(audio) = audio {
            let pts = time_ns(audio.timing.pts);
            playback.queue_audio(audio, pts)?;
        } else {
            playback.audio_done(audio_failed);
        }
        if video.is_none() {
            playback.video_done(video_failed);
        }
        Ok(Self {
            playback,
            pcm,
            video,
            lookahead,
            period,
        })
    }
}

/// How long a window keeps its size before what it has is made again.
const SETTLED: Duration = Duration::from_millis(50);

fn fill(
    movie: &mut MovieDecoder,
    pcm: &mut Option<MoviePcm>,
    playback: &MoviePlayback,
    cancel: &AtomicBool,
) -> bool {
    let mut worked = false;
    while playback.wants_audio() && !cancel.load(Ordering::Acquire) {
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
    worked
}

/// Makes a picture again at the size its window has now.
fn remake(playback: &MoviePlayback, stale: Option<(i64, Arc<VideoFrame>)>) -> bool {
    let Some((pts, frame)) = stale else {
        return false;
    };
    match MovieSurface::convert(&frame, playback.target_size()) {
        Ok(surface) => playback.refresh(pts, Arc::new(surface)),
        Err(_) => return false,
    }
    true
}

fn period(frame: &VideoFrame, previous: Option<i64>) -> i64 {
    frame
        .format
        .frame_rate
        .map(|r| 1_000_000_000i64 * i64::from(r.denominator()) / i64::from(r.numerator()))
        .or(previous)
        .unwrap_or(0)
}
/// Late pictures still passed through the reference decoder, but need no
/// conversion. The last one stays in the window, and a machine that is always
/// late sees four a second.
fn wanted(late: i64, last: bool, since: Duration) -> bool {
    late < 0 || last || since >= Duration::from_millis(250)
}
fn decode(
    movie: &mut MovieDecoder,
    mut prepared: Prepared,
    cancel: &AtomicBool,
    input_failed: &AtomicBool,
    controls: &mpsc::Receiver<Resume>,
) {
    let origin = Instant::now();
    // The two queued pictures and the one in the window.
    let mut recent = VecDeque::with_capacity(4);
    let mut queued = origin;
    let mut size = (prepared.playback.target_size(), origin);
    while !cancel.load(Ordering::Acquire) && !prepared.playback.retired() {
        if let Ok(request) = controls.try_recv() {
            input_failed.store(false, Ordering::Release);
            let size = prepared.playback.target_size();
            let result = movie.rewind().and_then(|()| {
                Prepared::read(
                    movie,
                    request.generation,
                    request.gain,
                    size,
                    request.position,
                    input_failed,
                )
            });
            match result {
                Ok(next) => {
                    next.playback.follow(&prepared.playback);
                    prepared = next;
                    let _ = request.reply.send(Ok(prepared.playback.clone()));
                }
                Err(error) => {
                    let _ = request.reply.send(Err(error));
                }
            }
        }
        let playback = &prepared.playback;
        if input_failed.load(Ordering::Acquire) {
            playback.video_done(true);
            playback.audio_done(true);
        }
        let stale = playback.stale().and_then(|pts| {
            let found = recent.iter().find(|(at, _)| *at == pts);
            found.map(|(_, frame): &(i64, Arc<VideoFrame>)| (pts, frame.clone()))
        });
        if playback.stopped() {
            if !remake(playback, stale) {
                thread::sleep(Duration::from_millis(1));
            }
            continue;
        }
        playback.monotonic(origin.elapsed().as_nanos().min(i64::MAX as u128) as i64);
        // Sound first: one picture can take longer than one block of it lasts.
        let mut worked = fill(movie, &mut prepared.pcm, playback, cancel);
        // A window that is being dragged needs pictures, and not the same one
        // again and again.
        if size.0 != playback.target_size() {
            size = (playback.target_size(), Instant::now());
        }
        let due = prepared.video.as_ref().map(|v| time_ns(v.timing.pts));
        let late =
            playback.queue_levels().0 == 0 && due.is_some_and(|due| due <= playback.position_ns());
        if !late && size.1.elapsed() >= SETTLED {
            worked |= remake(playback, stale);
        }
        if playback.wants_video() {
            worked = true;
            let next = prepared
                .lookahead
                .take()
                .map(|frame| Ok(Some(frame)))
                .unwrap_or_else(|| next_video(movie));
            let (next, failed) = match next {
                Ok(next) => (next, false),
                Err(_) => (None, true),
            };
            fill(movie, &mut prepared.pcm, playback, cancel);
            if let Some(frame) = prepared.video.take() {
                let pts = time_ns(frame.timing.pts);
                let end = next
                    .as_ref()
                    .map(|n| time_ns(n.timing.pts))
                    .unwrap_or_else(|| pts.saturating_add(period(&frame, prepared.period)));
                prepared.period = Some(end.saturating_sub(pts));
                let late = playback.position_ns().saturating_sub(end);
                if wanted(late, next.is_none(), queued.elapsed()) {
                    match MovieSurface::convert(&frame, playback.target_size()) {
                        Ok(surface) => {
                            playback.queue_video(PresentedMovie {
                                pts_ns: pts,
                                end_ns: end,
                                surface: Arc::new(surface),
                            });
                            queued = Instant::now();
                            if recent.len() == 3 {
                                recent.pop_front();
                            }
                            recent.push_back((pts, frame));
                        }
                        Err(_) => {
                            playback.video_done(true);
                            prepared.video = None;
                            continue;
                        }
                    }
                }
            }
            prepared.video = next;
            if prepared.video.is_none() {
                playback.video_done(failed);
            }
        }
        if !worked {
            thread::sleep(Duration::from_millis(1));
        }
    }
}

#[cfg(test)]
pub(in crate::run) mod tests;
