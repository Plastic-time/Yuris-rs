use super::*;

#[derive(Default)]
struct Fake {
    played: u64,
    capacity: usize,
    prefix: usize,
    fail_open: bool,
    fail_write: bool,
    fail_status: bool,
    opens: usize,
    closes: usize,
    pcm: Vec<u8>,
    overreport: bool,
    writes: usize,
    close_count: Option<std::sync::Arc<std::sync::atomic::AtomicUsize>>,
}
impl AudioDevice for Fake {
    fn open(&mut self) -> io::Result<()> {
        self.opens += 1;
        self.played = 0;
        if self.fail_open {
            Err(io::Error::other("open"))
        } else {
            Ok(())
        }
    }
    fn status(&mut self) -> io::Result<AudioDeviceStatus> {
        if self.fail_status {
            return Err(io::Error::other("lost"));
        }
        Ok(AudioDeviceStatus {
            played_frames: self.played,
            writable_frames: self.capacity,
        })
    }
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        assert!(bytes.len() <= 1764, "at most 10 ms per device write");
        if self.fail_write {
            return Err(io::Error::other("write"));
        }
        if self.overreport {
            return Ok(bytes.len() / 4 + 1);
        }
        let n = (bytes.len() / 4).min(self.prefix);
        self.writes += 1;
        self.pcm.extend(&bytes[..n * 4]);
        Ok(n)
    }
    fn close(&mut self) {
        self.closes += 1;
        if let Some(count) = &self.close_count {
            count.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
    }
}

#[test]
fn device_overreport_is_a_loss_and_drop_closes_the_owned_device() {
    let closes = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let mut out = output();
    out.device.close_count = Some(closes.clone());
    out.device.overreport = true;
    out.poll(0);
    assert!(!out.enabled());
    assert_eq!(closes.load(std::sync::atomic::Ordering::Relaxed), 1);
    drop(out);
    assert_eq!(closes.load(std::sync::atomic::Ordering::Relaxed), 2);
}

#[test]
fn advancing_position_restarts_the_stall_interval() {
    let mut out = output();
    out.poll(0);
    out.device.played = 1;
    out.poll(500);
    out.poll(999);
    out.poll(1000);
    assert!(out.enabled());
    out.poll(1001);
    assert!(!out.enabled());
}
fn output() -> AudioOutput<Fake> {
    AudioOutput::new(Fake {
        capacity: 44100,
        prefix: usize::MAX,
        ..Fake::default()
    })
}
fn signal(n: usize) -> Vec<u8> {
    (0..n)
        .flat_map(|i| {
            (i as i16)
                .wrapping_mul(7)
                .wrapping_sub(3000)
                .to_le_bytes()
                .into_iter()
                .chain((i as i16).wrapping_mul(3).wrapping_add(211).to_le_bytes())
        })
        .collect()
}

#[test]
fn one_frame_and_one_second_requests_deliver_the_same_ordered_pcm() {
    for prefix in [1, 44100] {
        let mut out = output();
        out.device.prefix = prefix;
        out.poll(0);
        assert_eq!(
            out.device.pcm.len(),
            21168,
            "120 ms of stereo16 at 44100 Hz"
        );
        assert_eq!(out.device.pcm, vec![0; PRIME_FRAMES * 4]);
        out.device.played = 2646;
        let pcm = signal(1000);
        out.push(&pcm).unwrap();
        out.poll(20);
        // The converter holds back the 16 frames its window needs.
        assert_eq!(&out.device.pcm[PRIME_FRAMES * 4..], &pcm[..984 * 4]);
        assert_eq!(out.pending.len(), 0);
        assert!(out.enabled());
        assert_eq!(out.dropped_frames(), 0);
    }
}

#[test]
fn failures_back_off_reopen_and_drop_disconnected_audio() {
    for failure in [0, 1, 2] {
        let mut out = output();
        if failure == 0 {
            out.device.fail_open = true;
        }
        if failure == 1 {
            out.device.fail_write = true;
        }
        if failure == 2 {
            out.device.fail_status = true;
        }
        out.poll(0);
        assert!(!out.enabled());
        for now in [1, 500, 999] {
            out.push(&signal(3)).unwrap();
            out.poll(now);
        }
        assert_eq!(out.device.opens, 1);
        out.device.fail_open = false;
        out.device.fail_write = false;
        out.device.fail_status = false;
        out.poll(1000);
        assert!(out.enabled());
        assert_eq!(out.device.opens, 2);
        assert!(out.device.pcm.iter().all(|&b| b == 0));
        out.device.played = 100;
        out.push(&signal(33)).unwrap();
        out.poll(1001);
        assert_eq!(&out.device.pcm[out.device.pcm.len() - 68..], signal(17));
    }
}

#[test]
fn stopped_device_and_backward_position_recover_without_unbounded_storage() {
    for backward in [false, true] {
        let mut out = output();
        out.poll(0);
        out.device.played = 100;
        out.poll(1);
        if backward {
            out.device.played = 99;
        }
        out.push(&signal(8000)).unwrap();
        assert!(out.pending.len() <= MAX_FRAMES);
        out.poll(400);
        assert_eq!(out.enabled(), !backward);
        out.poll(502);
        assert!(!out.enabled());
        assert!(out.pending.is_empty());
        // Everything but what the device took in between.
        assert!((7984 - 110..=7986).contains(&out.dropped_frames()));
        out.poll(1502);
        assert!(out.enabled());
    }
}

#[test]
fn a_dry_device_rebuilds_its_queue_once() {
    let mut out = output();
    out.poll(0);
    let pcm = signal(2000);
    out.push(&pcm[..1600]).unwrap();
    out.device.played = 5292;
    out.poll(10);
    // 384 frames were ready, so 4908 of silence bring it back to 120 ms.
    assert_eq!(out.device.pcm.len(), 5292 * 8);
    let after = &out.device.pcm[5292 * 4..];
    assert!(after[..4908 * 4].iter().all(|&b| b == 0));
    // The first 3 ms fade in from that silence, then the signal is exact.
    assert_eq!(&after[(4908 + 131) * 4..], &pcm[131 * 4..384 * 4]);
    let first = i16::from_le_bytes([after[4908 * 4], after[4908 * 4 + 1]]);
    assert_eq!(first, -3000 / 132);
    out.device.played += 441;
    out.push(&pcm[1600..]).unwrap();
    out.poll(20);
    assert_eq!(
        &out.device.pcm[5292 * 8..],
        &pcm[384 * 4..825 * 4],
        "no second gap"
    );
    assert_eq!(out.dropped_frames(), 0);
}

#[test]
fn a_dry_device_that_takes_nothing_gets_the_newest_120_ms_later() {
    let mut out = output();
    out.poll(0);
    out.device.played = 90000;
    out.device.capacity = 0;
    out.push(&signal(8000)).unwrap();
    out.poll(10);
    assert_eq!(out.pending.len(), 5292);
    assert_eq!(out.dropped_frames(), 8000 - 16 - 5292);
    // Playing silence of its own accord is not more than was written.
    assert_eq!(out.submitted, 90000);
    for now in 11..18 {
        out.device.played += 441;
        out.poll(now);
        assert_eq!(out.pending.len(), 5292);
    }
    out.device.capacity = 1;
    out.poll(20);
    assert_eq!(out.device.pcm.len(), 5292 * 4 + 4);
    assert!(out.push(&[0, 1, 2]).is_err());
}

#[test]
fn a_restarted_queue_that_was_too_long_keeps_its_newest_frames() {
    let mut out = output();
    out.poll(0);
    let pcm = signal(5292 + 16 + 200);
    out.push(&pcm).unwrap();
    out.device.played = 5292;
    out.poll(10);
    assert_eq!(out.dropped_frames(), 200);
    let after = &out.device.pcm[5292 * 4..];
    assert_eq!(after.len(), 5292 * 4);
    assert_eq!(&after[131 * 4..], &pcm[331 * 4..5492 * 4]);
}

#[test]
fn zero_acceptance_and_later_loss_preserve_bounds_and_teardown() {
    let mut out = output();
    out.device.prefix = 0;
    out.poll(0);
    assert!(out.enabled());
    out.push(&signal(8000)).unwrap();
    assert!(out.pending.len() <= 10584, "240 ms of 44100 Hz stereo16");
    assert_eq!(
        out.dropped_frames() as usize + out.pending.len(),
        5292 + 8000 - 16
    );
    out.device.prefix = 5;
    out.device.capacity = 7;
    out.poll(10);
    assert_eq!(out.device.pcm.len(), 28);
    out.device.fail_status = true;
    out.poll(11);
    assert_eq!(out.device.closes, 1);
    assert!(!out.enabled());
}

#[test]
fn a_queue_over_240_ms_skips_once_to_120_ms_without_a_click() {
    let mut out = output();
    out.poll(0);
    // 120 ms in the device and 120 ms waiting is the most allowed.
    let mut at = 0;
    let pcm = tone(&mut at, 5292 + 16 + 1000);
    out.push(&pcm[..(5292 + 16) * 4]).unwrap();
    out.poll(1);
    assert_eq!(out.pending.len(), 5292);
    assert_eq!(out.dropped_frames(), 0);
    out.push(&pcm[(5292 + 16) * 4..(5292 + 17) * 4]).unwrap();
    out.poll(2);
    assert_eq!(out.pending.len(), 0, "the device already holds 120 ms");
    assert_eq!(out.dropped_frames(), 5293);

    // Only the part above 120 ms goes: here 3000 frames are in the device.
    let mut out = output();
    out.device.capacity = 3000;
    out.poll(0);
    out.pending.clear();
    let mut at = 0;
    let pcm = tone(&mut at, 8000);
    out.device.capacity = 0;
    out.push(&pcm[..(7584 + 16) * 4]).unwrap();
    out.poll(1);
    assert_eq!(out.dropped_frames(), 0);
    out.push(&pcm[(7584 + 16) * 4..(7584 + 17) * 4]).unwrap();
    out.poll(2);
    assert_eq!(out.dropped_frames(), 5293);
    assert_eq!(out.pending.len(), 2292);
    let sample = |frame: &[u8; 4]| i32::from(i16::from_le_bytes([frame[0], frame[1]]));
    let source = pcm.as_chunks::<4>().0;
    // The join starts as the dropped part did and ends as the kept part.
    assert!((sample(&out.pending[0]) - sample(&source[0])).abs() < 300);
    assert_eq!(out.pending[131], source[5293 + 131]);
    let frames: Vec<_> = out.pending.iter().map(sample).collect();
    for pair in frames.windows(2) {
        assert!((pair[1] - pair[0]).abs() < 1200, "{pair:?}");
    }
}

#[test]
fn stalled_position_is_tolerated_through_500_ms_and_retried_at_1501() {
    let mut out = output();
    out.poll(0);
    out.device.played = 1;
    out.poll(0);
    out.poll(499);
    out.poll(500);
    assert!(out.enabled());
    out.poll(501);
    assert!(!out.enabled());
    out.poll(1500);
    assert!(!out.enabled());
    out.poll(1501);
    assert!(out.enabled());
}

#[test]
fn the_queue_is_averaged_and_every_join_starts_afresh() {
    let mut out = output();
    out.poll(5000);
    assert_eq!(out.device.writes, 12, "blocks of 10 ms");
    out.push(&signal(441 + 16)).unwrap();
    out.poll(5010);
    let expected = 441.0 * (1.0 - (-10.0f64 / 2000.0).exp());
    assert!((out.error - expected).abs() < 1e-9, "{}", out.error);
    // A skip.
    out.error = 1e6;
    out.push(&signal(6000)).unwrap();
    out.poll(5010);
    assert_eq!(out.error, 0.0);
    // What nobody collects is cut back to 120 ms as well.
    out.push(&signal(10585)).unwrap();
    assert!(
        (5292..5292 + 441 + 10).contains(&out.pending.len()),
        "{}",
        out.pending.len()
    );
    // A gap.
    out.error = 1e6;
    out.device.played = 5292;
    out.poll(5010);
    assert_eq!(out.error, 0.0);
    // A new device, after working output for a second or not.
    out.error = 1e6;
    out.resampler.set_correction(0.005);
    out.push(&signal(50)).unwrap();
    out.device.fail_status = true;
    out.poll(5011);
    assert!(!out.enabled());
    assert_eq!(out.retry_ms, 6011, "open for 11 ms only");
    let dropped = out.dropped_frames();
    out.push(&signal(123)).unwrap();
    assert_eq!(out.dropped_frames(), dropped + 123);
    assert!(out.pending.is_empty());
    out.device.fail_status = false;
    out.poll(6011);
    assert_eq!(out.error, 0.0);
    let mut fresh = Vec::new();
    Resampler::new().push(&signal(100), |frame| fresh.push(frame));
    out.push(&signal(100)).unwrap();
    assert_eq!(out.pending, fresh);
}

#[test]
fn a_device_opened_late_is_not_behind() {
    // The time before opening is neither a stall nor an averaging interval.
    let mut out = output();
    out.device.fail_open = true;
    out.poll(0);
    out.device.fail_open = false;
    out.poll(10_000);
    assert_eq!((out.error, out.polled_ms), (0.0, 10_000));
    out.device.played = 441;
    out.device.capacity = 0;
    out.poll(10_001);
    let expected = -441.0 * (1.0 - (-1.0f64 / 2000.0).exp());
    assert!((out.error - expected).abs() < 1e-9, "{}", out.error);
}

#[test]
fn the_first_frame_may_take_three_seconds() {
    let mut out = output();
    for now in (0..=3000).step_by(500) {
        out.poll(now);
    }
    assert!(out.enabled());
    out.poll(3001);
    assert!(!out.enabled());
    assert_eq!(out.device.closes, 1);
}

#[test]
fn a_device_that_takes_nothing_while_dry_is_stalled_too() {
    let mut out = output();
    out.poll(0);
    out.device.played = 5292;
    out.device.capacity = 0;
    for now in [100, 300, 600] {
        out.poll(now);
        assert!(out.enabled(), "{now}");
    }
    out.poll(601);
    assert!(!out.enabled());
}

#[test]
fn time_nobody_watched_is_not_a_stall() {
    let mut out = output();
    out.poll(0);
    out.device.played = 1;
    out.poll(1);
    out.poll(60_000);
    assert!(out.enabled());
    out.poll(60_500);
    assert!(out.enabled());
    out.poll(60_501);
    assert!(!out.enabled());
}

#[test]
fn a_device_that_worked_for_a_second_is_reopened_at_once() {
    for (age, opens) in [(999, 1), (1000, 2)] {
        let mut out = output();
        out.poll(0);
        for now in (0..=age).step_by(333) {
            out.device.played += 1;
            out.poll(now);
        }
        out.device.fail_status = true;
        out.poll(age);
        assert!(!out.enabled());
        out.device.fail_status = false;
        out.poll(age);
        assert_eq!(out.device.opens, opens, "{age}");
    }
    // One that never moved is not.
    let mut out = output();
    out.poll(0);
    out.poll(400);
    out.poll(800);
    out.poll(1200);
    out.device.fail_status = true;
    out.poll(1200);
    out.poll(1201);
    assert_eq!(out.device.opens, 1);
}

#[test]
fn a_slow_open_counts_from_its_end() {
    let mut out = output();
    out.device.fail_open = true;
    let mut reads = [2000, 5000].into_iter();
    out.poll_at(|| reads.next().unwrap());
    out.poll(5999);
    assert_eq!(out.device.opens, 1);
    out.device.fail_open = false;
    let mut reads = [6000, 7000].into_iter();
    out.poll_at(|| reads.next().unwrap());
    assert_eq!(out.device.opens, 2);
    out.poll(9999);
    out.poll(10_000);
    assert!(out.enabled());
}

/// A device with its own crystal: it consumes `rate` frames per system
/// millisecond and plays nothing (its position stands still) when empty.
struct Crystal {
    rate: f64,
    written: u64,
    played: f64,
    starved: f64,
    pcm: Vec<u8>,
    keep: bool,
}
impl AudioDevice for Crystal {
    fn open(&mut self) -> io::Result<()> {
        Ok(())
    }
    fn status(&mut self) -> io::Result<AudioDeviceStatus> {
        Ok(AudioDeviceStatus {
            played_frames: self.played as u64,
            writable_frames: 28224 - (self.written - self.played as u64) as usize,
        })
    }
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.written += (bytes.len() / 4) as u64;
        if self.keep {
            self.pcm.extend(bytes);
        }
        Ok(bytes.len() / 4)
    }
    fn close(&mut self) {}
}
impl Crystal {
    fn tick(&mut self, ms: f64) {
        let wanted = ms * self.rate;
        let given = wanted.min(self.written as f64 - self.played);
        self.played += given;
        self.starved += wanted - given;
    }
}
fn crystal(parts_per_million: f64) -> AudioOutput<Crystal> {
    AudioOutput::new(Crystal {
        rate: 44.1 * (1.0 + parts_per_million / 1e6),
        written: 0,
        played: 0.0,
        starved: 0.0,
        pcm: Vec::new(),
        keep: false,
    })
}
fn tone(at: &mut u64, frames: u64) -> Vec<u8> {
    let pcm = (*at..*at + frames)
        .flat_map(|i| {
            let s = (i as f64 * 440.0 * std::f64::consts::TAU / 44100.0).sin() * 12000.0;
            let s = (s as i16).to_le_bytes();
            [s[0], s[1], s[0], s[1]]
        })
        .collect();
    *at += frames;
    pcm
}
fn run(out: &mut AudioOutput<Crystal>, from: u64, to: u64, at: &mut u64) {
    for tick in (from..to).step_by(5) {
        out.device.tick(5.0);
        let due = (tick + 5) * 441 / 10;
        let pcm = tone(at, due - *at);
        out.push(&pcm).unwrap();
        out.poll(tick as i64 + 5);
    }
}

#[test]
fn a_device_clock_that_runs_fast_or_slow_neither_starves_nor_drops() {
    for drift in [-3000.0, 3000.0] {
        let mut out = crystal(drift);
        let mut at = 0;
        out.poll(0);
        run(&mut out, 0, 60_000, &mut at);
        assert_eq!(out.device.starved as u64, 0, "{drift} ppm");
        assert_eq!(out.dropped_frames(), 0, "{drift} ppm");
        let queued = out.device.written as f64 - out.device.played;
        let level = (queued + out.pending.len() as f64 / 4.0) / 44.1;
        assert!((80.0..=160.0).contains(&level), "{drift} ppm: {level} ms");
    }
}

#[test]
fn a_long_difference_is_corrected_smoothly() {
    let mut out = crystal(1000.0);
    let mut at = 0;
    out.poll(0);
    run(&mut out, 0, 20_000, &mut at);
    out.device.keep = true;
    run(&mut out, 20_000, 22_000, &mut at);
    let samples: Vec<_> = out
        .device
        .pcm
        .as_chunks::<4>()
        .0
        .iter()
        .map(|f| f64::from(i16::from_le_bytes([f[0], f[1]])))
        .collect();
    // A pure tone stays one: each sample follows from the two before it.
    let w = 440.0 * std::f64::consts::TAU / 44100.0;
    for at in samples.windows(3) {
        assert!((at[2] + at[0] - 2.0 * (w * 1.001).cos() * at[1]).abs() < 4.0);
    }
    assert!(
        (out.error / 44.1 + 10.0).abs() < 2.0,
        "{}",
        out.error / 44.1
    );
    // A correction stays within half a per cent however wrong the queue is.
    out.error = 1e9;
    out.poll(22_001);
    out.device.pcm.clear();
    out.pending.clear();
    let mut made = 0;
    out.resampler.push(&tone(&mut at, 44100), |_| made += 1);
    assert!((43870..=43890).contains(&made), "{made}");
}
