use super::*;
use crate::run::sound::tests::{Scratch, wave};
use std::sync::atomic::{AtomicU64, AtomicUsize};
use yuris_host::AudioDeviceStatus;

#[derive(Default)]
struct Metrics {
    pcm: Vec<u8>,
    opens: usize,
    closes: usize,
    submitted: u64,
}
struct Fake {
    metrics: Arc<Mutex<Metrics>>,
    clock: Arc<AtomicU64>,
    origin: u64,
    fail: Arc<AtomicBool>,
}
impl AudioDevice for Fake {
    fn open(&mut self) -> io::Result<()> {
        self.metrics.lock().unwrap().opens += 1;
        self.origin = self.clock.load(Ordering::Relaxed);
        self.metrics.lock().unwrap().submitted = 0;
        if self.fail.load(Ordering::Relaxed) {
            Err(io::Error::other("no device"))
        } else {
            Ok(())
        }
    }
    fn status(&mut self) -> io::Result<AudioDeviceStatus> {
        if self.fail.load(Ordering::Relaxed) {
            return Err(io::Error::other("unplugged"));
        }
        let frames = self
            .clock
            .load(Ordering::Relaxed)
            .saturating_sub(self.origin)
            * 44100
            / 1000;
        Ok(AudioDeviceStatus {
            played_frames: frames.min(self.metrics.lock().unwrap().submitted),
            writable_frames: 44100,
        })
    }
    fn write(&mut self, pcm: &[u8]) -> io::Result<usize> {
        let mut metrics = self.metrics.lock().unwrap();
        metrics.pcm.extend(pcm);
        metrics.submitted += (pcm.len() / 4) as u64;
        Ok(pcm.len() / 4)
    }
    fn close(&mut self) {
        self.metrics.lock().unwrap().closes += 1;
    }
}
fn fake() -> Fake {
    Fake {
        metrics: Arc::default(),
        clock: Arc::default(),
        origin: 0,
        fail: Arc::default(),
    }
}
fn config(version: u32) -> Vec<u8> {
    let mut config = vec![0; 0x50];
    config[0x24] = if version == 247 { 1 } else { 2 };
    config[0x30] = 1;
    config
}
fn window() -> WindowState {
    WindowState::new(Arc::new(AtomicBool::new(true)))
}
fn set(id: &[u8], file: Option<&[u8]>, numbers: &[(&[u8], i64)]) -> SoundRequest {
    SoundRequest::Set {
        id: id.to_vec(),
        file: file.map(<[u8]>::to_vec),
        numbers: numbers.iter().map(|(k, v)| (k.to_vec(), *v)).collect(),
    }
}
fn query(engine: &mut Engine<Fake>, id: &[u8], field: &[u8]) -> i64 {
    match engine
        .request(SoundRequest::Query {
            id: id.to_vec(),
            fields: vec![field.to_vec()],
        })
        .unwrap()
        .as_slice()
    {
        [Some(yuris_core::vm::SoundValue::Integer(n))] => *n,
        other => panic!("unexpected query {other:?}"),
    }
}

#[test]
fn first_device_failure_has_no_private_voice_and_recovery_initializes_once() {
    let scratch = fixture();
    let fake = fake();
    let failed = fake.fail.clone();
    failed.store(true, Ordering::Relaxed);
    let mut engine = Engine::new(481, Some(&config(481)), &scratch.0, fake).unwrap();
    let window = window();
    advance(&mut engine, 0, &window);
    assert!(!engine.output.enabled());
    assert_eq!(
        engine
            .request(SoundRequest::Query {
                id: b"ROOT".to_vec(),
                fields: vec![b"PLAY".to_vec()]
            })
            .unwrap(),
        vec![None]
    );
    failed.store(false, Ordering::Relaxed);
    advance(&mut engine, 1000, &window);
    assert!(engine.output.enabled());
    assert_eq!(query(&mut engine, b"ROOT", b"PLAY"), 1);
    engine
        .request(set(b"voice", Some(b"tone.wav"), &[(b"PLAY", 1)]))
        .unwrap();
    advance(&mut engine, 1200, &window);
    failed.store(true, Ordering::Relaxed);
    advance(&mut engine, 1220, &window);
    failed.store(false, Ordering::Relaxed);
    advance(&mut engine, 2220, &window);
    assert_eq!(
        query(&mut engine, b"voice", b"TIME"),
        1220,
        "reconnect must not replace the runtime"
    );
}

#[test]
fn command_to_output_latency_includes_120_ms_queue_and_worker_gain_tick() {
    let scratch = fixture();
    let fake = fake();
    let metrics = fake.metrics.clone();
    let clock = fake.clock.clone();
    let mut engine = Engine::new(481, Some(&config(481)), &scratch.0, fake).unwrap();
    let window = window();
    advance(&mut engine, 0, &window);
    engine
        .request(set(b"voice", Some(b"tone.wav"), &[(b"PLAY", 1)]))
        .unwrap();
    for ms in (5..=100).step_by(5) {
        clock.store(ms, Ordering::Relaxed);
        advance(&mut engine, ms as i64, &window);
    }
    let metrics = metrics.lock().unwrap();
    let first = metrics
        .pcm
        .as_chunks::<4>()
        .0
        .iter()
        .position(|frame| *frame != [0, 0, 0, 0])
        .unwrap();
    assert_eq!(first, 6174, "44100*(120+20)/1000");
}
fn fixture() -> Scratch {
    let scratch = Scratch::new();
    let mut pcm = Vec::new();
    for i in 0i16..2000 {
        pcm.extend((1001 + i * 3).to_le_bytes());
        pcm.extend((-2003 - i * 2).to_le_bytes());
    }
    scratch.loose("tone.wav", &wave(2, 16, 1000, &pcm));
    scratch
}
fn advance(engine: &mut Engine<Fake>, time: i64, window: &WindowState) {
    engine.advance(time, window).unwrap();
}

#[test]
fn sixteen_buffers_and_two_positions_of_one_file_keep_separate_decoders() {
    let scratch = fixture();
    let fake = fake();
    let clock = fake.clock.clone();
    let mut engine = Engine::new(481, Some(&config(481)), &scratch.0, fake).unwrap();
    let window = window();
    advance(&mut engine, 0, &window);
    for i in 0..16 {
        engine
            .request(set(
                format!("v{i}").as_bytes(),
                Some(b"tone.wav"),
                &[(b"PLAY", 1), (b"START", i * 37), (b"LOOP", 0)],
            ))
            .unwrap();
    }
    for time in (20..=3000).step_by(20) {
        clock.store(time as u64, Ordering::Relaxed);
        advance(&mut engine, time, &window);
    }
    let output = engine.host.sound.output.as_ref().unwrap();
    assert_eq!(output.live_decoder_count(), 16);
    assert_eq!(query(&mut engine, b"v0", b"TIME"), 1000);
    // 37+1960=1997 is before END. The next 20 ms update resets TIME
    // to RESTART=0, discarding its 17 ms overshoot; 1020 ms then follows.
    assert_eq!(query(&mut engine, b"v1", b"TIME"), 1020);
    assert_eq!(query(&mut engine, b"v0", b"DATALEFT"), 4001);
    assert_eq!(query(&mut engine, b"v1", b"DATALEFT"), 4112);
    for i in 0..16 {
        engine
            .request(SoundRequest::Remove(format!("v{i}").into_bytes()))
            .unwrap();
    }
    assert_eq!(
        engine
            .host
            .sound
            .output
            .as_ref()
            .unwrap()
            .live_decoder_count(),
        0
    );
}

#[test]
fn device_loss_and_five_second_stall_leave_sound_time_loops_and_fades_running() {
    let scratch = fixture();
    for version in [247, 290, 481, 500, 555] {
        let fake = fake();
        let clock = fake.clock.clone();
        let fail = fake.fail.clone();
        let mut engine = Engine::new(version, Some(&config(version)), &scratch.0, fake).unwrap();
        let window = window();
        advance(&mut engine, 0, &window);
        engine
            .request(set(
                b"voice",
                Some(b"tone.wav"),
                &[(b"PLAY", 1), (b"FADE", 1000), (b"VOLUME", 173)],
            ))
            .unwrap();
        clock.store(400, Ordering::Relaxed);
        advance(&mut engine, 400, &window);
        fail.store(true, Ordering::Relaxed);
        clock.store(5400, Ordering::Relaxed);
        advance(&mut engine, 5400, &window);
        assert!(!engine.output.enabled());
        assert_eq!(query(&mut engine, b"voice", b"TIME"), 1400, "{version}");
        assert_eq!(query(&mut engine, b"voice", b"LOOPCOUNT"), 2, "{version}");
        assert_eq!(query(&mut engine, b"voice", b"VOLUME"), 173, "{version}");
        let before = query(&mut engine, b"voice", b"DATALEFT");
        fail.store(false, Ordering::Relaxed);
        clock.store(6420, Ordering::Relaxed);
        advance(&mut engine, 6420, &window);
        assert!(engine.output.enabled());
        assert_eq!(query(&mut engine, b"voice", b"TIME"), 420, "{version}");
        if matches!(version, 481 | 555) {
            assert_ne!(
                query(&mut engine, b"voice", b"DATALEFT"),
                before,
                "{version}"
            );
        } else {
            assert_eq!(query(&mut engine, b"voice", b"DATALEFT"), 4000);
        }
    }
}

#[test]
fn background_pause_freezes_time_and_fade_without_changing_own_pause() {
    let scratch = fixture();
    for version in [290, 481, 500, 555] {
        let mut engine = Engine::new(version, Some(&config(version)), &scratch.0, fake()).unwrap();
        let window = window();
        advance(&mut engine, 0, &window);
        engine
            .request(set(
                b"voice",
                Some(b"tone.wav"),
                &[(b"PLAY", 1), (b"FADE", 1000), (b"VOLUME", 173)],
            ))
            .unwrap();
        advance(&mut engine, 200, &window);
        window.active.store(false, Ordering::Relaxed);
        // Default background execution keeps playing.
        advance(&mut engine, 400, &window);
        assert_eq!(query(&mut engine, b"voice", b"TIME"), 400, "{version}");
        window.background.store(false, Ordering::Relaxed);
        advance(&mut engine, 420, &window);
        let time = query(&mut engine, b"voice", b"TIME");
        let volume = query(&mut engine, b"voice", b"VOLUME");
        advance(&mut engine, 1240, &window);
        assert_eq!(query(&mut engine, b"voice", b"TIME"), time, "{version}");
        assert_eq!(query(&mut engine, b"voice", b"VOLUME"), volume, "{version}");
        assert_eq!(query(&mut engine, b"voice", b"PAUSE"), 0);
        window.active.store(true, Ordering::Relaxed);
        advance(&mut engine, 1260, &window);
        advance(&mut engine, 1460, &window);
        assert_eq!(
            query(&mut engine, b"voice", b"TIME"),
            time + 200,
            "{version}"
        );
        assert!(
            query(&mut engine, b"voice", b"VOLUME") > volume,
            "{version}"
        );
    }
}

#[test]
fn global_resume_does_not_replace_a_buffer_loaded_during_pause_or_retry_siblings() {
    let scratch = fixture();
    for version in [290, 481, 500, 555] {
        let mut engine = Engine::new(version, Some(&config(version)), &scratch.0, fake()).unwrap();
        let window = window();
        advance(&mut engine, 0, &window);
        // 290 visits in reverse creation order; the occupied one must be first.
        let ids = if version == 290 {
            [b"b".as_slice(), b"a"]
        } else {
            [b"a".as_slice(), b"b"]
        };
        for id in ids {
            engine
                .request(set(id, Some(b"tone.wav"), &[(b"PLAY", 1)]))
                .unwrap();
        }
        advance(&mut engine, 200, &window);
        window.background.store(false, Ordering::Relaxed);
        window.active.store(false, Ordering::Relaxed);
        advance(&mut engine, 220, &window);
        assert!(
            engine.host.sound.cursor(b"a").is_none() && engine.host.sound.cursor(b"b").is_none()
        );
        engine
            .request(set(b"a", Some(b"tone.wav"), &[(b"PLAY", 1)]))
            .unwrap();
        assert!(engine.host.sound.cursor(b"a").is_some());
        window.active.store(true, Ordering::Relaxed);
        advance(&mut engine, 240, &window);
        assert!(
            engine.host.sound.cursor(b"b").is_none(),
            "failed global resume stops its visit, version {version}"
        );
        advance(&mut engine, 260, &window);
        assert!(
            engine.host.sound.cursor(b"b").is_none(),
            "latch was cleared before the failed visit"
        );
    }
}

#[test]
fn global_pause_version_switches_and_repeated_forced_visits_keep_their_order() {
    let scratch = fixture();
    for version in [247, 290, 481, 500, 555] {
        let mut engine = Engine::new(version, Some(&config(version)), &scratch.0, fake()).unwrap();
        let window = window();
        advance(&mut engine, 0, &window);
        engine
            .request(set(b"a", Some(b"tone.wav"), &[(b"PLAY", 1)]))
            .unwrap();
        advance(&mut engine, 200, &window);
        window.background.store(false, Ordering::Relaxed);
        window.active.store(false, Ordering::Relaxed);
        advance(&mut engine, 220, &window);
        window.background.store(true, Ordering::Relaxed);
        window.active.store(true, Ordering::Relaxed);
        advance(&mut engine, 240, &window);
        assert_eq!(
            query(&mut engine, b"a", b"TIME"),
            if version == 290 {
                220
            } else if version == 247 {
                240
            } else {
                220
            },
            "{version}"
        );
        advance(&mut engine, 260, &window);
        assert_eq!(
            query(&mut engine, b"a", b"TIME"),
            if version == 290 {
                220
            } else if version == 247 {
                260
            } else {
                240
            },
            "{version}"
        );
        if matches!(version, 481 | 500 | 555) {
            window.forced.store(true, Ordering::Relaxed);
            advance(&mut engine, 280, &window);
            engine
                .request(set(b"new", Some(b"tone.wav"), &[(b"PLAY", 1)]))
                .unwrap();
            advance(&mut engine, 300, &window);
            assert!(
                engine.host.sound.cursor(b"new").is_some(),
                "latched pause does not re-pause new PLAY"
            );
            window.background.store(false, Ordering::Relaxed);
            engine
                .request(set(b"new2", Some(b"tone.wav"), &[(b"PLAY", 1)]))
                .unwrap();
            advance(&mut engine, 320, &window);
            assert!(
                engine.host.sound.cursor(b"new2").is_none(),
                "forced pause revisits with background disabled"
            );
            assert!(
                engine.host.sound.cursor(b"new").is_some(),
                "the previous paused fade already wrote pauseTick"
            );
            assert_eq!(query(&mut engine, b"new2", b"PAUSE"), 0);
        }
    }
}

#[test]
fn reconnect_retains_pitch_and_ring_position_instead_of_attaching_output_again() {
    let scratch = fixture();
    let fake = fake();
    let failed = fake.fail.clone();
    let mut engine = Engine::new(481, Some(&config(481)), &scratch.0, fake).unwrap();
    let window = window();
    advance(&mut engine, 0, &window);
    engine
        .request(set(
            b"a",
            Some(b"tone.wav"),
            &[(b"PLAY", 1), (b"VOLUME", 128), (b"PAN", 384)],
        ))
        .unwrap();
    advance(&mut engine, 20, &window);
    engine.request(set(b"a", None, &[(b"PITCH", 512)])).unwrap();
    advance(&mut engine, 200, &window);
    // PITCH is consumed at 23 ms (the modern 3 ms queue wake). TIME was
    // sampled at 183 ms: 23 + 160*1.5 = 263, while DATA stays instantaneous.
    assert_eq!(query(&mut engine, b"a", b"TIME"), 263);
    failed.store(true, Ordering::Relaxed);
    advance(&mut engine, 220, &window);
    failed.store(false, Ordering::Relaxed);
    advance(&mut engine, 1220, &window);
    assert_eq!(query(&mut engine, b"a", b"TIME"), 1793);
    assert_eq!(query(&mut engine, b"a", b"DATALEFT"), 6455);
    assert_eq!(engine.host.sound.cursor(b"a").unwrap().bytes, 3272);
    assert_eq!(engine.host.sound.cursor(b"a").unwrap().fraction, 500);
    assert_eq!(query(&mut engine, b"a", b"VOLUME"), 128);
    assert_eq!(query(&mut engine, b"a", b"PAN"), 384);
}

#[test]
fn a_long_catch_up_can_stop_between_bounded_mix_chunks() {
    let scratch = fixture();
    let mut engine = Engine::new(481, Some(&config(481)), &scratch.0, fake()).unwrap();
    let window = window();
    let mut visits = 0;
    engine
        .advance_until(3600000, &window, || {
            visits += 1;
            visits > 3
        })
        .unwrap();
    assert_eq!(engine.now, 60);
}

#[test]
fn thread_runs_while_the_caller_is_idle_and_joins_before_device_drop() {
    let scratch = fixture();
    let metrics = Arc::new(Mutex::new(Metrics::default()));
    let captured = metrics.clone();
    let closed = Arc::new(AtomicUsize::new(0));
    let count = closed.clone();
    struct Counted(Fake, Arc<AtomicUsize>);
    impl AudioDevice for Counted {
        fn open(&mut self) -> io::Result<()> {
            self.0.open()
        }
        fn status(&mut self) -> io::Result<AudioDeviceStatus> {
            self.0.status()
        }
        fn write(&mut self, b: &[u8]) -> io::Result<usize> {
            self.0.write(b)
        }
        fn close(&mut self) {
            self.0.close()
        }
    }
    impl Drop for Counted {
        fn drop(&mut self) {
            self.1.fetch_add(1, Ordering::Relaxed);
        }
    }
    let mut live = LiveSound::start(
        481,
        Some(config(481)),
        scratch.0.clone(),
        window(),
        move || {
            let mut fake = fake();
            fake.metrics = captured;
            Counted(fake, count)
        },
    )
    .unwrap();
    assert!(live.enabled());
    live.request(set(
        b"voice",
        Some(b"tone.wav"),
        &[(b"PLAY", 1), (b"LOOP", 1)],
    ))
    .unwrap();
    let deadline = Instant::now() + Duration::from_secs(2);
    while !metrics.lock().unwrap().pcm.iter().any(|&v| v != 0) && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(10));
    }
    assert!(metrics.lock().unwrap().pcm.iter().any(|&v| v != 0));
    live.check().unwrap();
    drop(live);
    assert_eq!(closed.load(Ordering::Relaxed), 1);
}

#[test]
#[ignore = "optional real-file CPU benchmark; no audio device is opened"]
fn live_mixing_benchmark() {
    let game = PathBuf::from(std::env::var_os("YURIS_BENCH_GAME").expect("YURIS_BENCH_GAME"));
    let name = std::env::var("YURIS_BENCH_SOUND")
        .expect("ASCII YURIS_BENCH_SOUND")
        .into_bytes();
    struct Discard {
        clock: Arc<AtomicU64>,
        submitted: u64,
    }
    impl AudioDevice for Discard {
        fn open(&mut self) -> io::Result<()> {
            self.submitted = 0;
            Ok(())
        }
        fn status(&mut self) -> io::Result<AudioDeviceStatus> {
            Ok(AudioDeviceStatus {
                played_frames: (self.clock.load(Ordering::Relaxed) * 44100 / 1000)
                    .min(self.submitted),
                writable_frames: 44100,
            })
        }
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.submitted += (bytes.len() / 4) as u64;
            Ok(bytes.len() / 4)
        }
        fn close(&mut self) {}
    }
    for voices in [1, 16] {
        for round in 0..9 {
            let clock = Arc::new(AtomicU64::new(0));
            let mut engine = Engine::new(
                247,
                Some(&config(247)),
                &game,
                Discard {
                    clock: clock.clone(),
                    submitted: 0,
                },
            )
            .unwrap();
            let window = window();
            engine.advance(0, &window).unwrap();
            let begin = Instant::now();
            for i in 0..voices {
                engine
                    .request(set(
                        format!("v{i}").as_bytes(),
                        Some(&name),
                        &[
                            (b"PLAY", 1),
                            (b"START", 180000 + i * 137),
                            (b"LOOP", 0),
                            (b"VOLUME", 64),
                        ],
                    ))
                    .unwrap();
            }
            let setup = begin.elapsed();
            let mut steps = Vec::new();
            for time in (5..=62000).step_by(5) {
                clock.store(time as u64, Ordering::Relaxed);
                let begin = Instant::now();
                engine.advance(time, &window).unwrap();
                if time > 2000 {
                    steps.push(begin.elapsed().as_secs_f64());
                }
            }
            let total = steps.iter().sum::<f64>();
            steps.sort_by(f64::total_cmp);
            let resident = engine
                .host
                .sound
                .output
                .as_ref()
                .unwrap()
                .live_decoder_resident();
            println!(
                "BENCH voices={voices} round={round} setup_ms={:.3} work_seconds={total:.6} work_percent={:.3} max_ms={:.3} p99_ms={:.3} resident={resident}",
                setup.as_secs_f64() * 1000.0,
                total / 60.0 * 100.0,
                steps.last().unwrap() * 1000.0,
                steps[steps.len() * 99 / 100] * 1000.0
            );
        }
    }
}
