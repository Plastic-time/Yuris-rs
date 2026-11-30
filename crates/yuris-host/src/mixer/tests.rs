use super::*;
use std::io::Cursor;

/// On the 16-bit scale, so that the values of a ring read the same here.
fn samples(frames: &[[f32; 2]]) -> Vec<f32> {
    frames.as_flattened().iter().map(|s| s * 32768.0).collect()
}
fn left(frames: &[[f32; 2]]) -> Vec<f32> {
    frames.iter().map(|frame| frame[0] * 32768.0).collect()
}
fn close(actual: &[f32], expected: &[f32], error: f32) {
    assert_eq!(actual.len(), expected.len());
    for (at, (a, b)) in actual.iter().zip(expected).enumerate() {
        assert!((a - b).abs() <= error, "{at}: {a} {b}");
    }
}
/// Lets `ms` pass on both clocks.
fn pass(mixer: &mut AudioMixer, ms: i64) -> Vec<[f32; 2]> {
    let now = mixer.audio_ms + ms;
    let game = mixer.game_ms + ms;
    let mut output = Vec::new();
    mixer.interval(now, game).unwrap();
    mixer.advance(now, &mut output).unwrap();
    output
}
fn ring(mixer: &mut AudioMixer, rate: u32, pcm: &[i16]) {
    mixer.create(b"x", rate, 1, 16, pcm.len() * 2).unwrap();
    let bytes = pcm.iter().flat_map(|s| s.to_le_bytes()).collect::<Vec<_>>();
    mixer.write(b"x", 0, &bytes).unwrap();
    mixer.play(b"x");
}
fn buffer(mixer: &mut AudioMixer, id: &[u8], channels: u16, pcm: &[i16]) {
    mixer.create(id, 1000, channels, 16, pcm.len() * 2).unwrap();
    let bytes = pcm.iter().flat_map(|s| s.to_le_bytes()).collect::<Vec<_>>();
    mixer.write(id, 0, &bytes).unwrap();
    mixer.play(id);
}

#[test]
fn a_sum_goes_beyond_full_scale_and_mono_is_heard_on_both_sides() {
    let mut mixer = AudioMixer::new(1000).unwrap();
    buffer(&mut mixer, b"stereo", 2, &[30001, -28003, 1007, -2011]);
    buffer(&mut mixer, b"mono", 1, &[4001, -5003]);
    let mut output = Vec::new();
    mixer.interval(2, 2).unwrap();
    mixer.advance(2, &mut output).unwrap();
    assert_eq!(samples(&output), [34002.0, -24002.0, -3996.0, -7014.0]);
    assert_eq!(mixer.cursor(b"stereo"), Some((0, 0)));
}

#[test]
fn eight_bit_zero_is_negative_amplitude_and_pan_keeps_the_other_channel() {
    let mut mixer = AudioMixer::new(1000).unwrap();
    mixer.create(b"x", 1000, 1, 8, 3).unwrap();
    mixer.write(b"x", 0, &[0, 128, 255]).unwrap();
    mixer.play(b"x");
    assert!(mixer.pan(b"x", -10000));
    let mut output = Vec::new();
    mixer.interval(3, 3).unwrap();
    mixer.advance(3, &mut output).unwrap();
    assert_eq!(samples(&output), [-32768.0, 0.0, 0.0, 0.0, 32512.0, 0.0]);
}

#[test]
fn a_new_ring_is_silent() {
    for bits in [8, 16, 24, 32] {
        for rate in [100, 200_000] {
            let mut mixer = AudioMixer::new(44100).unwrap();
            mixer.create(b"x", rate, 2, bits, 24).unwrap();
            mixer.play(b"x");
            let mut output = Vec::new();
            mixer.interval(4, 4).unwrap();
            mixer.advance(4, &mut output).unwrap();
            assert_eq!(output, [[0.0; 2]; 177], "{bits}");
        }
    }
}

#[test]
fn wide_samples_are_mixed_with_their_high_sixteen_bits() {
    for (bits, bytes) in [
        (
            24,
            &[
                0xff, 0x35, 0x12, 0x80, 0x98, 0xed, 1, 0, 0x80, 0, 0xff, 0x7f,
            ][..],
        ),
        (
            32,
            &[
                9, 0xff, 0x35, 0x12, 0x80, 0x80, 0x98, 0xed, 0, 1, 0, 0x80, 0, 0, 0xff, 0x7f,
            ],
        ),
    ] {
        let mut mixer = AudioMixer::new(1000).unwrap();
        mixer.create(b"x", 1000, 2, bits, bytes.len()).unwrap();
        mixer.write(b"x", 0, bytes).unwrap();
        mixer.play(b"x");
        let mut output = Vec::new();
        mixer.interval(2, 2).unwrap();
        mixer.advance(2, &mut output).unwrap();
        let expected = [0x1235, -0x1268, -32768, 32767].map(|s| s as f32);
        assert_eq!(samples(&output), expected, "{bits}");
        assert_eq!(mixer.cursor(b"x"), Some((0, 0)));
    }
}

#[test]
fn resampling_crosses_the_ring_seam_and_keeps_fraction_between_ticks() {
    let mut mixer = AudioMixer::new(1000).unwrap();
    buffer(&mut mixer, b"x", 1, &[1000, 3000, -1000, -3000]);
    assert!(mixer.frequency(b"x", 500));
    let mut output = Vec::new();
    for tick in 1..=8 {
        mixer.interval(tick, tick).unwrap();
        mixer.advance(tick, &mut output).unwrap();
    }
    // Between two frames: (9 * the two - the ones beside them) / 16.
    close(
        &left(&output),
        &[
            1000.0, 2312.5, 3000.0, 1250.0, -1000.0, -2500.0, -3000.0, -1250.0,
        ],
        0.01,
    );
    assert_eq!(mixer.cursor(b"x"), Some((0, 0)));
}

#[test]
fn odd_rate_ticks_and_partial_frame_writes_match_one_continuous_interval() {
    let render = |ticks: &[i64], hz: u32| {
        let mut mixer = AudioMixer::new(44100).unwrap();
        mixer.create(b"x", 32089, 2, 16, 12).unwrap();
        // The second write starts inside a 16-bit sample, as an unaligned
        // native half-ring or source interval can do.
        mixer.write(b"x", 0, &[0x35, 0x12, 0x98]).unwrap();
        mixer
            .write(b"x", 3, &[0xed, 7, 0, 0xf5, 0xff, 3, 0x80, 0xfc, 0x7f])
            .unwrap();
        assert!(mixer.frequency(b"x", hz));
        mixer.play(b"x");
        let mut output = Vec::new();
        mixer.interval(23, 23).unwrap();
        for &tick in ticks {
            mixer.advance(tick, &mut output).unwrap();
        }
        (output, mixer.cursor(b"x"))
    };
    // Interpolated by the long filter, by the short one, and not at all.
    for hz in [32089, 32003, 44100] {
        assert_eq!(render(&[23], hz), render(&[1, 3, 7, 11, 20, 23], hz));
        assert_eq!(render(&[23], hz).0.len(), 1015);
    }
    // 23*32089=738047 thousandths of a frame. Ring period=3 frames.
    assert_eq!(render(&[23], 32089).1, Some((0, 47)));
}

#[test]
fn busy_poll_moves_sound_without_extending_duration_and_stop_freezes_cursor() {
    let mut mixer = AudioMixer::new(1000).unwrap();
    buffer(&mut mixer, b"x", 1, &[1001, 2003, 3007, 4009]);
    let mut output = Vec::new();
    mixer.interval(2, 0).unwrap();
    mixer.advance(2, &mut output).unwrap();
    assert!(output.is_empty());
    assert_eq!(mixer.cursor(b"x"), Some((4, 0)));
    mixer.interval(4, 2).unwrap();
    mixer.advance(4, &mut output).unwrap();
    assert_eq!(samples(&output), [3007.0, 3007.0, 4009.0, 4009.0]);
    mixer.stop(b"x");
    mixer.interval(7, 5).unwrap();
    mixer.advance(7, &mut output).unwrap();
    assert_eq!(output.len(), 5);
    assert_eq!(&output[2..], [[0.0; 2]; 3]);
    assert_eq!(mixer.cursor(b"x"), Some((0, 0)));
}

#[test]
fn volume_and_pan_accumulate_and_invalid_controls_keep_previous_values() {
    let mut mixer = AudioMixer::new(1000).unwrap();
    buffer(&mut mixer, b"x", 2, &[30000, -20000]);
    assert!(mixer.volume(b"x", -2000));
    assert!(mixer.pan(b"x", 2000));
    assert!(!mixer.volume(b"x", 1));
    assert!(!mixer.pan(b"x", -10001));
    assert!(!mixer.frequency(b"x", 99));
    let mut output = Vec::new();
    mixer.interval(1, 1).unwrap();
    mixer.advance(1, &mut output).unwrap();
    // -4000 in all on the left: 662 of 65535. On the right 6629 of 65535.
    close(
        &samples(&output),
        &[30000.0 * 662.0 / 65535.0, -20000.0 * 6629.0 / 65535.0],
        0.01,
    );
    for hz in [100, 200000, 0] {
        assert!(mixer.frequency(b"x", hz));
    }
    assert!(!mixer.frequency(b"x", 200001));
}

#[test]
fn frequency_acceptance_and_original_match_the_system_library_observation() {
    for rate in [44100, 96000] {
        let mut mixer = AudioMixer::new(44100).unwrap();
        mixer.create(b"x", rate, 1, 16, 65536).unwrap();
        mixer.play(b"x");
        let mut expected_phase = 0;
        let mut tick = 0;
        let mut output = Vec::new();
        for (request, accepted, actual) in [
            (100, true, 100),
            (100000, true, 100000),
            (100001, true, 100001),
            (200000, true, 200000),
            (144000, true, 144000),
            (99, false, 144000),
            (200001, false, 144000),
            (0x80000000, false, 144000),
            (0, true, rate),
        ] {
            assert_eq!(mixer.frequency(b"x", request), accepted);
            tick += 1;
            mixer.interval(tick, tick).unwrap();
            mixer.advance(tick, &mut output).unwrap();
            expected_phase += actual;
            assert_eq!(
                mixer.cursor(b"x"),
                Some((
                    u64::from(expected_phase / 1000) * 2,
                    (expected_phase % 1000) as u16
                ))
            );
        }
    }
}

#[test]
fn frames_before_a_refill_keep_the_bytes_that_were_playing() {
    let mut mixer = AudioMixer::new(44100).unwrap();
    ring(&mut mixer, 44100, &[1009; 4096]);
    let mut output = Vec::new();
    for (interval, ticks) in [((10, 10), &[7, 10][..]), ((15, 15), &[11, 15])] {
        mixer.interval(interval.0, interval.1).unwrap();
        for &tick in ticks {
            mixer.advance(tick, &mut output).unwrap();
            // 1009 up to 7 ms, 1010 up to 10 ms, 1011 up to 11 ms.
            let next = left(&output).last().unwrap() + 1.0;
            let bytes = (next as i16).to_le_bytes().repeat(4096);
            mixer.write(b"x", 0, &bytes).unwrap();
        }
    }
    // 7*44.1=308.7, 10*44.1=441, 11*44.1=485.1, 15*44.1=661.5. The 32 frames
    // that the filter looks ahead were read before the refill.
    let mut expected = vec![1009f32; 309 + 32];
    expected.extend([1010.0; 441 - 309]);
    expected.extend([1011.0; 486 - 441]);
    expected.extend([1012.0; 662 - 486 - 32]);
    assert!(left(&output) == expected, "{}", output.len());
}

#[test]
fn the_first_frame_after_play_or_resume_cannot_interpolate_before_it() {
    let mut mixer = AudioMixer::new(44100).unwrap();
    let mut output = Vec::new();
    mixer.interval(22, 22).unwrap();
    mixer.advance(22, &mut output).unwrap();
    assert_eq!(output, [[0.0; 2]; 971]);
    mixer.create(b"x", 44100, 1, 16, 2048).unwrap();
    mixer
        .write(b"x", 0, &1001i16.to_le_bytes().repeat(512))
        .unwrap();
    mixer.play(b"x");
    mixer.interval(23, 23).unwrap();
    mixer.advance(23, &mut output).unwrap();
    assert!(samples(&output[971..]).iter().all(|&s| s == 1001.0));
    mixer.stop(b"x");
    mixer.interval(24, 24).unwrap();
    mixer.advance(24, &mut output).unwrap();
    assert_eq!(mixer.cursor(b"x"), Some((88, 100)));
    // Give the resumed phase a different constant span and zero its predecessor.
    mixer.write(b"x", 0, &vec![0; 2048]).unwrap();
    mixer
        .write(b"x", 88, &2003i16.to_le_bytes().repeat(256))
        .unwrap();
    mixer.play(b"x");
    mixer.interval(25, 25).unwrap();
    mixer.advance(25, &mut output).unwrap();
    assert!(samples(&output[1059..]).iter().all(|&s| s == 2003.0));
}

#[test]
fn control_endpoints_and_original_frequency_change_the_actual_output() {
    let mut mixer = AudioMixer::new(1000).unwrap();
    buffer(&mut mixer, b"x", 1, &[1000, 3000, -1000, -3000]);
    mixer.frequency(b"x", 500);
    let mut output = Vec::new();
    mixer.interval(2, 2).unwrap();
    mixer.advance(2, &mut output).unwrap();
    assert!(mixer.frequency(b"x", 0));
    assert!(mixer.pan(b"x", 10000));
    mixer.interval(4, 4).unwrap();
    mixer.advance(4, &mut output).unwrap();
    // At 1 kHz the 4 ms of a ramp are four frames.
    let steps = [
        [1000.0, 1000.0],
        [2312.5, 2312.5],
        [3000.0 * 0.75, 3000.0],
        [-1000.0 * 0.5, -1000.0],
    ];
    close(&samples(&output), steps.as_flattened(), 0.01);
    assert!(mixer.volume(b"x", -10000));
    let output = pass(&mut mixer, 1);
    close(&samples(&output), &[-3000.0 * 0.375, -3000.0 * 0.75], 0.01);
    assert!(mixer.volume(b"x", 0));
    assert!(mixer.pan(b"x", -10000));
    let output = pass(&mut mixer, 1);
    close(
        &samples(&output),
        &[1000.0 * 0.53125, 1000.0 * 0.5625],
        0.01,
    );
}

#[test]
fn buffer_count_and_byte_budget_allow_exact_limits_and_release_or_replacement() {
    let mut mixer = AudioMixer::new(200000).unwrap();
    mixer
        .create(b"large", 1000, 1, 8, MAX_BUFFER_BYTES)
        .unwrap();
    assert!(mixer.create(b"next", 1000, 1, 8, 1).is_err());
    mixer.release(b"large");
    assert!(
        mixer
            .create(b"too-big", 1000, 1, 8, MAX_BUFFER_BYTES + 1)
            .is_err()
    );
    for id in 0..MAX_BUFFERS {
        mixer.create(&id.to_le_bytes(), 1000, 1, 8, 1).unwrap();
    }
    assert!(mixer.create(b"next", 1000, 1, 8, 1).is_err());
    mixer.create(&0usize.to_le_bytes(), 1000, 1, 8, 2).unwrap();
    mixer.release(&1usize.to_le_bytes());
    mixer.create(b"next", 1000, 1, 8, 3).unwrap();
    assert!(mixer.write(b"next", usize::MAX, &[1]).is_err());
    let mut output = Vec::new();
    mixer.interval(1, 1).unwrap();
    mixer.advance(1, &mut output).unwrap();
    assert_eq!(output, [[0.0; 2]; 200]);
    assert_eq!(
        mixer.cursor(b"next"),
        Some((0, 0)),
        "a created buffer is stopped"
    );
}

#[test]
fn duration_covers_every_started_frame_and_wav_header_and_bytes_repeat_exactly() {
    let render = || {
        let mut mixer = AudioMixer::new(44100).unwrap();
        let mut wave = PcmWaveWriter::new(Cursor::new(Vec::new()), 44100).unwrap();
        for tick in [3, 20, 31] {
            mixer.interval(tick, tick).unwrap();
            mixer.advance(tick, &mut wave).unwrap();
        }
        wave.finish().unwrap().into_inner()
    };
    let first = render();
    assert_eq!(first, render());
    assert_eq!(first.len(), 44 + 1368 * 4);
    assert_eq!(&first[..4], b"RIFF");
    assert_eq!(&first[8..24], b"WAVEfmt \x10\0\0\0\x01\0\x02\0");
    assert_eq!(
        u32::from_le_bytes(first[4..8].try_into().unwrap()),
        36 + 1368 * 4
    );
    assert_eq!(u32::from_le_bytes(first[24..28].try_into().unwrap()), 44100);
    // Stereo16 stores four bytes per frame: 44100 * 2 * 2 = 176400.
    assert_eq!(
        u32::from_le_bytes(first[28..32].try_into().unwrap()),
        176400
    );
    assert_eq!(&first[32..36], [4, 0, 16, 0]);
    assert_eq!(
        u32::from_le_bytes(first[40..44].try_into().unwrap()),
        1368 * 4
    );
}

#[test]
fn formats_extents_clocks_and_riff_bounds_are_checked_before_mutation() {
    let mut mixer = AudioMixer::new(1000).unwrap();
    for (rate, channels, bits, size) in [
        (0, 1, 16, 4),
        (99, 1, 16, 4),
        (200_001, 1, 16, 4),
        (1000, 3, 16, 6),
        (1000, 0, 16, 6),
        (1000, 1, 12, 4),
        (1000, 1, 64, 8),
        (1000, 1, 24, 4),
        (1000, 2, 16, 3),
        (1000, 1, 16, 0),
        (1000, 1, 16, MAX_BUFFER_BYTES + 2),
    ] {
        assert!(mixer.create(b"x", rate, channels, bits, size).is_err());
    }
    assert!(AudioMixer::new(999).is_err());
    assert!(AudioMixer::new(200001).is_err());
    buffer(&mut mixer, b"x", 1, &[1, 3]);
    assert!(mixer.write(b"x", 3, &[9, 7]).is_err());
    assert!(mixer.write(b"missing", 0, &[]).is_err());
    mixer.interval(2, 2).unwrap();
    let mut output = Vec::new();
    assert!(mixer.advance(3, &mut output).is_err());
    mixer.advance(2, &mut output).unwrap();
    assert!(mixer.interval(1, 2).is_err());
    assert!(mixer.interval(2, 1).is_err());
    mixer.release(b"x");
    assert_eq!(mixer.cursor(b"x"), None);
    let mut writer = PcmWaveWriter::new(Cursor::new(Vec::new()), 1000).unwrap();
    assert!(writer.write(&[1, 2]).is_err());
    writer.bytes = u32::MAX - 39;
    assert!(writer.write(&[0; 4]).is_err());
    assert!(PcmWaveWriter::new(Cursor::new(Vec::new()), 0).is_err());
    assert!(PcmWaveWriter::new(Cursor::new(Vec::new()), u32::MAX).is_err());
}

#[test]
fn a_fresh_mixer_is_at_time_zero_and_a_buffer_at_full_volume() {
    let mut mixer = AudioMixer::new(1000).unwrap();
    let mut output = Vec::new();
    mixer.advance(0, &mut output).unwrap();
    assert!(mixer.advance(1, &mut output).is_err());
    assert!(output.is_empty());
    // 33226 of 65535.
    const HALF: f32 = 5069.962;
    for (pan, expected) in [(-600, [10000.0, HALF]), (600, [HALF, 10000.0])] {
        let mut mixer = AudioMixer::new(1000).unwrap();
        buffer(&mut mixer, b"pan", 1, &[10000]);
        assert!(mixer.pan(b"pan", pan));
        let mut output = Vec::new();
        mixer.interval(1, 1).unwrap();
        mixer.advance(1, &mut output).unwrap();
        close(&samples(&output), &expected, 0.01);
        let mut mixer = AudioMixer::new(1000).unwrap();
        buffer(&mut mixer, b"volume", 1, &[10000]);
        assert!(mixer.volume(b"volume", -600));
        let mut output = Vec::new();
        mixer.interval(1, 1).unwrap();
        mixer.advance(1, &mut output).unwrap();
        close(&samples(&output), &[HALF; 2], 0.01);
    }
}

#[test]
fn game_time_without_audio_time_repeats_the_current_frame() {
    let mut mixer = AudioMixer::new(44100).unwrap();
    buffer(&mut mixer, b"x", 1, &[100, 200, 300, 400]);
    let mut output = Vec::new();
    mixer.interval(2, 2).unwrap();
    mixer.advance(2, &mut output).unwrap();
    assert_eq!(output.len(), 89);
    output.clear();
    mixer.interval(2, 9).unwrap();
    mixer.advance(2, &mut output).unwrap();
    assert_eq!(output.len(), 397 - 89);
    assert!(samples(&output).iter().all(|&sample| sample == 300.0));
    assert_eq!(mixer.cursor(b"x"), Some((4, 0)));
}

#[test]
fn controls_refuse_missing_buffers_and_values_out_of_range() {
    let mut mixer = AudioMixer::new(1000).unwrap();
    assert!(!mixer.volume(b"x", 0) && !mixer.pan(b"x", 0) && !mixer.frequency(b"x", 1000));
    buffer(&mut mixer, b"x", 1, &[1]);
    for (volume, accepted) in [(-10_001, false), (-10_000, true), (0, true), (1, false)] {
        assert_eq!(mixer.volume(b"x", volume), accepted, "{volume}");
    }
    for (pan, accepted) in [
        (-10_001, false),
        (-10_000, true),
        (10_000, true),
        (10_001, false),
    ] {
        assert_eq!(mixer.pan(b"x", pan), accepted, "{pan}");
    }
}

#[test]
fn replacing_a_buffer_returns_its_bytes_to_the_budget() {
    let mut mixer = AudioMixer::new(1000).unwrap();
    for _ in 0..3 {
        mixer.create(b"x", 1000, 1, 8, MAX_BUFFER_BYTES).unwrap();
    }
    assert!(mixer.create(b"y", 1000, 1, 8, 1).is_err());
    mixer.create(b"x", 1000, 1, 8, 1).unwrap();
    let rest = MAX_BUFFER_BYTES - 1;
    assert!(mixer.create(b"y", 1000, 1, 8, rest + 1).is_err());
    mixer.create(b"y", 1000, 1, 8, rest).unwrap();
    mixer.release(b"y");
    mixer.create(b"y", 1000, 1, 8, rest).unwrap();
}

#[test]
fn a_finished_wave_is_flushed_and_positioned_at_its_end() {
    struct Failing;
    impl Write for Failing {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            Ok(bytes.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Err(io::Error::other("disk full"))
        }
    }
    impl Seek for Failing {
        fn seek(&mut self, _: SeekFrom) -> io::Result<u64> {
            Ok(0)
        }
    }
    assert!(PcmWaveWriter::new(Failing, 1).unwrap().finish().is_err());
    assert!(PcmWaveWriter::new(Failing, 0).is_err());
    let mut wave = PcmWaveWriter::new(Cursor::new(Vec::new()), 44100).unwrap();
    wave.write_all(&[1; 8]).unwrap();
    assert_eq!(wave.finish().unwrap().position(), 52);
}

#[test]
fn an_advance_longer_than_the_write_buffer_matches_short_ones() {
    let render = |ticks: &[i64], hz: u32| {
        let mut mixer = AudioMixer::new(44100).unwrap();
        let pcm: Vec<i16> = (0..997).map(|i| (i * 61 % 5003) as i16).collect();
        buffer(&mut mixer, b"x", 1, &pcm);
        if hz != 1000 {
            assert!(mixer.frequency(b"x", hz));
        }
        let mut output = Vec::new();
        mixer.interval(200, 200).unwrap();
        for &tick in ticks {
            mixer.advance(tick, &mut output).unwrap();
        }
        output
    };
    let ticks: Vec<_> = (1..=200).collect();
    for hz in [1000, 44089] {
        let whole = render(&[200], hz);
        assert_eq!(whole.len(), 8820);
        assert!(whole == render(&ticks, hz));
    }
}

#[test]
fn gains_are_the_measured_ones() {
    for (db, factor) in [
        (-1, 64785),
        (-24, 64785),
        (-25, 64044),
        (-99, 59085),
        (-600, 33226),
        (-2000, 6629),
        (-5000, 209),
        (-9644, 1),
        (-9645, 0),
        (-10_000, 0),
        (i32::MIN, 0),
    ] {
        assert_eq!(gain(db), factor as f32 / 65535.0, "{db}");
    }
    assert_eq!((gain(0), gain(1)), (1.0, 1.0));
}

#[test]
fn a_changed_gain_is_reached_in_a_straight_line_of_4_ms() {
    let mut mixer = AudioMixer::new(48000).unwrap();
    ring(&mut mixer, 48000, &[8000; 4096]);
    // Nothing was heard yet, so there is nothing to fade from.
    assert!(mixer.volume(b"x", -10_000));
    assert_eq!(pass(&mut mixer, 1), [[0.0; 2]; 48]);
    assert!(mixer.volume(b"x", 0));
    let output = pass(&mut mixer, 1);
    let line = |at: usize| 8000.0 * at as f32 / 192.0;
    close(
        &left(&output),
        &(1..=48).map(line).collect::<Vec<_>>(),
        0.05,
    );
    // The same value again does not start over.
    assert!(mixer.volume(b"x", 0) && mixer.pan(b"x", 0));
    let output = pass(&mut mixer, 4);
    let rest: Vec<_> = (49..=240).map(|at| line(at.min(192))).collect();
    close(&left(&output), &rest, 0.05);
    assert!(left(&output)[143..].iter().all(|&s| s == 8000.0));
    // Another value on the way starts from where the gain is now.
    assert!(mixer.pan(b"x", 10_000));
    let output = pass(&mut mixer, 2);
    assert!((output[95][0] * 32768.0 - 4000.0).abs() < 0.1);
    assert_eq!(output[95][1], 8000.0 / 32768.0);
    assert!(mixer.pan(b"x", 0));
    let output = pass(&mut mixer, 4);
    assert!((output[0][0] * 32768.0 - 4000.0 - 4000.0 / 192.0).abs() < 0.1);
    assert!((output[190][0] * 32768.0 - 8000.0 + 4000.0 / 192.0).abs() < 0.1);
    assert_eq!(output[191], [8000.0 / 32768.0; 2]);
}

#[test]
fn stop_and_play_are_hard_and_a_gain_ramps_across_them() {
    let mut mixer = AudioMixer::new(1000).unwrap();
    ring(&mut mixer, 1000, &[8000; 64]);
    assert_eq!(left(&pass(&mut mixer, 2)), [8000.0; 2]);
    mixer.stop(b"x");
    assert!(mixer.volume(b"x", -10_000));
    assert_eq!(left(&pass(&mut mixer, 2)), [0.0; 2]);
    mixer.play(b"x");
    let output = left(&pass(&mut mixer, 6));
    assert_eq!(output, [6000.0, 4000.0, 2000.0, 0.0, 0.0, 0.0]);
    mixer.stop(b"x");
    assert!(mixer.volume(b"x", 0));
    mixer.play(b"x");
    let output = left(&pass(&mut mixer, 5));
    assert_eq!(output, [2000.0, 4000.0, 6000.0, 8000.0, 8000.0]);
}

#[test]
fn an_impulse_comes_out_as_the_system_mixer_gives_it() {
    // Read off the mix of a DirectSound buffer, at 48000 Hz.
    for (rate, points) in [
        (
            22050,
            [
                (0.215625, 0.898586),
                (0.5125, 0.620225),
                (0.796875, 0.263291),
                (1.296875, -0.173855),
                (-2.703125, 0.106615),
                (5.390625, -0.031230),
                (-11.60625, -0.008650),
                (19.30625, 0.001885),
                (-27.184375, 0.000073),
                (30.49375, -0.000008),
            ],
        ),
        (
            44100,
            [
                (0.1875, 0.914833),
                (0.5125, 0.620221),
                (0.8375, 0.213578),
                (1.26875, -0.162267),
                (-2.73125, 0.101748),
                (5.43125, -0.035625),
                (-11.59375, -0.008257),
                (19.29375, 0.001929),
                (-27.2125, 0.000077),
                (30.50625, -0.000008),
            ],
        ),
    ] {
        let kernel = Kernel::new(rate, 48000);
        for (t, expected) in points {
            // The impulse is `t` frames before the position that is asked for.
            let mut window = vec![[0.0; 2]; kernel.half() * 2];
            let whole = f64::floor(t);
            window[(kernel.half() as f64 - 1.0 - whole) as usize] = [1.0, -1.0];
            let [l, r] = kernel.sample(&window, t - whole);
            assert!(
                (f64::from(l) - expected).abs() < 5e-6,
                "{t}: {l} {expected}"
            );
            assert_eq!(l, -r);
        }
        // Through the mixer: the peak is at its time, neither early nor late.
        let mut mixer = AudioMixer::new(48000).unwrap();
        let mut pcm = vec![0; 1024];
        pcm[100] = 16384;
        ring(&mut mixer, rate, &pcm);
        let output = pass(&mut mixer, 20);
        for (at, frame) in output.iter().enumerate() {
            let t = at as f64 * f64::from(rate) / 48000.0 - 100.0;
            let whole = t.floor();
            let mut window = vec![[0.0; 2]; kernel.half() * 2];
            let place = kernel.half() as f64 - 1.0 - whole;
            if (0.0..window.len() as f64).contains(&place) {
                window[place as usize] = [0.5; 2];
            }
            let expected = kernel.sample(&window, t - whole)[0];
            assert!(
                (frame[0] - expected).abs() < 1e-6,
                "{at}: {frame:?} {expected}"
            );
        }
    }
}

#[test]
fn a_kernel_keeps_the_level_at_every_phase() {
    for (source, output) in [
        (11025, 44100),
        (44100, 44100),
        (48000, 44100),
        (200_000, 44100),
    ] {
        let kernel = Kernel::new(source, output);
        let window = vec![[1.0, 0.5]; kernel.half() * 2];
        for at in 0..=1000 {
            let [l, r] = kernel.sample(&window, f64::from(at) / 1000.0);
            assert!(
                (l - 1.0).abs() < 1e-4 && (r - 0.5).abs() < 1e-4,
                "{source} {at}: {l}"
            );
        }
    }
}

#[test]
fn what_the_output_cannot_hold_is_filtered_out() {
    // 18 kHz passes at 48 kHz, 30 kHz would fold back to 14.1 kHz.
    let tone = |hz: f64, rate: f64| -> Vec<i16> {
        (0..rate as usize)
            .map(|at| ((at as f64 * hz / rate * std::f64::consts::TAU).sin() * 20000.0) as i16)
            .collect()
    };
    let level = |rate: u32, hz: f64| {
        let mut mixer = AudioMixer::new(44100).unwrap();
        ring(&mut mixer, rate, &tone(hz, f64::from(rate)));
        let output = left(&pass(&mut mixer, 100));
        let sum: f32 = output[1000..].iter().map(|s| s * s).sum();
        (sum / (output.len() - 1000) as f32).sqrt() / 14142.0
    };
    assert!((level(48000, 18000.0) - 1.0).abs() < 0.01);
    assert!(level(96000, 30000.0) < 1e-3);
    assert!((level(22050, 8000.0) - 1.0).abs() < 0.01);
}

#[test]
fn equal_rates_are_passed_through_and_a_changed_frequency_stays_cubic() {
    let pcm: Vec<i16> = (0..1024).map(|at| (at * 7919 % 20011) as i16).collect();
    let direct: Vec<_> = pcm.iter().map(|&s| f32::from(s)).collect();
    let mut mixer = AudioMixer::new(44100).unwrap();
    ring(&mut mixer, 44100, &pcm);
    assert_eq!(left(&pass(&mut mixer, 10)), direct[..441]);

    // The same frequency set while it plays changes nothing that is heard at
    // this rate, but the buffer no longer takes the long filter.
    let sample = |set: &dyn Fn(&mut AudioMixer)| {
        let mut mixer = AudioMixer::new(44100).unwrap();
        ring(&mut mixer, 22050, &pcm);
        set(&mut mixer);
        left(&pass(&mut mixer, 10))
    };
    let long = sample(&|_| ());
    let cubic = sample(&|mixer| assert!(mixer.frequency(b"x", 22050)));
    for at in (2..200).step_by(2) {
        assert!((cubic[at] - direct[at / 2]).abs() < 0.01);
        let p = &direct[at / 2 - 1..at / 2 + 3];
        let expected = (9.0 * (p[1] + p[2]) - p[0] - p[3]) / 16.0;
        assert!((cubic[at + 1] - expected).abs() < 0.01, "{at}");
    }
    assert!(long.iter().zip(&cubic).any(|(a, b)| (a - b).abs() > 100.0));
    let stopped = |hz: u32| {
        sample(&|mixer| {
            mixer.stop(b"x");
            assert!(mixer.frequency(b"x", hz));
            assert!(mixer.frequency(b"x", 22050));
            mixer.play(b"x");
        })
    };
    assert_eq!(stopped(22050), long);
    assert_eq!(stopped(0), long);
    assert_eq!(stopped(22051), cubic);
    // A new ring starts over.
    let mut mixer = AudioMixer::new(44100).unwrap();
    ring(&mut mixer, 22050, &pcm);
    assert!(mixer.frequency(b"x", 1000));
    ring(&mut mixer, 22050, &pcm);
    assert_eq!(left(&pass(&mut mixer, 10)), long);
}

#[test]
fn a_frequency_set_at_any_time_does_not_move_what_is_heard() {
    let omega = 3000.0 * std::f64::consts::TAU / 44100.0;
    let pcm: Vec<i16> = (0..44100)
        .map(|at| ((f64::from(at) * omega).sin() * 20000.0) as i16)
        .collect();
    for at in [0, 1, 5, 13] {
        for hz in [44100, 44144] {
            let mut mixer = AudioMixer::new(44100).unwrap();
            pass(&mut mixer, at);
            ring(&mut mixer, 44100, &pcm);
            let mut output = left(&pass(&mut mixer, 20));
            assert!(mixer.frequency(b"x", hz));
            output.extend(left(&pass(&mut mixer, 7)));
            output.extend(left(&pass(&mut mixer, 13)));
            // Each sample of a tone follows from the two before it.
            for (n, at) in output.windows(3).enumerate().skip(1) {
                let expected = 2.0 * omega.cos() * f64::from(at[1]) - f64::from(at[0]);
                let error = (f64::from(at[2]) - expected).abs();
                assert!(error < 60.0, "{hz} {n}: {at:?}");
            }
        }
    }
}

#[test]
fn a_sound_that_starts_muted_is_in_full_swing_when_it_is_heard() {
    let mut mixer = AudioMixer::new(44100).unwrap();
    ring(&mut mixer, 1000, &[5000; 1000]);
    assert!(mixer.volume(b"x", -10_000));
    pass(&mut mixer, 200);
    assert!(mixer.volume(b"x", 0));
    let output = left(&pass(&mut mixer, 40));
    for (at, sample) in output.iter().enumerate() {
        let expected = 5000.0 * (at + 1).min(176) as f32 / 176.0;
        assert!((sample - expected).abs() < 1.0, "{at}: {sample}");
    }
}

#[test]
fn a_mute_does_not_keep_bytes_that_were_replaced() {
    let mut mixer = AudioMixer::new(44100).unwrap();
    ring(&mut mixer, 22050, &[5000; 4096]);
    pass(&mut mixer, 5);
    assert!(mixer.volume(b"x", -10_000));
    pass(&mut mixer, 5);
    mixer.write(b"x", 0, &[0; 8192]).unwrap();
    pass(&mut mixer, 1);
    assert!(mixer.volume(b"x", 0));
    let output = left(&pass(&mut mixer, 5));
    assert!(output[60..].iter().all(|s| s.abs() < 1.0));
    // Frames that the filter still holds were heard before.
    let first = output[..20].iter().map(|s| s.abs()).fold(0.0, f32::max);
    assert!(first < 300.0, "{first}");
}

#[test]
fn cubic_interpolation_is_exact_for_a_cubic() {
    let f = |x: f32| 0.1 * x * x * x - 0.3 * x * x + 0.2 * x + 0.4;
    let frames = [-1.0, 0.0, 1.0, 2.0].map(|x| [f(x), -f(x)]);
    for at in 0..=16 {
        let t = at as f32 / 16.0;
        let [l, r] = kernel::cubic(&frames, t);
        assert!((l - f(t)).abs() < 1e-6 && (r + f(t)).abs() < 1e-6, "{t}");
    }
}

#[test]
fn a_refill_cannot_change_what_was_heard() {
    // The half that was left is overwritten while the filter still holds it.
    let pcm: Vec<i16> = (0..256).map(|at| (at * 7919 % 20011) as i16).collect();
    let render = |ms: i64, refill: Option<usize>| {
        let mut mixer = AudioMixer::new(44100).unwrap();
        ring(&mut mixer, 22050, &pcm);
        let mut output = pass(&mut mixer, ms);
        if let Some(offset) = refill {
            mixer.write(b"x", offset, &[0x55; 200]).unwrap();
        }
        output.extend(pass(&mut mixer, 3));
        output
    };
    // 6 ms are 132.3 frames. 12 ms are 264.6, which is past the seam.
    for (ms, offset) in [(6, 0), (12, 312)] {
        assert!(render(ms, None) == render(ms, Some(offset)), "{ms}");
    }
}

#[test]
fn playing_on_reads_what_lies_ahead_again() {
    let mut mixer = AudioMixer::new(44100).unwrap();
    ring(&mut mixer, 22050, &[5000; 1024]);
    // 2 ms are 44.1 frames, the last one read is 44.
    pass(&mut mixer, 2);
    mixer.stop(b"x");
    pass(&mut mixer, 1);
    mixer.write(b"x", 90, &[0; 1958]).unwrap();
    let mut other = AudioMixer::new(44100).unwrap();
    let mut pcm = [0; 1024];
    pcm[..45].fill(5000);
    ring(&mut other, 22050, &pcm);
    let expected = pass(&mut other, 4).split_off(89);
    mixer.play(b"x");
    let output = pass(&mut mixer, 2);
    assert_eq!(output.len(), expected.len());
    for (a, b) in output.iter().zip(&expected) {
        // Half a frame apart at most: both start on a frame of the output.
        assert!((a[0] - b[0]).abs() < 0.06, "{a:?} {b:?}");
    }
    assert!(output[60][0].abs() < 1e-4);
    // Play on a buffer that plays does nothing, neither now nor to a Play
    // that was not heard yet.
    let render = |plays: usize, stop: bool| {
        let mut mixer = AudioMixer::new(44100).unwrap();
        ring(&mut mixer, 22050, &[5000; 1024]);
        pass(&mut mixer, 2);
        if stop {
            mixer.stop(b"x");
        }
        mixer.write(b"x", 90, &[0; 1958]).unwrap();
        for _ in 0..plays {
            mixer.play(b"x");
        }
        pass(&mut mixer, 2)
    };
    assert_eq!(render(1, true), render(2, true));
    assert_eq!(render(0, false), render(1, false));
    assert_ne!(render(1, true), render(1, false));
}

#[test]
fn the_filter_starts_from_silence_wherever_the_cursor_is() {
    let mut mixer = AudioMixer::new(44100).unwrap();
    ring(&mut mixer, 22050, &[5000; 4096]);
    let start = pass(&mut mixer, 5);
    let mut mixer = AudioMixer::new(44100).unwrap();
    ring(&mut mixer, 22050, &[5000; 4096]);
    mixer.interval(20, 0).unwrap();
    mixer.advance(20, &mut Vec::new()).unwrap();
    mixer.interval(25, 5).unwrap();
    let mut output = Vec::new();
    mixer.advance(25, &mut output).unwrap();
    assert_eq!(output, start);
    // Half of the filter holds silence at the first frame.
    assert!((output[0][0] * 32768.0 - 5000.0 * 0.98).abs() < 100.0);
    assert!(
        output[8..40]
            .iter()
            .any(|f| (f[0] * 32768.0 - 5000.0).abs() > 20.0)
    );
}

#[test]
fn a_side_alone_is_heard() {
    for (pan, expected) in [(10_000, [0.0, 8000.0]), (-10_000, [8000.0, 0.0])] {
        let mut mixer = AudioMixer::new(1000).unwrap();
        ring(&mut mixer, 1000, &[8000; 64]);
        assert!(mixer.pan(b"x", pan));
        assert_eq!(samples(&pass(&mut mixer, 1)), expected);
        assert_eq!(samples(&pass(&mut mixer, 1)), expected);
    }
}

#[test]
fn a_cubic_buffer_stays_so_at_equal_rates() {
    let pcm: Vec<i16> = (0..1024).map(|at| (at * 7919 % 20011) as i16).collect();
    let mut mixer = AudioMixer::new(44100).unwrap();
    ring(&mut mixer, 44100, &pcm);
    assert!(mixer.frequency(b"x", 22050));
    // 3 ms at half the rate leave the cursor between two frames.
    pass(&mut mixer, 3);
    assert_eq!(mixer.cursor(b"x"), Some((132, 150)));
    let begin = mixer.written_frames as f64;
    assert!(mixer.frequency(b"x", 44100));
    let output = left(&pass(&mut mixer, 2));
    for (at, sample) in output.iter().enumerate() {
        let position = 66.15 + (begin + at as f64) - 3.0 * 44.1;
        let whole = position.floor() as usize;
        let frames = [0, 1, 2, 3].map(|at| [f32::from(pcm[whole - 1 + at]); 2]);
        let expected = kernel::cubic(&frames, (position - whole as f64) as f32)[0];
        assert!((sample - expected).abs() < 0.1, "{at}: {sample} {expected}");
    }
}

#[test]
fn a_filter_that_was_left_behind_is_read_anew() {
    let pcm: Vec<i16> = (0..4096).map(|at| (at * 7919 % 20011) as i16).collect();
    // Time that is heard by nobody, 1 ms or far more than the filter's length.
    for ms in [1, 100, 5000] {
        let mut mixer = AudioMixer::new(44100).unwrap();
        ring(&mut mixer, 22050, &pcm);
        pass(&mut mixer, 10);
        mixer.interval(10 + ms, 10).unwrap();
        let mut output = Vec::new();
        mixer.advance(10 + ms, &mut output).unwrap();
        assert!(output.is_empty());
        mixer.interval(30 + ms, 30).unwrap();
        mixer.advance(30 + ms, &mut output).unwrap();
        let mut other = AudioMixer::new(44100).unwrap();
        ring(&mut other, 22050, &pcm);
        other.interval(ms, 0).unwrap();
        other.advance(ms, &mut Vec::new()).unwrap();
        other.interval(30 + ms, 30).unwrap();
        let mut whole = Vec::new();
        other.advance(30 + ms, &mut whole).unwrap();
        assert_eq!(output, whole[441..], "{ms}");
    }
    // The same for one that was too quiet to be mixed.
    let mut mixer = AudioMixer::new(44100).unwrap();
    ring(&mut mixer, 22050, &pcm);
    assert!(mixer.volume(b"x", -10_000));
    let mut output = pass(&mut mixer, 10);
    assert!(output.iter().all(|&frame| frame == [0.0; 2]));
    assert!(mixer.volume(b"x", 0));
    output.extend(pass(&mut mixer, 20));
    let mut other = AudioMixer::new(44100).unwrap();
    ring(&mut other, 22050, &pcm);
    let whole = pass(&mut other, 30);
    assert_eq!(output[441 + 176..], whole[441 + 176..]);
}

#[test]
fn a_ring_shorter_than_the_filter_repeats_inside_it() {
    let mut mixer = AudioMixer::new(44100).unwrap();
    ring(&mut mixer, 22050, &[3000]);
    let output = left(&pass(&mut mixer, 50));
    assert!(output[100..].iter().all(|s| (s - 3000.0).abs() < 1.0));
}

#[test]
fn kernels_are_shared_and_their_number_is_bounded() {
    let mut mixer = AudioMixer::new(44100).unwrap();
    assert!(Arc::ptr_eq(&mixer.kernel(22050), &mixer.kernel(44100)));
    let first = mixer.kernel(48000);
    assert!(!Arc::ptr_eq(&first, &mixer.kernel(44100)));
    for rate in 0..40 {
        mixer.kernel(50_000 + rate);
    }
    assert_eq!(mixer.kernels.len(), MAX_KERNELS);
    // One for the rate of the file, not one for each pitch.
    let mut mixer = AudioMixer::new(44100).unwrap();
    ring(&mut mixer, 48000, &[1; 64]);
    for hz in 50_000..50_010 {
        assert!(mixer.frequency(b"x", hz));
        pass(&mut mixer, 1);
    }
    assert_eq!(mixer.kernels.len(), 1);
    let mut mixer = AudioMixer::new(44100).unwrap();
    for rate in 0..40 {
        mixer.kernel(50_000 + rate);
    }
    let first = mixer.kernel(50_039);
    for rate in 0..16 {
        mixer.kernel(60_000 + rate);
    }
    assert!(!Arc::ptr_eq(&first, &mixer.kernel(50_039)));
}

#[test]
fn a_wave_file_clips_what_goes_beyond_full_scale() {
    let mut wave = PcmWaveWriter::new(Cursor::new(Vec::new()), 44100).unwrap();
    let frames = [[1.5, -1.5], [0.25, -0.00002], [1.0, -1.0]];
    wave.frames(&frames).unwrap();
    wave.frames(&vec![[0.5; 2]; 1500]).unwrap();
    let bytes = wave.finish().unwrap().into_inner();
    let samples: Vec<_> = bytes[44..]
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&s| i16::from_le_bytes(s))
        .collect();
    assert_eq!(samples[..6], [32767, -32768, 8192, -1, 32767, -32768]);
    assert_eq!(samples[6..], [16384; 3000]);
}

fn soft(rate: u32) -> AudioMixer {
    let mut mixer = AudioMixer::new(44100).unwrap();
    mixer.soft_cuts(true);
    let pcm: Vec<i16> = (0..rate)
        .map(|at| {
            let x = f64::from(at) * 441.0 * std::f64::consts::TAU / f64::from(rate);
            (x.sin() * 20000.0) as i16
        })
        .collect();
    ring(&mut mixer, rate, &pcm);
    mixer
}
fn half_cosine(at: usize) -> f32 {
    ((at as f32 / 352.0 * std::f32::consts::PI).cos() + 1.0) / 2.0
}

#[test]
fn a_sound_cut_off_goes_on_while_it_dies_away() {
    type Cut = fn(&mut AudioMixer);
    let cuts: [Cut; 4] = [
        |mixer| mixer.stop(b"x"),
        |mixer| mixer.release(b"x"),
        // What the engine does on removal.
        |mixer| {
            assert!(mixer.volume(b"x", -10000));
            mixer.stop(b"x");
            mixer.release(b"x");
        },
        |mixer| mixer.create(b"x", 44100, 1, 16, 8).unwrap(),
    ];
    for (rate, frequency) in [(44100, 0), (22050, 0), (48000, 0), (22050, 30000)] {
        for ms in [3, 13, 20] {
            for cut in cuts {
                let mut whole = soft(rate);
                let mut mixer = soft(rate);
                assert!(whole.volume(b"x", -600) && mixer.volume(b"x", -600));
                for mixer in [&mut whole, &mut mixer] {
                    assert!(mixer.frequency(b"x", frequency));
                    // Its clocks need not read the same.
                    mixer.interval(7, 0).unwrap();
                    mixer.advance(7, &mut Vec::new()).unwrap();
                }
                assert_eq!(pass(&mut whole, ms), pass(&mut mixer, ms));
                cut(&mut mixer);
                let (whole, tail) = (pass(&mut whole, 20), pass(&mut mixer, 20));
                let faded: Vec<_> = whole
                    .iter()
                    .enumerate()
                    .map(|(at, frame)| {
                        frame.map(|s| if at < 352 { s * half_cosine(at) } else { 0.0 })
                    })
                    .collect();
                close(&samples(&tail), &samples(&faded), 0.2);
                assert!(tail[352..].iter().all(|frame| *frame == [0.0; 2]));
            }
        }
    }
}

#[test]
fn a_soft_cut_stops_the_cursor_and_leaves_the_sound_as_it_was() {
    for frequency in [44100, 30000] {
        let mut hard = soft(44100);
        hard.soft_cuts(false);
        let mut mixer = soft(44100);
        for mixer in [&mut hard, &mut mixer] {
            pass(mixer, 10);
            assert!(mixer.frequency(b"x", frequency) && mixer.volume(b"x", -300));
            pass(mixer, 2);
            mixer.stop(b"x");
        }
        assert_eq!(hard.cursor(b"x"), mixer.cursor(b"x"));
        pass(&mut hard, 30);
        pass(&mut mixer, 30);
        assert_eq!(hard.cursor(b"x"), mixer.cursor(b"x"));
        // What was heard before the stop stays, whatever the ring holds now.
        hard.write(b"x", 0, &[7; 8000]).unwrap();
        mixer.write(b"x", 0, &[7; 8000]).unwrap();
        hard.play(b"x");
        mixer.play(b"x");
        assert_eq!(pass(&mut hard, 20), pass(&mut mixer, 20));
    }
}

#[test]
fn only_sounds_that_are_heard_leave_a_tail() {
    let mut mixer = soft(44100);
    // Never mixed, then stopped twice, then released.
    mixer.release(b"x");
    assert!(pass(&mut mixer, 10).iter().all(|frame| *frame == [0.0; 2]));
    let mut mixer = soft(44100);
    pass(&mut mixer, 10);
    mixer.stop(b"x");
    pass(&mut mixer, 10);
    mixer.stop(b"x");
    mixer.release(b"x");
    mixer.release(b"x");
    assert!(pass(&mut mixer, 10).iter().all(|frame| *frame == [0.0; 2]));
    let mut mixer = soft(44100);
    assert!(mixer.volume(b"x", -10000));
    pass(&mut mixer, 10);
    mixer.release(b"x");
    assert!(pass(&mut mixer, 10).iter().all(|frame| *frame == [0.0; 2]));
    let mut mixer = soft(44100);
    mixer.soft_cuts(false);
    pass(&mut mixer, 3);
    mixer.release(b"x");
    assert!(pass(&mut mixer, 10).iter().all(|frame| *frame == [0.0; 2]));
}

#[test]
fn tails_add_up_and_run_over_several_ticks() {
    let mut one = soft(44100);
    pass(&mut one, 3);
    assert!(one.pan(b"x", 900));
    pass(&mut one, 5);
    one.release(b"x");
    let tail = pass(&mut one, 10);
    for frame in &tail {
        assert!((frame[0] - frame[1] * gain(-900)).abs() < 1e-5);
    }
    // A sound that goes on is heard with it.
    let mut other = soft(44100);
    let pcm = other.buffers[&b"x"[..]].bytes.clone();
    other.create(b"y", 44100, 1, 16, pcm.len()).unwrap();
    other.write(b"y", 0, &pcm).unwrap();
    other.play(b"y");
    let mut alone = soft(44100);
    pass(&mut other, 8);
    pass(&mut alone, 8);
    other.release(b"x");
    let (with, alone) = (pass(&mut other, 10), pass(&mut alone, 10));
    for (at, (with, alone)) in with.iter().zip(&alone).enumerate() {
        let fade = if at < 352 { half_cosine(at) } else { 0.0 };
        assert!((with[0] - alone[0] * (1.0 + fade)).abs() < 1e-5);
    }
    let mut mixer = soft(44100);
    let pcm = mixer.buffers[&b"x"[..]].bytes.clone();
    mixer.create(b"y", 44100, 1, 16, pcm.len()).unwrap();
    mixer.write(b"y", 0, &pcm).unwrap();
    mixer.play(b"y");
    pass(&mut mixer, 3);
    assert!(mixer.pan(b"x", 900) && mixer.pan(b"y", 900));
    pass(&mut mixer, 5);
    mixer.release(b"x");
    mixer.release(b"y");
    let mut both = Vec::new();
    for _ in 0..10 {
        both.extend(pass(&mut mixer, 1));
    }
    let doubled: Vec<_> = tail.iter().map(|frame| frame.map(|s| s * 2.0)).collect();
    assert!(tail[..176].iter().any(|frame| frame[0].abs() > 0.1));
    close(&samples(&both), &samples(&doubled), 0.01);
    assert!(mixer.tail.is_empty());
}
