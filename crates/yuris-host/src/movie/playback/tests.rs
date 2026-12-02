use super::*;
use crate::movie::{FrameTiming, MediaTime};

#[derive(Default)]
struct DeviceState {
    played: u64,
    submitted: u64,
    peak: f32,
    captured: Vec<[f32; 2]>,
    capture: bool,
    partial: usize,
    fails: bool,
}
struct Fake(Arc<Mutex<DeviceState>>);
impl AudioDevice for Fake {
    fn open(&mut self) -> io::Result<()> {
        let mut state = self.0.lock().unwrap();
        state.played = 0;
        state.submitted = 0;
        Ok(())
    }
    fn close(&mut self) {}
    fn status(&mut self) -> io::Result<AudioDeviceStatus> {
        let state = self.0.lock().unwrap();
        Ok(AudioDeviceStatus {
            played_frames: state.played.min(state.submitted),
            writable_frames: 10000,
        })
    }
    fn write(&mut self, frames: &[[f32; 2]]) -> io::Result<usize> {
        let mut state = self.0.lock().unwrap();
        if state.fails {
            return Err(io::Error::other("no device"));
        }
        let count = if state.partial == 0 {
            frames.len()
        } else {
            frames.len().min(state.partial)
        };
        state.submitted += count as u64;
        for frame in &frames[..count] {
            state.peak = state.peak.max(frame[0].abs()).max(frame[1].abs());
        }
        if state.capture {
            state.captured.extend_from_slice(&frames[..count]);
        }
        Ok(count)
    }
}
fn block(at: i64, frames: usize, values: impl Fn(usize) -> [f32; 2]) -> AudioBlock {
    AudioBlock {
        sample_rate: OUTPUT_RATE,
        channels: 2,
        samples: (0..frames).flat_map(values).collect(),
        offset: 0,
        timing: FrameTiming {
            pts: MediaTime::new(at, u64::from(OUTPUT_RATE)).unwrap(),
            ..FrameTiming::default()
        },
        damaged: false,
    }
}
fn playback(audio: bool) -> MoviePlayback {
    MoviePlayback::new(MediaTime::default(), audio, 1, 1.0)
}

#[test]
fn movie_pcm_uses_exact_sample_periods_clamps_before_gain_and_shares_the_mix() {
    let bus = MovieAudioBus::default();
    let playback = MoviePlayback::new(MediaTime::new(7, 10).unwrap(), true, 1, 0.25);
    let values = |i| [if i % 2 == 0 { 1.4 } else { -1.4 }, (i % 29) as f32 / 100.0];
    let mut audio = block(0, 4410, values);
    audio.timing.pts = MediaTime::new(7, 10).unwrap();
    playback.queue_audio(audio, 700_000_000).unwrap();
    playback.play(1);
    bus.set(playback);
    let state = Arc::new(Mutex::new(DeviceState {
        capture: true,
        partial: 17,
        ..DeviceState::default()
    }));
    let mut device = MovieDevice::new(Fake(state.clone()), bus);
    device.open().unwrap();
    for _ in 0..10 {
        let mut left = 441;
        while left != 0 {
            left -= device.write(&vec![[0.1, -0.1]; left]).unwrap();
        }
    }
    let state = state.lock().unwrap();
    for at in 1000..4000 {
        let output = state.captured[at + LIMITER_DELAY as usize];
        let expected = values(at).map(|s| s.clamp(-1.0, 1.0) * 0.25);
        assert_eq!(
            output,
            [expected[0] + 0.1, expected[1] - 0.1],
            "sample {at}"
        );
    }
    assert!(state.peak <= 1.0);
}

#[test]
fn partial_write_retries_never_exceed_the_current_request_or_write_empty_input() {
    let state = Arc::new(Mutex::new(DeviceState {
        partial: 17,
        ..Default::default()
    }));
    let mut device = MovieDevice::new(Fake(state), MovieAudioBus::default());
    device.open().unwrap();
    assert_eq!(device.write(&[[0.1; 2]; 441]).unwrap(), 17);
    assert_eq!(device.write(&[[0.1; 2]; 1]).unwrap(), 1);
    assert_eq!(device.write(&[]).unwrap(), 0);
    for length in [3, 7, 200, 2] {
        assert!(device.write(&vec![[0.1; 2]; length]).unwrap() <= length);
    }
}

#[test]
fn partial_write_backpressure_then_a_smaller_window_keeps_the_shared_output_enabled() {
    #[derive(Default)]
    struct Progress {
        polls: usize,
        writes: Vec<usize>,
        closes: usize,
    }
    struct Shrinking(Arc<Mutex<Progress>>);
    impl AudioDevice for Shrinking {
        fn open(&mut self) -> io::Result<()> {
            Ok(())
        }
        fn status(&mut self) -> io::Result<AudioDeviceStatus> {
            let mut p = self.0.lock().unwrap();
            p.polls += 1;
            Ok(AudioDeviceStatus {
                played_frames: 0,
                writable_frames: if p.polls == 1 { 441 } else { 1 },
            })
        }
        fn write(&mut self, frames: &[[f32; 2]]) -> io::Result<usize> {
            let mut p = self.0.lock().unwrap();
            p.writes.push(frames.len());
            Ok(if p.writes.len() == 1 { 0 } else { frames.len() })
        }
        fn close(&mut self) {
            self.0.lock().unwrap().closes += 1;
        }
    }
    let progress = Arc::new(Mutex::new(Progress::default()));
    let mut output = crate::AudioOutput::new(MovieDevice::new(
        Shrinking(progress.clone()),
        MovieAudioBus::default(),
    ));
    output.poll(0);
    output.poll(5);
    assert!(
        output.enabled(),
        "valid backpressure disconnected the shared device"
    );
    let p = progress.lock().unwrap();
    assert_eq!(p.writes, [441, 1]);
    assert_eq!(p.closes, 0);
}

#[test]
fn silent_movie_clock_ignores_focus_and_sleep_and_stops_at_stop() {
    let playback = playback(false);
    playback.play(1);
    playback.monotonic(10);
    playback.monotonic(10_000_010);
    assert_eq!(playback.position_ns(), 10_000_000);
    playback.monotonic(600_010_000_010);
    assert_eq!(playback.position_ns(), 10_000_000);
    playback.monotonic(600_020_000_010);
    assert_eq!(playback.position_ns(), 20_000_000);
    playback.stop();
    playback.monotonic(600_030_000_010);
    assert_eq!(playback.position_ns(), 20_000_000);
}

#[test]
fn stop_clears_both_queues_and_rejects_in_flight_output() {
    let playback = playback(true);
    let picture = || PresentedMovie {
        pts_ns: 0,
        end_ns: 40_000_000,
        surface: Arc::new(MovieSurface {
            size: (1, 1),
            bgra: vec![0; 4],
        }),
    };
    assert!(playback.queue_video(picture()));
    playback
        .queue_audio(block(0, 441, |_| [0.2; 2]), 0)
        .unwrap();
    assert_eq!(playback.queue_levels(), (1, 3528));
    playback.play(1);
    playback.stop();
    assert_eq!(playback.queue_levels(), (0, 0));
    assert!(playback.0.queues.lock().unwrap().audio.is_empty());
    assert!(!playback.queue_video(picture()));
    playback
        .queue_audio(block(441, 441, |_| [0.2; 2]), 10_000_000)
        .unwrap();
    assert_eq!(playback.queue_levels(), (0, 0));
    assert!(playback.take_video().is_none());
    assert_eq!(playback.completed(), None);
}

#[test]
fn a_late_present_uses_the_latest_due_picture_and_keeps_future_pictures_queued() {
    let p = playback(false);
    let picture = |at| PresentedMovie {
        pts_ns: at,
        end_ns: at + 40_000_000,
        surface: Arc::new(MovieSurface {
            size: (1, 1),
            bgra: vec![0; 4],
        }),
    };
    p.play(1);
    p.monotonic(0);
    p.queue_video(picture(40_000_000));
    p.queue_video(picture(80_000_000));
    p.monotonic(95_000_000);
    assert_eq!(p.take_video().unwrap().pts_ns, 80_000_000);
    p.queue_video(picture(120_000_000));
    assert!(p.take_video().is_none());
    assert_eq!(p.queue_levels().0, 1);
    p.monotonic(120_000_000);
    assert_eq!(p.take_video().unwrap().pts_ns, 120_000_000);
}

#[test]
fn a_silent_movie_keeps_its_monotonic_clock_when_the_shared_device_runs() {
    let p = playback(false);
    p.play(1);
    p.monotonic(0);
    p.monotonic(10_000_000);
    let bus = MovieAudioBus::default();
    bus.set(p.clone());
    let state = Arc::new(Mutex::new(DeviceState::default()));
    let mut device = MovieDevice::new(Fake(state.clone()), bus);
    device.open().unwrap();
    for _ in 0..10 {
        device.write(&[[0.0; 2]; 441]).unwrap();
    }
    state.lock().unwrap().played = 4410;
    device.status().unwrap();
    assert_eq!(p.position_ns(), 10_000_000);
    for ms in (15..=180_000).step_by(5) {
        p.monotonic(ms * 1_000_000);
    }
    assert_eq!(p.position_ns(), 180_000_000_000);
}

#[test]
fn repeated_play_on_a_running_movie_does_not_repeat_or_freeze_consumed_audio() {
    let bus = MovieAudioBus::default();
    let playback = playback(true);
    playback
        .queue_audio(block(0, 8000, |_| [0.2; 2]), 0)
        .unwrap();
    playback.play(1);
    bus.set(playback.clone());
    let state = Arc::new(Mutex::new(DeviceState::default()));
    let mut device = MovieDevice::new(Fake(state.clone()), bus);
    for _ in 0..4 {
        device.write(&[[0.0; 2]; 441]).unwrap();
    }
    state.lock().unwrap().played = 661;
    device.status().unwrap();
    assert_eq!(playback.position_ns(), 10_000_000);
    // MCI's PLAY while already playing neither seeks nor resets the device
    // timeline. Its new generation still rejects notifications from the old one.
    playback.play(2);
    device.write(&[[0.0; 2]; 441]).unwrap();
    state.lock().unwrap().played = 1323;
    device.status().unwrap();
    assert_eq!(playback.generation(), 2);
    assert_eq!(
        playback.position_ns(),
        (1323 - LIMITER_DELAY) as i64 * NS / i64::from(OUTPUT_RATE)
    );
}

#[test]
fn a_regressed_device_counter_does_not_rewind_the_consumed_movie_position() {
    let p = playback(true);
    p.queue_audio(block(0, 8000, |_| [0.2; 2]), 0).unwrap();
    p.play(1);
    let bus = MovieAudioBus::default();
    bus.set(p.clone());
    let state = Arc::new(Mutex::new(DeviceState::default()));
    let mut device = MovieDevice::new(Fake(state.clone()), bus);
    device.open().unwrap();
    for _ in 0..4 {
        device.write(&[[0.0; 2]; 441]).unwrap();
    }
    state.lock().unwrap().played = 1102;
    device.status().unwrap();
    let consumed = p.position_ns();
    assert_eq!(consumed, 20_000_000);
    state.lock().unwrap().played = 10;
    assert!(device.status().is_err());
    assert_eq!(p.position_ns(), consumed);
    device.close();
    device.open().unwrap();
    assert_eq!(p.position_ns(), consumed);
}

#[test]
fn device_clock_drift_stays_synchronized_for_three_minutes_without_queue_growth() {
    use crate::AudioOutput;
    for ppm in [-5000i64, 5000] {
        let bus = MovieAudioBus::default();
        let playback = playback(true);
        playback.play(1);
        bus.set(playback.clone());
        let state = Arc::new(Mutex::new(DeviceState::default()));
        let mut output = AudioOutput::new(MovieDevice::new(Fake(state.clone()), bus));
        let mut next_audio = 0i64;
        let mut next_video = 0i64;
        let mut generated = 0u64;
        let mut maximum_error = 0i64;
        let mut displayed_pts = None;
        let mut maximum_pcm = 0usize;
        let mut first_level = None;
        let mut last_level = 0;
        for ms in (0..=180_000i64).step_by(5) {
            while playback.wants_audio() {
                playback
                    .queue_audio(
                        block(next_audio, 1152, |_| [0.2, -0.1]),
                        next_audio * NS / i64::from(OUTPUT_RATE),
                    )
                    .unwrap();
                next_audio += 1152;
            }
            let consumed =
                ms as u64 * u64::from(OUTPUT_RATE) * (1_000_000 + ppm) as u64 / 1_000_000_000;
            state.lock().unwrap().played = consumed;
            let frames = ms as u64 * u64::from(OUTPUT_RATE) / 1000;
            output.push(&vec![[0.0; 2]; (frames - generated) as usize]);
            generated = frames;
            output.poll(ms);
            let position = playback.position_ns();
            while next_video * NS / 60 <= position {
                playback.queue_video(PresentedMovie {
                    pts_ns: next_video * NS / 60,
                    end_ns: (next_video + 1) * NS / 60,
                    surface: Arc::new(MovieSurface {
                        size: (1, 1),
                        bgra: vec![0; 4],
                    }),
                });
                next_video += 1;
                if playback.queue_levels().0 == 2 {
                    break;
                }
            }
            if let Some(frame) = playback.take_video() {
                displayed_pts = Some(frame.pts_ns);
            }
            if let Some(pts) = displayed_pts {
                maximum_error = maximum_error.max(position - pts);
            }
            let level = playback.queue_levels();
            maximum_pcm = maximum_pcm.max(level.1);
            assert!(level.0 <= 2);
            assert!(level.1 < AUDIO_BYTES);
            if ms == 30_000 {
                first_level = Some(level.1);
            }
            last_level = level.1;
        }
        assert!(
            maximum_error <= 20_000_000,
            "ppm={ppm} error={maximum_error}"
        );
        assert!(
            last_level <= first_level.unwrap() + 1152 * 8,
            "PCM queue grew"
        );
        assert!(state.lock().unwrap().peak <= 1.0);
        eprintln!(
            "movie drift ppm={ppm} duration_ms=180000 max_av_ns={maximum_error} max_pcm_bytes={maximum_pcm} first_pcm_bytes={} final_pcm_bytes={last_level} media_ns={}",
            first_level.unwrap(),
            playback.position_ns()
        );
    }
}

#[test]
fn retired_movie_clears_queues_and_the_next_movie_joins_its_last_value() {
    let bus = MovieAudioBus::default();
    let old = playback(true);
    old.queue_audio(block(0, 4000, |_| [0.4; 2]), 0).unwrap();
    old.play(1);
    bus.set(old.clone());
    let state = Arc::new(Mutex::new(DeviceState {
        capture: true,
        ..DeviceState::default()
    }));
    let mut device = MovieDevice::new(Fake(state.clone()), bus.clone());
    for _ in 0..3 {
        device.write(&[[0.0; 2]; 441]).unwrap();
    }
    old.retire();
    assert_eq!(old.queue_levels(), (0, 0));
    let new = playback(true);
    new.queue_audio(block(0, 4000, |_| [-0.2; 2]), 0).unwrap();
    new.play(2);
    bus.set(new.clone());
    for _ in 0..4 {
        device.write(&[[0.0; 2]; 441]).unwrap();
    }
    let state = state.lock().unwrap();
    let first_new = new.0.anchor.load(Ordering::Acquire) as usize + LIMITER_DELAY as usize;
    let old = &state.captured[..first_new];
    assert!(old[1000..].iter().all(|s| s[0] == 0.4));
    let joined = &state.captured[first_new + TAIL as usize..];
    assert!(joined.iter().all(|s| s[0] == -0.2));
    for pair in state.captured[1000..].windows(2) {
        assert!((pair[1][0] - pair[0][0]).abs() < 0.01);
    }
}

#[test]
fn both_movie_backends_mix_and_keep_independent_device_clock_origins() {
    let bus = MovieAudioBus::default();
    let a = playback(true);
    a.queue_audio(block(0, 8000, |_| [0.2; 2]), 0).unwrap();
    a.play(1);
    bus.set_slot(0, a.clone());
    let state = Arc::new(Mutex::new(DeviceState {
        capture: true,
        ..DeviceState::default()
    }));
    let mut device = MovieDevice::new(Fake(state.clone()), bus.clone());
    device.open().unwrap();
    for _ in 0..4 {
        device.write(&[[0.1; 2]; 441]).unwrap();
    }
    let b = MoviePlayback::new(MediaTime::new(7, 10).unwrap(), true, 2, 1.0);
    let mut audio = block(0, 8000, |_| [0.3; 2]);
    audio.timing.pts = MediaTime::new(7, 10).unwrap();
    b.queue_audio(audio, 700_000_000).unwrap();
    b.play(2);
    bus.set_slot(1, b.clone());
    for _ in 0..4 {
        device.write(&[[0.1; 2]; 441]).unwrap();
    }
    state.lock().unwrap().played = 2646;
    device.status().unwrap();
    assert_eq!(
        a.position_ns(),
        (2646 - LIMITER_DELAY) as i64 * NS / i64::from(OUTPUT_RATE)
    );
    assert_eq!(
        b.position_ns(),
        700_000_000 + (2646 - 1764 - LIMITER_DELAY) as i64 * NS / i64::from(OUTPUT_RATE)
    );
    assert!((state.lock().unwrap().captured[3200][0] - 0.6).abs() < 1e-6);
    a.stop();
    bus.clear_slot(0);
    for _ in 0..3 {
        device.write(&[[0.1; 2]; 441]).unwrap();
    }
    assert!((state.lock().unwrap().captured.last().unwrap()[0] - 0.4).abs() < 1e-6);
    assert!(b.running());
}

#[test]
fn device_reopen_resumes_the_consumed_source_position_without_old_pcm() {
    let bus = MovieAudioBus::default();
    let playback = playback(true);
    let values = |i| [(i % 127) as f32 / 512.0, -0.1];
    playback.queue_audio(block(0, 8000, values), 0).unwrap();
    playback.play(1);
    bus.set(playback.clone());
    let state = Arc::new(Mutex::new(DeviceState {
        capture: true,
        ..DeviceState::default()
    }));
    let mut device = MovieDevice::new(Fake(state.clone()), bus);
    device.open().unwrap();
    for _ in 0..5 {
        device.write(&[[0.0; 2]; 441]).unwrap();
    }
    state.lock().unwrap().played = 1323;
    device.status().unwrap();
    let saved = playback.position_ns();
    device.close();
    device.open().unwrap();
    let boundary = state.lock().unwrap().captured.len();
    for _ in 0..4 {
        device.write(&[[0.0; 2]; 441]).unwrap();
    }
    state.lock().unwrap().played = 1323;
    device.status().unwrap();
    assert_eq!(
        playback.position_ns(),
        saved + (1323 - LIMITER_DELAY) as i64 * NS / i64::from(OUTPUT_RATE)
    );
    assert_eq!(
        state.lock().unwrap().captured[boundary + 1000 + LIMITER_DELAY as usize],
        values(1103 + 1000)
    );
}

#[test]
fn a_retired_movie_takes_and_remakes_no_pictures() {
    let p = playback(false);
    p.resize((2, 2));
    let frame = |size: (u32, u32), pts| PresentedMovie {
        pts_ns: pts,
        end_ns: pts + 10,
        surface: Arc::new(MovieSurface {
            size,
            bgra: vec![0; size.0 as usize * size.1 as usize * 4],
        }),
    };
    p.queue_video(frame((2, 2), 0));
    p.take_video().unwrap();
    let queued = frame((2, 2), 10);
    let released = Arc::downgrade(&queued.surface);
    p.queue_video(queued);
    p.stop();
    // The stopped picture is made again for a new size, once.
    p.resize((3, 3));
    assert_eq!(p.stale(), Some(0));
    p.refresh(0, frame((3, 3), 0).surface);
    assert_eq!(p.stale(), None);
    assert_eq!(p.take_video().unwrap().surface.size, (3, 3));
    p.refresh(7, frame((3, 3), 7).surface);
    assert!(p.take_video().is_none());
    p.retire();
    assert!(released.upgrade().is_none());
    p.queue_video(frame((3, 3), 50));
    p.refresh(0, frame((3, 3), 0).surface);
    assert!(p.take_video().is_none());
}

#[test]
fn a_remade_picture_never_follows_a_newer_one() {
    let p = playback(false);
    p.resize((1, 1));
    let surface = || {
        Arc::new(MovieSurface {
            size: (1, 1),
            bgra: vec![0; 4],
        })
    };
    let queue = |pts_ns| {
        p.queue_video(PresentedMovie {
            pts_ns,
            end_ns: pts_ns + 10,
            surface: surface(),
        });
    };
    queue(0);
    assert_eq!(p.take_video().unwrap().pts_ns, 0);
    p.refresh(0, surface());
    queue(10);
    p.seek_ns(10);
    assert_eq!(p.take_video().unwrap().pts_ns, 10);
    assert!(p.take_video().is_none());
}

#[test]
fn pictures_of_one_time_are_all_made_again() {
    let p = playback(false);
    let surface = |size: (u32, u32)| {
        Arc::new(MovieSurface {
            size,
            bgra: vec![0; size.0 as usize * size.1 as usize * 4],
        })
    };
    for _ in 0..2 {
        p.queue_video(PresentedMovie {
            pts_ns: 0,
            end_ns: 10,
            surface: surface((1, 1)),
        });
    }
    p.resize((2, 2));
    for _ in 0..2 {
        assert_eq!(p.stale(), Some(0));
        p.refresh(0, surface((2, 2)));
    }
    assert_eq!(p.stale(), None);
}

#[test]
fn a_reopened_device_plays_nothing_mixed_for_the_old_one() {
    let state = Arc::new(Mutex::new(DeviceState {
        capture: true,
        partial: 100,
        ..DeviceState::default()
    }));
    let mut device = MovieDevice::new(Fake(state.clone()), MovieAudioBus::default());
    assert_eq!(device.write(&[[0.5; 2]; 441]).unwrap(), 100);
    device.open().unwrap();
    state.lock().unwrap().captured.clear();
    for _ in 0..10 {
        device.write(&[[0.0; 2]; 100]).unwrap();
    }
    assert!(
        state
            .lock()
            .unwrap()
            .captured
            .iter()
            .all(|s| *s == [0.0; 2])
    );
}

#[test]
fn a_movie_that_begins_where_the_last_one_ended_still_joins_it() {
    // The second one's first frame is the frame after the first one's block.
    let movies = [(0, 0.8), (1323, -0.8)].map(|(at, value)| {
        let p = playback(true);
        p.queue_audio(block(at, 1323, |_| [value; 2]), at * NS / 44100)
            .unwrap();
        p.seek_ns(at * NS / 44100);
        p.play(1);
        p
    });
    let pcm = captured(441, 5, |round, bus| match round {
        0 | 3 => bus.set(movies[round / 3].clone()),
        _ => {}
    });
    assert!(pcm.contains(&0.8) && pcm.contains(&-0.8));
    assert!(steepest(&pcm) < 0.01, "{}", steepest(&pcm));
}

#[test]
fn a_movie_is_as_loud_as_its_own_volume_from_the_first_frame() {
    let movies = [(0.0, 1.0), (0.8, 0.0), (0.8, 0.0)].map(|(value, gain)| {
        let p = MoviePlayback::new(MediaTime::default(), true, 1, gain);
        p.queue_audio(block(0, 8000, |_| [value; 2]), 0).unwrap();
        p.play(1);
        p
    });
    let pcm = captured(441, 15, |round, bus| match round {
        0 | 4 => bus.set(movies[round / 4].clone()),
        // A change of volume is no step either.
        8 => movies[1].volume(1.0),
        _ => {}
    });
    let changed = LIMITER_DELAY as usize + 8 * 441;
    assert!(pcm[..changed].iter().all(|s| *s == 0.0));
    assert_eq!(pcm.last(), Some(&0.8));
    assert!(steepest(&pcm) < 0.01, "{}", steepest(&pcm));
}

#[test]
fn sound_is_wanted_until_it_is_half_a_second_ahead() {
    let p = playback(true);
    for n in 0..50 {
        assert!(p.wants_audio(), "{n}");
        p.queue_audio(block(n * 441, 441, |_| [0.0; 2]), n * 10_000_000)
            .unwrap();
    }
    assert!(!p.wants_audio());
    p.seek_ns(1);
    assert!(p.wants_audio());
}

/// A movie with sound at every position and 10 ms of its worker's time.
fn long(frames: i64) -> MoviePlayback {
    let movie = playback(true);
    for n in 0..frames {
        let value = move |i: usize| [(n as usize * 441 + i) as f32 / 1e5; 2];
        movie
            .queue_audio(block(n * 441, 441, value), n * 10_000_000)
            .unwrap();
    }
    movie
}

#[test]
fn a_device_that_never_plays_a_frame_holds_the_movie_up_once() {
    for fails in [false, true] {
        let movie = long(200);
        movie.play(1);
        let bus = MovieAudioBus::default();
        let state = Arc::new(Mutex::new(DeviceState::default()));
        let mut device = MovieDevice::new(Fake(state.clone()), bus.clone());
        for round in 0..400_i64 {
            if round % 100 == 0 {
                device.close();
                device.open().unwrap();
                bus.set(movie.clone());
            }
            state.lock().unwrap().fails = fails;
            let _ = device.write(&[[0.0; 2]; 441]);
            device.status().unwrap();
            movie.monotonic(round * 10_000_000);
        }
        let position = movie.position_ns();
        assert!(position >= 3_400_000_000, "{fails}: {position}");
    }
}

#[test]
fn a_movie_without_a_device_begins_at_once() {
    let movie = long(1);
    movie.play(1);
    let bus = MovieAudioBus::default();
    bus.set(movie.clone());
    for round in 0..=10 {
        movie.monotonic(round * 10_000_000);
    }
    assert_eq!(movie.position_ns(), 100_000_000);
    // With one it waits, whether that was opened before or after.
    let mut device = MovieDevice::new(Fake(Arc::default()), bus.clone());
    device.open().unwrap();
    let movie = long(1);
    movie.play(1);
    bus.set(movie.clone());
    for round in 0..=10 {
        movie.monotonic(round * 10_000_000);
    }
    assert_eq!(movie.position_ns(), 0);
    device.close();
    bus.set(movie.clone());
    movie.monotonic(120_000_000);
    assert_eq!(movie.position_ns(), 20_000_000);
}

#[test]
fn a_device_that_appears_while_a_movie_plays_repeats_no_sound() {
    let movie = long(250);
    movie.play(1);
    let bus = MovieAudioBus::default();
    bus.set(movie.clone());
    let state = Arc::new(Mutex::new(DeviceState {
        capture: true,
        ..DeviceState::default()
    }));
    let mut device = MovieDevice::new(Fake(state.clone()), bus);
    let mut now = 0;
    let mut tick = || {
        now += 1_000_000;
        movie.monotonic(now);
    };
    // At first there is none, and later one is lost and comes back.
    for silent in [500, 700] {
        let before = movie.position_ns();
        for _ in 0..silent {
            tick();
        }
        assert!(movie.position_ns() > before);
        device.open().unwrap();
        state.lock().unwrap().captured.clear();
        let begin = movie.position_ns();
        // It is filled first, and plays some milliseconds later.
        for _ in 0..12 {
            device.write(&[[0.0; 2]; 441]).unwrap();
            tick();
        }
        for _ in 0..50 {
            state.lock().unwrap().played += 441;
            device.status().unwrap();
            device.write(&[[0.0; 2]; 441]).unwrap();
            for _ in 0..10 {
                tick();
            }
        }
        let heard = (50 * 441 - LIMITER_DELAY as i64) * NS / 44100;
        assert!((movie.position_ns() - begin - heard).abs() < 2_000_000);
        let captured = &state.lock().unwrap().captured;
        let pcm = &captured[(LIMITER_DELAY as u32 + TAIL) as usize..];
        let steps = pcm.windows(2).map(|p| p[1][0] - p[0][0]);
        assert!(steps.into_iter().all(|step| (step - 1e-5).abs() < 1e-6));
        device.close();
    }
}

#[test]
fn a_device_that_jumps_after_sleep_does_not_move_the_movie() {
    let movie = playback(true);
    movie.queue_audio(block(0, 8000, |_| [0.1; 2]), 0).unwrap();
    movie.play(1);
    let bus = MovieAudioBus::default();
    bus.set(movie.clone());
    let state = Arc::new(Mutex::new(DeviceState::default()));
    let mut device = MovieDevice::new(Fake(state.clone()), bus);
    let mut report = |submitted: u64, played: u64| {
        device.write(&[[0.0; 2]; 441]).unwrap();
        let mut state = state.lock().unwrap();
        state.submitted = submitted;
        state.played = played;
        drop(state);
        device.status().unwrap();
    };
    report(441, 441);
    report(882, 882);
    let before = movie.position_ns();
    assert_eq!(before, (882 - LIMITER_DELAY as i64) * NS / 44100);
    report(882 + 100_000, 882 + 100_000);
    assert_eq!(movie.position_ns(), before);
    report(882 + 100_441, 882 + 100_441);
    let after = movie.position_ns() - before;
    assert!((0..=10_000_000).contains(&after), "{after}");
}

#[test]
fn a_stopped_movie_goes_silent_without_a_step() {
    let movie = playback(true);
    movie.queue_audio(block(0, 8000, |_| [0.8; 2]), 0).unwrap();
    movie.play(1);
    let pcm = captured(441, 10, |round, bus| match round {
        0 => bus.set(movie.clone()),
        4 => movie.stop(),
        _ => {}
    });
    assert!(pcm.contains(&0.8));
    assert_eq!(pcm.last(), Some(&0.0));
    assert!(steepest(&pcm) < 0.01, "{}", steepest(&pcm));
}

fn captured(write: usize, rounds: usize, mut at: impl FnMut(usize, &MovieAudioBus)) -> Vec<f32> {
    let bus = MovieAudioBus::default();
    let state = Arc::new(Mutex::new(DeviceState {
        capture: true,
        ..DeviceState::default()
    }));
    let mut device = MovieDevice::new(Fake(state.clone()), bus.clone());
    for round in 0..rounds {
        at(round, &bus);
        device.write(&vec![[0.0; 2]; write]).unwrap();
    }
    let state = state.lock().unwrap();
    state.captured.iter().map(|s| s[0]).collect()
}
fn steepest(samples: &[f32]) -> f32 {
    samples
        .windows(2)
        .map(|p| (p[1] - p[0]).abs())
        .fold(0.0, f32::max)
}

#[test]
fn sound_ends_gaps_and_resumes_without_a_step() {
    let movie = playback(true);
    // Sound, a gap of 10 ms, sound of the other sign, the end.
    movie.queue_audio(block(0, 2000, |_| [0.8; 2]), 0).unwrap();
    movie
        .queue_audio(block(2441, 2000, |_| [-0.8; 2]), 2441 * NS / 44100)
        .unwrap();
    movie.audio_done(false);
    movie.play(1);
    let pcm = captured(441, 20, |round, bus| {
        if round == 0 {
            bus.set(movie.clone());
        }
    });
    assert_eq!(pcm[1000], 0.8);
    assert_eq!(pcm[LIMITER_DELAY as usize + 2441 + 1000], -0.8);
    assert_eq!(pcm.last(), Some(&0.0));
    assert!(steepest(&pcm) < 0.01, "{}", steepest(&pcm));
}

#[test]
fn a_join_inside_another_join_does_not_start_again_at_full_volume() {
    let movies: Vec<_> = (0..3)
        .map(|n| {
            let p = playback(true);
            let value = if n == 0 { 0.8 } else { 0.0 };
            p.queue_audio(block(0, 4000, |_| [value; 2]), 0).unwrap();
            p.play(n + 1);
            p
        })
        .collect();
    for write in [110, 220, 441] {
        let pcm = captured(write, 30, |round, bus| match round {
            0 => {
                bus.set(movies[0].clone());
            }
            10 | 11 => {
                bus.set(movies[round - 9].clone());
            }
            _ => {}
        });
        assert!(pcm.contains(&0.8));
        assert!(steepest(&pcm) < 0.01, "{write}: {}", steepest(&pcm));
        for movie in &movies {
            movie.0.anchor.store(NO_ANCHOR, Ordering::Release);
        }
    }
}

#[test]
fn a_device_that_stops_or_never_opens_leaves_the_movie_to_the_system_clock() {
    let movie = playback(true);
    for n in 0..40 {
        movie
            .queue_audio(block(n * 441, 441, |_| [0.1; 2]), n * 10_000_000)
            .unwrap();
    }
    movie.audio_done(false);
    movie.video_done(false);
    movie.play(1);
    let bus = MovieAudioBus::default();
    bus.set(movie.clone());
    let state = Arc::new(Mutex::new(DeviceState::default()));
    let mut device = MovieDevice::new(Fake(state.clone()), bus);
    let mut now = 0;
    let mut run = |ms: i64, device: Option<&mut MovieDevice<Fake>>| {
        let mut device = device;
        for _ in 0..ms / 10 {
            now += 10_000_000;
            if let Some(device) = &mut device {
                device.write(&[[0.0; 2]; 441]).unwrap();
                state.lock().unwrap().played += 441;
                device.status().unwrap();
            }
            movie.monotonic(now);
        }
    };
    run(100, Some(&mut device));
    let paced = movie.position_ns();
    assert_eq!(paced, (4410 - LIMITER_DELAY as i64) * NS / 44100);
    // Half a second without a report, and from then on the system clock.
    run(490, None);
    assert_eq!(movie.position_ns(), paced);
    run(100, None);
    let alone = movie.position_ns() - paced;
    assert!((90_000_000..=110_000_000).contains(&alone), "{alone}");
    // The device is back and goes on from there.
    let held = movie.position_ns();
    device.open().unwrap();
    state.lock().unwrap().played = 0;
    run(100, Some(&mut device));
    let played = movie.position_ns() - held;
    assert!((90_000_000..=100_000_000).contains(&played), "{played}");
    // It stalls again, and goes on without being opened again.
    run(600, None);
    let held = movie.position_ns();
    run(10, Some(&mut device));
    assert!(movie.position_ns() >= held);
    run(100, Some(&mut device));
    let played = movie.position_ns() - held;
    assert!((90_000_000..=110_000_000).contains(&played), "{played}");
    run(1500, None);
    assert_eq!(movie.completed(), Some(false));
    assert_eq!(movie.queue_levels().1, 0);
}

#[test]
fn one_failed_track_does_not_turn_the_other_tracks_end_into_an_error_abort() {
    for (video_failed, audio_failed, audio_present, video_present, expected) in [
        (true, false, true, false, false),
        (false, true, false, true, false),
        (true, true, true, false, true),
        (true, false, false, false, true),
    ] {
        let p = playback(audio_present);
        if audio_present {
            p.queue_audio(block(0, 441, |_| [0.0; 2]), 0).unwrap();
        }
        if video_present {
            p.queue_video(PresentedMovie {
                pts_ns: 0,
                end_ns: 10,
                surface: Arc::new(MovieSurface {
                    size: (1, 1),
                    bgra: vec![0; 4],
                }),
            });
        }
        p.video_done(video_failed);
        p.audio_done(audio_failed);
        p.play(1);
        p.0.position.store(NS, Ordering::Release);
        assert_eq!(p.completed(), Some(expected));
    }
}

#[test]
fn a_window_larger_than_the_surface_bound_still_receives_pictures() {
    let p = MoviePlayback::new(MediaTime::default(), false, 1, 1.0);
    p.resize((7680, 4320));
    assert_eq!(p.target_size(), (3840, 2160));
    p.play(1);
    p.queue_video(PresentedMovie {
        pts_ns: 0,
        end_ns: 1,
        surface: Arc::new(MovieSurface {
            size: p.target_size(),
            bgra: Vec::new(),
        }),
    });
    p.resize((7680, 4320));
    assert!(p.take_video().is_some());
}
