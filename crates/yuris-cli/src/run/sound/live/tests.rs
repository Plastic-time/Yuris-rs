use super::*;
use crate::run::sound::tests::{Scratch, wave};
use std::sync::atomic::{AtomicU64, AtomicUsize};
use yuris_host::{AudioDeviceStatus, AudioOutput};

#[derive(Default)]
struct Metrics {
    pcm: Vec<[f32; 2]>,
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
    fn write(&mut self, pcm: &[[f32; 2]]) -> io::Result<usize> {
        let mut metrics = self.metrics.lock().unwrap();
        metrics.pcm.extend(pcm);
        metrics.submitted += pcm.len() as u64;
        Ok(pcm.len())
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
fn query(engine: &mut Engine<AudioOutput<Fake>>, id: &[u8], field: &[u8]) -> i64 {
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
    let mut engine =
        Engine::new(481, Some(&config(481)), &scratch.0, AudioOutput::new(fake)).unwrap();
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
fn a_removed_voice_dies_away_without_a_click() {
    for version in [247, 290, 481, 500, 555] {
        let scratch = fixture();
        let fake = fake();
        let metrics = fake.metrics.clone();
        let clock = fake.clock.clone();
        let mut engine = Engine::new(
            version,
            Some(&config(version)),
            &scratch.0,
            AudioOutput::new(fake),
        )
        .unwrap();
        let window = window();
        let run = |engine: &mut Engine<AudioOutput<Fake>>, from: u64, to: u64| {
            for ms in (from..=to).step_by(5) {
                clock.store(ms, Ordering::Relaxed);
                advance(engine, ms as i64, &window);
            }
        };
        advance(&mut engine, 0, &window);
        engine
            .request(set(b"voice", Some(b"tone.wav"), &[(b"PLAY", 1)]))
            .unwrap();
        run(&mut engine, 5, 300);
        engine
            .request(SoundRequest::Remove(b"voice".to_vec()))
            .unwrap();
        run(&mut engine, 305, 600);
        let pcm = metrics.lock().unwrap().pcm.clone();
        let step = |pcm: &[[f32; 2]]| {
            pcm.windows(2)
                .map(|pair| (pair[1][0] - pair[0][0]).abs())
                .fold(0.0, f32::max)
        };
        let first = pcm.iter().position(|frame| *frame != [0.0; 2]).unwrap();
        let last = pcm.iter().rposition(|frame| *frame != [0.0; 2]).unwrap();
        // The start and the private voice's end are not of interest here.
        let (heard, end) = (&pcm[first + 500..last - 1000], &pcm[last - 1000..]);
        assert!(step(heard) > 0.0 || heard[0][0].abs() > 0.01, "{version}");
        assert!(step(end) <= step(heard) + 0.02, "{version}: {}", step(end));
    }
}

#[test]
fn command_to_output_latency_includes_120_ms_queue_and_worker_gain_tick() {
    let scratch = fixture();
    let fake = fake();
    let metrics = fake.metrics.clone();
    let clock = fake.clock.clone();
    let mut engine =
        Engine::new(481, Some(&config(481)), &scratch.0, AudioOutput::new(fake)).unwrap();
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
        .iter()
        // The rate converter rings before it, below what 16 bits can hold.
        .position(|frame| frame[0].abs() > 1e-4)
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
fn advance(engine: &mut Engine<AudioOutput<Fake>>, time: i64, window: &WindowState) {
    engine.advance_until(time, window, || false).unwrap();
}

#[test]
fn sixteen_buffers_and_two_positions_of_one_file_keep_separate_decoders() {
    let scratch = fixture();
    let fake = fake();
    let clock = fake.clock.clone();
    let mut engine =
        Engine::new(481, Some(&config(481)), &scratch.0, AudioOutput::new(fake)).unwrap();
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
        let mut engine = Engine::new(
            version,
            Some(&config(version)),
            &scratch.0,
            AudioOutput::new(fake),
        )
        .unwrap();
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
        let mut engine = Engine::new(
            version,
            Some(&config(version)),
            &scratch.0,
            AudioOutput::new(fake()),
        )
        .unwrap();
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
        let mut engine = Engine::new(
            version,
            Some(&config(version)),
            &scratch.0,
            AudioOutput::new(fake()),
        )
        .unwrap();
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
        let mut engine = Engine::new(
            version,
            Some(&config(version)),
            &scratch.0,
            AudioOutput::new(fake()),
        )
        .unwrap();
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
            // The pass that PLAY waits for freezes the new fade and writes
            // pauseTick, so the forced visits skip this buffer, as in the
            // original.
            assert!(
                engine.host.sound.cursor(b"new2").is_some(),
                "the paused fade of its own pass wrote pauseTick"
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
    let mut engine =
        Engine::new(481, Some(&config(481)), &scratch.0, AudioOutput::new(fake)).unwrap();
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
    // PITCH is consumed at the next pass, at 40 ms. TIME was sampled at
    // 200 ms: 40 + 160*1.5 = 280, while DATA stays instantaneous.
    assert_eq!(query(&mut engine, b"a", b"TIME"), 280);
    failed.store(true, Ordering::Relaxed);
    advance(&mut engine, 220, &window);
    failed.store(false, Ordering::Relaxed);
    advance(&mut engine, 1220, &window);
    // 40 + 1180*1.5 = 1810 ms: frame 1810 of the source and byte 7240, 3240 in
    // the ring of 4000.
    assert_eq!(query(&mut engine, b"a", b"TIME"), 1810);
    assert_eq!(query(&mut engine, b"a", b"DATALEFT"), 6431);
    assert_eq!(engine.host.sound.cursor(b"a").unwrap().bytes, 3240);
    assert_eq!(engine.host.sound.cursor(b"a").unwrap().fraction, 0);
    assert_eq!(query(&mut engine, b"a", b"VOLUME"), 128);
    assert_eq!(query(&mut engine, b"a", b"PAN"), 384);
}

#[test]
fn a_long_catch_up_can_stop_between_bounded_mix_chunks() {
    let scratch = fixture();
    let mut engine = Engine::new(
        481,
        Some(&config(481)),
        &scratch.0,
        AudioOutput::new(fake()),
    )
    .unwrap();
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
fn a_global_resume_brings_back_what_was_playing_and_nothing_else() {
    let scratch = fixture();
    for version in [290, 481, 500, 555] {
        let mut engine = Engine::new(
            version,
            Some(&config(version)),
            &scratch.0,
            AudioOutput::new(fake()),
        )
        .unwrap();
        let window = window();
        advance(&mut engine, 0, &window);
        let playing = |engine: &Engine<AudioOutput<Fake>>| {
            [b"a".as_slice(), b"g/x", b"p", b"e", b"f"]
                .map(|id| engine.host.sound.cursor(id).is_some())
        };
        engine.request(set(b"g/", None, &[])).unwrap();
        for id in [b"a".as_slice(), b"g/x", b"p", b"e", b"f"] {
            engine
                .request(set(id, Some(b"tone.wav"), &[(b"PLAY", 1), (b"LOOP", 0)]))
                .unwrap();
        }
        advance(&mut engine, 20, &window);
        engine.request(set(b"f", None, &[(b"PITCH", 512)])).unwrap();
        advance(&mut engine, 200, &window);
        assert_eq!(playing(&engine), [true; 5], "{version}");
        engine.request(set(b"p", None, &[(b"PAUSE", 1)])).unwrap();
        advance(&mut engine, 220, &window);
        assert_eq!(
            playing(&engine),
            [true, true, false, true, true],
            "{version}"
        );
        window.background.store(false, Ordering::Relaxed);
        window.active.store(false, Ordering::Relaxed);
        advance(&mut engine, 220, &window);
        engine
            .request(set(b"a", None, &[(b"VOLUME", 200), (b"END", 900)]))
            .unwrap();
        advance(&mut engine, 240, &window);
        assert_eq!(query(&mut engine, b"a", b"END"), 900);
        assert_eq!(playing(&engine), [false; 5], "{version}");
        engine.request(set(b"e", None, &[(b"E", 0)])).unwrap();
        advance(&mut engine, 400, &window);
        assert_eq!(query(&mut engine, b"p", b"PAUSE"), 1);
        assert_eq!(query(&mut engine, b"a", b"PAUSE"), 0);
        window.active.store(true, Ordering::Relaxed);
        advance(&mut engine, 420, &window);
        assert_eq!(
            playing(&engine),
            [true, true, false, false, true],
            "{version}"
        );
        let end = if matches!(version, 290 | 500) {
            2000
        } else {
            900
        };
        assert_eq!(query(&mut engine, b"a", b"END"), end, "{version}");
        // The pitch of the one that had it comes back with it.
        let at = |engine: &Engine<AudioOutput<Fake>>, id: &[u8]| {
            engine.host.sound.cursor(id).unwrap().bytes
        };
        let before = (at(&engine, b"a"), at(&engine, b"f"));
        advance(&mut engine, 520, &window);
        assert_eq!(at(&engine, b"a") - before.0, 400, "{version}");
        assert_eq!(at(&engine, b"f") - before.1, 600, "{version}");
    }
}

#[test]
fn a_play_in_the_iteration_that_loses_the_focus_comes_after_the_pause() {
    let scratch = fixture();
    for version in [290, 481, 500, 555] {
        let mut engine = Engine::new(
            version,
            Some(&config(version)),
            &scratch.0,
            AudioOutput::new(fake()),
        )
        .unwrap();
        let window = window();
        advance(&mut engine, 0, &window);
        for (id, play) in [(b"a".as_slice(), 1), (b"b", 0)] {
            engine
                .request(set(id, Some(b"tone.wav"), &[(b"PLAY", play)]))
                .unwrap();
        }
        advance(&mut engine, 220, &window);
        window.background.store(false, Ordering::Relaxed);
        window.active.store(false, Ordering::Relaxed);
        advance(&mut engine, 220, &window);
        engine.request(set(b"b", None, &[(b"PLAY", 1)])).unwrap();
        advance(&mut engine, 240, &window);
        assert!(engine.host.sound.cursor(b"a").is_none(), "{version}");
        assert!(engine.host.sound.cursor(b"b").is_some(), "{version}");
    }
}

#[test]
fn a_caption_pause_needs_no_focus_loss_and_290_has_none() {
    let scratch = fixture();
    for version in [247, 290, 481, 500, 555] {
        for background in [false, true] {
            let mut engine = Engine::new(
                version,
                Some(&config(version)),
                &scratch.0,
                AudioOutput::new(fake()),
            )
            .unwrap();
            let window = window();
            advance(&mut engine, 0, &window);
            engine
                .request(set(b"a", Some(b"tone.wav"), &[(b"PLAY", 1)]))
                .unwrap();
            advance(&mut engine, 200, &window);
            window.background.store(background, Ordering::Relaxed);
            window.forced.store(true, Ordering::Relaxed);
            for now in [220, 240, 260] {
                advance(&mut engine, now, &window);
            }
            assert_eq!(
                engine.host.sound.cursor(b"a").is_some(),
                version < 481,
                "{version}"
            );
            window.forced.store(false, Ordering::Relaxed);
            advance(&mut engine, 280, &window);
            assert!(engine.host.sound.cursor(b"a").is_some(), "{version}");
        }
    }
}

#[test]
fn a_night_asleep_costs_one_second_of_mixing_and_sounds_resume() {
    let scratch = fixture();
    let mut engine = Engine::new(
        481,
        Some(&config(481)),
        &scratch.0,
        AudioOutput::new(fake()),
    )
    .unwrap();
    let window = window();
    engine.tick(0, &window, || false).unwrap();
    engine
        .request(set(
            b"voice",
            Some(b"tone.wav"),
            &[(b"PLAY", 1), (b"LOOP", 0)],
        ))
        .unwrap();
    engine.tick(400, &window, || false).unwrap();
    engine.tick(1400, &window, || false).unwrap();
    assert_eq!((engine.now, engine.skipped), (1400, 0));
    engine.tick(1400 + 1001, &window, || false).unwrap();
    assert_eq!((engine.now, engine.skipped), (2400, 1));
    let night = 8 * 3600 * 1000;
    engine.tick(night, &window, || false).unwrap();
    assert_eq!(engine.now, 3400);
    assert_eq!(query(&mut engine, b"voice", b"TIME"), 1400);
    engine.tick(night + 20, &window, || false).unwrap();
    assert_eq!(engine.now, 3420);
    // A catch-up that was cut short goes on later instead of being skipped.
    engine.tick(night + 520, &window, || true).unwrap();
    assert_eq!(engine.now, 3420);
    engine.tick(night + 540, &window, || false).unwrap();
    assert_eq!(engine.now, 3940);
}

#[derive(Default)]
struct Recorder {
    pushed: Vec<usize>,
    polls: Vec<i64>,
    enabled: bool,
}
impl Sink for Recorder {
    fn push(&mut self, pcm: &[[f32; 2]]) -> io::Result<()> {
        self.pushed.push(pcm.len());
        Ok(())
    }
    fn poll(&mut self, now: i64) -> io::Result<()> {
        self.polls.push(now);
        Ok(())
    }
    fn enabled(&self) -> bool {
        self.enabled
    }
}

#[test]
fn a_late_worker_hands_over_only_what_is_still_worth_playing() {
    let scratch = fixture();
    let window = window();
    assert!(window.background.load(Ordering::Relaxed));
    let sink = Recorder {
        enabled: true,
        ..Recorder::default()
    };
    let mut engine = Engine::new(481, Some(&config(481)), &scratch.0, sink).unwrap();
    assert_eq!(engine.output.polls, [0], "@4 needs the first answer");
    assert!(engine.initialized);
    engine.tick(0, &window, || false).unwrap();
    engine.output.pushed.clear();
    engine.tick(1000, &window, || false).unwrap();
    // 760, 780, ... 1000: the oldest is 240 ms old when it arrives.
    assert_eq!(engine.output.pushed, [882; 13]);
    assert_eq!(engine.output.polls, [0, 0, 1000]);
    engine.tick(1007, &window, || false).unwrap();
    assert_eq!(engine.output.pushed[13..], [309]);

    let sink = Recorder {
        enabled: true,
        ..Recorder::default()
    };
    let mut engine = Engine::new(481, Some(&[0; 0x50]), &scratch.0, sink).unwrap();
    assert!(!engine.initialized, "sound is switched off");
    engine.tick(1000, &window, || false).unwrap();
    assert!(engine.output.polls.is_empty() && engine.output.pushed.is_empty());
}

#[test]
fn a_stopped_thread_is_disabled_and_its_fault_is_not_lost() {
    let live = start(|| ()).unwrap();
    let enabled = live.enabled.clone();
    assert!(enabled.load(Ordering::Relaxed));
    drop(live);
    assert!(!enabled.load(Ordering::Relaxed));

    let mut sound = SoundHost::new(Some(&config(481)));
    sound.live = Some(start(|| ()).unwrap());
    sound.check_live().unwrap();
    let live = sound.live.as_ref().unwrap();
    live.tx.send(Message::Stop).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while live.check().is_ok() && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(1));
    }
    let error = sound.check_live().unwrap_err().to_string();
    assert_eq!(error, "sound thread stopped");
    let live = sound.live.as_mut().unwrap();
    let error = live.request(SoundRequest::Remove(vec![])).unwrap_err();
    assert!(format!("{error:?}").contains("sound thread stopped"));
    *live.fault.lock().unwrap() = Some(Fault::Invalid("the reason"));
    let error = sound.stop_live().unwrap_err().to_string();
    assert!(error.contains("the reason"), "{error}");
    assert!(sound.live.is_none());
}

#[test]
fn disabled_configuration_never_opens_the_device_or_creates_private_sound() {
    let scratch = fixture();
    for version in [247, 290, 481, 500, 555] {
        let fake = fake();
        let metrics = fake.metrics.clone();
        let mut engine = Engine::new(
            version,
            Some(&[0; 0x50]),
            &scratch.0,
            AudioOutput::new(fake),
        )
        .unwrap();
        advance(&mut engine, 5000, &window());
        assert!(!engine.output.enabled());
        assert_eq!(metrics.lock().unwrap().opens, 0);
        let id = if version == 247 {
            b"YU-RIS_SYSTEM_MUTE_999999999".as_slice()
        } else {
            b"ROOT"
        };
        assert_eq!(
            engine
                .request(SoundRequest::Query {
                    id: id.to_vec(),
                    fields: vec![b"PLAY".to_vec()]
                })
                .unwrap(),
            [None]
        );
    }
}

#[test]
fn a_current_focus_change_is_not_backdated_into_five_seconds_of_catch_up() {
    let scratch = fixture();
    let mut engine = Engine::new(
        481,
        Some(&config(481)),
        &scratch.0,
        AudioOutput::new(fake()),
    )
    .unwrap();
    let window = window();
    advance(&mut engine, 0, &window);
    engine
        .request(set(
            b"voice",
            Some(b"tone.wav"),
            &[(b"PLAY", 1), (b"LOOP", 0)],
        ))
        .unwrap();
    advance(&mut engine, 200, &window);
    window.background.store(false, Ordering::Relaxed);
    window.active.store(false, Ordering::Relaxed);
    advance(&mut engine, 5200, &window);
    assert_eq!(query(&mut engine, b"voice", b"TIME"), 1200);
    assert_eq!(query(&mut engine, b"voice", b"LOOPCOUNT"), 2);
    assert_eq!(query(&mut engine, b"voice", b"PAUSE"), 0);
    advance(&mut engine, 5400, &window);
    assert_eq!(query(&mut engine, b"voice", b"TIME"), 1200);
}

#[test]
fn stop_cancels_a_joined_workers_catch_up_before_it_can_mix() {
    let scratch = fixture();
    let game = scratch.0.clone();
    let stopped = Arc::new(AtomicBool::new(false));
    let flag = stopped.clone();
    let final_time = Arc::new(AtomicU64::new(u64::MAX));
    let result = final_time.clone();
    let (tx, requests) = mpsc::channel();
    let (_reply, rx) = mpsc::channel();
    let worker = thread::spawn(move || {
        let mut engine =
            Engine::new(481, Some(&config(481)), &game, AudioOutput::new(fake())).unwrap();
        assert!(matches!(requests.recv().unwrap(), Message::Stop));
        let mut visits = 0;
        // The extra bound keeps a broken cancellation test finite.
        engine
            .advance_until(3600000, &window(), || {
                visits += 1;
                flag.load(Ordering::Relaxed) || visits > 4
            })
            .unwrap();
        result.store(engine.now as u64, Ordering::Relaxed);
    });
    let mut live = LiveSound {
        tx,
        rx,
        thread: Some(worker),
        enabled: Arc::default(),
        fault: Arc::default(),
        stopped,
    };
    live.stop();
    assert_eq!(final_time.load(Ordering::Relaxed), 0);
    assert!(live.thread.is_none());
}

#[test]
fn thread_runs_while_the_caller_is_idle_and_joins_before_device_drop() {
    let scratch = fixture();
    let metrics = Arc::new(Mutex::new(Metrics::default()));
    let captured = metrics.clone();
    let clock = Arc::new(AtomicU64::new(0));
    let ticks = clock.clone();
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
        fn write(&mut self, b: &[[f32; 2]]) -> io::Result<usize> {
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
        None,
        Some(config(481)),
        scratch.0.clone(),
        window(),
        || (),
        move || {
            let mut fake = fake();
            fake.metrics = captured;
            fake.clock = ticks;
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
    while !metrics.lock().unwrap().pcm.iter().any(|&v| v != [0.0; 2]) && Instant::now() < deadline {
        clock.fetch_add(10, Ordering::Relaxed);
        thread::sleep(Duration::from_millis(10));
    }
    assert!(metrics.lock().unwrap().pcm.iter().any(|&v| v != [0.0; 2]));
    live.check().unwrap();
    drop(live);
    assert_eq!(closed.load(Ordering::Relaxed), 1);
}

fn start(configure: impl FnOnce() + Send + 'static) -> io::Result<LiveSound> {
    let scratch = fixture();
    LiveSound::start(
        481,
        None,
        Some(config(481)),
        scratch.0.clone(),
        window(),
        configure,
        fake,
    )
}

#[test]
fn live_sound_receives_both_555_play_retry_values() {
    use yuris_core::vm::{SoundPlayRetry, SoundValue};
    for (policy, expected) in [(SoundPlayRetry::Acknowledge, 0), (SoundPlayRetry::Retry, 1)] {
        let scratch = fixture();
        let mut live = LiveSound::start(
            555,
            Some(policy),
            Some(config(555)),
            scratch.0.clone(),
            window(),
            || (),
            fake,
        )
        .unwrap();
        live.request(set(
            b"voice",
            Some(b"tone.wav"),
            &[(b"LOOP", 1), (b"PLAY", 1)],
        ))
        .unwrap();
        // The pass that PLAY waits for leaves the level at the start of its
        // fade. A STOP in the next timed pass would start from there and end
        // at once, so a later pass completes the fade first.
        thread::sleep(Duration::from_millis(50));
        live.request(set(b"voice", None, &[(b"PLAY", 0), (b"FADE", 1000)]))
            .unwrap();
        live.request(set(b"voice", None, &[(b"PLAY", 1)])).unwrap();
        let reply = live
            .request(SoundRequest::Query {
                id: b"voice".to_vec(),
                fields: vec![b"PLAY".to_vec()],
            })
            .unwrap();
        assert_eq!(reply, [Some(SoundValue::Integer(expected))], "{policy:?}");
    }
}

#[test]
fn play_retry_survives_delayed_device_initialization() {
    use yuris_core::vm::SoundPlayRetry;
    for (policy, expected) in [(SoundPlayRetry::Acknowledge, 0), (SoundPlayRetry::Retry, 1)] {
        let scratch = fixture();
        let device = fake();
        let failed = device.fail.clone();
        failed.store(true, Ordering::Relaxed);
        let mut engine = Engine::new(
            555,
            Some(&config(555)),
            &scratch.0,
            AudioOutput::new(device),
        )
        .unwrap();
        engine.host.sound.play_retry = Some(policy);
        engine.runtime.set_play_retry(policy);
        let window = window();
        advance(&mut engine, 0, &window);
        assert!(!engine.initialized);
        failed.store(false, Ordering::Relaxed);
        advance(&mut engine, 1000, &window);
        assert!(engine.initialized);
        engine
            .request(set(
                b"voice",
                Some(b"tone.wav"),
                &[(b"LOOP", 1), (b"PLAY", 1)],
            ))
            .unwrap();
        engine
            .request(set(b"voice", None, &[(b"PLAY", 0), (b"FADE", 1000)]))
            .unwrap();
        engine
            .request(set(b"voice", None, &[(b"PLAY", 1)]))
            .unwrap();
        assert_eq!(
            query(&mut engine, b"voice", b"PLAY"),
            expected,
            "{policy:?}"
        );
    }
}

#[test]
fn a_sound_thread_that_panics_says_why_and_answers_nothing() {
    let error = start(|| panic!("worker {}", "bug")).err().unwrap();
    assert!(error.to_string().contains("worker bug"), "{error}");
    let error = start(|| panic!("plain bug")).err().unwrap();
    assert!(error.to_string().contains("plain bug"), "{error}");

    struct Bug(Arc<AtomicBool>);
    impl AudioDevice for Bug {
        fn open(&mut self) -> io::Result<()> {
            Ok(())
        }
        fn status(&mut self) -> io::Result<AudioDeviceStatus> {
            assert!(!self.0.load(Ordering::Relaxed), "driver bug");
            Ok(AudioDeviceStatus {
                played_frames: 0,
                writable_frames: 0,
            })
        }
        fn write(&mut self, _: &[[f32; 2]]) -> io::Result<usize> {
            Ok(0)
        }
        fn close(&mut self) {}
    }
    let scratch = fixture();
    let bug = Arc::new(AtomicBool::new(false));
    let trigger = bug.clone();
    let window = window();
    let failed = window.failed.clone();
    let mut live = LiveSound::start(
        481,
        None,
        Some(config(481)),
        scratch.0.clone(),
        window,
        || (),
        move || Bug(trigger),
    )
    .unwrap();
    assert!(live.enabled());
    bug.store(true, Ordering::Relaxed);
    let deadline = Instant::now() + Duration::from_secs(5);
    let error = loop {
        let request = SoundRequest::Remove(b"none".to_vec());
        if let Err(error) = live.request(request) {
            break format!("{error:?}");
        }
        assert!(Instant::now() < deadline);
        thread::sleep(Duration::from_millis(1));
    };
    assert!(error.contains("audio thread stopped"), "{error}");
    while live.enabled() {
        assert!(Instant::now() < deadline);
    }
    assert!(
        live.check()
            .unwrap_err()
            .to_string()
            .contains("audio thread")
    );
    while !failed.load(Ordering::Acquire) {
        assert!(Instant::now() < deadline);
    }
}

#[test]
fn a_fault_in_the_last_request_reaches_the_window() {
    let mut live = start(|| ()).unwrap();
    *live.fault.lock().unwrap() = Some(Fault::Invalid("the reason"));
    // The thread ends between the check and the reply.
    let error = live.gone();
    assert!(format!("{error:?}").contains("the reason"));
    assert!(live.request(SoundRequest::Remove(vec![])).is_err());
}

#[test]
fn sound_commands_work_during_a_device_loss() {
    use std::collections::HashMap;
    use yuris_core::vm::{Effect, Limits, Program, Stop};
    use yuris_core::ybn::{
        Command, CommandArgument, Commands, Label, Labels, Script, Variable, VariableInitial,
        VariableScope, Variables,
    };

    struct VmHost {
        sound: SoundHost,
        fail: Arc<AtomicBool>,
        metrics: Arc<Mutex<Metrics>>,
        lines: Vec<Vec<u8>>,
    }
    impl Host for VmHost {
        fn word(&mut self, _: Site, bytes: &[u8]) -> io::Result<()> {
            self.lines.push(bytes.to_vec());
            Ok(())
        }
        fn sound_enabled(&self) -> bool {
            self.sound.enabled()
        }
        fn sound_driver(&mut self) -> Option<&mut dyn SoundDriver> {
            self.sound.driver()
        }
        fn effect(
            &mut self,
            _: &Command<'_>,
            _: &Script,
            _: &[yuris_core::ybn::Argument],
        ) -> Effect {
            Effect::Ignore
        }
        fn instruction(&mut self, _: Site, command: &Command<'_>) -> io::Result<()> {
            self.sound.check_live()?;
            if matches!(command.name, b"CHECK_OFF" | b"CHECK_ON") {
                let lost = command.name == b"CHECK_OFF";
                self.fail.store(lost, Ordering::Relaxed);
                let count = || {
                    let metrics = self.metrics.lock().unwrap();
                    (metrics.opens, metrics.closes)
                };
                let before = count();
                let deadline = Instant::now() + Duration::from_secs(5);
                let done = || {
                    let now = count();
                    if lost {
                        now.1 > before.1
                    } else {
                        now.0 > before.0
                    }
                };
                while !done() && Instant::now() < deadline {
                    self.sound.check_live()?;
                    thread::sleep(Duration::from_millis(5));
                }
                assert!(done());
                assert!(self.sound.enabled(), "initialized stays initialized");
            }
            Ok(())
        }
    }
    fn command(name: &'static [u8], fields: &[(&'static [u8], u8, u8)]) -> Command<'static> {
        Command {
            name,
            arguments: fields
                .iter()
                .map(|&(name, type_code, flags)| CommandArgument {
                    name,
                    type_code,
                    flags,
                })
                .collect(),
        }
    }
    fn number(n: i64) -> Vec<u8> {
        let mut bytes = b"L\x08\0".to_vec();
        bytes.extend(n.to_le_bytes());
        bytes
    }
    fn reference(slot: u16) -> Vec<u8> {
        let mut bytes = b"H\x03\0@".to_vec();
        bytes.extend(slot.to_le_bytes());
        bytes
    }
    fn string(value: &[u8]) -> Vec<u8> {
        let mut bytes = vec![b'M'];
        bytes.extend(((value.len() + 2) as u16).to_le_bytes());
        bytes.push(b'"');
        bytes.extend(value);
        bytes.push(b'"');
        bytes
    }
    let commands = Commands {
        reserved: 0,
        trailing: &[],
        commands: vec![
            command(b"_", &[(b"", 0, 0)]),
            command(
                b"SOUND",
                &[
                    (b"ID", 1, 0),
                    (b"FILE", 1, 0),
                    (b"PLAY", 0, 3),
                    (b"LOOP", 0, 1),
                ],
            ),
            command(
                b"SOUNDINFO",
                &[
                    (b"ID", 1, 0),
                    (b"PLAY", 0, 3),
                    (b"EXIST", 0, 3),
                    (b"LET", 0, 0),
                ],
            ),
            command(b"CHECK_OFF", &[]),
            command(b"CHECK_ON", &[]),
            command(b"END", &[]),
        ],
    };
    let mut code = Vec::new();
    let mut descriptors = Vec::new();
    let mut resources = Vec::new();
    let mut push = |opcode: u8, args: Vec<(u16, u8, Vec<u8>)>| {
        code.extend([opcode, args.len() as u8, 0, 0]);
        for (id, kind, bytes) in args {
            descriptors.extend(id.to_le_bytes());
            descriptors.extend([kind, 0]);
            descriptors.extend((bytes.len() as u32).to_le_bytes());
            descriptors.extend((resources.len() as u32).to_le_bytes());
            resources.extend(bytes);
        }
    };
    push(0, vec![(0, 1, reference(4))]);
    push(
        1,
        vec![
            (0, 3, string(b"a")),
            (1, 3, string(b"tone.wav")),
            (2, 1, number(1)),
            (3, 1, number(0)),
        ],
    );
    push(3, vec![]);
    push(0, vec![(0, 1, reference(4))]);
    // A voice or BGM that starts during the loss must not stay away for good.
    push(
        1,
        vec![
            (0, 3, string(b"during")),
            (1, 3, string(b"tone.wav")),
            (2, 1, number(1)),
            (3, 1, number(0)),
        ],
    );
    push(
        2,
        vec![
            (0, 3, string(b"a")),
            (1, 1, number(0)),
            (3, 1, reference(1000)),
        ],
    );
    push(0, vec![(0, 1, reference(1000))]);
    push(
        2,
        vec![
            (0, 3, string(b"during")),
            (1, 1, number(0)),
            (3, 1, reference(1000)),
        ],
    );
    push(0, vec![(0, 1, reference(1000))]);
    push(4, vec![]);
    push(0, vec![(0, 1, reference(4))]);
    push(
        1,
        vec![
            (0, 3, string(b"b")),
            (1, 3, string(b"tone.wav")),
            (2, 1, number(1)),
        ],
    );
    push(
        2,
        vec![
            (0, 3, string(b"b")),
            (1, 1, number(0)),
            (3, 1, reference(1000)),
        ],
    );
    push(0, vec![(0, 1, reference(1000))]);
    push(5, vec![]);
    let mut bytes = b"YSTB".to_vec();
    bytes.extend(481u32.to_le_bytes());
    for word in [
        code.len() as u32 / 4,
        code.len() as u32,
        descriptors.len() as u32,
        resources.len() as u32,
        code.len() as u32,
        0,
    ] {
        bytes.extend(word.to_le_bytes());
    }
    let lines = vec![0; code.len()];
    bytes.extend(code);
    bytes.extend(descriptors);
    bytes.extend(resources);
    bytes.extend(lines);
    let mut other = bytes.clone();
    other[4..8].copy_from_slice(&555u32.to_le_bytes());
    let mut scripts = HashMap::from([(1, Script::read(bytes, &commands, Some(0)).unwrap())]);
    scripts.insert(2, Script::read(other, &commands, Some(0)).unwrap());
    let labels = Labels {
        buckets: [0; 256],
        labels: vec![Label {
            name: b"SYSTEM_START",
            checksum: 0,
            instruction: 0,
            script_id: 1,
            if_depth: 0,
            loop_depth: 0,
        }],
    };
    let variables = Variables {
        variables: vec![Variable {
            scope: VariableScope::Global,
            extension: 0,
            script_id: 0,
            slot: 1000,
            dimensions: vec![],
            initial: VariableInitial::Integer(0),
        }],
    };
    let program = Program {
        scripts: &scripts,
        commands: &commands,
        labels: &labels,
        variables: &variables,
        script_index: None,
    };
    for _ in 0..20 {
        // Not the version of whichever script happens to come first.
        assert_eq!(program.version(), Some(481));
    }
    let scratch = fixture();
    let fake = fake();
    let fail = fake.fail.clone();
    let metrics = fake.metrics.clone();
    let mut sound = SoundHost::new(Some(&config(481)));
    sound.script_version(481);
    sound.live = Some(
        LiveSound::start(
            481,
            None,
            Some(config(481)),
            scratch.0.clone(),
            window(),
            || (),
            move || fake,
        )
        .unwrap(),
    );
    let mut host = VmHost {
        sound,
        fail,
        metrics,
        lines: vec![],
    };
    assert_eq!(
        program.run(&mut host, Limits::default()).unwrap(),
        Stop::End
    );
    assert_eq!(host.lines, [b"1", b"1", b"1", b"1", b"1", b"1"]);
    host.sound.stop_live().unwrap();
    assert!(host.sound.driver().is_none());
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
        fn write(&mut self, frames: &[[f32; 2]]) -> io::Result<usize> {
            self.submitted += frames.len() as u64;
            Ok(frames.len())
        }
        fn close(&mut self) {}
    }
    let rounds = std::env::var("YURIS_BENCH_ROUNDS").map_or(9, |n| n.parse().unwrap());
    let counts = std::env::var("YURIS_BENCH_VOICES")
        .map_or_else(|_| vec![1, 16], |n| vec![n.parse().unwrap()]);
    for voices in counts {
        for round in 0..rounds {
            let clock = Arc::new(AtomicU64::new(0));
            let mut engine = Engine::new(
                247,
                Some(&config(247)),
                &game,
                AudioOutput::new(Discard {
                    clock: clock.clone(),
                    submitted: 0,
                }),
            )
            .unwrap();
            let window = window();
            engine.advance_until(0, &window, || false).unwrap();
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
                engine.advance_until(time, &window, || false).unwrap();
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
