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
        let pcm = signal(1000);
        out.push(&pcm).unwrap();
        out.poll(20);
        assert_eq!(&out.device.pcm[PRIME_FRAMES * 4..], pcm);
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
        out.push(&signal(17)).unwrap();
        out.poll(1001);
        assert_eq!(&out.device.pcm[out.device.pcm.len() - 68..], signal(17));
    }
}

#[test]
fn stopped_device_and_backward_position_recover_without_unbounded_storage() {
    for backward in [false, true] {
        let mut out = output();
        out.poll(0);
        if backward {
            out.device.played = 100;
            out.poll(1);
            out.device.played = 99;
        }
        out.push(&signal(8000)).unwrap();
        assert!(out.pending.len() <= MAX_FRAMES * 4);
        out.poll(5001);
        assert!(!out.enabled());
        assert!(out.pending.is_empty());
        assert!(out.dropped_frames() >= 8000);
        out.poll(6001);
        assert!(out.enabled());
    }
}

#[test]
fn fast_device_zero_capacity_and_short_writes_do_not_control_the_producer() {
    let mut out = output();
    out.poll(0);
    out.device.played = 90000;
    out.device.capacity = 0;
    out.push(&signal(17)).unwrap();
    out.poll(10);
    assert_eq!(out.pending.len(), 68);
    out.device.capacity = 1;
    for i in 0..17 {
        out.poll(11 + i);
    }
    assert!(out.pending.is_empty());
    assert_eq!(&out.device.pcm[PRIME_FRAMES * 4..], signal(17));
    assert!(out.push(&[0, 1, 2]).is_err());
}

#[test]
fn zero_acceptance_and_later_loss_preserve_bounds_and_teardown() {
    let mut out = output();
    out.device.prefix = 0;
    out.poll(0);
    assert!(out.enabled());
    out.push(&signal(8000)).unwrap();
    assert_eq!(out.pending.len(), MAX_FRAMES * 4);
    assert_eq!(out.pending.len(), 42336, "240 ms of 44100 Hz stereo16");
    assert_eq!(
        out.dropped_frames(),
        (8000 + PRIME_FRAMES - MAX_FRAMES) as u64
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
fn stalled_position_is_tolerated_through_500_ms_and_retried_at_1501() {
    let mut out = output();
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
