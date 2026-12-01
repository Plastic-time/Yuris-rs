use std::io::Cursor;
use yuris_host::movie::{MediaTime, MovieDecoder, TimestampOrigin, bt601_limited_rgb};

fn packet(id: u8, data: &[u8], pts: u64) -> Vec<u8> {
    let mut bytes = vec![0, 0, 1, id];
    bytes.extend(((data.len() + 5) as u16).to_be_bytes());
    bytes.extend([
        0x21 | ((pts >> 29) as u8 & 14),
        (pts >> 22) as u8,
        ((pts >> 14) as u8 & 254) | 1,
        (pts >> 7) as u8,
        ((pts as u8 & 127) << 1) | 1,
    ]);
    bytes.extend(data);
    bytes
}

fn audio() -> Vec<u8> {
    let mut bytes = vec![0; 384];
    bytes[..4].copy_from_slice(&0xfffd_8400_u32.to_be_bytes());
    bytes
}

fn video() -> Vec<u8> {
    let mut bytes = vec![0, 0, 1, 0xb3, 1, 0, 0x10, 0x13, 0xff, 0xff, 0xe0, 0xa0];
    bytes.extend([0, 0, 1, 0]);
    let mut bits = Vec::new();
    let mut put = |value: u32, count: usize| {
        for i in (0..count).rev() {
            bits.push(((value >> i) & 1) as u8);
        }
    };
    put(0, 10);
    put(4, 3);
    put(65535, 16);
    put(0, 1);
    for part in bits.chunks(8) {
        bytes.push(part.iter().fold(0, |n, &bit| n * 2 + bit) << (8 - part.len()));
    }
    bytes.extend([0, 0, 1, 1]);
    let mut slice = vec![0, 1, 0, 0, 0, 0, 1]; // quantizer 8, no extra, address 1
    slice.push(1); // intra macroblock
    for _ in 0..4 {
        slice.extend([1, 0, 0]);
    }
    for _ in 0..2 {
        slice.extend([0, 0]);
    }
    slice.push(1); // D-picture end of macroblock
    for part in slice.chunks(8) {
        bytes.push(part.iter().fold(0, |n, &bit| n * 2 + bit) << (8 - part.len()));
    }
    bytes.extend([0, 0, 1, 0xb7]);
    bytes
}

#[test]
fn metadata_has_both_formats_and_preserves_different_stream_starts() {
    let mut source = packet(0xe3, &video(), 9000);
    let mut sound = audio();
    sound.extend(audio());
    source.extend(packet(0xc2, &sound, 18000));
    let mut movie =
        MovieDecoder::open_with_duration(Cursor::new(source.clone()), Cursor::new(source)).unwrap();
    let metadata = movie.metadata();
    let format = metadata.video.as_ref().unwrap();
    assert_eq!((format.width, format.height), (16, 16));
    assert_eq!(format.sample_aspect_ratio.numerator(), 1);
    assert_eq!(format.frame_rate.unwrap().numerator(), 25);
    assert_eq!(metadata.audio.as_ref().unwrap().sample_rate, 48000);
    assert_eq!(metadata.start, MediaTime::new(1, 10).unwrap());
    assert_eq!(metadata.duration, Some(MediaTime::new(148, 1000).unwrap()));
    assert_eq!(
        movie.next_audio().unwrap().unwrap().timing.pts,
        MediaTime::new(1, 5).unwrap()
    );
    let frame = movie.next_video().unwrap().unwrap();
    assert!(!frame.damaged);
    assert_eq!(frame.timing.pts, MediaTime::new(1, 10).unwrap());
    assert_eq!(frame.timing.origin, TimestampOrigin::File);
    assert!(movie.next_video().unwrap().is_none());
    movie.rewind().unwrap();
    assert_eq!(movie.next_audio().unwrap().unwrap().offset, 0);
    assert_eq!(movie.next_video().unwrap().unwrap().offset, 12);
}

#[test]
fn metadata_and_end_are_defined_for_single_stream_movies() {
    for (id, data) in [(0xc0, audio()), (0xe0, video())] {
        let bytes = packet(id, &data, 0);
        let mut movie =
            MovieDecoder::open_with_duration(Cursor::new(bytes.clone()), Cursor::new(bytes))
                .unwrap();
        assert_eq!(movie.metadata().video.is_some(), id == 0xe0);
        assert_eq!(movie.metadata().audio.is_some(), id == 0xc0);
        if id == 0xc0 {
            assert!(movie.next_video().unwrap().is_none());
        } else {
            assert!(movie.next_audio().unwrap().is_none());
        }
        assert!(movie.metadata().duration.is_some());
    }
}

#[test]
fn unrecognized_or_empty_sources_are_explicit_open_failures() {
    let mut bad_asf = vec![0; 32];
    bad_asf[..16].copy_from_slice(&[
        0x30, 0x26, 0xb2, 0x75, 0x8e, 0x66, 0xcf, 0x11, 0xa6, 0xd9, 0, 0xaa, 0, 0x62, 0xce, 0x6c,
    ]);
    for bytes in [vec![], vec![0; 1024], vec![0, 0, 1, 0xba, 0x44], bad_asf] {
        assert!(MovieDecoder::open(Cursor::new(bytes.clone()), Cursor::new(bytes)).is_err());
    }
}

#[test]
fn limited_range_conversion_rounds_and_saturates_at_the_shared_boundary() {
    assert_eq!(bt601_limited_rgb(16, 128, 128), [0, 0, 0]);
    assert_eq!(bt601_limited_rgb(235, 128, 128), [255, 255, 255]);
    assert_eq!(bt601_limited_rgb(81, 90, 240), [255, 0, 0]);
    assert_eq!(bt601_limited_rgb(0, 0, 0), [0, 135, 0]);
    assert_eq!(bt601_limited_rgb(255, 255, 255), [255, 125, 255]);
}

#[test]
fn only_the_first_audio_stream_reaches_the_audio_decoder() {
    let mut source = packet(0xe0, &video(), 0);
    source.extend(packet(0xc1, &audio(), 0));
    source.extend(packet(0xc2, &audio().repeat(50), 0));
    let mut movie =
        MovieDecoder::open_with_duration(Cursor::new(source.clone()), Cursor::new(source)).unwrap();
    assert_eq!(
        movie.metadata().duration,
        Some(MediaTime::new(40, 1000).unwrap())
    );
    assert!(movie.next_audio().unwrap().is_some());
    assert!(movie.next_audio().unwrap().is_none());
}

#[test]
fn an_unsupported_audio_format_does_not_hide_usable_video() {
    let mut source = packet(0xe0, &video(), 0);
    // MPEG-2 low sampling rate, Layer II.
    source.extend(packet(0xc0, &0xfff5_8400_u32.to_be_bytes(), 0));
    let mut movie =
        MovieDecoder::open_with_duration(Cursor::new(source.clone()), Cursor::new(source)).unwrap();
    assert!(movie.metadata().audio.is_none());
    assert!(movie.diagnostics().audio_failure.is_some());
    assert!(movie.next_video().unwrap().is_some());
}

#[test]
fn scanning_the_duration_restarts_both_streams() {
    let mut source = packet(0xe0, &video(), 0);
    source.extend(packet(0xc0, &audio().repeat(2), 0));
    let mut movie = MovieDecoder::open(Cursor::new(source.clone()), Cursor::new(source)).unwrap();
    for _ in 0..2 {
        assert!(movie.next_video().unwrap().is_some());
        assert!(movie.next_audio().unwrap().is_some());
        movie.scan_duration().unwrap();
        assert_eq!(
            movie.metadata().duration,
            Some(MediaTime::new(48, 1000).unwrap())
        );
    }
    assert_eq!(movie.next_video().unwrap().unwrap().offset, 12);
    assert_eq!(movie.next_audio().unwrap().unwrap().offset, 0);
}

#[test]
fn a_track_found_after_opening_can_move_the_start_earlier() {
    let late = |first: Vec<u8>, second: Vec<u8>| {
        let mut source = first;
        for _ in 0..32 {
            source.extend([0, 0, 1, 0xbe, 0xff, 0xff]);
            source.extend([0x55; 65535]);
        }
        source.extend(second);
        source.extend([0, 0, 1, 0xb9]);
        MovieDecoder::open(Cursor::new(source.clone()), Cursor::new(source)).unwrap()
    };
    let mut movie = late(
        packet(0xc0, &audio().repeat(2), 18000),
        packet(0xe0, &video(), 9000),
    );
    assert_eq!(movie.metadata().start, MediaTime::new(1, 5).unwrap());
    assert!(movie.next_video().unwrap().is_some());
    assert_eq!(movie.metadata().start, MediaTime::new(1, 10).unwrap());
    let mut movie = late(
        packet(0xe0, &video(), 18000),
        packet(0xc0, &audio().repeat(2), 9000),
    );
    assert!(movie.next_audio().unwrap().is_some());
    assert_eq!(movie.metadata().start, MediaTime::new(1, 10).unwrap());
}
