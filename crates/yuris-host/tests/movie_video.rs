use std::io::Cursor;

use yuris_host::movie::{FailureClass, MediaTime, MpegVideo, TimestampOrigin};

#[derive(Default)]
struct Writer {
    bytes: Vec<u8>,
    bits: usize,
}

fn timestamp(prefix: u8, value: u64) -> [u8; 5] {
    [
        (prefix << 4) | (((value >> 30) as u8 & 7) << 1) | 1,
        (value >> 22) as u8,
        (((value >> 15) as u8 & 127) << 1) | 1,
        (value >> 7) as u8,
        (((value as u8) & 127) << 1) | 1,
    ]
}

fn packet(data: &[u8], pts: Option<u64>, dts: Option<u64>, scr: u64) -> Vec<u8> {
    let mut bytes = vec![0, 0, 1, 0xba];
    bytes.extend(timestamp(2, scr));
    bytes.extend([0x80, 0, 1]);
    let mut header = match (pts, dts) {
        (Some(pts), Some(dts)) => [timestamp(3, pts), timestamp(1, dts)].concat(),
        (Some(pts), None) => timestamp(2, pts).to_vec(),
        (None, None) => vec![15],
        _ => unreachable!(),
    };
    header.extend(data);
    bytes.extend([0, 0, 1, 0xe0]);
    bytes.extend((header.len() as u16).to_be_bytes());
    bytes.extend(header);
    bytes
}

#[test]
fn custom_matrices_reject_zero_at_every_position_and_accept_both_nonzero_limits() {
    for selected_matrix in 0..2 {
        for selected_entry in 0..64 {
            for coefficient in [0, 1, 255] {
                let mut data = Writer::default();
                data.code(0xb3);
                for (value, count) in [
                    (16, 12),
                    (16, 12),
                    (1, 4),
                    (3, 4),
                    (0x3ffff, 18),
                    (1, 1),
                    (20, 10),
                    (0, 1),
                ] {
                    data.put(value, count);
                }
                for matrix in 0..2 {
                    data.put(1, 1);
                    for entry in 0..64 {
                        data.put(
                            if matrix == selected_matrix && entry == selected_entry {
                                coefficient
                            } else {
                                16
                            },
                            8,
                        );
                    }
                }
                data.picture(1, 0, 16, 16);
                data.code(0xb7);
                let mut video = MpegVideo::new(Cursor::new(data.bytes));
                if coefficient == 0 {
                    let error = video.next_frame().unwrap_err();
                    assert_eq!(error.class, FailureClass::Recoverable);
                    assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
                    assert_eq!(error.to_string(), "zero quantization matrix coefficient");
                } else {
                    let frame = video.next_frame().unwrap().unwrap();
                    assert!(!frame.damaged);
                    assert!(video.next_frame().unwrap().is_none());
                }
            }
        }
    }
}

#[test]
fn a_bad_first_picture_does_not_lose_its_packet_presentation_epoch() {
    let mut data = Writer::default();
    data.sequence(16, 16, 3);
    data.picture(1, 0, 16, 16);
    data.picture(2, 1, 16, 16);
    let first = data
        .bytes
        .windows(4)
        .position(|b| b == [0, 0, 1, 0])
        .unwrap();
    data.bytes[first + 5] &= 0xc7;
    let stream = packet(&data.bytes, Some(9000), None, 8000);
    let mut video = yuris_host::movie::MovieDecoder::open_with_duration(
        Cursor::new(stream.clone()),
        Cursor::new(stream),
    )
    .unwrap();
    let expected = MediaTime::new(12600, 90000).unwrap();
    assert_eq!(video.metadata().start, expected);
    assert_eq!(
        video.next_video().unwrap_err().class,
        FailureClass::Recoverable
    );
    assert_eq!(video.next_video().unwrap().unwrap().timing.pts, expected);
}

#[test]
fn long_gops_unwrap_temporal_references_before_and_after_b_reordering() {
    let mut data = Writer::default();
    data.sequence(16, 16, 3);
    for temporal in 0..1023 {
        data.picture(1, temporal, 16, 16);
    }
    data.picture(2, 0, 16, 16);
    data.picture(3, 1023, 16, 16);
    data.picture(2, 2, 16, 16);
    data.picture(3, 1, 16, 16);
    let mut video = MpegVideo::new(Cursor::new(data.bytes));
    for index in 0..1027 {
        let frame = video.next_frame().unwrap().unwrap();
        assert_eq!(
            frame.timing.pts,
            MediaTime::new(index, 25).unwrap(),
            "frame {index}"
        );
    }
    assert!(video.next_frame().unwrap().is_none());
}

#[test]
fn a_pes_timestamp_belongs_to_its_first_picture_after_display_reordering() {
    let mut data = Writer::default();
    data.sequence(16, 16, 3);
    for (kind, temporal) in [(1, 0), (2, 3), (3, 1), (3, 2)] {
        data.picture(kind, temporal, 16, 16);
    }
    let stream = packet(&data.bytes, Some(9000), Some(5000), 4000);
    let mut video = MpegVideo::from_program_stream(Cursor::new(stream), 0);
    for (i, temporal) in [0, 1, 2, 3].into_iter().enumerate() {
        let frame = video.next_frame().unwrap().unwrap();
        assert_eq!(frame.temporal_reference, temporal);
        assert_eq!(
            frame.timing.pts,
            MediaTime::new(9000 + i as i64 * 3600, 90000).unwrap()
        );
        assert_eq!(
            frame.timing.origin,
            if i == 0 {
                TimestampOrigin::File
            } else {
                TimestampOrigin::Inferred
            }
        );
        if i == 0 {
            assert_eq!(frame.timing.dts, Some(MediaTime::new(5000, 90000).unwrap()));
            assert_eq!(frame.timing.scr, Some(MediaTime::new(4000, 90000).unwrap()));
        }
    }
    assert!(video.next_frame().unwrap().is_none());
}

#[test]
fn a_picture_prefix_crossing_pes_keeps_the_first_byte_packet_clock() {
    let mut data = Writer::default();
    data.sequence(16, 16, 3);
    data.picture(1, 0, 16, 16);
    data.picture(2, 1, 16, 16);
    let split = 13; // sequence header plus the first byte of picture_start_code
    let mut stream = packet(&data.bytes[..split], Some(9000), None, 8000);
    stream.extend(packet(&data.bytes[split..], Some(14000), None, 12000));
    let mut video = MpegVideo::from_program_stream(Cursor::new(stream), 0);
    for ticks in [9000, 14000] {
        let frame = video.next_frame().unwrap().unwrap();
        assert_eq!(frame.timing.pts, MediaTime::new(ticks, 90000).unwrap());
        assert_eq!(frame.timing.origin, TimestampOrigin::File);
    }
}

#[test]
fn presentation_times_are_monotonic_across_the_mid_stream_33_bit_wrap() {
    let wrap = 1_u64 << 33;
    let mut data = Writer::default();
    data.sequence(16, 16, 6);
    data.picture(1, 0, 16, 16);
    let mut stream = packet(&data.bytes, Some(wrap - 3600), None, wrap - 4000);
    for (kind, temporal, pts, scr) in [(2, 2, 0, 0), (3, 1, wrap - 1800, 1800)] {
        let mut data = Writer::default();
        data.picture(kind, temporal, 16, 16);
        stream.extend(packet(&data.bytes, Some(pts), None, scr));
    }
    let mut video = MpegVideo::from_program_stream(Cursor::new(stream), 0);
    let mut previous = MediaTime::default();
    for ticks in [-3600, -1800, 0] {
        let time = video.next_frame().unwrap().unwrap().timing.pts;
        assert_eq!(time, MediaTime::new(ticks, 90000).unwrap());
        if ticks != -3600 {
            assert!(time > previous);
        }
        previous = time;
    }
}

impl Writer {
    fn put(&mut self, value: u32, count: usize) {
        for bit in (0..count).rev() {
            if self.bits.is_multiple_of(8) {
                self.bytes.push(0);
            }
            let last = self.bytes.last_mut().unwrap();
            *last |= (((value >> bit) & 1) << (7 - self.bits % 8)) as u8;
            self.bits += 1;
        }
    }

    fn code(&mut self, code: u8) {
        self.bits = self.bits.div_ceil(8) * 8;
        self.bytes.extend([0, 0, 1, code]);
        self.bits += 32;
    }

    fn sequence(&mut self, width: u32, height: u32, rate: u32) {
        self.code(0xb3);
        self.put(width, 12);
        self.put(height, 12);
        self.put(1, 4);
        self.put(rate, 4);
        self.put(0x3ffff, 18);
        self.put(1, 1);
        self.put(20, 10);
        self.put(0, 3);
    }

    fn picture(&mut self, kind: u32, temporal: u32, width: usize, height: usize) {
        self.code(0);
        self.put(temporal, 10);
        self.put(kind, 3);
        self.put(0xffff, 16);
        if kind == 2 || kind == 3 {
            self.put(1, 1); // full-pel vectors
            self.put(1, 3);
        }
        if kind == 3 {
            self.put(0, 1);
            self.put(1, 3);
        }
        self.put(0, 1);
        for row in 0..height.div_ceil(16) {
            self.code((row + 1) as u8);
            self.put(8, 5);
            self.put(0, 1);
            for _ in 0..width.div_ceil(16) {
                self.put(1, 1); // macroblock address increment = 1
                match kind {
                    1 | 4 => {
                        self.put(1, 1); // intra macroblock
                        for block in 0..6 {
                            self.put(if block < 4 { 4 } else { 0 }, if block < 4 { 3 } else { 2 });
                            if kind != 4 {
                                self.put(2, 2); // End of block, DC difference = 0
                            }
                        }
                        if kind == 4 {
                            self.put(1, 1); // end_of_macroblock
                        }
                    }
                    2 => {
                        self.put(1, 3); // forward-only, not coded
                        self.put(3, 2); // zero horizontal and vertical motion
                    }
                    3 => {
                        self.put(2, 2); // bidirectional, not coded
                        self.put(15, 4); // four zero motion components
                    }
                    _ => unreachable!(),
                }
            }
        }
    }
}

#[test]
fn i_p_b_display_order_odd_dimensions_and_rewind() {
    let mut data = Writer::default();
    data.sequence(17, 19, 3);
    for (kind, temporal) in [(1, 0), (2, 3), (3, 1), (3, 2), (2, 4)] {
        data.picture(kind, temporal, 17, 19);
    }
    data.code(0xb7);
    let mut video = MpegVideo::new(Cursor::new(data.bytes));
    for temporal in 0..5 {
        let frame = video.next_frame().unwrap().unwrap();
        assert_eq!(frame.temporal_reference, temporal);
        assert_eq!((frame.width, frame.height), (17, 19));
        assert_eq!(frame.frame_rate_code, 3);
        assert!(!frame.damaged);
        assert!(
            frame
                .y
                .iter()
                .chain(&frame.cb)
                .chain(&frame.cr)
                .all(|&p| p == 128)
        );
    }
    assert!(video.next_frame().unwrap().is_none());
    video.rewind().unwrap();
    assert_eq!(video.next_frame().unwrap().unwrap().temporal_reference, 0);
}

#[test]
fn d_pictures_do_not_need_reference_frames() {
    let mut data = Writer::default();
    data.sequence(31, 15, 4);
    data.picture(4, 0, 31, 15);
    data.picture(4, 1, 31, 15);
    let mut video = MpegVideo::new(Cursor::new(data.bytes));
    for temporal in 0..2 {
        let frame = video.next_frame().unwrap().unwrap();
        assert_eq!(frame.temporal_reference, temporal);
        assert!(frame.y.iter().all(|&p| p == 128));
    }
    assert!(video.next_frame().unwrap().is_none());
}

#[test]
fn sequence_changes_flush_the_last_picture_and_update_geometry() {
    let mut data = Writer::default();
    data.sequence(16, 16, 1);
    data.picture(1, 0, 16, 16);
    data.sequence(32, 48, 8);
    data.picture(1, 0, 32, 48);
    let mut video = MpegVideo::new(Cursor::new(data.bytes));
    assert_eq!(video.next_frame().unwrap().unwrap().width, 16);
    let frame = video.next_frame().unwrap().unwrap();
    assert_eq!(
        (frame.width, frame.height, frame.frame_rate_code),
        (32, 48, 8)
    );
    assert!(video.next_frame().unwrap().is_none());
}

#[test]
fn repeated_sequence_headers_keep_open_gop_references() {
    let mut data = Writer::default();
    data.sequence(16, 16, 3);
    data.picture(1, 0, 16, 16);
    data.picture(2, 3, 16, 16);
    data.sequence(16, 16, 3);
    data.picture(1, 6, 16, 16);
    data.picture(3, 4, 16, 16);
    data.picture(3, 5, 16, 16);
    let mut video = MpegVideo::new(Cursor::new(data.bytes));
    for temporal in [0, 3, 4, 5, 6] {
        let frame = video.next_frame().unwrap().unwrap();
        assert_eq!(frame.temporal_reference, temporal);
        assert!(!frame.damaged);
    }
    assert!(video.next_frame().unwrap().is_none());
}

#[test]
fn zero_byte_padding_before_start_codes_is_not_a_bad_macroblock() {
    let mut data = Writer::default();
    data.sequence(16, 16, 3);
    for (kind, temporal) in [(1, 0), (2, 1)] {
        data.picture(kind, temporal, 16, 16);
        data.bits = data.bits.div_ceil(8) * 8;
        data.bytes.extend([0; 16]);
        data.bits += 128;
    }
    data.code(0xb7);
    let mut video = MpegVideo::new(Cursor::new(data.bytes));
    for temporal in 0..2 {
        let frame = video.next_frame().unwrap().unwrap();
        assert_eq!(frame.temporal_reference, temporal);
        assert!(!frame.damaged);
    }
    assert!(video.next_frame().unwrap().is_none());
}

#[test]
fn video_budget_is_checked_on_both_sides_of_the_padded_boundary() {
    for (height, valid) in [(2688, true), (2689, false)] {
        let mut data = Writer::default();
        data.sequence(4095, height, 3);
        let result = MpegVideo::new(Cursor::new(data.bytes)).next_frame();
        assert_eq!(result.is_ok(), valid);
    }
}

#[test]
fn deterministic_damaged_video_is_bounded_and_never_panics() {
    let mut data = Writer::default();
    data.sequence(17, 19, 3);
    data.picture(1, 0, 17, 19);
    data.picture(2, 1, 17, 19);
    let mut seed = 0xae39_17c5_u32;
    for _ in 0..2048 {
        let mut bytes = data.bytes.clone();
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        let position = seed as usize % bytes.len();
        bytes[position] ^= (seed >> 16) as u8;
        let mut video = MpegVideo::new(Cursor::new(bytes));
        for count in 0..=4 {
            match video.next_frame() {
                Ok(Some(_)) => assert!(count < 4),
                Ok(None) | Err(_) => break,
            }
        }
    }
}

#[test]
fn leading_one_does_not_stand_in_for_a_three_byte_start_code_prefix() {
    for bytes in [vec![1, 0], vec![0, 1, 0], vec![1, 0, 0, 1]] {
        let mut video = MpegVideo::new(Cursor::new(bytes));
        for _ in 0..4 {
            if !matches!(video.next_frame(), Ok(Some(_))) {
                break;
            }
        }
    }
}

#[test]
fn corrupt_i_p_and_last_pictures_are_concealed_and_enter_reference_order() {
    for broken in 0..3 {
        let mut data = Writer::default();
        data.sequence(16, 16, 3);
        for (i, kind) in [1, 2, 2].into_iter().enumerate() {
            let start = data.bytes.len();
            data.picture(kind, i as u32, 16, 16);
            if i == broken {
                let slice = data.bytes[start..]
                    .windows(4)
                    .position(|b| b == [0, 0, 1, 1])
                    .unwrap()
                    + start;
                data.bytes[slice + 4] &= 7; // invalid zero quantizer
            }
        }
        let mut decoder = MpegVideo::new(Cursor::new(data.bytes));
        for i in 0..3 {
            let frame = decoder.next_frame().unwrap().unwrap();
            assert_eq!(frame.temporal_reference, i);
            assert_eq!(frame.damaged, usize::from(i) >= broken);
            assert!(
                frame
                    .y
                    .iter()
                    .chain(&frame.cb)
                    .chain(&frame.cr)
                    .all(|&v| v == 128)
            );
        }
        assert!(decoder.next_frame().unwrap().is_none());
    }
}

#[test]
fn a_truncated_container_hands_out_its_last_reference_before_the_error() {
    let mut data = Writer::default();
    data.sequence(16, 16, 3);
    data.picture(1, 0, 16, 16);
    data.picture(2, 1, 16, 16);
    let mut stream = packet(&data.bytes, Some(9000), None, 8000);
    stream[16..18].copy_from_slice(&u16::MAX.to_be_bytes());
    let mut decoder = MpegVideo::from_program_stream(Cursor::new(stream), 0);
    for i in 0..2 {
        assert_eq!(decoder.next_frame().unwrap().unwrap().temporal_reference, i);
    }
    assert_eq!(decoder.next_frame().unwrap_err().class, FailureClass::Fatal);
    assert!(decoder.next_frame().unwrap().is_none());
}

#[test]
fn stray_slice_and_unknown_start_codes_resynchronize_once() {
    let mut data = Writer::default();
    data.sequence(16, 16, 3);
    data.code(1);
    data.put(0, 8);
    data.code(0xb4);
    data.put(0, 8);
    data.picture(1, 0, 16, 16);
    let mut decoder = MpegVideo::new(Cursor::new(data.bytes));
    let frame = decoder.next_frame().unwrap().unwrap();
    assert!(frame.damaged);
    assert_eq!(frame.temporal_reference, 0);
    assert!(decoder.next_frame().unwrap().is_none());
}

#[test]
fn invalid_sizes_rates_and_all_small_prefixes_return_safely() {
    for (width, height, rate) in [
        (0, 16, 3),
        (16, 0, 3),
        (4095, 4095, 3),
        (16, 16, 0),
        (16, 16, 9),
    ] {
        let mut data = Writer::default();
        data.sequence(width, height, rate);
        data.picture(1, 0, 16, 16);
        let error = MpegVideo::new(Cursor::new(data.bytes))
            .next_frame()
            .unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
    }
    let mut data = Writer::default();
    data.sequence(16, 16, 3);
    data.picture(1, 0, 16, 16);
    for length in 0..data.bytes.len() {
        let mut video = MpegVideo::new(Cursor::new(&data.bytes[..length]));
        for _ in 0..3 {
            if !matches!(video.next_frame(), Ok(Some(_))) {
                break;
            }
        }
    }
}

fn times(video: &mut MpegVideo<Cursor<Vec<u8>>>) -> Vec<(u16, i64, bool)> {
    let mut output = Vec::new();
    loop {
        match video.next_frame() {
            Ok(Some(frame)) => output.push((
                frame.temporal_reference,
                frame.timing.pts.milliseconds().unwrap(),
                frame.damaged,
            )),
            Ok(None) => return output,
            Err(error) => assert_eq!(error.class, FailureClass::Recoverable),
        }
    }
}

#[test]
fn a_missing_reference_keeps_the_order_and_the_timeline() {
    let pictures = [
        (1, 0),
        (2, 3),
        (3, 1),
        (3, 2),
        (2, 6),
        (3, 4),
        (3, 5),
        (2, 9),
        (3, 7),
        (3, 8),
    ];
    for damaged in [false, true] {
        let mut data = Writer::default();
        data.sequence(16, 16, 3);
        for (kind, temporal) in pictures {
            if temporal == 6 {
                if !damaged {
                    continue;
                }
                let start = data.bytes.len();
                data.picture(kind, temporal, 16, 16);
                data.bytes[start + 5] &= 0xc7; // forbidden coding type
            } else {
                data.picture(kind, temporal, 16, 16);
            }
        }
        data.code(0xb7);
        let mut video = MpegVideo::new(Cursor::new(data.bytes.clone()));
        let expected: Vec<_> = [0_u16, 1, 2, 3, 4, 5, 7, 8, 9]
            .into_iter()
            .map(|n| (n, i64::from(n) * 40, damaged && n >= 4))
            .collect();
        assert_eq!(times(&mut video), expected);
        let source = packet(&data.bytes, Some(9000), None, 8000);
        let movie = yuris_host::movie::MovieDecoder::open_with_duration(
            Cursor::new(source.clone()),
            Cursor::new(source),
        )
        .unwrap();
        assert_eq!(movie.metadata().start, MediaTime::new(1, 10).unwrap());
        assert_eq!(movie.metadata().duration, MediaTime::new(2, 5).ok());
    }
}

#[test]
fn one_wrong_temporal_reference_does_not_move_the_movie() {
    for wrong in [1, 2, 600, 1023] {
        let mut data = Writer::default();
        for _ in 0..3 {
            data.sequence(16, 16, 3);
            data.code(0xb8);
            data.put(0, 27);
            for temporal in 0..12 {
                let kind = if temporal == 0 { 1 } else { 2 };
                data.picture(kind, temporal, 16, 16);
            }
        }
        // The fourth picture of the first group.
        let start = data
            .bytes
            .windows(4)
            .enumerate()
            .filter(|(_, code)| *code == [0, 0, 1, 0])
            .nth(3)
            .unwrap()
            .0;
        data.bytes[start + 4] = (wrong >> 2) as u8;
        data.bytes[start + 5] = data.bytes[start + 5] & 0x3f | ((wrong & 3) << 6) as u8;
        let frames = times(&mut MpegVideo::new(Cursor::new(data.bytes)));
        assert_eq!(frames.len(), 36);
        assert!(frames.windows(2).all(|pair| pair[0].1 <= pair[1].1));
        // At most the three pictures before it are counted twice.
        let end = frames.last().unwrap().1;
        assert!((1400..=1520).contains(&end), "{wrong} {end}");
    }
}

#[test]
fn an_extension_code_after_the_first_picture_is_damage() {
    let mut data = Writer::default();
    data.sequence(16, 16, 3);
    for (kind, temporal) in [(1, 0), (2, 1), (2, 2)] {
        data.picture(kind, temporal, 16, 16);
    }
    let slice = data
        .bytes
        .windows(4)
        .enumerate()
        .filter(|(_, code)| *code == [0, 0, 1, 1])
        .nth(1)
        .unwrap()
        .0;
    data.bytes[slice + 3] = 0xb5;
    let frames = times(&mut MpegVideo::new(Cursor::new(data.bytes)));
    assert_eq!(frames, [(0, 0, false), (1, 40, true), (2, 80, true)]);

    let mut data = Writer::default();
    data.sequence(16, 16, 3);
    data.code(0);
    data.put(0, 10);
    data.put(1, 3);
    data.put(0xffff, 16);
    data.put(0, 1);
    data.code(0xb5);
    data.put(0x8f, 8);
    assert_eq!(
        MpegVideo::new(Cursor::new(data.bytes))
            .next_frame()
            .unwrap_err()
            .kind(),
        std::io::ErrorKind::Unsupported
    );
}

#[test]
fn repeated_slices_stop_being_decoded() {
    let mut data = Writer::default();
    data.sequence(16, 16, 3);
    data.picture(1, 0, 16, 16);
    let slice = data
        .bytes
        .windows(4)
        .position(|code| code == [0, 0, 1, 1])
        .unwrap();
    let bytes = data.bytes[slice..].to_vec();
    for (copies, damaged) in [(1, false), (4, false), (5, true), (100, true)] {
        let mut stream = data.bytes[..slice].to_vec();
        stream.extend(bytes.repeat(copies));
        let frames = times(&mut MpegVideo::new(Cursor::new(stream)));
        assert_eq!(frames, [(0, 0, damaged)], "{copies}");
    }
}

/// The times of pictures that share one inferred timeline. None ends a group.
fn inferred(pictures: &[Option<(u32, u32)>], bad: Option<usize>) -> Vec<i64> {
    let mut data = Writer::default();
    data.sequence(16, 16, 3);
    for (index, picture) in pictures.iter().enumerate() {
        let start = data.bytes.len();
        match picture {
            Some((kind, temporal)) => data.picture(*kind, *temporal, 16, 16),
            None => {
                data.code(0xb8);
                data.put(0, 27);
            }
        }
        if bad == Some(index) {
            data.bytes[start + 5] &= 0xc7; // forbidden coding type
        }
    }
    data.code(0xb7);
    times(&mut MpegVideo::new(Cursor::new(data.bytes)))
        .into_iter()
        .map(|(_, time, _)| time / 40)
        .collect()
}

#[test]
fn a_lost_group_header_continues_the_timeline() {
    let group = [(1, 2), (3, 0), (3, 1), (2, 5), (3, 3), (3, 4)].map(Some);
    for header in [None, Some(None)] {
        let pictures: Vec<_> = group
            .into_iter()
            .chain(header)
            .chain(group)
            .chain(header)
            .chain(group)
            .collect();
        assert_eq!(inferred(&pictures, None), (0..18).collect::<Vec<_>>());
    }
}

#[test]
fn one_wrong_temporal_reference_of_any_kind_stays_local() {
    // A B picture, then the first picture of a group.
    let pictures = [(1, 0), (2, 3), (3, 600), (3, 2), (2, 4)].map(Some);
    assert_eq!(inferred(&pictures, None), [0, 2, 2, 3, 4]);
    let pictures = [
        Some((1, 0)),
        Some((2, 1)),
        None,
        Some((1, 512)),
        Some((2, 1)),
    ];
    assert_eq!(inferred(&pictures, None), [0, 1, 2, 3]);
}

#[test]
fn a_bad_reference_at_the_end_of_a_group_still_takes_its_time() {
    let pictures = [Some((1, 0)), Some((2, 1)), Some((2, 2)), None, Some((1, 0))];
    assert_eq!(inferred(&pictures, Some(2)), [0, 1, 3]);
    // Its temporal reference is ignored when it is damaged as well.
    let pictures = [
        Some((1, 0)),
        Some((2, 1)),
        Some((2, 700)),
        None,
        Some((1, 0)),
    ];
    assert_eq!(inferred(&pictures, Some(2)), [0, 1, 2]);
}

#[test]
fn a_reference_shown_early_is_returned_once_and_forgotten_on_rewind() {
    let pictures = [(1, 0), (2, 3), (3, 1), (3, 2), (3, 4)];
    assert_eq!(inferred(&pictures.map(Some), None), [0, 1, 2, 3, 4]);
    let mut data = Writer::default();
    data.sequence(16, 16, 3);
    for (kind, temporal) in pictures {
        data.picture(kind, temporal, 16, 16);
    }
    for read in 0..=5 {
        let mut video = MpegVideo::new(Cursor::new(data.bytes.clone()));
        for _ in 0..read {
            assert!(video.next_frame().unwrap().is_some());
        }
        video.rewind().unwrap();
        let order: Vec<_> = times(&mut video).into_iter().map(|f| f.0).collect();
        assert_eq!(order, [0, 1, 2, 3, 4], "{read}");
    }
}

#[test]
fn an_extension_code_after_a_slice_is_damage_even_in_the_first_picture() {
    let mut data = Writer::default();
    data.sequence(16, 32, 3);
    data.picture(1, 0, 16, 32);
    let slice = data
        .bytes
        .windows(4)
        .position(|code| code == [0, 0, 1, 2])
        .unwrap();
    data.bytes[slice + 3] = 0xb5;
    let frames = times(&mut MpegVideo::new(Cursor::new(data.bytes)));
    assert_eq!(frames, [(0, 0, true)]);
}

#[test]
fn skipped_macroblocks_count_as_decoded_ones() {
    for (copies, damaged) in [(4, false), (5, true)] {
        let mut data = Writer::default();
        data.sequence(48, 16, 3);
        data.picture(1, 0, 48, 16);
        data.code(0);
        data.put(1, 10);
        data.put(2, 3);
        data.put(0xffff, 16);
        data.put(1, 1);
        data.put(1, 3);
        data.put(0, 1);
        for _ in 0..copies {
            data.code(1);
            data.put(8, 5);
            data.put(0, 1);
            data.put(1, 1); // the first macroblock
            data.put(1, 3);
            data.put(3, 2);
            data.put(3, 3); // skip one, then the last
            data.put(1, 3);
            data.put(3, 2);
        }
        let frames = times(&mut MpegVideo::new(Cursor::new(data.bytes)));
        assert_eq!(frames, [(0, 0, false), (1, 40, damaged)]);
    }
}

impl Writer {
    /// A picture header with both vector scales, up to the first macroblock.
    fn header(&mut self, kind: u32, temporal: u32, full: [u32; 2]) {
        self.code(0);
        self.put(temporal, 10);
        self.put(kind, 3);
        self.put(0xffff, 16);
        for full in &full[..if kind == 3 { 2 } else { usize::from(kind == 2) }] {
            self.put(*full, 1);
            self.put(2, 3); // f_code 2: one residual bit
        }
        self.put(0, 1);
    }

    fn slice(&mut self, quantizer: u32) {
        self.code(1);
        self.put(quantizer, 5);
        self.put(0, 1);
    }

    /// An intra macroblock whose six blocks differ by one from their prediction.
    fn brighter(&mut self) {
        self.put(3, 2); // address increment and intra type
        for block in 0..6 {
            self.put(u32::from(block > 3), 2); // one bit of difference
            self.put(1, 1);
            self.put(2, 2);
        }
    }
}

#[test]
fn each_direction_scales_its_vectors_by_its_own_flag() {
    for full in [[0, 0], [1, 0], [0, 1], [1, 1]] {
        let mut data = Writer::default();
        data.sequence(64, 16, 3);
        data.picture(1, 0, 64, 16);
        data.header(1, 2, [0; 2]);
        data.slice(8);
        for _ in 0..3 {
            data.put(3, 2);
            for block in 0..6 {
                data.put(if block < 4 { 4 } else { 0 }, if block < 4 { 3 } else { 2 });
                data.put(2, 2);
            }
        }
        data.brighter(); // the last of four macroblocks
        data.header(3, 1, full);
        data.slice(8);
        for delta in [0, 31, -31, 0_i32] {
            data.put(1, 1);
            data.put(2, 3); // backward only, not coded
            if delta == 0 {
                data.put(1, 1);
            } else {
                // Code 16 and residual 0: 15.5 pixels, or 31 at full scale.
                data.put(0x0c, 10);
                data.put(u32::from(delta < 0), 1);
                data.put(0, 1);
            }
            data.put(1, 1);
        }
        let mut video = MpegVideo::new(Cursor::new(data.bytes));
        let frames: Vec<_> = std::iter::from_fn(|| video.next_frame().unwrap()).collect();
        assert_eq!(frames.len(), 3);
        assert!(frames.iter().all(|frame| !frame.damaged));
        let row = &frames[1].y[..64];
        assert!(row[48..].iter().all(|&y| y > 128) && row[32..48].iter().all(|&y| y == 128));
        // Only the full-scale vector reaches the last macroblock.
        assert_eq!(
            row[16..32].iter().any(|&y| y > 128),
            full[1] == 1,
            "{full:?}"
        );
    }
}

#[test]
fn a_lost_b_picture_shows_the_reference_before_it() {
    let mut data = Writer::default();
    data.sequence(16, 16, 3);
    data.picture(1, 0, 16, 16);
    data.header(1, 2, [0; 2]);
    data.slice(8);
    data.brighter();
    data.header(3, 1, [0; 2]);
    let mut video = MpegVideo::new(Cursor::new(data.bytes));
    let frames: Vec<_> = std::iter::from_fn(|| video.next_frame().unwrap()).collect();
    assert_eq!(
        frames
            .iter()
            .map(|f| f.temporal_reference)
            .collect::<Vec<_>>(),
        [0, 1, 2]
    );
    assert_eq!(
        frames.iter().map(|f| f.damaged).collect::<Vec<_>>(),
        [false, true, false]
    );
    assert_ne!(frames[0].y, frames[2].y);
    assert_ne!(frames[0].cb, frames[2].cb);
    assert_eq!((&frames[1].y, &frames[1].cb), (&frames[0].y, &frames[0].cb));
}

/// The luma of one block: a first coefficient and one escaped level.
fn escaped(bytes: &[u32]) -> (Vec<u8>, bool) {
    let mut data = Writer::default();
    data.sequence(16, 16, 3);
    data.header(1, 0, [0; 2]);
    data.slice(1);
    data.put(3, 2);
    for block in 0..6 {
        data.put(if block < 4 { 4 } else { 0 }, if block < 4 { 3 } else { 2 });
        if block == 0 {
            data.put(1, 6);
            data.put(0, 6); // run
            for &byte in bytes {
                data.put(byte, 8);
            }
        }
        data.put(2, 2);
    }
    let mut video = MpegVideo::new(Cursor::new(data.bytes));
    let frame = video.next_frame().unwrap().unwrap();
    (frame.y.clone(), frame.damaged)
}

#[test]
fn escaped_levels_in_one_and_two_bytes_have_the_same_scale() {
    for level in 1..128 {
        assert_eq!(escaped(&[level]), escaped(&[0, level]), "{level}");
        assert_eq!(
            escaped(&[256 - level]),
            escaped(&[128, 256 - level]),
            "-{level}"
        );
    }
    assert!(!escaped(&[255]).1);
    assert_ne!(escaped(&[0, 200]).0, escaped(&[0, 201]).0);
    assert_ne!(escaped(&[128, 56]).0, escaped(&[128, 55]).0);
    for bad in [&[0_u32, 0][..], &[128, 0]] {
        assert!(escaped(bad).1, "{bad:?}");
    }
}

#[test]
fn a_d_picture_macroblock_ends_with_its_marker() {
    let mut data = Writer::default();
    data.sequence(16, 16, 3);
    data.picture(4, 0, 16, 16);
    let end = data.bits - 1;
    for damaged in [false, true] {
        let mut bytes = data.bytes.clone();
        bytes[end / 8] ^= u8::from(damaged) << (7 - end % 8);
        let frames = times(&mut MpegVideo::new(Cursor::new(bytes)));
        assert_eq!(frames, [(0, 0, damaged)]);
    }
}

#[test]
fn a_new_size_continues_the_timeline() {
    let mut data = Writer::default();
    for (width, temporal) in [(16, 2), (32, 0)] {
        data.sequence(width, 16, 3);
        data.picture(1, temporal, width as usize, 16);
        data.picture(1, temporal + 100, width as usize, 16);
    }
    let times: Vec<_> = times(&mut MpegVideo::new(Cursor::new(data.bytes)))
        .iter()
        .map(|f| f.1 / 40)
        .collect();
    assert_eq!(times, [2, 3, 4, 5]);
}
