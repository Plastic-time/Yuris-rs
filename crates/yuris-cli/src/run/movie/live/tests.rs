use super::*;

#[test]
fn a_decoder_io_error_can_leave_the_other_track_usable_with_no_distinct_error_kind() {
    struct Faulting {
        data: std::io::Cursor<Vec<u8>>,
        fail: Arc<AtomicBool>,
    }
    impl Read for Faulting {
        fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
            if self.fail.load(Ordering::Acquire) {
                Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "test input read failure",
                ))
            } else {
                self.data.read(out)
            }
        }
    }
    impl Seek for Faulting {
        fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
            self.data.seek(to)
        }
    }
    let data = fixture_packets(4);
    let fail = Arc::new(AtomicBool::new(false));
    let mut movie = MovieDecoder::open(
        Faulting {
            data: std::io::Cursor::new(data.clone()),
            fail: fail.clone(),
        },
        std::io::Cursor::new(data),
    )
    .unwrap();
    fail.store(true, Ordering::Release);
    let error = movie.next_video().unwrap_err();
    assert_eq!(error.class, FailureClass::Fatal);
    assert_eq!(error.kind(), io::ErrorKind::InvalidData);
    assert!(next_audio(&mut movie).unwrap().is_some());
}

#[test]
fn source_io_failures_are_distinct_from_cancellation_and_cannot_open_successfully() {
    let path = std::env::temp_dir().join(format!("yuris-input-failure-{}.mpg", std::process::id()));
    let failed = Arc::new(AtomicBool::new(false));
    let mut input = Input {
        file: File::create(&path).unwrap(),
        cancel: Arc::default(),
        failed: failed.clone(),
    };
    // A write-only handle fails real ReadFile; no decoder damage is involved.
    assert!(input.read(&mut [0; 1]).is_err());
    assert!(input_check(&failed).is_err());
    failed.store(false, Ordering::Release);
    assert!(input.seek(SeekFrom::Current(i64::MIN)).is_err());
    assert!(input_check(&failed).is_err());
    let cancelled_failure = Arc::new(AtomicBool::new(false));
    let mut cancelled = Input {
        file: File::open(&path).unwrap(),
        cancel: Arc::new(AtomicBool::new(true)),
        failed: cancelled_failure.clone(),
    };
    assert!(cancelled.read(&mut [0; 1]).is_err());
    assert!(input_check(&cancelled_failure).is_ok());
    std::fs::remove_file(path).unwrap();
}

#[test]
fn a_source_io_failure_never_becomes_success_when_the_other_track_is_usable() {
    let cancel = Arc::new(AtomicBool::new(false));
    let failed = Arc::new(AtomicBool::new(false));
    let (ready, received) = mpsc::sync_channel(1);
    let (go, start) = mpsc::sync_channel(1);
    let (_control, controls) = mpsc::sync_channel(1);
    let worker_cancel = cancel.clone();
    let worker_failed = failed.clone();
    let thread = thread::spawn(move || {
        let data = fixture_packets(4);
        let mut movie = MovieDecoder::open(
            std::io::Cursor::new(data.clone()),
            std::io::Cursor::new(data),
        )
        .unwrap();
        let prepared = Prepared::read(&mut movie, 1, 1.0, (32, 24), None, &worker_failed).unwrap();
        prepared.playback.seek_ns(1_000_000_000);
        prepared.playback.play(1);
        ready.send(prepared.playback.clone()).unwrap();
        start.recv().unwrap();
        decode(
            &mut movie,
            prepared,
            &worker_cancel,
            &worker_failed,
            &controls,
        );
    });
    let p = received.recv_timeout(Duration::from_secs(20)).unwrap();
    assert!(p.has_audio());
    failed.store(true, Ordering::Release);
    go.send(()).unwrap();
    let deadline = Instant::now() + Duration::from_secs(20);
    while p.completed() != Some(true) {
        if Instant::now() >= deadline {
            cancel.store(true, Ordering::Release);
            thread.join().unwrap();
            panic!("source I/O failure did not become ErrorAbort");
        }
        thread::sleep(Duration::from_millis(1));
    }
    cancel.store(true, Ordering::Release);
    thread.join().unwrap();
}

#[test]
fn an_unanswered_open_only_presents_and_close_cancels_at_once() {
    let (_tx, rx) = mpsc::channel::<()>();
    let opening = AtomicBool::new(false);
    let cancel = AtomicBool::new(false);
    let mut pumps = 0;
    let clock = 1234;
    let tasks = 0;
    let completions = 0;
    let mut input = std::collections::VecDeque::new();
    let result = wait(&rx, &opening, &cancel, || {
        pumps += 1;
        input.push_back(pumps);
        assert_eq!((clock, tasks, completions), (1234, 0, 0));
        assert!(wait(&rx, &opening, &cancel, || panic!("re-entry dispatched")).is_err());
        Ok(pumps < 4)
    })
    .unwrap();
    assert_eq!(result, None);
    assert_eq!(pumps, 4);
    assert!(cancel.load(Ordering::Acquire));
    assert!(!opening.load(Ordering::Acquire));
    assert_eq!(input.into_iter().collect::<Vec<_>>(), [1, 2, 3, 4]);
}

#[test]
fn opening_failure_and_present_failure_release_the_reentry_guard() {
    let (tx, rx) = mpsc::channel();
    let opening = AtomicBool::new(false);
    let cancel = AtomicBool::new(false);
    tx.send(7).unwrap();
    assert_eq!(wait(&rx, &opening, &cancel, || Ok(true)).unwrap(), Some(7));
    assert!(!opening.load(Ordering::Acquire));
    assert!(wait(&rx, &opening, &cancel, || Err(io::Error::other("closed"))).is_err());
    assert!(!opening.load(Ordering::Acquire));
}

#[test]
fn a_worker_that_never_answers_cannot_hold_the_window_open() {
    let opening = AtomicBool::new(false);
    let (entered, start) = mpsc::sync_channel(1);
    let (release, held) = mpsc::sync_channel(1);
    let (finished, done) = mpsc::sync_channel(1);
    let answer = background(
        &opening,
        move || {
            entered.send(()).unwrap();
            // Deliberately ignores cancellation and cannot answer before the test
            // window returned. It still owns its storage while it is detached.
            held.recv().unwrap();
            finished.send(()).unwrap();
            Ok(9)
        },
        || Ok(start.try_recv().is_err()),
    )
    .unwrap();
    assert_eq!(answer, None);
    assert!(!opening.load(Ordering::Acquire));
    release.send(()).unwrap();
    done.recv_timeout(Duration::from_secs(20)).unwrap();
}

#[test]
fn reentry_rejects_the_command_before_creating_another_worker() {
    let opening = AtomicBool::new(true);
    let (called, observed) = mpsc::sync_channel(1);
    assert!(
        background(
            &opening,
            move || {
                let _ = called.send(());
                Ok(())
            },
            || panic!("re-entry presented")
        )
        .is_err()
    );
    assert!(
        observed.recv_timeout(Duration::from_millis(100)).is_err(),
        "re-entry started another worker"
    );
    assert!(
        opening.load(Ordering::Acquire),
        "the original wait lost its guard"
    );
}

#[test]
fn a_stale_release_or_stop_does_not_touch_a_new_movie_session() {
    let playback = MoviePlayback::new(yuris_host::movie::MediaTime::default(), false, 12, 1.0);
    playback.play(12);
    let mut movies = LiveMovies::new(MovieAudioBus::default());
    movies.sessions[0] = Some(Session {
        file: MovieFile {
            name: b"new.mpg".to_vec(),
            path: "new.mpg".into(),
        },
        rect: MovieRect::default(),
        playback: playback.clone(),
        cancel: Arc::default(),
        control: mpsc::sync_channel(1).0,
        thread: None,
        completed: false,
    });
    for event in [
        MovieEvent::Stop {
            backend: MovieBackend::DirectShow,
            generation: 11,
        },
        MovieEvent::Release {
            backend: MovieBackend::DirectShow,
            generation: 11,
        },
    ] {
        movies
            .event(event, (1, 1), || panic!("stale command waited"))
            .unwrap();
        assert!(playback.running());
        assert!(!playback.retired());
    }
    assert!(movies.sessions[0].is_some());
}

#[test]
fn a_third_play_waits_for_retirement_and_close_does_not_join_the_workers() {
    let mut movies = LiveMovies::new(MovieAudioBus::default());
    let (a, held_a) = mpsc::sync_channel::<()>(1);
    let (b, held_b) = mpsc::sync_channel::<()>(1);
    movies.retiring[0].push(thread::spawn(move || {
        held_a.recv().unwrap();
    }));
    movies.retiring[0].push(thread::spawn(move || {
        held_b.recv().unwrap();
    }));
    let mut pumps = 0;
    assert!(
        !movies
            .capacity(0, || {
                pumps += 1;
                Ok(pumps < 4)
            })
            .unwrap()
    );
    assert_eq!(pumps, 4);
    assert_eq!(movies.retiring[0].len(), 2);
    assert!(
        movies
            .capacity(1, || panic!("unrelated backend waited"))
            .unwrap()
    );
    a.send(()).unwrap();
    b.send(()).unwrap();
    assert!(movies.capacity(0, || Ok(true)).unwrap());
    let deadline = Instant::now() + Duration::from_secs(20);
    while movies.retiring[0].iter().any(|h| !h.is_finished()) {
        assert!(Instant::now() < deadline);
        thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn movie_volume_uses_the_native_request_for_both_backends() {
    assert_eq!(native_gain(MovieBackend::DirectShow, -10000), 0.0);
    assert_eq!(native_gain(MovieBackend::DirectShow, 0), 1.0);
    assert!((native_gain(MovieBackend::DirectShow, -1204) - 0.2500345).abs() < 1e-6);
    assert_eq!(native_gain(MovieBackend::Mci, 500), 0.5);
}

#[test]
fn a_movie_whose_file_cannot_be_read_is_not_prepared() {
    for failed in [false, true] {
        let data = fixture_packets(4);
        let mut movie = MovieDecoder::open(
            std::io::Cursor::new(data.clone()),
            std::io::Cursor::new(data),
        )
        .unwrap();
        let failed = AtomicBool::new(failed);
        let prepared = Prepared::read(&mut movie, 1, 1.0, (32, 24), None, &failed);
        assert_eq!(prepared.is_err(), failed.into_inner());
    }
}

#[test]
fn only_late_pictures_are_not_converted_and_never_the_last_or_all_of_them() {
    let moment = Duration::from_millis(1);
    assert!(wanted(-1, false, moment));
    assert!(!wanted(0, false, moment) && !wanted(40, false, moment));
    assert!(wanted(40, true, moment));
    assert!(!wanted(40, false, Duration::from_millis(249)));
    assert!(wanted(40, false, Duration::from_millis(250)));
}

#[test]
fn reusing_a_failed_prepare_does_not_open_the_file_again() {
    let mut movies = LiveMovies::new(MovieAudioBus::default());
    let file = MovieFile {
        name: b"missing.mpg".to_vec(),
        path: std::env::temp_dir().join("yuris-missing-mci-prepare.mpg"),
    };
    assert_eq!(
        movies
            .event(
                MovieEvent::Play {
                    backend: MovieBackend::Mci,
                    generation: 4,
                    file: Some(&file),
                    rect: MovieRect::default(),
                    volume: 256,
                    reuse: true,
                },
                (1, 1),
                || panic!("missing prepared resource was reopened")
            )
            .unwrap(),
        MovieReply::Failed(MovieFailure::Invalid)
    );
}

#[test]
fn mci_stop_resumes_the_retained_resource_and_natural_end_replays_from_start() {
    use yuris_host::{AudioDevice, movie::MovieDevice};
    let path = std::env::temp_dir().join(format!("yuris-mci-resume-{}.mpg", std::process::id()));
    std::fs::write(&path, fixture()).unwrap();
    let file = MovieFile {
        name: b"mci.mpg".to_vec(),
        path: path.clone(),
    };
    let rect = MovieRect {
        x: 0,
        y: 0,
        width: 32,
        height: 24,
    };
    let bus = MovieAudioBus::default();
    let mut device = MovieDevice::new(
        FakeDevice {
            frames: 0,
            writes: 0,
        },
        bus.clone(),
    );
    device.open().unwrap();
    let mut movies = LiveMovies::new(bus);
    assert_eq!(
        movies
            .event(
                MovieEvent::Prepare {
                    backend: MovieBackend::Mci,
                    generation: 3,
                    file: &file,
                    rect,
                    volume: 256,
                },
                (32, 24),
                || Ok(true)
            )
            .unwrap(),
        MovieReply::Done
    );
    let prepared = movies.views()[1].as_ref().unwrap().0.clone();
    assert!(!prepared.running());
    // All later PLAYs must use the two retained file handles and decoder.
    std::fs::remove_file(path).unwrap();
    let play = |generation| MovieEvent::Play {
        backend: MovieBackend::Mci,
        generation,
        file: Some(&file),
        rect,
        volume: 256,
        reuse: true,
    };
    assert_eq!(
        movies.event(play(4), (32, 24), || Ok(true)).unwrap(),
        MovieReply::Started
    );
    for _ in 0..25 {
        device.write(&[[0.0; 2]; 441]).unwrap();
        device.status().unwrap();
        prepared.take_video();
        thread::sleep(Duration::from_millis(1));
    }
    let saved = prepared.position_ns();
    assert!(saved > 100_000_000);
    until("two more pictures", || prepared.queue_levels().0 == 2);
    movies
        .event(
            MovieEvent::Stop {
                backend: MovieBackend::Mci,
                generation: 4,
            },
            (32, 24),
            || panic!("STOP waited"),
        )
        .unwrap();
    assert_eq!(prepared.queue_levels(), (0, 0));
    for _ in 0..4 {
        device.write(&[[0.0; 2]; 441]).unwrap();
        device.status().unwrap();
    }
    assert_eq!(prepared.position_ns(), saved);
    // A worker that went on decoding would be at the end by now.
    thread::sleep(Duration::from_millis(100));
    assert!(prepared.wants_video());
    assert_eq!(
        movies.event(play(5), (32, 24), || Ok(true)).unwrap(),
        MovieReply::Started
    );
    let resumed = movies.views()[1].as_ref().unwrap().0.clone();
    // The window goes on with the same movie and keeps the picture it has.
    assert!(!prepared.retired() && !prepared.running());
    assert_eq!(resumed.position_ns(), saved);
    assert_eq!(resumed.generation(), 5);
    // Both new pictures and the one of the window are made again.
    until("two pictures", || resumed.queue_levels().0 == 2);
    resumed.resize((36, 28));
    until("three pictures made again", || resumed.stale().is_none());
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut last = None;
    loop {
        assert!(Instant::now() < deadline, "resumed MCI did not finish");
        device.write(&[[0.0; 2]; 441]).unwrap();
        device.status().unwrap();
        if let Some(frame) = resumed.take_video() {
            last = Some(frame.surface);
        }
        if let Some(completion) = movies.completed()[1] {
            assert_eq!(completion.reason, MovieCompletionReason::Complete);
            assert_eq!(completion.generation, 5);
            break;
        }
        thread::sleep(Duration::from_millis(1));
    }
    assert!(last.is_some());
    assert_eq!(movies.completed(), [None, None]);
    assert!(
        movies.views()[1].is_some(),
        "MCI EOF released its window resource"
    );
    assert!(resumed.stopped());
    assert_eq!(
        movies.event(play(6), (32, 24), || Ok(true)).unwrap(),
        MovieReply::Started
    );
    let replay = movies.views()[1].as_ref().unwrap().0.clone();
    assert_eq!(replay.position_ns(), 0);
    assert_eq!(replay.generation(), 6);
    assert!(!resumed.retired() && !resumed.running());
    // Stopped before it showed one of its own, it still has that picture.
    replay.stop();
    replay.resize((40, 44));
    until("the picture of the window", || {
        replay
            .take_video()
            .is_some_and(|f| f.surface.size == (40, 44))
    });
    movies
        .event(
            MovieEvent::Release {
                backend: MovieBackend::Mci,
                generation: 6,
            },
            (32, 24),
            || panic!("END waited"),
        )
        .unwrap();
    assert!(movies.views()[1].is_none());
}

struct FakeDevice {
    frames: u64,
    writes: u64,
}
impl yuris_host::AudioDevice for FakeDevice {
    fn open(&mut self) -> io::Result<()> {
        Ok(())
    }
    fn status(&mut self) -> io::Result<yuris_host::AudioDeviceStatus> {
        Ok(yuris_host::AudioDeviceStatus {
            played_frames: self.frames,
            writable_frames: 441,
        })
    }
    fn write(&mut self, frames: &[[f32; 2]]) -> io::Result<usize> {
        assert!(
            frames
                .iter()
                .flatten()
                .all(|s| s.is_finite() && s.abs() <= 1.0)
        );
        self.frames += frames.len() as u64;
        self.writes += 1;
        Ok(frames.len())
    }
    fn close(&mut self) {}
}

/// The fake device is faster than a clock. A busy machine gets some time to
/// decode before the device passes the picture, and less than the half second
/// after which the movie no longer follows the device.
fn decoded(playback: &MoviePlayback) {
    let deadline = Instant::now() + Duration::from_millis(400);
    while playback.queue_levels().0 == 0
        && playback.wants_video()
        && !playback.stopped()
        && Instant::now() < deadline
    {
        thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn a_movie_opens_decodes_presents_and_completes_through_the_live_host() {
    use yuris_host::{
        AudioDevice,
        movie::{MovieAudioBus, MovieDevice},
    };
    let path = std::env::temp_dir().join(format!("yuris-live-movie-{}.mpg", std::process::id()));
    if let Some(input) = std::env::var_os("YURIS_LIVE_MOVIE") {
        std::fs::copy(input, &path).unwrap();
    } else {
        std::fs::write(&path, fixture()).unwrap();
    }
    struct Remove(std::path::PathBuf);
    impl Drop for Remove {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }
    let _remove = Remove(path.clone());
    let mut reference =
        MovieDecoder::open(File::open(&path).unwrap(), File::open(&path).unwrap()).unwrap();
    let mut expected = std::collections::BTreeMap::new();
    while let Some(frame) = next_video(&mut reference).unwrap() {
        expected.insert(
            time_ns(frame.timing.pts),
            MovieSurface::convert(&frame, (32, 24)).unwrap().bgra,
        );
    }
    let bus = MovieAudioBus::default();
    let mut movies = LiveMovies::new(bus.clone());
    let mut device = MovieDevice::new(
        FakeDevice {
            frames: 0,
            writes: 0,
        },
        bus,
    );
    device.open().unwrap();
    let file = MovieFile {
        name: b"movie.mpg".to_vec(),
        path,
    };
    let started = movies
        .event(
            MovieEvent::Play {
                backend: MovieBackend::DirectShow,
                generation: 17,
                file: Some(&file),
                rect: MovieRect {
                    x: 0,
                    y: 0,
                    width: 32,
                    height: 24,
                },
                volume: 256,
                reuse: false,
            },
            (32, 24),
            || Ok(true),
        )
        .unwrap();
    assert_eq!(started, MovieReply::Started);
    let playback = movies.views()[0].as_ref().unwrap().0.clone();
    let deadline = Instant::now() + Duration::from_secs(10 + expected.len() as u64 / 60);
    let mut shown = 0;
    let completion = loop {
        assert!(Instant::now() < deadline, "movie did not complete");
        decoded(&playback);
        device.write(&[[0.0; 2]; 441]).unwrap();
        device.status().unwrap();
        if let Some(frame) = playback.take_video() {
            assert_eq!(frame.surface.bgra, expected[&frame.pts_ns]);
            shown += 1;
        }
        if let Some(completed) = movies.completed()[0] {
            break completed;
        }
        thread::sleep(Duration::from_millis(1));
    };
    assert!(shown > 10, "only {shown} pictures shown");
    assert_eq!(
        completion,
        MovieCompletion {
            backend: MovieBackend::DirectShow,
            generation: 17,
            reason: MovieCompletionReason::Complete
        }
    );
    assert_eq!(movies.completed(), [None, None]);
    eprintln!(
        "live movie decoded_pictures={} presented_pictures={shown} completion_generation=17",
        expected.len()
    );
}

#[test]
fn both_retained_movie_backends_decode_and_present_independently() {
    use yuris_host::{AudioDevice, movie::MovieDevice};
    let path = std::env::temp_dir().join(format!("yuris-dual-movie-{}.mpg", std::process::id()));
    if let Some(input) = std::env::var_os("YURIS_LIVE_DUAL_MOVIE") {
        std::fs::copy(input, &path).unwrap();
    } else {
        std::fs::write(&path, fixture()).unwrap();
    }
    let mut reference =
        MovieDecoder::open(File::open(&path).unwrap(), File::open(&path).unwrap()).unwrap();
    let mut expected = std::collections::BTreeMap::new();
    while let Some(frame) = next_video(&mut reference).unwrap() {
        expected.insert(
            time_ns(frame.timing.pts),
            MovieSurface::convert(&frame, (32, 24)).unwrap().bgra,
        );
    }
    let file = MovieFile {
        name: b"dual.mpg".to_vec(),
        path: path.clone(),
    };
    let bus = MovieAudioBus::default();
    let mut device = MovieDevice::new(
        FakeDevice {
            frames: 0,
            writes: 0,
        },
        bus.clone(),
    );
    device.open().unwrap();
    let mut movies = LiveMovies::new(bus);
    let rect = MovieRect {
        x: 0,
        y: 0,
        width: 32,
        height: 24,
    };
    assert_eq!(
        movies
            .event(
                MovieEvent::Play {
                    backend: MovieBackend::DirectShow,
                    generation: 11,
                    file: Some(&file),
                    rect,
                    volume: 256,
                    reuse: false
                },
                (32, 24),
                || Ok(true)
            )
            .unwrap(),
        MovieReply::Started
    );
    let a = movies.views()[0].as_ref().unwrap().0.clone();
    for _ in 0..15 {
        device.write(&[[0.0; 2]; 441]).unwrap();
        device.status().unwrap();
        a.take_video();
        thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(
        movies
            .event(
                MovieEvent::Prepare {
                    backend: MovieBackend::Mci,
                    generation: 12,
                    file: &file,
                    rect,
                    volume: 256
                },
                (32, 24),
                || Ok(true)
            )
            .unwrap(),
        MovieReply::Done
    );
    assert_eq!(
        movies
            .event(
                MovieEvent::Play {
                    backend: MovieBackend::Mci,
                    generation: 13,
                    file: Some(&file),
                    rect,
                    volume: 256,
                    reuse: true
                },
                (32, 24),
                || Ok(true)
            )
            .unwrap(),
        MovieReply::Started
    );
    let b = movies.views()[1].as_ref().unwrap().0.clone();
    assert!(a.position_ns() > b.position_ns());
    let deadline = Instant::now() + Duration::from_secs(20 + expected.len() as u64 / 30);
    let mut done = [false; 2];
    let mut shown = [0; 2];
    while !done.iter().all(|&done| done) {
        assert!(Instant::now() < deadline, "dual movies did not complete");
        decoded(&a);
        decoded(&b);
        device.write(&[[0.0; 2]; 441]).unwrap();
        device.status().unwrap();
        for (i, p) in [&a, &b].into_iter().enumerate() {
            if let Some(frame) = p.take_video() {
                assert_eq!(frame.surface.bgra, expected[&frame.pts_ns]);
                shown[i] += 1;
            }
        }
        for (i, completion) in movies.completed().into_iter().enumerate() {
            if let Some(completion) = completion {
                assert!(!done[i], "duplicate completion");
                assert_eq!(completion.generation, [11, 13][i]);
                assert_eq!(completion.reason, MovieCompletionReason::Complete);
                done[i] = true;
                if i == 0 {
                    movies
                        .event(
                            MovieEvent::Release {
                                backend: MovieBackend::DirectShow,
                                generation: 11,
                            },
                            (32, 24),
                            || panic!("DS release waited"),
                        )
                        .unwrap();
                    assert!(!b.retired());
                }
            }
        }
        thread::sleep(Duration::from_millis(1));
    }
    // The first one goes on by itself while a busy machine opens the second.
    assert!(shown[0] > 0 && shown[1] > 10, "{shown:?}");
    assert!(movies.views()[0].is_none() && movies.views()[1].is_some());
    assert_eq!(movies.completed(), [None, None]);
    std::fs::remove_file(path).unwrap();
    eprintln!(
        "dual live movie reference_pictures={} presented={shown:?} generations=[11,13]",
        expected.len()
    );
}

#[test]
#[ignore = "opt-in release benchmark with a read-only movie and fake output"]
fn measure_live_movie_pipeline_with_fake_output() {
    use yuris_host::{AudioDevice, movie::MovieDevice};
    let path = std::env::var_os("YURIS_LIVE_BENCH").expect("set YURIS_LIVE_BENCH");
    let file = MovieFile {
        name: b"benchmark.mpg".to_vec(),
        path: path.into(),
    };
    let size = std::env::var("YURIS_LIVE_BENCH_SIZE").unwrap_or_else(|_| "1920x1080".into());
    let (width, height) = size.split_once('x').unwrap();
    let size = (
        width.parse::<u32>().unwrap(),
        height.parse::<u32>().unwrap(),
    );
    let bus = MovieAudioBus::default();
    let mut movies = LiveMovies::new(bus.clone());
    let mut device = MovieDevice::new(
        FakeDevice {
            frames: 0,
            writes: 0,
        },
        bus,
    );
    device.open().unwrap();
    assert_eq!(
        movies
            .event(
                MovieEvent::Play {
                    backend: MovieBackend::DirectShow,
                    generation: 1,
                    file: Some(&file),
                    rect: MovieRect {
                        x: 0,
                        y: 0,
                        width: size.0 as i32,
                        height: size.1 as i32
                    },
                    volume: 256,
                    reuse: false
                },
                size,
                || Ok(true)
            )
            .unwrap(),
        MovieReply::Started
    );
    let p = movies.views()[0].as_ref().unwrap().0.clone();
    let start = Instant::now();
    let mut shown = 0;
    let mut max_queue = (0, 0);
    let mut polls = Vec::new();
    let mut displayed = None;
    for step in 1..10_000 {
        let before = Instant::now();
        device.write(&[[0.0; 2]; 441]).unwrap();
        device.status().unwrap();
        if let Some(frame) = p.take_video() {
            assert_eq!(frame.surface.size, size);
            displayed = Some(frame.surface);
            shown += 1;
        }
        let levels = p.queue_levels();
        max_queue = (max_queue.0.max(levels.0), max_queue.1.max(levels.1));
        let completed = movies.completed()[0];
        polls.push(before.elapsed().as_nanos());
        if let Some(completed) = completed {
            assert_eq!(completed.reason, MovieCompletionReason::Complete);
            assert!(displayed.is_some());
            polls.sort_unstable();
            eprintln!(
                "live pipeline target={}x{} presented={shown} wall_ms={} media_ns={} max_video_queue={} max_pcm_bytes={} fake_ui_p99_ns={} fake_ui_max_ns={}",
                size.0,
                size.1,
                start.elapsed().as_millis(),
                p.position_ns(),
                max_queue.0,
                max_queue.1,
                polls[polls.len() * 99 / 100],
                polls[polls.len() - 1]
            );
            return;
        }
        let due = start + Duration::from_millis(step * 10);
        if let Some(delay) = due.checked_duration_since(Instant::now()) {
            thread::sleep(delay);
        }
    }
    panic!("movie pipeline did not terminate");
}

#[test]
fn an_unusable_track_does_not_prevent_the_other_track_from_playing() {
    use yuris_host::{AudioDevice, movie::MovieDevice};
    for bad_video in [false, true] {
        let mut bytes = fixture_packets(4);
        let needle = if bad_video {
            [0, 0, 1, 0xb3]
        } else {
            0xfffd_8400u32.to_be_bytes()
        };
        for at in 0..bytes.len() - 3 {
            if bytes[at..at + 4] == needle {
                bytes[at..at + 4].fill(0);
            }
        }
        let path = std::env::temp_dir().join(format!(
            "yuris-one-movie-track-{}-{bad_video}.mpg",
            std::process::id()
        ));
        std::fs::write(&path, bytes).unwrap();
        let file = MovieFile {
            name: b"one-track.mpg".to_vec(),
            path: path.clone(),
        };
        let bus = MovieAudioBus::default();
        let mut movies = LiveMovies::new(bus.clone());
        let mut device = MovieDevice::new(
            FakeDevice {
                frames: 0,
                writes: 0,
            },
            bus,
        );
        device.open().unwrap();
        assert_eq!(
            movies
                .event(
                    MovieEvent::Play {
                        backend: MovieBackend::DirectShow,
                        generation: 1,
                        file: Some(&file),
                        rect: MovieRect::default(),
                        volume: 256,
                        reuse: false
                    },
                    (32, 24),
                    || Ok(true)
                )
                .unwrap(),
            MovieReply::Started
        );
        std::fs::remove_file(path).unwrap();
        let p = movies.views()[0].as_ref().unwrap().0.clone();
        assert_eq!(p.has_audio(), bad_video);
        let deadline = Instant::now() + Duration::from_secs(3);
        let mut shown = 0;
        loop {
            assert!(Instant::now() < deadline);
            device.write(&[[0.0; 2]; 441]).unwrap();
            device.status().unwrap();
            if p.take_video().is_some() {
                shown += 1;
            }
            if let Some(done) = movies.completed()[0] {
                assert_eq!(done.reason, MovieCompletionReason::Complete);
                break;
            }
            thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(shown > 0, !bad_video);
    }
}

fn fixture() -> Vec<u8> {
    fixture_packets(100)
}

pub(in crate::run) fn fixture_packets(count: u64) -> Vec<u8> {
    fn packet(id: u8, data: &[u8], pts: u64) -> Vec<u8> {
        let mut out = vec![0, 0, 1, id];
        out.extend(((data.len() + 5) as u16).to_be_bytes());
        out.extend([
            0x21 | ((pts >> 29) as u8 & 14),
            (pts >> 22) as u8,
            ((pts >> 14) as u8 & 254) | 1,
            (pts >> 7) as u8,
            ((pts as u8 & 127) << 1) | 1,
        ]);
        out.extend(data);
        out
    }
    // A 16x16 D picture. Four luma and two chroma blocks have zero DC delta.
    let mut video = vec![0, 0, 1, 0xb3, 1, 0, 0x10, 0x13, 0xff, 0xff, 0xe0, 0xa0];
    video.extend([0, 0, 1, 0, 0, 0x27, 0xff, 0xf8]);
    let mut bits = vec![0, 1, 0, 0, 0, 0, 1, 1];
    for _ in 0..4 {
        bits.extend([1, 0, 0]);
    }
    for _ in 0..2 {
        bits.extend([0, 0]);
    }
    bits.push(1);
    video.extend([0, 0, 1, 1]);
    for part in bits.chunks(8) {
        video.push(part.iter().fold(0, |n, &bit| n * 2 + bit) << (8 - part.len()));
    }
    video.extend([0, 0, 1, 0xb7]);
    let mut audio = vec![0; 384];
    audio[..4].copy_from_slice(&0xfffd_8400_u32.to_be_bytes());
    let mut out = Vec::new();
    for i in 0..count {
        if i < 60 {
            out.extend(packet(0xe0, &video, i * 3600));
        }
        out.extend(packet(0xc0, &audio, i * 2160));
    }
    out
}

#[test]
fn a_movie_opens_and_shows_pictures_on_a_screen_of_any_size() {
    let path = std::env::temp_dir().join(format!("yuris-movie-screen-{}.mpg", std::process::id()));
    std::fs::write(&path, fixture()).unwrap();
    let file = MovieFile {
        name: b"movie.mpg".to_vec(),
        path: path.clone(),
    };
    let mut movies = LiveMovies::new(MovieAudioBus::default());
    for (size, shown) in [
        ((2560, 1440), (2560, 1440)),
        ((3840, 2160), (3840, 2160)),
        ((7680, 4320), (3840, 2160)),
    ] {
        let event = MovieEvent::Play {
            backend: MovieBackend::DirectShow,
            generation: 1,
            file: Some(&file),
            rect: MovieRect::default(),
            volume: 256,
            reuse: false,
        };
        let reply = movies.event(event, size, || Ok(true)).unwrap();
        assert_eq!(reply, MovieReply::Started, "{size:?}");
        let playback = movies.views()[0].as_ref().unwrap().0.clone();
        let deadline = Instant::now() + Duration::from_secs(20);
        let frame = loop {
            assert!(Instant::now() < deadline, "no picture at {size:?}");
            if let Some(frame) = playback.take_video() {
                break frame;
            }
            thread::sleep(Duration::from_millis(1));
        };
        assert_eq!(frame.surface.size, shown);
    }
    movies.retire(0);
    let _ = std::fs::remove_file(path);
}

struct Opened {
    movies: LiveMovies,
    playback: MoviePlayback,
    path: std::path::PathBuf,
}
impl Drop for Opened {
    fn drop(&mut self) {
        self.movies.retire(0);
        let _ = std::fs::remove_file(&self.path);
    }
}
fn opened(name: &str, size: (u32, u32)) -> Opened {
    let file = format!("yuris-movie-{name}-{}.mpg", std::process::id());
    let path = std::env::temp_dir().join(file);
    std::fs::write(&path, fixture()).unwrap();
    let file = MovieFile {
        name: b"movie.mpg".to_vec(),
        path: path.clone(),
    };
    let mut movies = LiveMovies::new(MovieAudioBus::default());
    let event = MovieEvent::Prepare {
        backend: MovieBackend::DirectShow,
        generation: 1,
        file: &file,
        rect: MovieRect::default(),
        volume: 256,
    };
    let reply = movies.event(event, size, || Ok(true)).unwrap();
    assert_eq!(reply, MovieReply::Done);
    let playback = movies.views()[0].as_ref().unwrap().0.clone();
    Opened {
        movies,
        playback,
        path,
    }
}
fn until(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while !done() {
        assert!(Instant::now() < deadline, "{what}");
        thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn resizing_neither_loses_pictures_nor_decodes_ahead_of_the_clock() {
    let movie = opened("resize", (32, 24));
    let p = &movie.playback;
    until("pictures", || p.queue_levels().0 == 2);
    let first = p.stale();
    for n in 0..100 {
        let moved = Instant::now();
        p.resize((32 + n, 24 + n));
        thread::sleep(Duration::from_millis(1));
        // While it moves nothing is made again, unless this thread was late.
        assert!(n == 0 || moved.elapsed() > SETTLED / 4 || p.stale().is_some());
    }
    assert_eq!(first, None);
    until("remade pictures", || p.stale().is_none());
    assert_eq!(p.queue_levels().0, 2);
    let start = p.position_ns();
    let mut first = None;
    until("the first picture", || {
        first = p.take_video();
        first.is_some()
    });
    let first = first.unwrap();
    assert_eq!((first.pts_ns, first.surface.size), (start, (131, 123)));
    // The picture in the window follows as well, also while nothing plays.
    p.resize((50, 40));
    until("the shown picture", || {
        p.take_video()
            .is_some_and(|f| (f.pts_ns, f.surface.size) == (start, (50, 40)))
    });
    p.stop();
    p.resize((60, 30));
    until("the stopped picture", || {
        p.take_video()
            .is_some_and(|f| (f.pts_ns, f.surface.size) == (start, (60, 30)))
    });
}

#[test]
fn sound_is_queued_before_a_picture_is_made() {
    let movie = opened("sound-first", (3840, 2160));
    let p = &movie.playback;
    until("a picture", || p.queue_levels().0 >= 1);
    let bytes = p.queue_levels().1;
    // 450 of the 500 ms that are queued at most.
    assert!(bytes >= 44100 * 8 * 450 / 1000, "{bytes}");
}
