use std::io::{self, Cursor};
use yuris_host::movie::{FailureClass, MediaTime, Mp2Audio, TimestampOrigin};

fn packet(data: &[u8], pts: u64) -> Vec<u8> {
    let mut bytes = vec![0, 0, 1, 0xc0];
    bytes.extend(((data.len() + 5) as u16).to_be_bytes());
    bytes.extend([
        0x21 | (((pts >> 30) as u8 & 7) << 1),
        (pts >> 22) as u8,
        (((pts >> 15) as u8 & 127) << 1) | 1,
        (pts >> 7) as u8,
        ((pts as u8 & 127) << 1) | 1,
    ]);
    bytes.extend(data);
    bytes
}

#[test]
fn one_to_three_bytes_of_a_following_audio_header_are_terminal_damage() {
    let frame = silence(8, 0, false);
    for count in 1..=3 {
        let mut bytes = frame.clone();
        bytes.extend(&frame[..count]);
        let mut decoder = Mp2Audio::new(Cursor::new(bytes));
        assert!(decoder.next_block().unwrap().is_some());
        let error = decoder.next_block().unwrap_err();
        assert_eq!(error.class, FailureClass::Fatal);
        assert_eq!(error.kind(), io::ErrorKind::UnexpectedEof);
        assert!(decoder.next_block().unwrap().is_none());
    }
}

#[test]
fn a_lost_header_reports_once_and_keeps_the_presentation_gap() {
    let frame = silence(8, 0, false);
    for packet_clock in [false, true] {
        let mut damaged = frame.clone();
        damaged[0] = 0;
        let bytes = if packet_clock {
            let mut bytes = packet(&[frame.clone(), frame.clone()].concat(), 9000);
            bytes.extend(packet(
                &[damaged, frame.clone(), frame.clone()].concat(),
                13320,
            ));
            bytes
        } else {
            [
                frame.clone(),
                frame.clone(),
                damaged,
                frame.clone(),
                frame.clone(),
            ]
            .concat()
        };
        let mut decoder = Mp2Audio::from_program_stream(
            Cursor::new(if packet_clock {
                bytes
            } else {
                packet(&bytes, 9000)
            }),
            0,
        );
        for _ in 0..2 {
            assert!(decoder.next_block().unwrap().is_some());
        }
        assert_eq!(
            decoder.next_block().unwrap_err().class,
            FailureClass::Recoverable
        );
        let block = decoder.next_block().unwrap().unwrap();
        assert_eq!(block.offset, (3 * frame.len()) as u64);
        assert_eq!(block.timing.pts, MediaTime::new(15480, 90000).unwrap());
        assert!(decoder.next_block().unwrap().is_some());
        assert!(decoder.next_block().unwrap().is_none());
    }
}

#[test]
fn false_unsupported_headers_in_garbage_do_not_hide_valid_audio() {
    for word in [0xfff5_8400_u32, 0xffe5_8400, 0xfffd_0400] {
        let mut bytes = word.to_be_bytes().to_vec();
        bytes.extend([19; 23]);
        bytes.extend(silence(8, 0, false));
        bytes.extend(silence(8, 0, false));
        let mut decoder = Mp2Audio::new(Cursor::new(bytes));
        for _ in 0..2 {
            assert_eq!(decoder.next_block().unwrap().unwrap().offset % 384, 27);
        }
        assert!(decoder.next_block().unwrap().is_none());
    }
}

#[test]
fn audio_header_crossing_a_packet_uses_its_first_byte_clock() {
    let frame = silence_at(8, 0, false, 0);
    let mut data = frame.clone();
    data.extend(&frame);
    data.extend(&frame);
    let mut bytes = packet(&data[..1], 9000);
    bytes.extend(packet(&data[1..], 18000));
    let mut decoder = Mp2Audio::from_program_stream(Cursor::new(bytes), 0);
    for (i, time) in [
        MediaTime::new(1, 10).unwrap(),
        MediaTime::new(1, 5).unwrap(),
        MediaTime::new(1, 5)
            .unwrap()
            .add_units(1152, 44100)
            .unwrap(),
    ]
    .into_iter()
    .enumerate()
    {
        let block = decoder.next_block().unwrap().unwrap();
        assert_eq!(block.timing.pts, time);
        assert_eq!(
            block.timing.origin,
            if i < 2 {
                TimestampOrigin::File
            } else {
                TimestampOrigin::Inferred
            }
        );
    }
    assert!(decoder.next_block().unwrap().is_none());
    decoder.rewind().unwrap();
    assert_eq!(
        decoder.next_block().unwrap().unwrap().timing.pts,
        MediaTime::new(1, 10).unwrap()
    );
}

#[test]
fn complete_audio_precedes_one_terminal_truncation_error() {
    let frame = silence(8, 0, false);
    let mut data = frame.clone();
    data.extend(&frame[..29]);
    let mut bytes = packet(&data, 9000);
    bytes[4..6].copy_from_slice(&u16::MAX.to_be_bytes());
    let mut decoder = Mp2Audio::from_program_stream(Cursor::new(bytes), 0);
    assert!(decoder.next_block().unwrap().is_some());
    assert_eq!(decoder.next_block().unwrap_err().class, FailureClass::Fatal);
    for _ in 0..3 {
        assert!(decoder.next_block().unwrap().is_none());
    }
}

#[test]
fn crc_damage_consumes_one_frame_then_resynchronizes() {
    let frame = silence(8, 0, true);
    let mut data = frame.clone();
    data.extend(&frame);
    data.extend(&frame);
    data[frame.len() + 4] ^= 1;
    let mut decoder = Mp2Audio::new(Cursor::new(data));
    assert!(decoder.next_block().unwrap().is_some());
    assert_eq!(
        decoder.next_block().unwrap_err().class,
        FailureClass::Recoverable
    );
    let last = decoder.next_block().unwrap().unwrap();
    assert_eq!(last.offset, (2 * frame.len()) as u64);
    assert_eq!(last.timing.pts, MediaTime::new(2304, 48000).unwrap());
    assert!(decoder.next_block().unwrap().is_none());
}

#[test]
fn reserved_scale_factor_conceals_only_its_subband() {
    let block = Mp2Audio::new(Cursor::new(allocated_subband(63, 0)))
        .next_block()
        .unwrap()
        .unwrap();
    assert!(block.damaged);
    assert!(block.samples.iter().all(|&sample| sample == 0.0));
}

#[test]
fn reserved_group_code_retains_the_full_third_radix_digit() {
    let block = Mp2Audio::new(Cursor::new(allocated_subband(3, 28)))
        .next_block()
        .unwrap()
        .unwrap();
    assert!(block.damaged);
    let peak = block
        .samples
        .iter()
        .map(|s| s.abs())
        .fold(0.0_f32, f32::max);
    // Independently generated one-band impulse, checked with a black-box
    // floating-point decoder. Reserved codes still consume one whole group.
    assert!((peak - 1.558_372_1).abs() < 1.0 / 32768.0);
}

fn allocated_subband(scale: u32, group: u32) -> Vec<u8> {
    let mut frame = silence(8, 3, false);
    let mut fields = Vec::new();
    let mut put = |value: u32, count: usize| {
        for i in (0..count).rev() {
            fields.push(((value >> i) & 1) as u8);
        }
    };
    for band in 0..27 {
        let width = if band < 11 {
            4
        } else if band < 23 {
            3
        } else {
            2
        };
        put(u32::from(band == 0), width);
    }
    put(2, 2); // one scale factor for all three groups
    put(scale, 6);
    for i in 0..12 {
        put(if i == 0 { group } else { 13 }, 5);
    }
    for (i, bit) in fields.into_iter().enumerate() {
        frame[4 + i / 8] |= bit << (7 - i % 8);
    }
    frame
}

#[test]
fn corrupted_audio_and_every_small_prefix_finish_after_bounded_calls() {
    let mut input = silence(8, 0, true);
    input.extend(silence(8, 0, true));
    let check = |data: &[u8]| {
        let mut decoder = Mp2Audio::new(Cursor::new(data));
        for _ in 0..8 {
            match decoder.next_block() {
                Ok(None) => return,
                Err(error) if error.class == FailureClass::Fatal => {
                    assert!(decoder.next_block().unwrap().is_none());
                    return;
                }
                _ => {}
            }
        }
        panic!("audio decoder did not finish");
    };
    for length in 0..input.len() {
        check(&input[..length]);
    }
    let mut seed = 0x3129_ea79_u32;
    for _ in 0..2048 {
        let mut bytes = input.clone();
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        let position = seed as usize % bytes.len();
        bytes[position] ^= (seed >> 16) as u8;
        check(&bytes);
    }
}

fn silence(index: u32, mode: u32, crc: bool) -> Vec<u8> {
    silence_at(index, mode, crc, 1)
}

fn silence_at(index: u32, mode: u32, crc: bool, rate_index: u32) -> Vec<u8> {
    let bitrate = [
        0, 32, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 384,
    ][index as usize];
    let rate = [44_100, 48_000, 32_000][rate_index as usize];
    let header =
        0xfffc_0000 | (rate_index << 10) | (u32::from(!crc) << 16) | (index << 12) | (mode << 6);
    let mut frame = vec![0; 144_000 * bitrate / rate];
    frame[..4].copy_from_slice(&header.to_be_bytes());
    if crc {
        let mut value = 0xffff_u16;
        let channels = if mode == 3 { 1 } else { 2 };
        let per_channel = bitrate / channels;
        let mut allocation_bits = if per_channel >= 56 {
            if rate != 48_000 && per_channel >= 96 {
                94 * channels
            } else {
                88 * channels
            }
        } else {
            if rate == 32_000 {
                38 * channels
            } else {
                26 * channels
            }
        };
        if mode == 1 {
            allocation_bits = allocation_bits / 2 + if per_channel >= 56 { 16 } else { 14 };
        }
        // Header low 16 bits, then zero allocation bits. No allocated
        // sub-band has a ScFSI field in this independently generated frame.
        for bit in (0..16).rev() {
            let feedback = ((value >> 15) ^ ((header >> bit) as u16)) & 1;
            value <<= 1;
            if feedback != 0 {
                value ^= 0x8005;
            }
        }
        for _ in 0..allocation_bits {
            let feedback = value >> 15;
            value <<= 1;
            if feedback != 0 {
                value ^= 0x8005;
            }
        }
        frame[4..6].copy_from_slice(&value.to_be_bytes());
    }
    frame
}

#[test]
fn all_mpeg1_sample_rates_select_their_native_allocation_domains() {
    for rate_index in 0..3 {
        for index in 1..=14 {
            for mode in 0..4 {
                let mut decoder =
                    Mp2Audio::new(Cursor::new(silence_at(index, mode, true, rate_index)));
                let block = decoder.next_block().unwrap().unwrap();
                assert_eq!(
                    block.sample_rate,
                    [44_100, 48_000, 32_000][rate_index as usize]
                );
                assert!(block.samples.iter().all(|&x| x == 0.0));
                assert!(decoder.next_block().unwrap().is_none());
            }
        }
    }
}

#[test]
fn all_48khz_bitrates_and_four_channel_modes_decode_silence() {
    for index in 1..=14 {
        for mode in 0..4 {
            for crc in [false, true] {
                let mut decoder = Mp2Audio::new(Cursor::new(silence(index, mode, crc)));
                let block = decoder.next_block().unwrap().unwrap();
                let channels = if mode == 3 { 1 } else { 2 };
                assert_eq!(block.sample_rate, 48_000);
                assert_eq!(block.channels, channels);
                assert_eq!(block.samples.len(), 1152 * usize::from(channels));
                assert!(block.samples.iter().all(|&x| x == 0.0));
                assert!(decoder.next_block().unwrap().is_none());
                decoder.rewind().unwrap();
                assert!(
                    decoder
                        .next_block()
                        .unwrap()
                        .unwrap()
                        .samples
                        .iter()
                        .all(|&x| x == 0.0)
                );
            }
        }
    }
}

#[test]
fn crc_mismatch_and_every_truncated_frame_are_errors() {
    let mut frame = silence(8, 0, true);
    frame[4] ^= 1;
    assert_eq!(
        Mp2Audio::new(Cursor::new(frame))
            .next_block()
            .unwrap_err()
            .kind(),
        io::ErrorKind::InvalidData
    );
    let frame = silence(8, 0, false);
    for length in 4..frame.len() {
        assert!(
            Mp2Audio::new(Cursor::new(&frame[..length]))
                .next_block()
                .is_err(),
            "{length}"
        );
    }
}

#[test]
fn id3_and_garbage_prefix_do_not_hide_the_next_audio_frame() {
    let mut bytes = vec![19, 29, 39];
    bytes.extend(b"ID3\x04\0\0\0\0\0\x04");
    bytes.extend([0xff, 0xfd, 0, 0]); // sync-shaped ID3 payload
    bytes.extend(silence(8, 0, false));
    let block = Mp2Audio::new(Cursor::new(bytes))
        .next_block()
        .unwrap()
        .unwrap();
    assert_eq!(block.samples.len(), 2304);
}

#[test]
fn free_format_and_low_sample_rates_are_explicitly_unsupported() {
    for header in [0xfffd_0400_u32, 0xfff5_8400] {
        assert_eq!(
            Mp2Audio::new(Cursor::new(header.to_be_bytes()))
                .next_block()
                .unwrap_err()
                .kind(),
            io::ErrorKind::Unsupported
        );
    }
}

/// The presentation times in units of 90 kHz, with None for an error.
fn timeline(bytes: &[u8]) -> Vec<Option<i64>> {
    let mut decoder = Mp2Audio::from_program_stream(Cursor::new(packet(bytes, 0)), 0);
    let mut output = Vec::new();
    loop {
        match decoder.next_block() {
            Ok(Some(block)) => {
                let pts = block.timing.pts;
                output.push(Some(pts.ticks() * 90000 / pts.rate() as i64));
            }
            Ok(None) => return output,
            Err(error) => {
                assert_eq!(error.class, FailureClass::Recoverable);
                output.push(None);
            }
        }
    }
}

#[test]
fn every_damaged_header_leaves_one_reported_gap() {
    let frame = silence(8, 0, false); // 24 ms, 2160 ticks
    for (byte, mask) in [
        (0, 0xff), // synchronization
        (1, 0x08), // MPEG-2
        (1, 0x10), // reserved version
        (1, 0x06), // reserved layer
        (2, 0x80), // another bitrate
        (2, 0xf0), // reserved bitrate
        (2, 0x04), // another sampling rate
        (2, 0x08), // reserved sampling rate
    ] {
        for index in [2, 5] {
            let mut bytes = frame.repeat(7);
            bytes[index * frame.len() + byte] ^= mask;
            let mut expected: Vec<_> = (0..7).map(|n| Some(n * 2160)).collect();
            expected[index] = None;
            assert_eq!(timeline(&bytes), expected, "{byte} {mask:x} {index}");
        }
    }
    let mut bytes = frame.repeat(7);
    bytes[2 * frame.len() + 2] &= 0x0f; // free format
    assert_eq!(timeline(&bytes)[2], None);
    // Two lost frames are one gap of two frames.
    let mut bytes = frame.repeat(7);
    bytes[2 * frame.len()] = 0;
    bytes[3 * frame.len()] = 0;
    let expected = [0, 1, -1, 4, 5, 6].map(|n| (n >= 0).then_some(n * 2160));
    assert_eq!(timeline(&bytes), expected);
    // A lost header right after a frame that failed to decode.
    let mut bytes = silence(8, 0, true).repeat(7);
    bytes[2 * frame.len() + 4] ^= 1;
    bytes[3 * frame.len()] = 0;
    let expected = [0, 1, -1, -1, 4, 5, 6].map(|n| (n >= 0).then_some(n * 2160));
    assert_eq!(timeline(&bytes), expected);
    // A few lost bytes still cost a whole frame.
    let mut bytes = frame.repeat(2);
    bytes.extend([0; 10]);
    bytes.extend(frame.repeat(2));
    let expected = [0, 1, -1, 3, 4].map(|n| (n >= 0).then_some(n * 2160));
    assert_eq!(timeline(&bytes), expected);
}

#[test]
fn bytes_that_only_look_like_an_id3_tag_are_skipped() {
    let frame = silence(8, 0, false);
    for data in [
        &b"ID3"[..],
        b"ID3\x05\0\0\0\0\0\0",
        b"ID3\x04\0\0\x7f\x7f\x7f\x7f",
        b"ID3\x04\0\0\x80\0\0\0",
        b"ID3\x04\0\0\0\0\0\x04",
    ] {
        let expected: Vec<_> = (0..4).map(|n| Some(n * 2160)).collect();
        assert_eq!(timeline(&[data, &frame.repeat(4)].concat()), expected);
        let bytes = [frame.repeat(2), data.to_vec(), frame.repeat(2)].concat();
        let expected = [0, 1, -1, 3, 4].map(|n| (n >= 0).then_some(n * 2160));
        assert_eq!(timeline(&bytes), expected, "{data:x?}");
    }
    // A real tag takes no time, at the start, between frames and at the end.
    let tag = b"ID3\x04\0\0\0\0\0\x04ABCD".to_vec();
    let expected: Vec<_> = (0..4).map(|n| Some(n * 2160)).collect();
    let bytes = [
        tag.clone(),
        frame.repeat(2),
        tag.clone(),
        frame.repeat(2),
        tag,
    ]
    .concat();
    assert_eq!(timeline(&bytes), expected);
}

#[test]
fn padded_frames_are_one_byte_longer() {
    let plain = silence_at(8, 0, false, 0);
    let mut padded = plain.clone();
    padded[2] |= 2;
    padded.push(0);
    let bytes = [plain.clone(), padded, plain].concat();
    let mut decoder = Mp2Audio::new(Cursor::new(bytes));
    for offset in [0, 417, 835] {
        assert_eq!(decoder.next_block().unwrap().unwrap().offset, offset);
    }
    assert!(decoder.next_block().unwrap().is_none());
}

#[test]
fn a_different_header_counts_only_with_a_following_frame_or_at_the_end() {
    let frame = silence(8, 0, false);
    let larger = silence(10, 0, false);
    let expected: Vec<_> = (0..3).map(|n| Some(n * 2160)).collect();
    assert_eq!(
        timeline(&[frame.repeat(2), larger.clone()].concat()),
        expected
    );
    assert_eq!(
        timeline(&[frame.clone(), larger, frame.clone()].concat()),
        expected
    );
    // The protection bit and the next header are damaged: one gap.
    let mut bytes = frame.repeat(7);
    bytes[2 * frame.len() + 1] ^= 1;
    bytes[3 * frame.len()] = 0;
    let expected = [0, 1, -1, 4, 5, 6].map(|n| (n >= 0).then_some(n * 2160));
    assert_eq!(timeline(&bytes), expected);
}

#[test]
fn id3_tag_sizes_are_limited_and_include_the_footer() {
    let frame = silence(8, 0, false);
    let tag = |size: usize, footer: bool| {
        let mut bytes = b"ID3".to_vec();
        bytes.extend([4, 0, if footer { 16 } else { 0 }, 0, 0]);
        bytes.extend([(size >> 7) as u8, (size & 127) as u8]);
        bytes.resize(10 + size + if footer { 10 } else { 0 }, 0);
        bytes
    };
    for (tag, gap) in [
        (tag(100, false), false),
        (tag(100, true), false),
        (tag(4082, false), false),
        (tag(4083, false), true),
        (tag(4072, true), false),
        (tag(4073, true), true),
    ] {
        let times = timeline(&[frame.repeat(2), tag, frame.repeat(2)].concat());
        assert_eq!(times.contains(&None), gap);
        assert_eq!(times.iter().flatten().count(), 4);
    }
}

#[test]
fn rewinding_forgets_where_the_last_frame_ended() {
    let mut bytes = vec![19; 9];
    bytes.extend(silence(8, 0, false).repeat(4));
    let mut decoder = Mp2Audio::new(Cursor::new(bytes));
    for read in 0..4 {
        decoder.rewind().unwrap();
        for index in 0..read {
            let offset = decoder.next_block().unwrap().unwrap().offset;
            assert_eq!(offset, 9 + 384 * index);
        }
    }
}

#[test]
fn joint_stereo_shares_samples_and_not_scale_factors() {
    let mut frame = silence(8, 1, false);
    let mut fields = Vec::new();
    let mut put = |value: u32, count: usize| {
        for i in (0..count).rev() {
            fields.push(((value >> i) & 1) as u8);
        }
    };
    for band in 0..27 {
        let width = match band {
            0..11 => 4,
            11..23 => 3,
            _ => 2,
        };
        // Both channels have their own allocation below band 4.
        for _ in 0..if band < 4 { 2 } else { 1 } {
            put(u32::from(band == 4), width);
        }
    }
    put(2, 2);
    put(2, 2);
    put(3, 6);
    put(6, 6); // half of the other channel
    for _ in 0..12 {
        put(21, 5);
    }
    for (i, bit) in fields.into_iter().enumerate() {
        frame[4 + i / 8] |= bit << (7 - i % 8);
    }
    let block = Mp2Audio::new(Cursor::new(frame))
        .next_block()
        .unwrap()
        .unwrap();
    assert!(!block.damaged);
    assert!(block.samples.iter().any(|s| s.abs() > 0.1));
    for pair in block.samples.chunks(2) {
        assert!((pair[0] - 2.0 * pair[1]).abs() < 1e-6, "{pair:?}");
    }
}
