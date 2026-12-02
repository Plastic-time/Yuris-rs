use super::*;
use std::cell::RefCell;

#[derive(Default)]
struct Fake {
    calls: Vec<&'static str>,
    headers: Vec<usize>,
    pcm: Vec<[f32; 2]>,
    prepares: usize,
    unavailable: bool,
    open_error: bool,
    prepare_error_at: usize,
    write_error: bool,
    reset_error: bool,
    unprepare_error: bool,
    close_error: bool,
    position_error: bool,
    position: u32,
    kind: u32,
    endpoint: u16,
    handles: usize,
    /// Handles whose driver is gone.
    broken: Vec<usize>,
    asked: u32,
}
thread_local! {
    static DRIVER: RefCell<Fake> = RefCell::default();
    pub(super) static FREED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}
fn preferred_fake() -> io::Result<(u32, Vec<u16>)> {
    DRIVER.with(|driver| {
        let state = driver.borrow();
        if state.unavailable {
            Err(io::Error::other("no device"))
        } else {
            Ok((7, vec![state.endpoint, 0]))
        }
    })
}
unsafe extern "system" fn open(
    out: *mut HWAVEOUT,
    id: u32,
    format: *const WAVEFORMATEX,
    callback: usize,
    instance: usize,
    flags: MIDI_WAVE_OPEN_TYPE,
) -> u32 {
    assert_eq!((id, callback, instance, flags), (7, 0, 0, CALLBACK_NULL));
    let format = unsafe { *format };
    let (tag, channels, rate) = (format.wFormatTag, format.nChannels, format.nSamplesPerSec);
    assert_eq!((tag, channels, rate), (3, 2, 44100));
    let (bytes, align) = (format.nAvgBytesPerSec, format.nBlockAlign);
    let (bits, extra) = (format.wBitsPerSample, format.cbSize);
    assert_eq!((bytes, align, bits, extra), (352800, 8, 32, 0));
    DRIVER.with(|driver| {
        let mut state = driver.borrow_mut();
        state.calls.push("open");
        if state.open_error {
            1
        } else {
            unsafe {
                state.handles += 1;
                *out = state.handles as HWAVEOUT;
            }
            0
        }
    })
}
unsafe extern "system" fn prepare(_: HWAVEOUT, header: *mut WAVEHDR, size: u32) -> u32 {
    assert_eq!(size, HEADER_SIZE);
    DRIVER.with(|driver| {
        let mut state = driver.borrow_mut();
        state.calls.push("prepare");
        state.prepares += 1;
        if state.prepare_error_at == state.prepares {
            return 1;
        }
        state.headers.push(header as usize);
        unsafe {
            (*header).dwFlags = WHDR_PREPARED;
        }
        0
    })
}
unsafe extern "system" fn unprepare(handle: HWAVEOUT, header: *mut WAVEHDR, _: u32) -> u32 {
    DRIVER.with(|driver| {
        let mut state = driver.borrow_mut();
        state.calls.push("unprepare");
        if state.unprepare_error || state.broken.contains(&(handle as usize)) {
            return WAVERR_STILLPLAYING;
        }
        assert_eq!(unsafe { (*header).dwFlags } & WHDR_INQUEUE, 0);
        state.headers.retain(|&old| old != header as usize);
        unsafe {
            (*header).dwFlags &= !WHDR_PREPARED;
        }
        0
    })
}
unsafe extern "system" fn write(_: HWAVEOUT, header: *mut WAVEHDR, _: u32) -> u32 {
    DRIVER.with(|driver| {
        let mut state = driver.borrow_mut();
        state.calls.push("write");
        if state.write_error {
            return 1;
        }
        unsafe {
            assert_ne!((*header).dwFlags & WHDR_PREPARED, 0);
            state.pcm.extend(std::slice::from_raw_parts(
                (*header).lpData.cast::<[f32; 2]>(),
                (*header).dwBufferLength as usize / 8,
            ));
            (*header).dwFlags |= WHDR_INQUEUE;
        }
        0
    })
}
unsafe extern "system" fn reset(handle: HWAVEOUT) -> u32 {
    DRIVER.with(|driver| {
        let mut state = driver.borrow_mut();
        state.calls.push("reset");
        if state.reset_error || state.broken.contains(&(handle as usize)) {
            return 1;
        }
        for &header in &state.headers {
            unsafe {
                (*(header as *mut WAVEHDR)).dwFlags = WHDR_PREPARED | WHDR_DONE;
            }
        }
        0
    })
}
unsafe extern "system" fn close(handle: HWAVEOUT) -> u32 {
    DRIVER.with(|driver| {
        let mut state = driver.borrow_mut();
        state.calls.push("close");
        if state.close_error || state.broken.contains(&(handle as usize)) {
            1
        } else {
            state.headers.clear();
            0
        }
    })
}
unsafe extern "system" fn position(_: HWAVEOUT, time: *mut MMTIME, _: u32) -> u32 {
    DRIVER.with(|driver| {
        let mut state = driver.borrow_mut();
        if state.position_error {
            return 1;
        }
        unsafe {
            state.asked = (*time).wType;
            if state.kind != 0 {
                (*time).wType = state.kind;
            }
            (*time).u.sample = state.position;
        }
        0
    })
}
const FAKE: Api = Api {
    preferred: preferred_fake,
    open,
    prepare,
    unprepare,
    write,
    reset,
    close,
    position,
};

#[test]
fn a_raised_thread_runs_above_the_ordinary_ones() {
    use windows_sys::Win32::System::Threading::{GetCurrentThread, GetThreadPriority};
    let priority = std::thread::spawn(|| {
        let before = unsafe { GetThreadPriority(GetCurrentThread()) };
        raise_sound_thread();
        (before, unsafe { GetThreadPriority(GetCurrentThread()) })
    })
    .join()
    .unwrap();
    assert_eq!(priority.0, 0);
    assert!(priority.1 >= 2, "{priority:?}");
}

fn device(muted: bool) -> WaveOut {
    DRIVER.with(|driver| *driver.borrow_mut() = Fake::default());
    let mut device = WaveOut::new(muted);
    device.api = FAKE;
    device
}

#[test]
fn mute_zeroes_native_buffers_and_cleanup_returns_every_header_before_close() {
    for muted in [false, true] {
        let mut device = device(muted);
        device.open().unwrap();
        assert_eq!(device.write(&[[0.5, -0.25], [1.5, -2.5]]).unwrap(), 2);
        assert_eq!(
            device.status().unwrap().writable_frames,
            (SLOTS - 1) * FRAMES
        );
        DRIVER.with(|driver| {
            assert_eq!(
                driver.borrow().pcm,
                if muted {
                    vec![[0.0; 2]; 2]
                } else {
                    vec![[0.5, -0.25], [1.5, -2.5]]
                }
            )
        });
        device.close();
        assert!(device.handle.is_null() && device.packets.is_empty());
        DRIVER.with(|driver| {
            let state = driver.borrow();
            assert!(state.headers.is_empty());
            let tail = &state.calls[state.calls.len() - SLOTS - 2..];
            assert_eq!(tail.first(), Some(&"reset"));
            assert!(tail[1..=SLOTS].iter().all(|&call| call == "unprepare"));
            assert_eq!(tail.last(), Some(&"close"));
        });
    }
}

#[test]
fn initialization_and_write_failures_release_partial_preparations() {
    for failure in 0..4 {
        let mut device = device(false);
        DRIVER.with(|driver| {
            let mut state = driver.borrow_mut();
            match failure {
                0 => state.unavailable = true,
                1 => state.open_error = true,
                2 => state.prepare_error_at = 3,
                _ => state.write_error = true,
            }
        });
        if failure < 3 {
            assert!(device.open().is_err());
            assert!(device.handle.is_null() && device.packets.is_empty());
        } else {
            device.open().unwrap();
            assert!(device.write(&[[0.1, 0.2]]).is_err());
            device.close();
        }
        DRIVER.with(|driver| assert!(driver.borrow().headers.is_empty()));
    }
}

fn set(change: impl FnOnce(&mut Fake)) {
    DRIVER.with(|driver| change(&mut driver.borrow_mut()));
}
fn get<T>(read: impl FnOnce(&Fake) -> T) -> T {
    DRIVER.with(|driver| read(&driver.borrow()))
}

#[test]
fn a_device_that_cannot_be_closed_keeps_its_storage_and_lets_the_next_one_open() {
    let mut device = device(false);
    device.open().unwrap();
    device.write(&[[0.1, 0.2]]).unwrap();
    let pointers: Vec<_> = device.packets.iter().map(Packet::pointer).collect();
    let pcm = unsafe { (*pointers[0]).lpData };
    set(|driver| driver.broken = vec![1]);
    device.close();
    // The first attempt keeps everything in place.
    assert_eq!(device.handle as usize, 1);
    assert_eq!(device.packets.len(), SLOTS);
    device.open().unwrap();
    assert_eq!(device.handle as usize, 2);
    assert_eq!(device.packets.len(), SLOTS);
    assert_eq!(device.write(&[[0.3, 0.4]]).unwrap(), 1);
    assert_eq!(device.abandoned.len(), 1);
    let kept: Vec<_> = device.abandoned[0]
        .packets
        .iter()
        .map(Packet::pointer)
        .collect();
    assert_eq!(kept, pointers);
    let kept = unsafe { *pcm.cast::<[f32; 2]>() };
    assert_eq!(kept, [0.1, 0.2], "the driver may still be reading this");
    // Once its driver answers again it goes away.
    set(|driver| driver.broken.clear());
    device.open().unwrap();
    assert!(device.abandoned.is_empty());
    assert_eq!(get(|driver| driver.headers.len()), SLOTS);
    device.close();
    assert!(device.handle.is_null() && device.packets.is_empty());
    assert_eq!(get(|driver| driver.headers.len()), 0);
}

#[test]
fn at_most_four_devices_are_abandoned() {
    let mut device = device(false);
    for handle in 1..=5 {
        device.open().unwrap();
        assert_eq!(device.handle as usize, handle);
        set(|driver| driver.broken.push(handle));
    }
    assert_eq!(device.abandoned.len(), 4);
    for _ in 0..3 {
        assert!(device.open().is_err());
        assert_eq!(get(|driver| driver.prepares), SLOTS * 5);
        assert_eq!(device.abandoned.len(), 4);
        assert_eq!(device.handle as usize, 5);
    }
    // One of them answering is enough to go on.
    set(|driver| driver.broken.retain(|&handle| handle != 3));
    device.open().unwrap();
    assert_eq!(device.handle as usize, 6);
    let kept: Vec<_> = device
        .abandoned
        .iter()
        .map(|old| old.handle as usize)
        .collect();
    assert_eq!(kept, [1, 2, 4, 5]);
}

#[test]
fn drop_closes_what_it_can_and_frees_nothing_a_driver_still_holds() {
    let mut first = device(false);
    first.open().unwrap();
    drop(first);
    assert_eq!(get(|driver| *driver.calls.last().unwrap()), "close");
    assert_eq!(get(|driver| driver.headers.len()), 0);

    let mut second = device(false);
    second.open().unwrap();
    set(|driver| driver.broken = vec![1]);
    second.open().unwrap();
    let old = second.abandoned[0].packets[0].pointer();
    let last = second.packets[0].pointer();
    set(|driver| driver.broken = vec![1, 2]);
    let freed = FREED.get();
    drop(second);
    assert_eq!(FREED.get(), freed, "a driver may still read these");
    for header in [old, last] {
        // Freed storage would not read back like this.
        let length = unsafe { (*header).dwBufferLength };
        let data = unsafe { (*header).lpData };
        assert_eq!(length as usize, FRAMES * 8);
        assert_eq!(
            unsafe { std::slice::from_raw_parts(data, FRAMES * 8) },
            [0; FRAMES * 8]
        );
    }
}

#[test]
fn a_closed_handle_owns_no_blocks_even_if_one_was_not_unprepared() {
    let mut device = device(false);
    device.open().unwrap();
    set(|driver| driver.unprepare_error = true);
    device.close();
    assert!(device.handle.is_null() && device.packets.is_empty());
}

#[test]
fn drop_tries_the_abandoned_once_more() {
    let mut device = device(false);
    device.open().unwrap();
    set(|driver| driver.broken = vec![1]);
    device.open().unwrap();
    set(|driver| driver.broken.clear());
    let closes = get(|driver| driver.calls.iter().filter(|&&call| call == "close").count());
    drop(device);
    let after = get(|driver| driver.calls.iter().filter(|&&call| call == "close").count());
    assert_eq!(after, closes + 2);
}

#[test]
fn positions_are_asked_for_in_bytes_and_extended_before_converting() {
    for kind in [0, TIME_BYTES, TIME_MS, TIME_SAMPLES] {
        let mut device = device(false);
        device.open().unwrap();
        set(|driver| driver.kind = kind);
        let mut total = 0u64;
        let frames = |units: u64| match kind {
            0 | TIME_BYTES => units / 8,
            TIME_MS => units * 44100 / 1000,
            _ => units,
        };
        for _ in 0..10 {
            total += 0x7000_0000;
            set(|driver| driver.position = total as u32);
            assert_eq!(device.status().unwrap().played_frames, frames(total));
        }
        assert_eq!(get(|driver| driver.asked), TIME_BYTES);
        // A reopened device counts from zero again.
        set(|driver| driver.position = 0);
        device.open().unwrap();
        assert_eq!(device.status().unwrap().played_frames, 0);
    }
}

#[test]
fn a_position_may_waver_but_not_go_back() {
    for (kind, tenth) in [(TIME_BYTES, 35280), (TIME_MS, 100), (TIME_SAMPLES, 4410)] {
        for base in [100_000u32, u32::MAX - 10, 5] {
            let mut device = device(false);
            device.open().unwrap();
            set(|driver| driver.kind = kind);
            let mut at = 0u32;
            for _ in 0..3 {
                at = at.wrapping_add((base - at).min(0x7000_0000));
                set(|driver| driver.position = at);
                device.status().unwrap();
            }
            assert_eq!(at, base);
            if base == 5 {
                // Over the wrap: this is still forwards.
                set(|driver| driver.position = 4);
                assert_eq!(
                    device.status().unwrap().played_frames,
                    match kind {
                        TIME_BYTES => 0,
                        TIME_MS => 220,
                        _ => 5,
                    }
                );
            }
            let frames = device.status().unwrap().played_frames;
            set(|driver| driver.position = base.wrapping_sub(tenth));
            assert_eq!(device.status().unwrap().played_frames, frames);
            set(|driver| driver.position = base.wrapping_add(if kind == TIME_MS { 1 } else { 44 }));
            assert!(device.status().unwrap().played_frames > frames);
            set(|driver| driver.position = base.wrapping_sub(tenth + 4 + 44));
            assert!(device.status().is_err());
        }
    }
}

#[test]
fn the_default_device_is_checked_once_a_second() {
    let mut device = device(false);
    let before = Instant::now();
    device.open().unwrap();
    set(|driver| driver.endpoint = 9);
    assert!(device.status().is_ok());
    let due = device.check_at;
    assert!(due >= before + Duration::from_secs(1));
    assert!(due <= Instant::now() + Duration::from_secs(1));
    device.check_at = Instant::now();
    let before = Instant::now();
    assert!(device.status().is_err());
    assert!(device.check_at >= before + Duration::from_secs(1));
    // Closing forgets which one it was.
    device.close();
    assert!(device.endpoint.is_none());
    assert!(device.status().is_err());
}

#[test]
fn a_write_fills_one_block_at_most() {
    let mut device = device(false);
    device.open().unwrap();
    let pcm: Vec<_> = (0..FRAMES + 2).map(|i| [i as f32, 0.5]).collect();
    assert_eq!(device.write(&pcm).unwrap(), FRAMES);
    assert_eq!(get(|driver| driver.pcm.clone()), pcm[..FRAMES]);
}

#[test]
fn positions_default_changes_and_full_packet_pool_are_checked_without_hardware() {
    let mut device = device(false);
    assert!(device.write(&[[0.0; 2]]).is_err());
    device.open().unwrap();
    assert_eq!(device.write(&[]).unwrap(), 0);
    for _ in 0..SLOTS {
        assert_eq!(device.write(&[[0.0; 2]]).unwrap(), 1);
    }
    assert_eq!(device.write(&[[0.0; 2]]).unwrap(), 0);
    assert_eq!(device.status().unwrap().writable_frames, 0);
    DRIVER.with(|driver| {
        let mut state = driver.borrow_mut();
        state.kind = TIME_SAMPLES;
    });
    DRIVER.with(|driver| driver.borrow_mut().kind = 0x4000);
    assert!(device.status().is_err());
    DRIVER.with(|driver| {
        let mut state = driver.borrow_mut();
        state.kind = TIME_SAMPLES;
        state.position_error = true;
    });
    assert!(device.status().is_err());
    DRIVER.with(|driver| {
        let mut state = driver.borrow_mut();
        state.position_error = false;
        state.endpoint = 9;
    });
    device.check_at = Instant::now() - Duration::from_secs(1);
    assert!(device.status().is_err());
    device.close();
}

#[test]
fn fallback_position_units_work_but_changing_units_requires_reopening() {
    for (kind, value, expected) in [
        (TIME_SAMPLES, 123, 123),
        (TIME_BYTES, 984, 123),
        (TIME_MS, 123, 5424),
    ] {
        let mut device = device(false);
        device.open().unwrap();
        DRIVER.with(|driver| {
            let mut state = driver.borrow_mut();
            state.kind = kind;
            state.position = value;
        });
        assert_eq!(device.status().unwrap().played_frames, expected);
        DRIVER.with(|driver| {
            driver.borrow_mut().kind = if kind == TIME_MS { TIME_BYTES } else { TIME_MS };
        });
        assert!(device.status().is_err());
        device.close();
        DRIVER.with(|driver| {
            let mut state = driver.borrow_mut();
            state.kind = TIME_SAMPLES;
            state.position = 0;
        });
        device.open().unwrap();
        assert_eq!(device.status().unwrap().played_frames, 0);
    }
}

#[test]
#[ignore = "opens the real default device and writes only zero PCM"]
fn real_device_zero_pcm_smoke() {
    let mut device = WaveOut::new(true);
    device.open().unwrap();
    assert_eq!(device.write(&[[0.0; 2]; FRAMES]).unwrap(), FRAMES);
    std::thread::sleep(Duration::from_millis(30));
    assert!(device.status().is_ok());
    device.close();
    assert!(device.handle.is_null() && device.packets.is_empty());
}
