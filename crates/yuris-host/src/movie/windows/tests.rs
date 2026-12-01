use super::*;

#[test]
fn metadata_input_cursors_have_independent_positions() {
    use std::io::{Read, Seek, SeekFrom};
    let source = stream::Source::new(Box::new(Cursor::new(vec![1, 2, 3, 4]))).unwrap();
    let (mut a, mut b) = (source.cursor(), source.cursor());
    let mut byte = [0];
    a.seek(SeekFrom::Start(2)).unwrap();
    a.read_exact(&mut byte).unwrap();
    assert_eq!(byte, [3]);
    b.read_exact(&mut byte).unwrap();
    assert_eq!(byte, [1]);
    a.read_exact(&mut byte).unwrap();
    assert_eq!(byte, [4]);
    b.read_exact(&mut byte).unwrap();
    assert_eq!(byte, [2]);
    assert!(b.seek(SeekFrom::Current(-3)).is_err());
    assert_eq!(b.stream_position().unwrap(), 2);
}

#[test]
fn a_source_reader_error_is_followed_only_by_release() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    #[repr(C)]
    struct Failed {
        _table: *const usize,
        _storage: Box<[usize; 15]>,
        calls: Arc<AtomicUsize>,
    }
    unsafe extern "system" fn release(this: Raw) -> u32 {
        // SAFETY: This is the sole owned reference to the Box allocated below; no mock QueryInterface/AddRef is invoked.
        unsafe {
            drop(Box::from_raw(this.cast::<Failed>()));
        }
        0
    }
    unsafe extern "system" fn select(this: Raw, _: u32, _: i32) -> Hr {
        // SAFETY: The mock COM interface borrows this live Failed allocation for the synchronous call.
        unsafe { &*this.cast::<Failed>() }
            .calls
            .fetch_add(1, Ordering::Relaxed);
        0
    }
    unsafe extern "system" fn read(
        this: Raw,
        _: u32,
        _: u32,
        _: *mut u32,
        flags: *mut u32,
        _: *mut i64,
        sample: *mut Raw,
    ) -> Hr {
        // SAFETY: Reader::sample supplies valid writable flags/sample outputs and holds the mock allocation live.
        unsafe {
            *flags = 1;
            *sample = ptr::null_mut();
            &*this.cast::<Failed>()
        }
        .calls
        .fetch_add(1, Ordering::Relaxed);
        0
    }
    let calls = Arc::new(AtomicUsize::new(0));
    let mut storage = Box::new([0; 15]);
    storage[2] = release as *const () as usize;
    storage[4] = select as *const () as usize;
    storage[9] = read as *const () as usize;
    let object = Box::new(Failed {
        _table: storage.as_ptr(),
        _storage: storage,
        calls: calls.clone(),
    });
    // SAFETY: The mock has a COM first-word vtable and initializes every SDK slot exercised by this test, with exact signatures.
    let reader = unsafe { Com::owned(Box::into_raw(object).cast()) };
    let runtime = Runtime::new().unwrap();
    let source = stream::Source::new(Box::new(Cursor::new(Vec::new()))).unwrap();
    let input = stream::create(source.cursor()).unwrap();
    // SAFETY: MFCreateMFByteStreamOnStream receives a live IStream and an initialized output pointer; the guards own both references.
    let byte_stream = Com::create("MFCreateMFByteStreamOnStream", |out| unsafe {
        (runtime.api.byte_stream)(input.raw(), out)
    })
    .unwrap();
    let mut reader = Reader {
        playback_target: None,
        reader,
        _byte_stream: ByteStream(byte_stream),
        _input: input,
        stream: VIDEO,
        actual_stream: 0,
        source,
        failed: false,
        format_changed: false,
        expected_eos: 1,
        eos_streams: Vec::new(),
        ended: false,
        next_time: MediaTime::default(),
        video: None,
        audio: None,
        _runtime: runtime,
    };
    assert!(reader.probe_movie_end(true, false).is_err());
    assert!(reader.failed);
    // Two selections before reading, then the error. No methods afterward.
    assert_eq!(calls.load(Ordering::Relaxed), 3);
}
use std::io::{Cursor, Read, Seek, SeekFrom};
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

fn layout(width: u32, height: u32, stride: i32) -> VideoLayout {
    VideoLayout {
        format: VideoFormat {
            width,
            height,
            sample_aspect_ratio: Ratio::new(1, 1).unwrap(),
            frame_rate: Ratio::new(30, 1).ok(),
            frame_rate_code: None,
            matrix: ColorMatrix::Bt601,
            range: ColorRange::Limited,
            aperture: None,
        },
        stride,
    }
}

#[test]
fn nv12_handles_padding_negative_stride_and_every_truncated_plane() {
    for pitch in [6, -6] {
        let mut bytes = vec![255; 36];
        for y in 0..4 {
            for x in 0..4 {
                let row = if pitch > 0 { y } else { 3 - y };
                bytes[row * 6 + x] = (y * 4 + x) as u8;
            }
        }
        for y in 0..2 {
            for x in 0..2 {
                let row = if pitch > 0 { y } else { 1 - y };
                bytes[24 + row * 6 + x * 2] = (50 + y * 2 + x) as u8;
                bytes[25 + row * 6 + x * 2] = (80 + y * 2 + x) as u8;
            }
        }
        let y_offset = if pitch > 0 { 0 } else { 18 };
        let frame = nv12_frame(
            &bytes,
            &layout(4, 4, pitch),
            y_offset,
            pitch,
            FrameTiming::default(),
        )
        .unwrap();
        assert_eq!(frame.y, (0..16).collect::<Vec<u8>>());
        assert_eq!(frame.cb, [50, 51, 52, 53]);
        assert_eq!(frame.cr, [80, 81, 82, 83]);
        for length in 0..34 {
            assert!(
                nv12_frame(
                    &bytes[..length],
                    &layout(4, 4, pitch),
                    y_offset,
                    pitch,
                    FrameTiming::default()
                )
                .is_err()
            );
        }
        assert!(
            nv12_frame(
                &bytes[..34],
                &layout(4, 4, pitch),
                y_offset,
                pitch,
                FrameTiming::default()
            )
            .is_ok()
        );
    }
    assert!(nv12_frame(&[0; 24], &layout(4, 4, 3), 0, 3, FrameTiming::default()).is_err());
}

#[test]
fn fractional_aperture_is_preserved_and_checked_against_the_surface() {
    let mut bytes = [0; 16];
    bytes[..2].copy_from_slice(&32768_u16.to_le_bytes()); // x = 1.5
    bytes[2..4].copy_from_slice(&1_i16.to_le_bytes());
    bytes[8..12].copy_from_slice(&10_i32.to_le_bytes());
    bytes[12..].copy_from_slice(&8_i32.to_le_bytes());
    let aperture = parse_aperture(&bytes, 12, 8).unwrap();
    assert_eq!(aperture.x_16, 98304);
    assert_eq!(aperture.width, 10);
    assert!(parse_aperture(&bytes, 11, 8).is_err());
    bytes[2..4].copy_from_slice(&(-1_i16).to_le_bytes());
    assert!(parse_aperture(&bytes, 12, 8).is_err());
    bytes[2..4].copy_from_slice(&0_i16.to_le_bytes());
    bytes[12..].copy_from_slice(&0_i32.to_le_bytes());
    assert!(parse_aperture(&bytes, 12, 8).is_err());
}

#[test]
fn allocation_limit_is_checked_before_any_surface_allocation() {
    assert!(frame_bytes(4096, 5418).is_ok());
    assert!(frame_bytes(4096, 5419).is_err());
    for (w, h) in [
        (0, 1),
        (1, 0),
        (u32::MAX, 1),
        (1, u32::MAX),
        (u32::MAX, u32::MAX),
    ] {
        assert!(frame_bytes(w, h).is_err());
    }
}

#[test]
fn media_type_refresh_preserves_format_and_color_changes() {
    let runtime = Runtime::new().unwrap();
    // SAFETY: Runtime keeps MF initialized and its DLL loaded; MFCreateMediaType writes an owned interface to valid output.
    let media = Com::create("MFCreateMediaType", |out| unsafe {
        (runtime.api.media_type)(out)
    })
    .unwrap();
    media.set_guid(&MF_MT_SUBTYPE, &NV12).unwrap();
    type Set = unsafe extern "system" fn(Raw, *const GUID, u64) -> Hr;
    let set = |key: &GUID, a: u32, b: u32| {
        check(
            // SAFETY: IMFAttributes::SetUINT64 slot 22 borrows this live test media type and key with the exact SDK signature.
            unsafe { media.slot::<Set>(22)(media.raw(), key, (u64::from(a) << 32) | u64::from(b)) },
            "SetUINT64",
        )
        .unwrap();
    };
    set(&MF_MT_FRAME_SIZE, 16, 16);
    set(&MF_MT_FRAME_RATE, 30000, 1001);
    set(&MF_MT_PIXEL_ASPECT_RATIO, 4, 3);
    media.set_u32(&MF_MT_YUV_MATRIX, 1).unwrap();
    media.set_u32(&MF_MT_VIDEO_NOMINAL_RANGE, 1).unwrap();
    let first = VideoLayout::parse(&media).unwrap();
    assert_eq!(first.format.matrix, ColorMatrix::Bt709);
    assert_eq!(first.format.range, ColorRange::Full);
    assert_eq!(first.format.frame_rate, Ratio::new(30000, 1001).ok());
    assert_eq!(first.format.sample_aspect_ratio, Ratio::new(4, 3).unwrap());
    set(&MF_MT_FRAME_RATE, 0, 0);
    set(&MF_MT_PIXEL_ASPECT_RATIO, 0, 0);
    media.set_u32(&MF_MT_YUV_MATRIX, 0).unwrap();
    media.set_u32(&MF_MT_VIDEO_NOMINAL_RANGE, 0).unwrap();
    let unknown = VideoLayout::parse(&media).unwrap();
    assert_eq!(unknown.format.frame_rate, None);
    assert_eq!(
        unknown.format.sample_aspect_ratio,
        Ratio::new(1, 1).unwrap()
    );
    assert_eq!(unknown.format.matrix, ColorMatrix::Bt601);
    assert_eq!(unknown.format.range, ColorRange::Limited);
    set(&MF_MT_FRAME_SIZE, 32, 48);
    set(&MF_MT_FRAME_RATE, 25, 1);
    media.set_u32(&MF_MT_YUV_MATRIX, 77).unwrap();
    media.set_u32(&MF_MT_VIDEO_NOMINAL_RANGE, 88).unwrap();
    let changed = VideoLayout::parse(&media).unwrap();
    assert_eq!((changed.format.width, changed.format.height), (32, 48));
    assert_eq!(changed.format.matrix, ColorMatrix::Other(77));
    assert_eq!(changed.format.range, ColorRange::Other(88));
    set(&MF_MT_FRAME_SIZE, 0, 16);
    assert!(VideoLayout::parse(&media).is_err());
}

struct Counted {
    cursor: Cursor<Vec<u8>>,
    drops: Arc<AtomicUsize>,
}
impl Read for Counted {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        let n = out.len().min(1);
        self.cursor.read(&mut out[..n])
    }
}
impl Seek for Counted {
    fn seek(&mut self, at: SeekFrom) -> io::Result<u64> {
        self.cursor.seek(at)
    }
}
impl Drop for Counted {
    fn drop(&mut self) {
        self.drops.fetch_add(1, Ordering::SeqCst);
    }
}

#[test]
fn stream_fills_short_reads_seeks_and_releases_every_reference() {
    let drops = Arc::new(AtomicUsize::new(0));
    let stream = stream::create(Box::new(Counted {
        cursor: Cursor::new(vec![1, 2, 3]),
        drops: drops.clone(),
    }))
    .unwrap();
    let cloned = stream
        .query(&guid(0x0000000c00000000c000000000000046))
        .unwrap();
    type ReadCall = unsafe extern "system" fn(Raw, *mut c_void, u32, *mut u32) -> Hr;
    type SeekCall = unsafe extern "system" fn(Raw, i64, u32, *mut u64) -> Hr;
    let mut output = [0_u8; 4];
    let mut read = 999;
    assert_eq!(
        // SAFETY: ISequentialStream::Read slot 3 receives a writable three-byte test buffer and a valid count output.
        unsafe {
            stream.slot::<ReadCall>(3)(stream.raw(), output.as_mut_ptr().cast(), 4, &mut read)
        },
        1
    );
    assert_eq!(read, 3);
    assert_eq!(output, [1, 2, 3, 0]);
    assert_eq!(
        // SAFETY: IStream::Seek slot 5 receives a live test stream and the SDK end-relative origin; the optional output is null.
        unsafe { stream.slot::<SeekCall>(5)(stream.raw(), -2, 2, ptr::null_mut()) },
        0
    );
    assert_eq!(
        // SAFETY: ISequentialStream::Read slot 3 receives valid test buffer and count output storage for the requested length.
        unsafe {
            stream.slot::<ReadCall>(3)(stream.raw(), output.as_mut_ptr().cast(), 2, &mut read)
        },
        0
    );
    assert_eq!(read, 2);
    assert_eq!(&output[..2], &[2, 3]);
    for (offset, origin, expected) in [
        (-2, 1, Some(1)),
        (1, 1, Some(2)),
        (0, 0, Some(0)),
        (-1, 0, None),
    ] {
        let mut position = 999;
        // SAFETY: IStream::Seek slot 5 receives a live test stream, an SDK origin and writable position output storage.
        let hr = unsafe { stream.slot::<SeekCall>(5)(stream.raw(), offset, origin, &mut position) };
        assert_eq!((hr >= 0).then_some(position), expected);
    }
    type StatCall =
        unsafe extern "system" fn(Raw, *mut windows_sys::Win32::System::Com::STATSTG, u32) -> Hr;
    let mut stat = windows_sys::Win32::System::Com::STATSTG::default();
    // SAFETY: IStream::Stat slot 12 receives a live test stream and writable STATSTG output storage.
    assert_eq!(
        unsafe { stream.slot::<StatCall>(12)(stream.raw(), &mut stat, 1) },
        0
    );
    assert_eq!((stat.r#type, stat.cbSize), (2, 3));
    assert!(stream.query(&guid(1)).is_err());
    drop(stream);
    assert_eq!(drops.load(Ordering::SeqCst), 0);
    drop(cloned);
    assert_eq!(drops.load(Ordering::SeqCst), 1);
}

#[test]
fn failed_source_creation_releases_both_readers_and_system_startup() {
    let drops = Arc::new(AtomicUsize::new(0));
    let reader = || {
        Box::new(Counted {
            cursor: Cursor::new(vec![0; 64]),
            drops: drops.clone(),
        }) as Input
    };
    assert!(AsfMovie::open(reader(), reader(), false, &Diagnostics::default(), None).is_err());
    for _ in 0..100 {
        if drops.load(Ordering::SeqCst) == 2 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!(drops.load(Ordering::SeqCst), 2);
    assert_eq!(
        check(0xc00d5212_u32 as i32, "codec").unwrap_err().kind(),
        io::ErrorKind::Unsupported
    );
}

#[test]
fn the_aperture_comes_from_the_first_attribute_that_applies() {
    let runtime = Runtime::new().unwrap();
    // SAFETY: Runtime keeps MF initialized and its DLL loaded; MFCreateMediaType writes an owned interface to valid output.
    let media = Com::create("MFCreateMediaType", |out| unsafe {
        (runtime.api.media_type)(out)
    })
    .unwrap();
    media.set_guid(&MF_MT_SUBTYPE, &NV12).unwrap();
    type Set = unsafe extern "system" fn(Raw, *const GUID, u64) -> Hr;
    check(
        // SAFETY: IMFAttributes::SetUINT64 slot 22 borrows this live test media type and key with the exact SDK signature.
        unsafe { media.slot::<Set>(22)(media.raw(), &MF_MT_FRAME_SIZE, (64 << 32) | 64) },
        "SetUINT64",
    )
    .unwrap();
    let blob = |key: &GUID, bytes: &[u8]| {
        type Blob = unsafe extern "system" fn(Raw, *const GUID, *const u8, u32) -> Hr;
        check(
            // SAFETY: IMFAttributes::SetBlob slot 26 borrows this live test media type, key and bytes for the call.
            unsafe { media.slot::<Blob>(26)(media.raw(), key, bytes.as_ptr(), bytes.len() as u32) },
            "SetBlob",
        )
        .unwrap();
    };
    let width = || {
        let layout = VideoLayout::parse(&media).unwrap();
        layout.format.aperture.map(|aperture| aperture.width)
    };
    let area = |width: i32| {
        let mut bytes = [0; 16];
        bytes[8..12].copy_from_slice(&width.to_le_bytes());
        bytes[12..].copy_from_slice(&1_i32.to_le_bytes());
        bytes
    };
    assert_eq!(width(), None);
    blob(&MF_MT_PAN_SCAN_APERTURE, &area(1));
    assert_eq!(width(), None);
    blob(&MF_MT_GEOMETRIC_APERTURE, &area(2));
    assert_eq!(width(), Some(2));
    blob(&MF_MT_MINIMUM_DISPLAY_APERTURE, &area(3));
    assert_eq!(width(), Some(3));
    media.set_u32(&MF_MT_PAN_SCAN_ENABLED, 1).unwrap();
    assert_eq!(width(), Some(1));
    media.set_u32(&MF_MT_PAN_SCAN_ENABLED, 0).unwrap();
    assert_eq!(width(), Some(3));
    blob(&MF_MT_MINIMUM_DISPLAY_APERTURE, &area(65));
    assert!(VideoLayout::parse(&media).is_err());
    blob(&MF_MT_MINIMUM_DISPLAY_APERTURE, &area(3)[..12]);
    assert!(VideoLayout::parse(&media).is_err());
}
