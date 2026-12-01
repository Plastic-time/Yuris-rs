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
}
struct Fake(Arc<Mutex<DeviceState>>);
impl AudioDevice for Fake {
    fn open(&mut self) -> io::Result<()> {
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
fn retired_movie_clears_queues_and_the_next_movie_starts_after_the_tail() {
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
    assert!(state.captured[first_new..].iter().all(|s| s[0] <= 0.0));
    for pair in state.captured[1000..].windows(2) {
        assert!((pair[1][0] - pair[0][0]).abs() < 0.01);
    }
}
