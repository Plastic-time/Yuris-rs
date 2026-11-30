use super::*;
use std::cell::RefCell;

#[derive(Default)]
struct Fake {
    calls: Vec<&'static str>,
    headers: Vec<usize>,
    pcm: Vec<u8>,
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
}
thread_local! { static DRIVER:RefCell<Fake>=RefCell::default(); }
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
    let rate = unsafe { (*format).nSamplesPerSec };
    assert_eq!(rate, 44100);
    DRIVER.with(|driver| {
        let mut state = driver.borrow_mut();
        state.calls.push("open");
        if state.open_error {
            1
        } else {
            unsafe {
                *out = 1usize as HWAVEOUT;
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
unsafe extern "system" fn unprepare(_: HWAVEOUT, header: *mut WAVEHDR, _: u32) -> u32 {
    DRIVER.with(|driver| {
        let mut state = driver.borrow_mut();
        state.calls.push("unprepare");
        if state.unprepare_error {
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
                (*header).lpData,
                (*header).dwBufferLength as usize,
            ));
            (*header).dwFlags |= WHDR_INQUEUE;
        }
        0
    })
}
unsafe extern "system" fn reset(_: HWAVEOUT) -> u32 {
    DRIVER.with(|driver| {
        let mut state = driver.borrow_mut();
        state.calls.push("reset");
        if state.reset_error {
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
unsafe extern "system" fn close(_: HWAVEOUT) -> u32 {
    DRIVER.with(|driver| {
        let mut state = driver.borrow_mut();
        state.calls.push("close");
        if state.close_error {
            1
        } else {
            state.headers.clear();
            0
        }
    })
}
unsafe extern "system" fn position(_: HWAVEOUT, time: *mut MMTIME, _: u32) -> u32 {
    DRIVER.with(|driver| {
        let state = driver.borrow();
        if state.position_error {
            return 1;
        }
        unsafe {
            (*time).wType = if state.kind == 0 {
                TIME_SAMPLES
            } else {
                state.kind
            };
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
fn worker_priority_request_is_specific_to_481() {
    for version in [247, 290, 481, 500, 555] {
        assert_eq!(
            thread_priority(version),
            if version == 481 { Some(-1) } else { None }
        );
    }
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
        assert_eq!(device.write(&[1, 2, 3, 4, 5, 6, 7, 8]).unwrap(), 2);
        assert_eq!(
            device.status().unwrap().writable_frames,
            (SLOTS - 1) * FRAMES
        );
        DRIVER.with(|driver| {
            assert_eq!(
                driver.borrow().pcm,
                if muted {
                    vec![0; 8]
                } else {
                    vec![1, 2, 3, 4, 5, 6, 7, 8]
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
            assert!(device.write(&[1, 2, 3, 4]).is_err());
            device.close();
        }
        DRIVER.with(|driver| assert!(driver.borrow().headers.is_empty()));
    }
}

#[test]
fn failed_close_retains_stable_storage_and_retry_cannot_allocate_more() {
    let mut device = device(false);
    device.open().unwrap();
    device.write(&[1, 2, 3, 4]).unwrap();
    let pointers: Vec<_> = device.packets.iter().map(Packet::pointer).collect();
    DRIVER.with(|driver| {
        let mut state = driver.borrow_mut();
        state.reset_error = true;
        state.unprepare_error = true;
        state.close_error = true;
    });
    device.close();
    assert!(!device.handle.is_null());
    assert_eq!(device.packets.len(), SLOTS);
    assert!(device.open().is_err());
    assert_eq!(
        device
            .packets
            .iter()
            .map(Packet::pointer)
            .collect::<Vec<_>>(),
        pointers
    );
    DRIVER.with(|driver| {
        let mut state = driver.borrow_mut();
        assert_eq!(state.prepares, SLOTS);
        state.reset_error = false;
        state.unprepare_error = false;
        state.close_error = false;
    });
    device.open().unwrap();
    device.close();
    assert!(device.handle.is_null() && device.packets.is_empty());
}

#[test]
fn byte_and_millisecond_positions_extend_the_raw_counter_before_converting() {
    for kind in [TIME_BYTES, TIME_MS] {
        let mut device = device(false);
        device.open().unwrap();
        DRIVER.with(|driver| {
            let mut state = driver.borrow_mut();
            state.kind = kind;
            state.position = u32::MAX - 3;
        });
        let first = if kind == TIME_BYTES {
            1073741823
        } else {
            u64::from(u32::MAX - 3) * 44100 / 1000
        };
        assert_eq!(device.status().unwrap().played_frames, first);
        DRIVER.with(|driver| driver.borrow_mut().position = 8);
        let after = if kind == TIME_BYTES {
            1073741826
        } else {
            ((1u64 << 32) + 8) * 44100 / 1000
        };
        assert_eq!(device.status().unwrap().played_frames, after);
    }
}

#[test]
fn positions_default_changes_and_full_packet_pool_are_checked_without_hardware() {
    let mut device = device(false);
    assert!(device.write(&[0; 4]).is_err());
    device.open().unwrap();
    assert!(device.write(&[0; 3]).is_err());
    assert_eq!(device.write(&[]).unwrap(), 0);
    for _ in 0..SLOTS {
        assert_eq!(device.write(&[0; 4]).unwrap(), 1);
    }
    assert_eq!(device.write(&[0; 4]).unwrap(), 0);
    assert_eq!(device.status().unwrap().writable_frames, 0);
    DRIVER.with(|driver| {
        let mut state = driver.borrow_mut();
        state.kind = TIME_SAMPLES;
        state.position = u32::MAX - 2;
    });
    assert_eq!(
        device.status().unwrap().played_frames,
        u64::from(u32::MAX - 2)
    );
    DRIVER.with(|driver| driver.borrow_mut().position = 5);
    assert_eq!(device.status().unwrap().played_frames, (1u64 << 32) + 5);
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
        (TIME_BYTES, 492, 123),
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
    assert_eq!(device.write(&[0; FRAMES * 4]).unwrap(), FRAMES);
    std::thread::sleep(Duration::from_millis(30));
    assert!(device.status().is_ok());
    device.close();
    assert!(device.handle.is_null() && device.packets.is_empty());
}
