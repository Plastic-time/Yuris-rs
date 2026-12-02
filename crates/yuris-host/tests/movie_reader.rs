use std::io::Cursor;
use yuris_host::movie::{
    MediaTime, MovieDecoder, PlaybackStorage, TimestampOrigin, bt601_limited_rgb,
};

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
fn a_new_size_in_the_middle_is_bounded_for_playback() {
    let mut large = video();
    // The smallest square that needs more than playback may hold.
    let size = (1..)
        .map(|n| n * 16)
        .find(|&n| PlaybackStorage::new((n, n)).is_err());
    let size = size.unwrap();
    large[4..7].copy_from_slice(&(size << 12 | size).to_be_bytes()[1..]);
    let source = [packet(0xe0, &video(), 0), packet(0xe0, &large, 3600)].concat();
    let input = || Cursor::new(source.clone());
    let sizes = |mut movie: MovieDecoder| {
        let mut sizes = Vec::new();
        loop {
            match movie.next_video() {
                Ok(Some(frame)) => sizes.push(frame.width),
                Ok(None) => break,
                Err(_) => {
                    sizes.push(0);
                    break;
                }
            }
        }
        sizes
    };
    assert_eq!(
        sizes(MovieDecoder::open(input(), input()).unwrap()),
        [16, size]
    );
    let bounded = MovieDecoder::open_for_playback(input(), input()).unwrap();
    assert_eq!(sizes(bounded).last(), Some(&0));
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
    // Without a time stamp it begins with the track found while opening.
    let begin = MediaTime::new(1, 5).unwrap();
    let audio = audio().repeat(2);
    let mut movie = late(packet(0xc0, &audio, 18000), untimed(0xe0, &video()));
    assert_eq!(movie.next_video().unwrap().unwrap().timing.pts, begin);
    let mut movie = late(packet(0xe0, &video(), 18000), untimed(0xc0, &audio));
    assert_eq!(movie.next_audio().unwrap().unwrap().timing.pts, begin);
}

fn pack() -> [u8; 12] {
    [0, 0, 1, 0xba, 0x21, 0, 1, 0, 1, 0x80, 0, 1]
}

fn system(audio: u8, video: u8) -> Vec<u8> {
    let mut bytes = vec![
        0,
        0,
        1,
        0xbb,
        0,
        9,
        0x80,
        0,
        1,
        audio << 2,
        0x20 | video,
        0xff,
    ];
    bytes.extend(if audio != 0 {
        [0xc0, 0xc0, 32]
    } else {
        [0xe0, 0xe0, 46]
    });
    bytes
}

#[test]
fn streams_listed_in_separate_system_headers_are_all_found() {
    // Video CD files start with one sector for each stream.
    let part = |id: u8| match id {
        0xc0 => [system(1, 0), packet(id, &audio().repeat(2), 0)].concat(),
        _ => [system(0, 1), packet(id, &video(), 0)].concat(),
    };
    for order in [[0xc0, 0xe0], [0xe0, 0xc0]] {
        let mut bytes = Vec::new();
        for id in order {
            bytes.extend(pack());
            bytes.extend(part(id));
        }
        bytes.extend([0, 0, 1, 0xb9]);
        for full in [false, true] {
            let source = || Cursor::new(bytes.clone());
            let mut movie = if full {
                MovieDecoder::open_with_duration(source(), source())
            } else {
                MovieDecoder::open(source(), source())
            }
            .unwrap();
            assert!(movie.next_video().unwrap().is_some(), "{order:x?} {full}");
            for _ in 0..2 {
                assert!(movie.next_audio().unwrap().is_some(), "{order:x?} {full}");
            }
            assert!(movie.metadata().video.is_some() && movie.metadata().audio.is_some());
        }
    }
}

#[test]
fn damage_after_the_first_picture_does_not_fail_opening() {
    let mut whole = pack().to_vec();
    whole.extend(system(1, 1));
    whole.extend(packet(0xe0, &video(), 0));
    whole.extend(packet(0xc0, &audio().repeat(2), 0));
    let mut bad_pack = pack();
    bad_pack[4] ^= 0x40;
    for tail in [
        vec![0, 0, 1, 0xbb, 0, 5, 1],
        vec![0, 0, 1, 0xbb, 0, 12, 0x80],
        bad_pack.to_vec(),
        packet(0xe0, &[0, 0, 1, 0xb5, 0x14], 3600),
    ] {
        let bytes = [whole.clone(), tail].concat();
        let mut movie =
            MovieDecoder::open_with_duration(Cursor::new(bytes.clone()), Cursor::new(bytes))
                .unwrap();
        assert!(movie.metadata().duration.is_some());
        assert!(movie.next_video().unwrap().is_some());
        assert!(movie.next_audio().unwrap().is_some());
    }
}

#[test]
fn a_stray_extension_before_any_sequence_is_not_mpeg2() {
    let data = [vec![0, 0, 1, 0xb5, 0x14, 0, 0, 0], video()].concat();
    let bytes = packet(0xe0, &data, 0);
    let mut movie =
        MovieDecoder::open_with_duration(Cursor::new(bytes.clone()), Cursor::new(bytes)).unwrap();
    assert!(movie.next_video().unwrap().is_some());
    // After the sequence header it is the sequence extension of MPEG-2.
    let mut data = video();
    data.splice(12..12, [0, 0, 1, 0xb5, 0x14, 0, 0, 0]);
    let bytes = packet(0xe0, &data, 0);
    let error = MovieDecoder::open_with_duration(Cursor::new(bytes.clone()), Cursor::new(bytes))
        .err()
        .unwrap();
    assert_eq!(error.kind(), std::io::ErrorKind::Unsupported);
}

#[test]
fn every_pixel_aspect_and_frame_rate_code_has_its_standard_value() {
    // ISO/IEC 11172-2, 2.4.3.2: sample height divided by width, times 10000.
    let aspects = [
        10000, 6735, 7031, 7615, 8055, 8437, 8935, 9157, 9815, 10255, 10695, 10950, 11575, 12015,
    ];
    let rates = [
        (24000, 1001),
        (24, 1),
        (25, 1),
        (30000, 1001),
        (30, 1),
        (50, 1),
        (60000, 1001),
        (60, 1),
    ];
    for (a, aspect) in aspects.into_iter().enumerate() {
        for (r, (numerator, denominator)) in rates.into_iter().enumerate() {
            let mut data = video();
            data[7] = ((a as u8 + 1) << 4) | (r as u8 + 1);
            let bytes = packet(0xe0, &data, 0);
            let movie = MovieDecoder::open(Cursor::new(bytes.clone()), Cursor::new(bytes)).unwrap();
            let format = movie.metadata().video.clone().unwrap();
            assert_eq!(
                format.sample_aspect_ratio,
                yuris_host::movie::Ratio::new(10000, aspect).unwrap()
            );
            assert_eq!(
                format.frame_rate,
                yuris_host::movie::Ratio::new(numerator, denominator).ok()
            );
        }
    }
}

#[test]
fn opening_waits_for_every_stream_the_system_headers_list() {
    for headers in [
        [system(1, 0), system(0, 1)].concat(),
        [system(0, 1), system(1, 0)].concat(),
    ] {
        let mut bytes = pack().to_vec();
        bytes.extend(headers);
        bytes.extend(packet(0xe0, &video(), 0));
        bytes.extend(packet(0xc0, &audio().repeat(2), 0));
        let movie = MovieDecoder::open(Cursor::new(bytes.clone()), Cursor::new(bytes)).unwrap();
        assert!(movie.metadata().video.is_some());
        assert!(movie.metadata().audio.is_some());
        assert_eq!(movie.pending_streams(), [false, false]);
    }
}

fn open(source: &[u8]) -> [MovieDecoder; 2] {
    let input = || Cursor::new(source.to_vec());
    [
        MovieDecoder::open(input(), input()).unwrap(),
        MovieDecoder::open_with_duration(input(), input()).unwrap(),
    ]
}

/// Elapsed times of both streams in 1/90,000 second.
fn elapsed(movie: &mut MovieDecoder) -> [Vec<i64>; 2] {
    let start = movie.metadata().start;
    let ticks = |time: MediaTime| {
        let time = time.checked_sub(start).unwrap();
        time.ticks() * 90_000 / time.rate() as i64
    };
    let mut result = [Vec::new(), Vec::new()];
    while let Some(frame) = movie.next_video().unwrap() {
        result[0].push(ticks(frame.timing.pts));
    }
    while let Some(block) = movie.next_audio().unwrap() {
        result[1].push(ticks(block.timing.pts));
    }
    result
}

fn untimed(id: u8, data: &[u8]) -> Vec<u8> {
    let mut bytes = vec![0, 0, 1, id];
    bytes.extend(((data.len() + 1) as u16).to_be_bytes());
    bytes.push(15);
    bytes.extend(data);
    bytes
}

#[test]
fn units_before_the_first_time_stamp_lead_up_to_it() {
    // Pictures last 3600 ticks and audio frames 2160.
    let source = [
        untimed(0xe0, &video()),
        untimed(0xc0, &audio()),
        untimed(0xe0, &video()),
        untimed(0xc0, &audio()),
        packet(0xe0, &video(), 107_200),
        packet(0xc0, &audio().repeat(2), 106_000),
    ]
    .concat();
    for mut movie in open(&source) {
        let known = movie.metadata().duration.is_some();
        for _ in 0..2 {
            assert_eq!(
                movie.metadata().start,
                MediaTime::new(100_000, 90_000).unwrap()
            );
            assert_eq!(
                elapsed(&mut movie),
                [vec![0, 3600, 7200], vec![1680, 3840, 6000, 8160]]
            );
            movie.rewind().unwrap();
        }
        if !known {
            movie.scan_duration().unwrap();
        }
        assert_eq!(
            movie.metadata().duration,
            Some(MediaTime::new(10_800, 90_000).unwrap())
        );
        assert_eq!(elapsed(&mut movie)[0], [0, 3600, 7200]);
    }
}

#[test]
fn a_stream_without_time_stamps_begins_with_the_other_one() {
    for timed in [0, 1] {
        let source = [
            if timed == 0 {
                packet(0xe0, &video(), 90_000)
            } else {
                untimed(0xe0, &video())
            },
            if timed == 1 {
                packet(0xc0, &audio().repeat(2), 90_000)
            } else {
                untimed(0xc0, &audio().repeat(2))
            },
            untimed(0xe0, &video()),
        ]
        .concat();
        for mut movie in open(&source) {
            assert_eq!(movie.metadata().start, MediaTime::new(1, 1).unwrap());
            assert_eq!(elapsed(&mut movie), [vec![0, 3600], vec![0, 2160]]);
            movie.rewind().unwrap();
            assert_eq!(elapsed(&mut movie), [vec![0, 3600], vec![0, 2160]]);
        }
    }
    let source = [untimed(0xe0, &video()), untimed(0xc0, &audio())].concat();
    for mut movie in open(&source) {
        assert_eq!(movie.metadata().start, MediaTime::default());
        assert_eq!(elapsed(&mut movie), [vec![0], vec![0]]);
    }
}

#[test]
fn the_search_for_the_first_time_stamp_is_bounded() {
    for (pictures, start) in [(63, 100_000 - 63 * 3600), (64, 0)] {
        let mut source = untimed(0xe0, &video()).repeat(pictures);
        source.extend(packet(0xe0, &video(), 100_000));
        let [fast, full] = open(&source);
        let full_start = 100_000 - pictures as i64 * 3600;
        assert_eq!(
            full.metadata().start,
            MediaTime::new(full_start, 90_000).unwrap()
        );
        assert_eq!(
            fast.metadata().start,
            MediaTime::new(start, 90_000).unwrap()
        );
    }
}

#[test]
fn a_damaged_first_stream_id_does_not_hide_the_stream() {
    let streams = |first_video, first_audio, packets| {
        let mut source = packet(first_video, &video(), 0);
        source.extend(packet(first_audio, &audio(), 0));
        for index in 1..packets {
            source.extend(packet(0xe0, &video(), index * 3600));
            source.extend(packet(0xc0, &audio(), index * 2160));
        }
        source
    };
    for (ids, counts) in [
        ([0xe0, 0xc0], [9, 9]),
        ([0xe4, 0xc0], [8, 9]),
        ([0xe0, 0xc8], [9, 8]),
        ([0xe1, 0xd0], [8, 8]),
    ] {
        for mut movie in open(&streams(ids[0], ids[1], 9)) {
            for _ in 0..2 {
                assert_eq!(elapsed(&mut movie).map(|t| t.len()), counts, "{ids:x?}");
                movie.rewind().unwrap();
            }
            movie.scan_duration().unwrap();
            // Without its first packet the stream starts later.
            let first = match (ids[0] == 0xe0, ids[1] == 0xc0) {
                (true, _) | (_, true) => 0,
                _ => 24,
            };
            assert_eq!(
                movie.metadata().duration,
                Some(MediaTime::new(9 * 40 - first, 1000).unwrap())
            );
            assert_eq!(elapsed(&mut movie).map(|t| t.len()), counts, "{ids:x?}");
        }
    }
    // Too little to tell, and two streams that both go on.
    for mut movie in open(&streams(0xe1, 0xc1, 8)) {
        assert_eq!(elapsed(&mut movie).map(|t| t.len()), [1, 1]);
    }
    let mut source = streams(0xe1, 0xc1, 2);
    source.extend(packet(0xe1, &video(), 3600));
    source.extend(packet(0xc1, &audio(), 2160));
    source.extend(streams(0xe0, 0xc0, 20));
    for mut movie in open(&source) {
        assert_eq!(elapsed(&mut movie).map(|t| t.len()), [2, 2]);
    }
}

#[test]
fn an_issue_counts_once_however_often_it_is_read() {
    let mut source = packet(0xe0, &video(), 0);
    source.extend([0, 0, 1, 0xb0]);
    source.extend(packet(0xe0, &video(), 3600));
    source.extend(packet(0xc0, &audio().repeat(2), 0));
    for mut movie in open(&source) {
        for _ in 0..3 {
            while movie.next_video().unwrap().is_some() {}
            while movie.next_audio().unwrap().is_some() {}
            movie.scan_duration().unwrap();
            assert_eq!(movie.diagnostics().total, 1);
            assert_eq!(movie.diagnostics().issues.len(), 1);
        }
    }
}

#[test]
fn the_number_of_issues_is_bounded() {
    let mut source = packet(0xe0, &video(), 0);
    for _ in 0..5000 {
        source.extend([0, 0, 1, 0xb0]);
    }
    source.extend(packet(0xe0, &video(), 3600));
    let [_, movie] = open(&source);
    assert_eq!(movie.diagnostics().total, 4096);
    assert_eq!(movie.diagnostics().issues.len(), 64);
}

#[test]
fn the_movie_starts_with_the_earliest_picture_in_any_order() {
    let source = [
        packet(0xe0, &video(), 10_800),
        packet(0xe0, &video(), 3_600),
        packet(0xe0, &video(), 7_200),
    ]
    .concat();
    let [_, full] = open(&source);
    assert_eq!(
        full.metadata().start,
        MediaTime::new(3_600, 90_000).unwrap()
    );
    assert_eq!(
        full.metadata().duration,
        Some(MediaTime::new(12, 100).unwrap())
    );
}

/// `video()` as an I picture at a place in its group, in display order.
fn picture(temporal: u8) -> Vec<u8> {
    let mut bytes = video();
    bytes[17] |= temporal << 6;
    bytes[16] = temporal >> 2;
    bytes
}

#[test]
fn a_movie_without_time_stamps_begins_at_its_first_picture() {
    let source = untimed(0xe0, &picture(2));
    for mut movie in open(&source) {
        let start = movie.metadata().start;
        assert_eq!(start, MediaTime::new(2 * 3600, 90_000).unwrap());
        assert_eq!(elapsed(&mut movie)[0], [0]);
        movie.scan_duration().unwrap();
        assert_eq!(
            movie.metadata().duration,
            Some(MediaTime::new(3600, 90_000).unwrap())
        );
        assert_eq!(elapsed(&mut movie)[0], [0]);
    }
}

#[test]
fn measuring_the_duration_also_finds_late_time_stamps() {
    let mut source = untimed(0xe0, &video()).repeat(64);
    source.extend(packet(0xe0, &video(), 100_000));
    let [mut fast, _] = open(&source);
    fast.scan_duration().unwrap();
    let times: Vec<_> = (0..65).map(|index| index * 3600).collect();
    assert_eq!(elapsed(&mut fast)[0], times);
}

#[test]
fn a_picture_shown_after_the_first_time_stamp_is_the_end() {
    // The header and the first slice code of a B picture, the first one shown.
    let b = [0, 0, 1, 0, 0, 0x1f, 0xff, 0xf8, 0x88, 0, 0, 1, 1, 0x40];
    let first = picture(2);
    let mut source = untimed(0xe0, &first[..first.len() - 4]);
    source.extend(packet(0xe0, &b, 90_000));
    let [_, movie] = open(&source);
    assert_eq!(movie.metadata().start, MediaTime::new(1, 1).unwrap());
    assert_eq!(
        movie.metadata().duration,
        Some(MediaTime::new(3 * 3600, 90_000).unwrap())
    );
}

#[test]
fn a_stream_that_goes_on_late_is_not_the_damaged_one() {
    for (filler, count) in [(0, 8), (20, 1)] {
        let mut source = packet(0xe1, &video(), 0);
        for index in 1..8 {
            source.extend(packet(0xe0, &video(), index * 3600));
        }
        for _ in 0..filler {
            source.extend([0, 0, 1, 0xbe, 0xff, 0xff]);
            source.extend([0xff; 0xffff]);
        }
        source.extend(packet(0xe0, &video(), 8 * 3600));
        for mut movie in open(&source) {
            assert_eq!(elapsed(&mut movie)[0].len(), count);
        }
    }
}

#[test]
fn a_damaged_first_packet_leaves_no_issue_of_its_stream() {
    let mut source = packet(0xe1, &video()[..20], 0);
    for index in 1..10 {
        source.extend(packet(0xe0, &video(), index * 3600));
    }
    for movie in open(&source) {
        assert!(movie.diagnostics().issues.is_empty());
    }
}

#[test]
fn bytes_after_an_end_code_are_no_issue() {
    for tail in [&[0x55; 100][..], &[0; 3], &[0, 0, 1, 0xba, 0x21]] {
        let mut source = packet(0xe0, &video(), 0);
        source.extend([0, 0, 1, 0xb9]);
        source.extend(tail);
        let [_, movie] = open(&source);
        assert_eq!(movie.diagnostics().total, 0, "{tail:?}");
    }
}

#[test]
fn a_damaged_picture_is_one_issue_for_the_scan_and_for_the_decoder() {
    let mut damaged = video();
    damaged[17] |= 0x38; // picture type 7
    let mut stray = video();
    stray.extend([0, 0, 1, 0xb5, 0, 0]);
    for (bad, count) in [(damaged, 2), (stray, 1)] {
        let source = [
            packet(0xe0, &video(), 0),
            packet(0xe0, &bad, 3600),
            packet(0xe0, &video(), 7200),
        ]
        .concat();
        for mut movie in open(&source) {
            while !matches!(movie.next_video(), Ok(None)) {}
            assert_eq!(movie.diagnostics().total, count);
            movie.scan_duration().unwrap();
            assert_eq!(movie.diagnostics().total, count);
            assert_eq!(
                movie.diagnostics().issues[0].offset,
                32 + if count == 2 { 12 } else { 32 }
            );
        }
    }
}

#[test]
fn a_search_that_stops_inside_a_header_reports_no_damage() {
    let cut = video();
    let mut source = packet(0xc0, &audio(), 0);
    source.extend(untimed(0xe0, &video()));
    source.extend(untimed(0xe0, &cut[..18]));
    for _ in 0..17 {
        source.extend([0, 0, 1, 0xbe, 0xff, 0xff]);
        source.extend([0xff; 0xffff]);
    }
    source.extend(untimed(0xe0, &cut[18..]));
    for mut movie in open(&source) {
        assert_eq!(elapsed(&mut movie)[0].len(), 2);
        assert_eq!(movie.diagnostics().total, 0);
    }
    // The same while a damaged first id ends the search.
    let mut source = packet(0xe5, &[video(), cut[..18].to_vec()].concat(), 0);
    for index in 1..20 {
        source.extend(packet(0xe0, &video(), index * 3600));
    }
    for movie in open(&source) {
        assert_eq!(movie.diagnostics().total, 0);
    }
}

#[test]
fn measuring_corrects_the_stream_of_a_track_found_late() {
    let mut source = pack().to_vec();
    source.extend(system(0, 1));
    for index in 0..4 {
        source.extend(packet(0xe0, &video(), index * 3600));
    }
    source.extend(packet(0xc5, &audio(), 0));
    for index in 1..20 {
        source.extend(packet(0xc0, &audio(), index * 2160));
    }
    let [mut fast, _] = open(&source);
    fast.scan_duration().unwrap();
    assert_eq!(elapsed(&mut fast)[1].len(), 19);
    let mut source = pack().to_vec();
    source.extend(system(1, 0));
    for index in 0..4 {
        source.extend(packet(0xc0, &audio(), index * 2160));
    }
    source.extend(packet(0xe5, &video(), 0));
    for index in 1..20 {
        source.extend(packet(0xe0, &video(), index * 3600));
    }
    let [mut fast, _] = open(&source);
    fast.scan_duration().unwrap();
    assert_eq!(elapsed(&mut fast)[0].len(), 19);
}
