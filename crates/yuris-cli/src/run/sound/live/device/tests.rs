use super::*;
use std::sync::Mutex;
use yuris_host::AudioDeviceStatus;

#[derive(Default)]
struct State {
    opens: usize,
    closes: usize,
    drops: usize,
    played: u64,
    written: u64,
    nonzero: u64,
    peak: f32,
    open_ms: u64,
    close_ms: u64,
    fail: bool,
    panic: bool,
}
struct Slow(Arc<Mutex<State>>);
impl AudioDevice for Slow {
    fn open(&mut self) -> io::Result<()> {
        let wait = {
            let mut state = self.0.lock().unwrap();
            state.opens += 1;
            state.open_ms
        };
        thread::sleep(Duration::from_millis(wait));
        let mut state = self.0.lock().unwrap();
        (state.played, state.written) = (0, 0);
        if state.fail {
            Err(io::Error::other("no device"))
        } else {
            Ok(())
        }
    }
    fn status(&mut self) -> io::Result<AudioDeviceStatus> {
        let mut state = self.0.lock().unwrap();
        let panic = state.panic;
        if state.fail {
            return Err(io::Error::other("lost"));
        }
        state.played = state.written.min(state.played + 220);
        let status = AudioDeviceStatus {
            played_frames: state.played,
            writable_frames: 28224,
        };
        drop(state);
        assert!(!panic, "driver bug");
        Ok(status)
    }
    fn write(&mut self, pcm: &[[f32; 2]]) -> io::Result<usize> {
        let mut state = self.0.lock().unwrap();
        state.written += pcm.len() as u64;
        let peak = |max: f32, sample: &f32| max.max(sample.abs());
        state.peak = pcm.as_flattened().iter().fold(state.peak, peak);
        state.nonzero += pcm.iter().filter(|&&frame| frame != [0.0; 2]).count() as u64;
        Ok(pcm.len())
    }
    fn close(&mut self) {
        let wait = {
            let mut state = self.0.lock().unwrap();
            state.closes += 1;
            state.close_ms
        };
        thread::sleep(Duration::from_millis(wait));
    }
}
impl Drop for Slow {
    fn drop(&mut self) {
        self.0.lock().unwrap().drops += 1;
    }
}

fn device(open_ms: u64) -> (Arc<Mutex<State>>, DeviceThread<Slow>) {
    let state = Arc::new(Mutex::new(State {
        open_ms,
        ..State::default()
    }));
    let shared = state.clone();
    (state, DeviceThread::new(move || Slow(shared)))
}

fn until(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !done() {
        assert!(Instant::now() < deadline, "{what}");
        thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn nothing_opens_before_the_first_poll_which_waits_for_the_result() {
    let (state, mut device) = device(150);
    device.push(&[[0.5; 2]; 100]).unwrap();
    assert!(!device.enabled());
    assert_eq!(state.lock().unwrap().opens, 0);
    device.poll(0).unwrap();
    assert!(device.enabled());
    device.poll(5).unwrap();
    device.push(&[[0.5; 2]; 1250]).unwrap();
    until("delivered", || state.lock().unwrap().nonzero > 750);
    drop(device);
    let state = state.lock().unwrap();
    assert_eq!((state.opens, state.drops), (1, 1));
}

#[test]
fn what_is_too_loud_is_limited_and_a_new_device_hears_nothing_old() {
    let (state, mut device) = device(0);
    device.poll(0).unwrap();
    device.push(&[[3.0, -2.0]; 4000]).unwrap();
    until("delivered", || state.lock().unwrap().nonzero > 3000);
    let peak = state.lock().unwrap().peak;
    assert!((0.9..0.96).contains(&peak), "{peak}");
    {
        let mut state = state.lock().unwrap();
        state.fail = true;
    }
    until("lost", || !device.enabled());
    {
        let mut state = state.lock().unwrap();
        (state.fail, state.nonzero) = (false, 0);
    }
    until("open", || device.enabled());
    device.push(&[[0.0; 2]; 2000]).unwrap();
    thread::sleep(Duration::from_millis(100));
    assert_eq!(state.lock().unwrap().nonzero, 0);
}

#[test]
fn a_refused_first_open_reports_at_once() {
    let (state, mut device) = device(0);
    state.lock().unwrap().fail = true;
    let start = Instant::now();
    device.poll(0).unwrap();
    assert!(start.elapsed() < Duration::from_secs(1));
    assert!(!device.enabled());
    device.push(&[[0.5; 2]; 100]).unwrap();
    state.lock().unwrap().fail = false;
    until("reopened", || device.enabled());
    assert_eq!(state.lock().unwrap().nonzero, 0, "stale output was dropped");
}

#[test]
fn a_blocked_reopen_neither_blocks_nor_queues_the_mixer() {
    let (state, mut device) = device(0);
    device.poll(0).unwrap();
    assert!(device.enabled());
    {
        let mut state = state.lock().unwrap();
        state.open_ms = 700;
        state.fail = true;
    }
    until("lost", || !device.enabled());
    until("reopening", || state.lock().unwrap().opens == 2);
    let start = Instant::now();
    for _ in 0..1000 {
        device.push(&[[0.5; 2]; 441]).unwrap();
        device.poll(0).unwrap();
    }
    assert!(start.elapsed() < Duration::from_millis(300));
    assert_eq!(state.lock().unwrap().opens, 2);
    state.lock().unwrap().fail = false;
    until("open", || device.enabled());
    thread::sleep(Duration::from_millis(80));
    assert_eq!(state.lock().unwrap().nonzero, 0, "the queue was stale");
    device.push(&[[0.5; 2]; 1250]).unwrap();
    until("sound again", || state.lock().unwrap().nonzero > 750);
}

#[test]
fn a_driver_that_is_busy_for_100_ms_loses_nothing() {
    let (state, mut device) = device(0);
    device.poll(0).unwrap();
    {
        let _busy = state.lock().unwrap();
        for _ in 0..1000 {
            device.push(&[]).unwrap();
        }
        for _ in 0..20 {
            device.push(&[[0.5; 2]; 220]).unwrap();
            thread::sleep(Duration::from_millis(2));
        }
    }
    // What the limiter and the resampler still hold does not count.
    device.push(&[[0.0; 2]; 300]).unwrap();
    until("delivered", || state.lock().unwrap().nonzero > 4250);
}

#[test]
fn a_driver_bug_is_reported() {
    let (state, mut device) = device(0);
    device.poll(0).unwrap();
    state.lock().unwrap().panic = true;
    until("reported", || device.push(&[[0.0; 2]]).is_err());
}

#[test]
fn a_driver_that_does_not_close_is_left_behind() {
    let (state, mut device) = device(0);
    device.poll(0).unwrap();
    state.lock().unwrap().close_ms = 4000;
    let start = Instant::now();
    drop(device);
    assert!(start.elapsed() >= Duration::from_millis(1900));
    assert!(start.elapsed() < Duration::from_millis(3500));
    assert_eq!(state.lock().unwrap().drops, 0);
}

#[test]
fn a_slow_driver_is_absent_until_it_is_there() {
    let (_, mut device) = device(3400);
    let start = Instant::now();
    device.poll(0).unwrap();
    assert!(start.elapsed() >= Duration::from_millis(2900));
    assert!(start.elapsed() < Duration::from_millis(3350));
    assert!(!device.enabled());
    until("late", || device.enabled());
}
